use af_desk_db::DbError;
use af_desk_db::outbound_send_outcomes::{
    FailedOutboundSend, OutboundSendDelivery, OutboundSendKey,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::event_hub::sync_db_events_and_notify;
use crate::features::read_api::registry::Registry;
use crate::mobile_project_guard::request_read_scope;
use crate::mobile_project_scope::bot_in_scope;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

pub(crate) fn is_send_execute(method: &Method, path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    *method == Method::POST
        && matches!(
            parts.as_slice(),
            ["", "api", "connectors", id, "send-execute"] if !id.is_empty()
        )
}

pub(crate) fn phone_may_send(method: &Method, path: &str, scope: &str) -> bool {
    scope == "mobile:standard" && is_send_execute(method, path)
}

fn asked_send(ctx: &Batch3Context<'_>, connector_id: &str) -> OutboundSendKey {
    let body: Value = serde_json::from_slice(ctx.body).unwrap_or_default();
    let said = |key: &str| {
        body[key]
            .as_str()
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    OutboundSendKey {
        approval_id: said("approvalId"),
        connector_id: connector_id.to_string(),
        bot_id: said("botId"),
        run_id: said("runId"),
    }
}

pub(crate) async fn refuse_other_projects(
    ctx: &Batch3Context<'_>,
    connector_id: &str,
) -> Option<Response<Full<Bytes>>> {
    let scope = request_read_scope(ctx);
    if !scope.is_restricted() {
        return None;
    }
    let asked = asked_send(ctx, connector_id);
    let allowed = run_db(ctx.db, move |db| {
        let owner = db.outbound_send_owner(&asked.approval_id)?;
        if owner != Some((asked.bot_id.clone(), asked.connector_id)) {
            return Ok(false);
        }
        bot_in_scope(db, &Registry::aliases(db)?, &scope, &asked.bot_id)
    })
    .await;
    match allowed {
        Ok(true) => None,
        Ok(false) => Some(ctx.err(
            StatusCode::NOT_FOUND,
            "approval_not_found",
            "Outbound send approval not found",
        )),
        Err(err) => Some(db_error_response(err, &ctx.as_batch1())),
    }
}

pub(crate) async fn record_failure(
    ctx: &Batch3Context<'_>,
    failed: FailedOutboundSend,
) -> OutboundSendDelivery {
    let unrecorded = failed.delivery(None);
    let delivery = run_db(ctx.db, move |db| db.fail_outbound_send(&failed))
        .await
        .unwrap_or(unrecorded);
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    delivery
}

pub(crate) fn failure_response(
    ctx: &Batch3Context<'_>,
    status: StatusCode,
    code: &str,
    message: &str,
    delivery: &OutboundSendDelivery,
) -> Response<Full<Bytes>> {
    json_response_opts(
        status,
        &json!({
            "error": { "code": code, "message": message },
            "delivery": delivery,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub(crate) async fn already_started_response(
    ctx: &Batch3Context<'_>,
    connector_id: &str,
) -> Option<Response<Full<Bytes>>> {
    let asked = asked_send(ctx, connector_id);
    let started = run_db(ctx.db, move |db| db.started_outbound_send_delivery(&asked)).await;
    earlier_result_response(ctx, started)
}

pub(crate) async fn already_closed_response(
    ctx: &Batch3Context<'_>,
    key: OutboundSendKey,
) -> Option<Response<Full<Bytes>>> {
    let closed = run_db(ctx.db, move |db| db.closed_outbound_send_delivery(&key)).await;
    earlier_result_response(ctx, closed)
}

fn earlier_result_response(
    ctx: &Batch3Context<'_>,
    earlier: Result<Option<OutboundSendDelivery>, DbError>,
) -> Option<Response<Full<Bytes>>> {
    match earlier {
        Ok(delivery) => delivery.map(|delivery| {
            failure_response(
                ctx,
                StatusCode::CONFLICT,
                "approval_already_consumed",
                "Outbound send approval has already been executed or closed",
                &delivery,
            )
        }),
        Err(err) => Some(db_error_response(err, &ctx.as_batch1())),
    }
}

#[cfg(test)]
mod tests {
    use super::phone_may_send;
    use http::Method;

    #[test]
    fn only_the_send_of_one_approval_is_open_to_a_standard_phone() {
        let path = "/api/connectors/slack-1/send-execute";
        assert!(phone_may_send(&Method::POST, path, "mobile:standard"));
        for scope in ["mobile:readonly", "qa:node", "mobile", ""] {
            assert!(!phone_may_send(&Method::POST, path, scope), "{scope}");
        }
        for method in [Method::PUT, Method::DELETE, Method::PATCH] {
            assert!(
                !phone_may_send(&method, path, "mobile:standard"),
                "{method}"
            );
        }
        for path in [
            "/api/connectors/send-execute",
            "/api/connectors//send-execute",
            "/api/connectors/slack-1/send-execute/",
            "/api/connectors/slack-1/send-execute/x",
            "/api/connectors/slack-1/x/send-execute",
            "/api/connectors/slack-1/send-request",
            "/api/channels/connectors/slack-1/send-execute",
        ] {
            assert!(
                !phone_may_send(&Method::POST, path, "mobile:standard"),
                "{path}"
            );
        }
    }
}
