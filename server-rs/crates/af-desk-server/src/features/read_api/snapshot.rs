use af_desk_db::{
    ProjectionReader,
    settings::{
        disabled_providers_from_settings, read_ui_locale, try_read_settings_json_with_reply_style,
    },
};
use bytes::Bytes;
use chrono::Utc;
use http::StatusCode;
use http::header::{CONTENT_LANGUAGE, HeaderValue};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::capability::snapshot_capabilities;
use crate::providers::all_provider_dtos;
use crate::routes_batch1::{
    AF_INBOX_ID_PREFIX, AfAttachReadView, Batch1Context, db_error_response, run_db,
};
use crate::routes_wave0::json_response_opts;

pub(crate) fn insert_attach_state(af: &mut Value, view: Option<&dyn AfAttachReadView>) {
    if let Some(view) = view
        && let Some(obj) = af.as_object_mut()
    {
        obj.insert("attach".to_string(), view.attach_state());
    }
}

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    match path {
        "/snapshot" => {
            let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
            let data_dir = ctx.data_dir.to_path_buf();
            let version = ctx.version.to_string();
            let host_mode = ctx.host_mode;
            let grant = ctx.grant;
            let discovery = ctx.model_discovery.cloned();
            let capabilities = snapshot_capabilities(&ctx.capability_probe);
            let reply_style_available = ctx.capability_probe.personal_reply_style_state()
                == crate::capability::State::Available;
            let af_view = ctx.af_attach.clone();
            let res = run_db(ctx.db, move |db| {
                let seq = db.head_seq()?;
                let mut settings =
                    try_read_settings_json_with_reply_style(&data_dir, reply_style_available)?;
                let matrix = crate::policy_api::execution_matrix(
                    db, &data_dir, &settings, host_mode, grant,
                )?;
                let allowed_ids = scope.allowed_in(db)?;
                let mut sessions = db.snapshot_sessions_in_projects(allowed_ids.as_deref())?;
                let mut archived_counts = db.archived_session_counts()?;
                let mut inbox = db.list_inbox_for_session(
                    Some("open"),
                    None,
                    None,
                    allowed_ids.as_deref(),
                    500,
                )?;
                let af_inbox_version = af_view.as_deref().map(|view| {
                    let (computed, version) = view.versioned_inbox();
                    inbox.extend(computed);
                    version
                });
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
                let (mut automations, mut scheduled) = if automations_enabled {
                    let mut records = db.list_automations()?;
                    let aliases = scope.aliases_in(db)?;
                    crate::mobile_project_scope::retain_automations(
                        db,
                        &aliases,
                        &scope,
                        &mut records,
                    )?;
                    let scheduled = crate::automations_catalog::upcoming_for_automations(
                        db, &records, None, &aliases, &scope, 20,
                    )?;
                    let automations = records
                        .iter()
                        .map(crate::automation_engine::automation_to_contract)
                        .collect::<Vec<_>>();
                    (automations, scheduled)
                } else {
                    (Vec::new(), json!([]))
                };
                let (orchestrator, mut pms) = db.role_session_refs()?;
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
                let mut runners = db.list_runners()?;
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
                let af_state = if projection.registered_projects()?.is_some() {
                    let mut af = projection.build_af_state_json(machine_state_root.as_deref());
                    insert_attach_state(&mut af, af_view.as_deref());
                    Some(af)
                } else {
                    None
                };

                let mut registry = super::registry::Registry::snapshot(db, af_state.as_ref())?;
                crate::policy_shadow::populate_sessions_effective_autonomy_with_settings(
                    db,
                    &settings,
                    &mut sessions,
                );
                for session in &mut sessions {
                    registry.session(session);
                }
                for item in &mut inbox {
                    if let Some(id) = &mut item.project_id {
                        registry.public_id(id);
                    }
                }
                registry.public_keys(&mut archived_counts);
                registry.public_keys(&mut pms);
                for automation in &mut automations {
                    if let Some(Value::String(id)) = automation.pointer_mut("/target/projectId") {
                        registry.public_id(id);
                    }
                }
                if let Some(rows) = scheduled.as_array_mut() {
                    registry.public_rows(rows);
                }
                let mut af_state = af_state;
                if scope.is_restricted() {
                    let mut filtered_projects = std::mem::take(&mut registry.projects);
                    filtered_projects.retain(|project| scope.allows(Some(&project.id), &registry));
                    registry.projects = filtered_projects;
                    inbox.retain(|item| {
                        !item.id.starts_with(AF_INBOX_ID_PREFIX)
                            || scope.allows(item.project_id.as_deref(), &registry)
                    });
                    archived_counts.retain(|pid, _| scope.allows(Some(pid), &registry));
                    pms.retain(|pid, _| scope.allows(Some(pid), &registry));
                    let mut visible_runners = Vec::with_capacity(runners.len());
                    for runner in runners.drain(..) {
                        if crate::mobile_project_scope::runner_in_scope(
                            db, &registry, &scope, &runner,
                        )? {
                            visible_runners.push(runner);
                        }
                    }
                    runners = visible_runners;
                    crate::mobile_project_scope::filter_settings_value(
                        &registry,
                        &scope,
                        &mut settings,
                    );
                    if let Some(af) = af_state.as_mut() {
                        crate::mobile_project_scope::filter_af_state_value(&registry, &scope, af);
                    }
                }

                let disabled = disabled_providers_from_settings(&settings);
                let provider_descriptors = all_provider_dtos(Some(&data_dir), &disabled);

                let locale = read_ui_locale(&settings);
                let mut body = json!({
                    "seq": seq,
                    "serverVersion": version,
                    "generatedAt": Utc::now().to_rfc3339(),
                    "settings": settings,
                    "projects": registry.projects,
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
                    "executionMatrix": matrix,
                    "providers": provider_descriptors,
                    "runner": runner_status,
                    "runners": runners,
                });
                if let Some(obj) = body.as_object_mut() {
                    if let Some(af) = af_state {
                        obj.insert("af".to_string(), af);
                    }
                    if let Some(version) = af_inbox_version {
                        obj.insert("afInboxVersion".to_string(), version);
                    }
                }
                Ok((body, locale))
            })
            .await;
            Some(match res {
                Ok((payload, locale)) => {
                    let mut resp =
                        json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp);
                    resp.headers_mut()
                        .insert(CONTENT_LANGUAGE, HeaderValue::from_static(locale));
                    let mut volatile = Vec::new();
                    if let Some(at) = payload.get("generatedAt").and_then(Value::as_str)
                        && let Ok(encoded) = serde_json::to_string(at)
                    {
                        volatile.push(format!("\"generatedAt\":{encoded}"));
                    }
                    if let Some(version) = payload.get("afInboxVersion").and_then(Value::as_object)
                        && let Some(rev) = version.get("revision").and_then(Value::as_u64)
                    {
                        let suffix = if version.len() > 1 { "," } else { "}" };
                        volatile.push(format!("\"afInboxVersion\":{{\"revision\":{rev}{suffix}"));
                    }
                    super::etag::mark(&mut resp, true, volatile);
                    resp
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        "/activity" => {
            let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
            let res = run_db(ctx.db, move |db| {
                if scope.is_restricted() {
                    let aliases = super::registry::Registry::aliases(db)?;
                    db.activity_summary_scoped(
                        |pid| scope.allows_or_projectless(pid, &aliases),
                        |pid| scope.allows(pid, &aliases),
                    )
                } else {
                    db.activity_summary()
                }
            })
            .await;
            Some(match res {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        "/af/state" => {
            let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
            let projection = ProjectionReader::for_data_dir(ctx.data_dir);
            let machine_state_root = std::env::var("AGENT_FLOW_STATE_ROOT")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let mut payload = projection.build_af_state_json(machine_state_root.as_deref());
            insert_attach_state(&mut payload, ctx.af_attach.as_deref());
            if scope.is_restricted() {
                let res = run_db(ctx.db, move |db| {
                    let aliases = super::registry::Registry::aliases(db)?;
                    crate::mobile_project_scope::filter_af_state_value(
                        &aliases,
                        &scope,
                        &mut payload,
                    );
                    Ok(payload)
                })
                .await;
                return Some(match res {
                    Ok(filtered) => {
                        json_response_opts(StatusCode::OK, &filtered, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, ctx),
                });
            }
            Some(json_response_opts(
                StatusCode::OK,
                &payload,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        "/settings" => {
            let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
            let reply_style_available = ctx.capability_probe.personal_reply_style_state()
                == crate::capability::State::Available;
            let mut settings =
                try_read_settings_json_with_reply_style(ctx.data_dir, reply_style_available);
            if scope.is_restricted()
                && let Ok(value) = &mut settings
            {
                let aliases = match run_db(ctx.db, super::registry::Registry::aliases).await {
                    Ok(aliases) => aliases,
                    Err(err) => return Some(db_error_response(err, ctx)),
                };
                crate::mobile_project_scope::filter_settings_value(&aliases, &scope, value);
            }
            Some(match settings {
                Ok(settings) => {
                    let locale = read_ui_locale(&settings);
                    let mut resp =
                        json_response_opts(StatusCode::OK, &settings, ctx.csp_host, ctx.skip_csp);
                    resp.headers_mut()
                        .insert(CONTENT_LANGUAGE, HeaderValue::from_static(locale));
                    resp
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use af_desk_db::InboxItemRecord;

    use super::*;

    struct FixedView;

    impl AfAttachReadView for FixedView {
        fn attach_state(&self) -> Value {
            json!({ "running": false, "reason": "not_started", "blocked": [] })
        }

        fn computed_inbox(&self, _project_id: Option<&str>) -> Vec<InboxItemRecord> {
            Vec::new()
        }

        fn versioned_inbox(&self) -> (Vec<InboxItemRecord>, Value) {
            (Vec::new(), json!({ "serverId": "s", "revision": 1 }))
        }
    }

    #[test]
    fn insert_attach_state_omits_the_key_without_a_view_and_never_writes_null() {
        let mut af = json!({ "cards": [] });
        insert_attach_state(&mut af, None);
        assert!(
            af.as_object().is_some_and(|o| !o.contains_key("attach")),
            "{af}"
        );

        insert_attach_state(&mut af, Some(&FixedView));
        assert!(af["attach"].is_object(), "{af}");
        assert_eq!(af["attach"]["reason"], "not_started");
    }
}
