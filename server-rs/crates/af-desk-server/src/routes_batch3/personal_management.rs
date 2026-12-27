use super::{
    Batch3Context,
    connectors_runtime::{self as rt, with_no_store},
    personal_oauth,
};
use crate::batch1_context::db_error_response;
use crate::http_primitives::run_db;
use crate::{
    auth::IngressMode,
    personal_connections::{ALIAS, MANAGEMENT},
    routes_wave0::json_response_opts,
};
use bytes::Bytes;
use http::{Method, Response, StatusCode};
use http_body_util::Full;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rename {
    connection_id: String,
    version: i64,
    alias: String,
}

fn valid(input: &Rename) -> bool {
    input.version>0 && crate::personal_connections::identifier(&input.connection_id)
    && input.alias.trim().chars().count()<=40
    && !input.alias.chars().any(|c| c.is_control() || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))
}

pub(crate) fn matches(method: &Method, path: &str) -> bool {
    (*method == Method::GET && path == MANAGEMENT) || (*method == Method::PUT && path == ALIAS)
}

pub(super) async fn handle(ctx: &Batch3Context<'_>, path: &str) -> Response<Full<Bytes>> {
    if let Err(response) = rt::require_connector_gate_open(ctx).await {
        return with_no_store(*response);
    }
    if !matches!(ctx.ingress_mode, IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local owner required",
        );
    }
    let invalid = || {
        ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Check management request",
        )
    };
    if ctx.raw_query.is_some() || ctx.body.len() > 8192 {
        return invalid();
    }
    let csp = ctx.csp_host.map(str::to_owned);
    let skip = ctx.skip_csp;
    let respond = move |value| json_response_opts(StatusCode::OK, &value, csp.as_deref(), skip);
    let result = if path == ALIAS {
        let Ok(rename) = serde_json::from_slice::<Rename>(ctx.body) else {
            return invalid();
        };
        if !valid(&rename) {
            return invalid();
        }
        run_db(ctx.db, move |db| {
            db.set_personal_alias(&rename.connection_id, rename.version, rename.alias.trim())?;
            Ok(respond(json!({"ok":true})))
        })
        .await
    } else {
        if !ctx.body.is_empty() {
            return invalid();
        }
        let vault = ctx.state.vault();
        let state = ctx.state.clone();
        let configured = rt::env_oauth_client_pair("gmail").0.is_some();
        let services = json!([
            {"kind":"gmail","configured":configured,"scopes":["openid",rt::GMAIL_READ_SCOPE],"operations":["mail.list","mail.read"]},
            {"kind":"google_calendar","configured":configured,"scopes":["openid",crate::personal_connections::calendar::SCOPE],"writeScopes":["openid",crate::personal_connections::calendar::SCOPE,crate::personal_connections::calendar::WRITE_SCOPE],"operations":["calendar.availability"],"writeOperations":["calendar.create"]}
        ]);
        run_db(ctx.db, move |db| {
            db.personal_management(
                |link, suspended, ext_meta| {
                    if link.kind == "slack" {
                        crate::personal_connections::slack::management_status(
                            &state.personal_reads.slack,
                            vault.as_deref(),
                            link,
                            ext_meta,
                        )
                    } else if link.kind == "imap_smtp" {
                        crate::personal_connections::imap::management_status(
                            vault.as_deref(),
                            link,
                            ext_meta,
                        )
                    } else {
                        personal_oauth::connection_status(
                            &state.personal_oauth,
                            vault.as_deref(),
                            link,
                            suspended,
                        )
                    }
                },
                |connections| respond(json!({"connections":connections,"services":services})),
            )
        })
        .await
    };
    with_no_store(match result {
        Ok(page) => page,
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    })
}
