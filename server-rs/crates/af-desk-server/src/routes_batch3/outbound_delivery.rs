use std::time::Duration;

use af_desk_db::ConnectorRuntimeRecord;
use http::StatusCode;
use serde_json::{Map, Value};
use tokio::time::{Instant, sleep, timeout_at};

use crate::routes_batch3::channels_ops::is_pre_send_certain_failure;
use crate::routes_batch3::connectors_runtime::{
    ConnectorEgress, HttpRequestSpec, connector_api_base, extract_external_message_id,
    require_connector_gate_open, safe_connector_http_request,
};
use crate::routes_batch3::{Batch3Context, messenger_rejection};

pub(super) const GATE_CLOSED: &str = "gate_closed_before_dispatch";
const PREPARE_LIMIT: Duration = Duration::from_secs(20);
const CONTAINER_CHECK_PAUSE: Duration = Duration::from_secs(3);
const _: () = assert!(
    PREPARE_LIMIT.as_secs() < 28 && CONTAINER_CHECK_PAUSE.as_secs() < PREPARE_LIMIT.as_secs()
);

pub(super) struct SendFailure {
    pub status: StatusCode,
    pub code: &'static str,
    pub reason_code: String,
    pub message: String,
    pub nothing_was_sent: bool,
}

impl SendFailure {
    fn new(reason_code: &str, message: &str, nothing_was_sent: bool) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            code: "delivery_failed",
            reason_code: reason_code.to_string(),
            message: message.to_string(),
            nothing_was_sent,
        }
    }

    fn before_publish(self) -> Self {
        Self {
            nothing_was_sent: true,
            ..self
        }
    }
}

pub(super) async fn request_once(
    kind: &str,
    spec: &HttpRequestSpec,
    secrets: &Map<String, Value>,
    egress: &impl ConnectorEgress,
) -> Result<Value, SendFailure> {
    let resp = safe_connector_http_request(
        spec.method,
        &spec.url,
        &spec.headers,
        spec.body.as_deref(),
        egress,
    )
    .await
    .map_err(|fail| SendFailure {
        status: fail.status,
        code: fail.code,
        reason_code: fail.code.to_string(),
        message: fail.message,
        nothing_was_sent: is_pre_send_certain_failure(fail.code),
    })?;
    let body: Value = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
    messenger_rejection::check(kind, resp.status, &body, secrets).map_err(|rejection| {
        SendFailure::new(
            &rejection.code,
            &rejection.message,
            rejection.nothing_was_sent,
        )
    })?;
    if matches!(kind, "slack" | "telegram") && body["ok"] != true {
        return Err(SendFailure::new(
            "upstream_unconfirmed",
            &format!("{kind} did not confirm that the message was sent"),
            false,
        ));
    }
    Ok(body)
}

pub(super) async fn deliver(
    rec: &ConnectorRuntimeRecord,
    spec: &HttpRequestSpec,
    secrets: &Map<String, Value>,
    ctx: &Batch3Context<'_>,
) -> Result<Value, SendFailure> {
    #[cfg(any(test, feature = "test-support"))]
    let prepare_limit = ctx.state.outbound_prepare_limit().unwrap_or(PREPARE_LIMIT);
    #[cfg(not(any(test, feature = "test-support")))]
    let prepare_limit = PREPARE_LIMIT;
    let deadline = Instant::now() + prepare_limit;
    let answer = request_once(&rec.kind, spec, secrets, ctx).await;
    if rec.kind != "threads" {
        return answer;
    }
    let created = answer.map_err(SendFailure::before_publish)?;
    let container_id = container_id(&created).ok_or_else(|| {
        SendFailure::new(
            "threads_container_missing",
            "threads did not return an id for the new post",
            true,
        )
    })?;
    let ready = wait_until_ready(rec, spec, &container_id, secrets, ctx);
    timeout_at(deadline, ready).await.unwrap_or_else(|_| {
        Err(SendFailure::new(
            "threads_container_not_ready",
            "threads did not finish preparing the post in time",
            true,
        ))
    })?;
    if require_connector_gate_open(ctx).await.is_err() {
        return Err(SendFailure::new(
            GATE_CLOSED,
            "Sending was stopped before the post was published",
            true,
        ));
    }
    let publish = HttpRequestSpec {
        method: "POST",
        url: format!("{}_publish", spec.url),
        headers: spec.headers.clone(),
        body: Some(format!("creation_id={container_id}")),
    };
    let published = request_once(&rec.kind, &publish, secrets, ctx).await?;
    if extract_external_message_id(&published).is_none() {
        return Err(SendFailure::new(
            "threads_post_id_missing",
            "threads did not confirm that the post was published",
            false,
        ));
    }
    Ok(published)
}

fn container_id(created: &Value) -> Option<String> {
    extract_external_message_id(created).filter(|id| {
        !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

async fn wait_until_ready(
    rec: &ConnectorRuntimeRecord,
    spec: &HttpRequestSpec,
    container_id: &str,
    secrets: &Map<String, Value>,
    ctx: &Batch3Context<'_>,
) -> Result<(), SendFailure> {
    let check = HttpRequestSpec {
        method: "GET",
        url: format!(
            "{}/v1.0/{container_id}?fields=status,error_message",
            connector_api_base(rec)
        ),
        headers: spec
            .headers
            .iter()
            .filter(|(name, _)| name == "Authorization")
            .cloned()
            .collect(),
        body: None,
    };
    #[cfg(any(test, feature = "test-support"))]
    let check_pause = ctx
        .state
        .outbound_container_check_pause()
        .unwrap_or(CONTAINER_CHECK_PAUSE);
    #[cfg(not(any(test, feature = "test-support")))]
    let check_pause = CONTAINER_CHECK_PAUSE;
    loop {
        let container = match request_once(&rec.kind, &check, secrets, ctx).await {
            Ok(container) => container,
            Err(failure) if failure.nothing_was_sent => return Err(failure),
            Err(_) => Value::Null,
        };
        match container["status"].as_str() {
            Some("FINISHED" | "PUBLISHED") => return Ok(()),
            Some("ERROR" | "EXPIRED") => {
                let reason =
                    messenger_rejection::plain_description(&container["error_message"], secrets)
                        .map_or_else(
                            || "threads could not prepare the post".to_string(),
                            |detail| format!("threads could not prepare the post: {detail}"),
                        );
                return Err(SendFailure::new("threads_container_failed", &reason, true));
            }
            _ => sleep(check_pause).await,
        }
    }
}
