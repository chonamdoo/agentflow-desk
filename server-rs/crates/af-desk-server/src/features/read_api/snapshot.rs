use af_desk_db::{
    ProjectionReader,
    settings::{read_disabled_providers, try_read_settings_json},
};
use bytes::Bytes;
use chrono::Utc;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::capability::snapshot_value;
use crate::providers::all_provider_dtos;
use crate::routes_batch1::{Batch1Context, db_error_response, run_db};
use crate::routes_wave0::json_response_opts;

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    match path {
        "/snapshot" => {
            let data_dir = ctx.data_dir.to_path_buf();
            let version = ctx.version.to_string();
            let host_mode = ctx.host_mode;
            let discovery = ctx.model_discovery.cloned();
            let capabilities = snapshot_value(&ctx.capability_probe);
            let res = run_db(ctx.db, move |db| {
                let seq = db.head_seq()?;
                let settings = try_read_settings_json(&data_dir)?;
                let projects = db.list_projects(false)?;
                let sessions = db.snapshot_sessions()?;
                let archived_counts = db.archived_session_counts()?;
                let inbox = db.list_inbox(Some("open"), None, 500)?;
                let accounts = db.list_provider_accounts().unwrap_or_default();
                let automations_enabled = settings
                    .get("automations")
                    .and_then(|a| a.get("enabled"))
                    .and_then(Value::as_bool)
                    .or_else(|| {
                        settings
                            .get("factory")
                            .and_then(|f| f.get("automations"))
                            .and_then(Value::as_bool)
                    })
                    .unwrap_or(false);
                let automations = if automations_enabled {
                    db.list_automations()?
                } else {
                    Vec::new()
                };
                let scheduled = if automations_enabled {
                    db.list_scheduled_runs(20)?
                } else {
                    Vec::new()
                };
                let (orchestrator, pms) = db.role_session_refs()?;
                let providers = match discovery {
                    Some(cache) => {
                        let items = cache.snapshot_providers(&data_dir, &accounts);
                        if !cache.is_live_discovery_disabled()
                            && tokio::runtime::Handle::try_current().is_ok()
                        {
                            cache.trigger_background_refresh_if_needed(&data_dir, &accounts);
                        }
                        items
                    }
                    None => Vec::new(),
                };
                let runners = db.list_runners()?;
                let home_runner = runners.iter().find(|r| r.is_home);
                let runner_status = match home_runner {
                    Some(r) => json!({
                        "state": r.state,
                        "runnerId": r.runner_id,
                        "version": r.version,
                        "providers": providers,
                        "lastError": r.last_error,
                        "responsive": r.state == "connected",
                    }),
                    None => json!({
                        "state": "disconnected",
                        "runnerId": null,
                        "version": null,
                        "providers": providers,
                        "lastError": null,
                        "responsive": false,
                    }),
                };
                let projection = ProjectionReader::for_data_dir(&data_dir);
                let machine_state_root = std::env::var("AGENT_FLOW_STATE_ROOT")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let af_state = if projection.is_initialized() {
                    Some(projection.build_af_state_json(machine_state_root.as_deref()))
                } else {
                    None
                };

                let disabled = read_disabled_providers(&data_dir);
                let provider_descriptors = all_provider_dtos(&disabled);

                let mut body = json!({
                    "seq": seq,
                    "serverVersion": version,
                    "generatedAt": Utc::now().to_rfc3339(),
                    "settings": settings,
                    "projects": projects,
                    "sessions": sessions,
                    "archivedSessionCounts": archived_counts,
                    "inbox": inbox,
                    "automations": automations,
                    "scheduled": scheduled,
                    "roleSessions": {
                        "orchestrator": orchestrator,
                        "pms": pms,
                    },
                    "hostMode": host_mode,
                    "features": {
                        "automations": automations_enabled,
                    },
                    "capabilities": capabilities,
                    "providers": provider_descriptors,
                    "runner": runner_status,
                    "runners": runners,
                });
                if let Some(af) = af_state
                    && let Some(obj) = body.as_object_mut()
                {
                    obj.insert("af".to_string(), af);
                }
                Ok(body)
            })
            .await;
            Some(match res {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        "/activity" => {
            let res = run_db(ctx.db, |db| db.activity_summary()).await;
            Some(match res {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        "/af/state" => {
            let projection = ProjectionReader::for_data_dir(ctx.data_dir);
            let machine_state_root = std::env::var("AGENT_FLOW_STATE_ROOT")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let payload = projection.build_af_state_json(machine_state_root.as_deref());
            Some(json_response_opts(
                StatusCode::OK,
                &payload,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        "/settings" => Some(match try_read_settings_json(ctx.data_dir) {
            Ok(settings) => {
                json_response_opts(StatusCode::OK, &settings, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, ctx),
        }),
        _ => None,
    }
}
