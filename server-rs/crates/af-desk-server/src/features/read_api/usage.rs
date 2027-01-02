use af_desk_db::{
    AfRunUsageRow, AfTaskUsageRow, DbError, DeskDb, TokenCountsSummary, UsageBucket,
    UsageReportResponse,
};
use bytes::Bytes;
use chrono::{Duration, FixedOffset, Utc};
use http::StatusCode;
use http::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use super::registry::Registry;
use crate::approved_recall::RecallProjectScope;
use crate::artifact_security::with_sandboxed_artifact_headers;
use crate::budget_alerts::{budget_periods_in, budget_storage_ids};
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_wave0::json_response_opts;

fn retain_current_windows(
    limits: &mut af_desk_db::RateLimitsResponse,
    accounts: &[af_desk_db::read::UsageAccount],
    meta: &std::collections::HashMap<
        (String, String, String),
        crate::quota_summary::WindowScopeMeta,
    >,
    dir: &std::path::Path,
    setup: &crate::setup_status::SetupStatusCache,
) {
    let probes = crate::provider_secrets_store::read_probes_map(dir);
    let now = Utc::now();
    let disabled = af_desk_db::read_disabled_providers(dir);
    limits.windows.retain(|w| {
        let provider = crate::providers::SupportedProvider::from_id(&w.provider);
        let Some(scope) = crate::quota_summary::window_meta_lookup(meta, w) else {
            return false;
        };
        if !crate::quota_summary::window_is_current(w, scope, now)
            || af_desk_db::is_provider_disabled(&w.provider, &disabled)
        {
            return false;
        }
        let probe = probes.get(&w.account_id);
        if let Some(account) = accounts.iter().find(|a| a.id == w.account_id) {
            return account.active
                && account.auth_mode == "subscription_cli"
                && provider.is_ok_and(|p| p.account_capabilities().per_account_usage_source)
                && crate::quota_summary::quota_identity_matches(
                    probe,
                    scope.auth_generation,
                    account.profile_isolation == "isolated_dir",
                    now,
                );
        }
        let Ok(provider) = provider else {
            return scope.auth_generation == 0;
        };
        scope.auth_generation == 0
            && (!provider.manual_account_quota()
                || crate::quota_summary::quota_identity_matches(probe, 0, false, now))
            && setup.cached_host_provider_ready(provider) != Some(false)
            && setup.host_observation_current(provider, &w.observed_at)
            && !super::usage_summary::host_probe_signed_out(
                &probes,
                provider,
                &format!("default:{}", provider.id()),
                &format!("host:{}", provider.id()),
                now,
            )
    });
}

pub async fn handle(
    path: &str,
    ctx: &Batch1Context<'_>,
    setup: &std::sync::Arc<crate::setup_status::SetupStatusCache>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/usage/report" {
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let q = parse_query_map(ctx.raw_query);
        let tz_offset = match parse_tz_offset_query(&q) {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, ctx)),
        };
        let (from, to) = default_range(&q, tz_offset);
        let opt_param = |key: &str| {
            q.get(key)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        };
        let host_filter = opt_param("hostId");
        let project_id = opt_param("projectId");
        let provider = opt_param("provider");
        let account_id = opt_param("accountId");
        let model = opt_param("model");
        let role = opt_param("role");
        let source = opt_param("source");
        let server_host_id = ctx.host_state.host_id().map(ToString::to_string);
        let host_mismatch = host_filter
            .as_deref()
            .is_some_and(|want| server_host_id.as_deref() != Some(want));
        let query_host_id = host_filter.clone();
        let response_host_id = server_host_id.clone();
        let res = run_db(ctx.db, move |db| {
            let projects = ScopedUsageProjects::resolve(db, &scope, project_id.as_deref())?;
            let mut report = if host_mismatch {
                empty_usage_report_for_host(
                    db.data_dir(),
                    &from,
                    &to,
                    tz_offset,
                    af_desk_db::read::UsageReportFilters {
                        project_id: projects.requested.as_deref(),
                        allowed_project_ids: projects.allowed.as_deref(),
                        provider: provider.as_deref(),
                        account_id: account_id.as_deref(),
                        model: model.as_deref(),
                        role: role.as_deref(),
                        source: source.as_deref(),
                    },
                )?
            } else {
                db.usage_report_with_filters(
                    &from,
                    &to,
                    tz_offset,
                    af_desk_db::read::UsageReportFilters {
                        project_id: projects.requested.as_deref(),
                        allowed_project_ids: projects.allowed.as_deref(),
                        provider: provider.as_deref(),
                        account_id: account_id.as_deref(),
                        model: model.as_deref(),
                        role: role.as_deref(),
                        source: source.as_deref(),
                    },
                )?
            };
            projects.publish_report(&mut report);
            apply_host_id_to_report(&mut report, response_host_id.as_deref());
            report.query.host_id = query_host_id;
            if report.query.project_id.is_some() {
                report.query.project_id = project_id;
            }
            Ok(report)
        })
        .await;
        return Some(match res {
            Ok(report) => json_response_opts(StatusCode::OK, &report, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/usage/breakdown" {
        let q = parse_query_map(ctx.raw_query);
        let tz_offset = match parse_tz_offset_query(&q) {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, ctx)),
        };
        let group_by = q
            .get("groupBy")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("provider")
            .to_string();
        let (from, to) = default_range(&q, tz_offset);
        let opt_param = |key: &str| {
            q.get(key)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        };
        let params = UsageBreakdownParams {
            group_by,
            from,
            to,
            host_id: opt_param("hostId"),
            project_id: opt_param("projectId"),
            provider: opt_param("provider"),
            account_id: opt_param("accountId"),
            model: opt_param("model"),
            role: opt_param("role"),
            source: opt_param("source"),
            tz_offset,
        };
        return Some(handle_usage_breakdown(ctx, params).await);
    }

    if path == "/usage/export.csv" {
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let q = parse_query_map(ctx.raw_query);
        let tz_offset = match parse_tz_offset_query(&q) {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, ctx)),
        };
        let (from, to) = default_range(&q, tz_offset);
        let project_id = q
            .get("projectId")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let from_disp = from.clone();
        let to_disp = to.clone();
        let res = run_db(ctx.db, move |db| {
            let projects = ScopedUsageProjects::resolve(db, &scope, project_id.as_deref())?;
            db.usage_csv_for_projects(
                &from,
                &to,
                projects.requested.as_deref(),
                projects.allowed.as_deref(),
                tz_offset,
            )
        })
        .await;
        return Some(match res {
            Ok(csv) => {
                let bytes = Bytes::from(csv.into_bytes());
                let safe_from = sanitize_filename_part(&from_disp);
                let safe_to = sanitize_filename_part(&to_disp);
                let disp = format!(
                    "attachment; filename=\"agentflow-usage-{safe_from}-to-{safe_to}.csv\""
                );
                let resp = Response::builder()
                    .status(StatusCode::OK)
                    .header(CONTENT_TYPE, "text/csv; charset=utf-8")
                    .header(CONTENT_LENGTH, bytes.len().to_string())
                    .header(CONTENT_DISPOSITION, disp)
                    .body(Full::new(bytes))
                    .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
                with_sandboxed_artifact_headers(resp)
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    if let Some(session_id) = path.strip_prefix("/usage/sessions/") {
        if session_id.is_empty() || session_id.contains('/') {
            return None;
        }
        let q = parse_query_map(ctx.raw_query);
        let tz_offset = match parse_tz_offset_query(&q) {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, ctx)),
        };
        let from = q
            .get("from")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let to = q
            .get("to")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let conversation_id = q
            .get("conversationId")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let sid = session_id.to_string();
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let mut summary = db.usage_session_in_range_for_conversation(
                &sid,
                conversation_id.as_deref(),
                from.as_deref(),
                to.as_deref(),
                tz_offset,
            )?;
            if let Some(context) = summary.context_usage.as_mut() {
                if crate::mcp_schema_compat::is_class_b_off() {
                    context.compaction.idle = None;
                }
                if let Some(idle) = context.compaction.idle.as_mut() {
                    af_desk_db::idle_compaction::defer_idle_summary_to_account_change(
                        idle,
                        || {
                            crate::session_runner::next_message_reseeds_for_account_change(
                                db, &data_dir, &sid,
                            )
                        },
                    )?;
                }
            }
            Ok(summary)
        })
        .await;
        return Some(match res {
            Ok(summary) => json_response_opts(StatusCode::OK, &summary, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if let Some(project_id) = path.strip_prefix("/usage/projects/") {
        if project_id.is_empty() || project_id.contains('/') {
            return None;
        }
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let pid = project_id.to_string();
        let res = run_db(ctx.db, move |db| {
            let projects = ScopedUsageProjects::resolve(db, &scope, Some(&pid))?;
            if let Some(ids) = projects.allowed {
                return db.usage_project_with_ids(&pid, &ids);
            }
            let mut summary = db.usage_project(projects.requested.as_deref().unwrap_or(&pid))?;
            summary.project_id = pid;
            Ok(summary)
        })
        .await;
        return Some(match res {
            Ok(summary) => json_response_opts(StatusCode::OK, &summary, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/usage/limits" {
        let q = parse_query_map(ctx.raw_query);
        if let Some(raw_headroom) = q
            .get("headroom")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if raw_headroom != "new_task" {
                return Some(crate::routes_wave0::json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "headroom query parameter must be 'new_task'",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let recall_scope = match &ctx.recall_scope {
                Ok(scope) => scope.clone(),
                Err(err) => return Some(err.clone().into_response(ctx.csp_host, ctx.skip_csp)),
            };
            let req_project_id = q
                .get("projectId")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let data_dir_db = ctx.data_dir.to_owned();
            let owned_host_id = ctx.host_state.host_id().map(ToString::to_string);
            let setup = setup.clone();
            let res = run_db(ctx.db, move |db| {
                let aliases = Registry::aliases(db)?;
                let storage_project_id = req_project_id.map(|mut id| {
                    aliases.storage_id(&mut id);
                    id
                });
                if matches!(
                    recall_scope,
                    crate::approved_recall::RecallProjectScope::Projects(_)
                ) && !recall_scope.allows(storage_project_id.as_deref(), &aliases)
                {
                    return Err(DbError::Forbidden {
                        code: "forbidden",
                        message: "Project access denied for headroom query".to_string(),
                    });
                }
                let (mut limits, accounts) = db.usage_limits_with_accounts()?;
                let (window_meta, _) =
                    crate::quota_summary::load_active_window_meta_and_generations(db)?;
                retain_current_windows(&mut limits, &accounts, &window_meta, &data_dir_db, &setup);
                let window_account_meta = super::usage_summary::classify_window_account_meta(
                    &accounts,
                    &limits.windows,
                    &data_dir_db,
                    owned_host_id.as_deref(),
                );
                let enriched_windows = crate::quota_summary::enrich_windows_with_origin(
                    limits.windows,
                    &window_meta,
                    owned_host_id.as_deref(),
                    &window_account_meta,
                );
                let now = Utc::now();
                let headroom = crate::provider_headroom::evaluate_new_task_headroom_from_db(
                    db,
                    &data_dir_db,
                    storage_project_id.as_deref(),
                    &std::collections::BTreeMap::new(),
                    now,
                )?;
                let mut payload = json!({
                    "windows": enriched_windows,
                    "warnPercent": limits.warn_percent,
                    "billing": limits.billing,
                    "headroom": headroom,
                });
                if let Some(hid) = owned_host_id
                    && let Some(obj) = payload.as_object_mut()
                {
                    obj.insert("hostId".to_string(), Value::String(hid));
                }
                Ok(payload)
            })
            .await;
            return Some(match res {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, ctx),
            });
        }
        let data_dir = ctx.data_dir.to_owned();
        let setup = std::sync::Arc::clone(setup);
        let probe_setup = setup.clone();
        let data_dir_db = data_dir.clone();
        let res = run_db(ctx.db, move |db| {
            let (mut limits, accounts) = db.usage_limits_with_accounts()?;
            let (mut window_meta, account_generations) =
                crate::quota_summary::load_active_window_meta_and_generations(db)?;
            if let Some(observation) =
                crate::providers::agy_usage_probe::host_usage_for_limits(&data_dir_db, &probe_setup)
            {
                let obs_at = observation.observed_at.clone();
                let appended = crate::providers::agy_usage_probe::append_host_usage(
                    &mut limits,
                    db,
                    observation,
                );
                for window_id in appended {
                    window_meta.insert(
                        (
                            crate::providers::agy_usage_probe::HOST_PROVIDER_ID.to_string(),
                            crate::providers::agy_usage_probe::host_account_id(),
                            window_id,
                        ),
                        crate::quota_summary::WindowScopeMeta {
                            auth_generation: 0,
                            observation_source:
                                af_protocol::RateLimitObservationSource::OfficialCli,
                            observed_at: obs_at.clone(),
                        },
                    );
                }
            }
            Ok((limits, accounts, window_meta, account_generations))
        })
        .await;
        return Some(match res {
            Ok((mut limits, accounts, window_meta, account_generations)) => {
                let host_providers: Vec<crate::providers::SupportedProvider> =
                    crate::providers::SupportedProvider::ALL
                        .into_iter()
                        .filter(
                            |&provider| match setup.cached_host_provider_ready(provider) {
                                Some(ready) => ready,
                                None => ctx.model_discovery.is_some_and(|cache| {
                                    cache.has_verified_host_provider(provider)
                                }),
                            },
                        )
                        .collect();
                retain_current_windows(&mut limits, &accounts, &window_meta, &data_dir, &setup);
                if let Some(cache) = ctx.model_discovery {
                    cache.trigger_host_quota_probe_if_needed(
                        ctx.db,
                        &data_dir,
                        &limits,
                        &accounts,
                        &host_providers,
                    );
                }
                let payload = super::usage_summary::response_with_cache(
                    super::usage_summary::SummaryRequest {
                        host_id: ctx.host_state.host_id(),
                        limits,
                        accounts,
                        dir: &data_dir,
                        host_providers: &host_providers,
                        usage_cache: ctx.usage_cache.map(std::sync::Arc::as_ref),
                        window_meta: Some(&window_meta),
                        account_generations: &account_generations,
                    },
                );
                json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/usage/budgets" {
        let q = parse_query_map(ctx.raw_query);
        let tz_offset = match parse_tz_offset_query(&q) {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, ctx)),
        };
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let asked = q
            .get("tzOffsetMinutes")
            .is_some_and(|raw| !raw.trim().is_empty());
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let storage_ids = budget_storage_ids(db, &data_dir)?;
            let mut report = if asked {
                db.usage_budgets_with_tz(Some(&data_dir), tz_offset, &storage_ids)?
            } else {
                let periods = budget_periods_in(&data_dir, Utc::now())?;
                db.usage_budgets_in(Some(&data_dir), &periods, &storage_ids)?
            };
            if scope.is_restricted() {
                let aliases = Registry::aliases(db)?;
                report.budgets.retain(|entry| {
                    scope.allows_or_projectless(entry["budget"]["projectId"].as_str(), &aliases)
                });
            }
            Ok(report)
        })
        .await;
        return Some(match res {
            Ok(budgets) => json_response_opts(StatusCode::OK, &budgets, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/usage/settings" {
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let mut usage = db.usage_settings(Some(&data_dir));
            if scope.is_restricted() {
                let aliases = Registry::aliases(db)?;
                crate::mobile_project_scope::filter_settings_value(
                    &aliases,
                    &scope,
                    &mut usage.settings,
                );
            }
            Ok(usage)
        })
        .await;
        return Some(match res {
            Ok(settings) => {
                json_response_opts(StatusCode::OK, &settings, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    None
}

pub(crate) struct UsageBreakdownParams {
    pub group_by: String,
    pub from: String,
    pub to: String,
    pub host_id: Option<String>,
    pub project_id: Option<String>,
    pub provider: Option<String>,
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub role: Option<String>,
    pub source: Option<String>,
    pub tz_offset: i32,
}

fn empty_usage_report_for_host(
    data_dir: Option<&std::path::Path>,
    from: &str,
    to: &str,
    tz_offset_minutes: i32,
    filters: af_desk_db::read::UsageReportFilters<'_>,
) -> Result<UsageReportResponse, DbError> {
    let range = af_desk_db::read::resolve_usage_date_range(from, to, tz_offset_minutes)?;
    let (from_date, to_date) = af_desk_db::read::resolve_report_calendar_bounds(from, to, &range);
    let days = af_desk_db::read::enumerate_report_days(from_date, to_date);
    let timezone = af_desk_db::read::resolve_usage_timezone(data_dir, tz_offset_minutes);
    let empty = af_desk_db::read::empty_totals();
    Ok(UsageReportResponse {
        from: from.to_string(),
        to: to.to_string(),
        host_id: None,
        query: af_desk_db::models::UsageQueryEcho {
            from: from_date.format("%Y-%m-%d").to_string(),
            to: to_date.format("%Y-%m-%d").to_string(),
            host_id: None,
            project_id: filters.project_id.map(ToString::to_string),
            provider: filters
                .provider
                .map(af_desk_db::read::normalize_usage_provider_id),
            account_id: filters.account_id.map(ToString::to_string),
            model: filters.model.map(ToString::to_string),
            role: af_desk_db::read::parse_usage_role_filter(filters.role).map(ToString::to_string),
            source: af_desk_db::read::parse_usage_source_filter(filters.source)
                .map(ToString::to_string),
        },
        timezone,
        days,
        totals: empty.clone(),
        previous_totals: empty,
        series: ["provider", "model", "project", "role", "source"]
            .into_iter()
            .map(|dim| (dim.to_string(), Vec::new()))
            .collect(),
        account_series: Vec::new(),
        top_sessions: Vec::new(),
        automations: af_desk_db::models::UsageAutomationsSummary {
            manual_cost_usd: 0.0,
            manual_resolved_cost_usd: None,
            manual_unpriced_turns: 0,
            automation_cost_usd: 0.0,
            automation_resolved_cost_usd: None,
            automation_unpriced_turns: 0,
            factory_cost_usd: 0.0,
            factory_resolved_cost_usd: None,
            factory_unpriced_turns: 0,
            by_automation: Vec::new(),
        },
        averages: af_desk_db::models::UsageAveragesSummary {
            per_session_usd: None,
            per_merged_pr_usd: None,
            merged_prs: 0,
            unpriced_turns: 0,
            cost_status: "no_data".to_string(),
        },
        billing: std::collections::BTreeMap::new(),
        by_day: Vec::new(),
        by_provider: Vec::new(),
        by_account: Vec::new(),
        daily_by_account: Vec::new(),
        by_model: Vec::new(),
        by_project: Vec::new(),
        by_initiator_kind: Vec::new(),
    })
}

fn apply_host_id_to_report(report: &mut UsageReportResponse, host_id: Option<&str>) {
    let owned = host_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    report.host_id = owned.clone();
    for bucket in &mut report.by_account {
        bucket.host_id = owned.clone();
    }
    for row in &mut report.daily_by_account {
        row.host_id = owned.clone();
    }
}

struct ScopedUsageProjects {
    requested: Option<String>,
    allowed: Option<Vec<String>>,
    aliases: Registry,
}

impl ScopedUsageProjects {
    pub fn resolve(
        db: &DeskDb,
        scope: &RecallProjectScope,
        requested: Option<&str>,
    ) -> Result<Self, DbError> {
        let names_a_project = requested
            .map(str::trim)
            .is_some_and(|id| !id.is_empty() && id != "unassigned");
        let aliases = if !names_a_project && !scope.is_restricted() {
            Registry::aliases(db).unwrap_or_default()
        } else {
            Registry::aliases(db)?
        };
        if scope.is_restricted() {
            return Ok(Self {
                requested: None,
                allowed: scope.allowed_ids(requested, &aliases),
                aliases,
            });
        }
        Ok(Self {
            requested: requested.map(|id| {
                let mut stored = id.to_string();
                aliases.storage_id(&mut stored);
                stored
            }),
            allowed: None,
            aliases,
        })
    }

    fn publish_report(&self, report: &mut UsageReportResponse) {
        self.aliases
            .public_ids(report.by_project.iter_mut().map(|bucket| &mut bucket.key));
        if let Some(projects) = report.series.get_mut("project") {
            self.aliases
                .public_ids(projects.iter_mut().map(|series| &mut series.key));
        }
        self.aliases.public_ids(
            report
                .top_sessions
                .iter_mut()
                .filter_map(|session| session.project_id.as_mut()),
        );
    }
}

pub(crate) async fn handle_usage_breakdown(
    ctx: &Batch1Context<'_>,
    params: UsageBreakdownParams,
) -> Response<Full<Bytes>> {
    let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
    let UsageBreakdownParams {
        group_by,
        from,
        to,
        host_id: host_filter,
        project_id,
        provider,
        account_id,
        model,
        role,
        source,
        tz_offset,
    } = params;
    let server_host_id = ctx.host_state.host_id().map(ToString::to_string);
    let host_mismatch = host_filter
        .as_deref()
        .is_some_and(|want| server_host_id.as_deref() != Some(want));
    let response_host_id = server_host_id.clone();
    let res = run_db(ctx.db, move |db| {
        let projects = ScopedUsageProjects::resolve(db, &scope, project_id.as_deref())?;
        let filters = af_desk_db::read::UsageReportFilters {
            project_id: projects.requested.as_deref(),
            allowed_project_ids: projects.allowed.as_deref(),
            provider: provider.as_deref(),
            account_id: account_id.as_deref(),
            model: model.as_deref(),
            role: role.as_deref(),
            source: source.as_deref(),
        };
        let (mut report, af) = if host_mismatch {
            (
                empty_usage_report_for_host(db.data_dir(), &from, &to, tz_offset, filters)?,
                af_desk_db::models::AfRunUsageBreakdown::default(),
            )
        } else {
            let report = db.usage_report_with_filters(&from, &to, tz_offset, filters.clone())?;
            let af = db.usage_af_run_breakdown_with_filters(&from, &to, tz_offset, filters)?;
            (report, af)
        };
        projects.publish_report(&mut report);
        apply_host_id_to_report(&mut report, response_host_id.as_deref());
        Ok((report, af))
    })
    .await;
    match res {
        Ok((report, af)) => {
            let buckets: Vec<Value> = match group_by.as_str() {
                "provider" | "by_provider" => report
                    .by_provider
                    .iter()
                    .map(breakdown_bucket_json)
                    .collect(),
                "account" | "by_account" => {
                    report.by_account.iter().map(account_bucket_json).collect()
                }
                "account_day" | "by_account_day" => report
                    .daily_by_account
                    .iter()
                    .map(daily_account_bucket_json)
                    .collect(),
                "model" | "by_model" => report.by_model.iter().map(breakdown_bucket_json).collect(),
                "project" | "by_project" => report
                    .by_project
                    .iter()
                    .map(breakdown_bucket_json)
                    .collect(),
                "day" | "by_day" => report.by_day.iter().map(breakdown_bucket_json).collect(),
                "initiator_kind" | "by_initiator_kind" => report
                    .by_initiator_kind
                    .iter()
                    .map(breakdown_bucket_json)
                    .collect(),
                "af_run" | "by_af_run" => af.runs.iter().map(af_run_bucket_json).collect(),
                "af_task" | "by_af_task" => af.tasks.iter().map(af_task_bucket_json).collect(),
                _ => Vec::new(),
            };
            json_response_opts(
                StatusCode::OK,
                &json!({
                    "groupBy": group_by,
                    "hostId": report.host_id,
                    "from": report.from,
                    "to": report.to,
                    "totals": breakdown_totals_json(&report.totals),
                    "buckets": buckets,
                    "afRuns": af.runs,
                    "afTasks": af.tasks,
                    "afRunSummary": af.summary,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => db_error_response(err, ctx),
    }
}

fn account_bucket_json(bucket: &af_desk_db::models::UsageAccountBucket) -> Value {
    json!({
        "key": bucket.key,
        "label": bucket.label,
        "hostId": bucket.host_id,
        "provider": bucket.provider,
        "accountId": bucket.account_id,
        "accountSource": bucket.account_source,
        "totals": breakdown_totals_json(&bucket.totals),
    })
}

fn daily_account_bucket_json(row: &af_desk_db::models::UsageDailyAccountRow) -> Value {
    json!({
        "key": format!("{}:{}:{}", row.date, row.provider, row.account_id),
        "label": row.label,
        "date": row.date,
        "hostId": row.host_id,
        "provider": row.provider,
        "accountId": row.account_id,
        "accountSource": row.account_source,
        "totals": breakdown_totals_json(&row.totals),
    })
}

fn breakdown_totals_json(totals: &TokenCountsSummary) -> Value {
    let cost_usd = if totals.turns == 0 || totals.unpriced_turns > 0 {
        None
    } else {
        Some(totals.cost_usd)
    };
    json!({
        "inputTokens": totals.input_tokens,
        "outputTokens": totals.output_tokens,
        "cacheReadTokens": totals.cache_read_tokens,
        "cacheWriteTokens": totals.cache_write_tokens,
        "reasoningTokens": totals.reasoning_tokens,
        "displayOutputTokens": totals.display_output_tokens,
        "totalTokens": totals.total_tokens,
        "unknownTokenTurns": totals.unknown_token_turns,
        "costUsd": cost_usd,
        "knownCostUsd": totals.cost_usd,
        "resolvedCostUsd": totals.resolved_cost_usd,
        "costStatus": totals.cost_status,
        "usageStatus": totals.usage_status,
        "estimatedCostUsd": totals.estimated_cost_usd,
        "unpricedTurns": totals.unpriced_turns,
        "turns": totals.turns,
        "sessions": totals.sessions,
        "cacheHitRate": totals.cache_hit_rate,
    })
}

fn af_row_cost_status(
    cost_status: &str,
    turns: i64,
    unpriced_turns: i64,
    estimated_cost_usd: f64,
) -> &str {
    if !cost_status.is_empty() {
        cost_status
    } else if turns <= 0 {
        "no_data"
    } else if unpriced_turns >= turns {
        "unknown"
    } else if unpriced_turns > 0 {
        "partial"
    } else if estimated_cost_usd > 0.0 {
        "estimated"
    } else {
        "reported"
    }
}

fn breakdown_bucket_json(bucket: &UsageBucket) -> Value {
    json!({
        "key": bucket.key,
        "label": bucket.label,
        "totals": breakdown_totals_json(&bucket.totals),
    })
}

fn af_run_bucket_json(row: &AfRunUsageRow) -> Value {
    let key = match row.project_id.as_deref() {
        Some(pid) => format!("{pid}:{}", row.af_run),
        None => row.af_run.clone(),
    };
    let label = row
        .af_task
        .as_deref()
        .map(|task| format!("{} ({task})", row.af_run))
        .unwrap_or_else(|| row.af_run.clone());
    json!({
        "key": key,
        "label": label,
        "afRun": row.af_run,
        "afTask": row.af_task,
        "projectId": row.project_id,
        "projectName": row.project_name,
        "completed": row.completed,
        "runState": row.run_state,
        "totals": {
            "inputTokens": row.input_tokens,
            "outputTokens": row.output_tokens,
            "cacheReadTokens": row.cache_read_tokens,
            "cacheWriteTokens": row.cache_write_tokens,
            "reasoningTokens": row.reasoning_tokens,
            "totalTokens": row.total_tokens,
            "unknownTokenTurns": row.unknown_token_turns,
            "costUsd": row.cost_usd,
            "knownCostUsd": row.known_cost_usd,
            "costStatus": af_row_cost_status(&row.cost_status, row.turns, row.unpriced_turns, row.estimated_cost_usd),
            "estimatedCostUsd": row.estimated_cost_usd,
            "unpricedTurns": row.unpriced_turns,
            "turns": row.turns,
            "sessions": row.sessions,
            "cacheHitRate": row.cache_hit_rate,
        },
    })
}

fn af_task_bucket_json(row: &AfTaskUsageRow) -> Value {
    let key = match row.project_id.as_deref() {
        Some(pid) => format!("{pid}:{}:{}", row.af_run, row.af_task),
        None => format!("{}:{}", row.af_run, row.af_task),
    };
    json!({
        "key": key,
        "label": format!("{} ({})", row.af_task, row.af_run),
        "afRun": row.af_run,
        "afTask": row.af_task,
        "afRuns": row.af_runs,
        "projectId": row.project_id,
        "projectName": row.project_name,
        "completed": row.completed,
        "runs": row.runs,
        "completedRuns": row.completed_runs,
        "totals": {
            "inputTokens": row.input_tokens,
            "outputTokens": row.output_tokens,
            "cacheReadTokens": row.cache_read_tokens,
            "cacheWriteTokens": row.cache_write_tokens,
            "reasoningTokens": row.reasoning_tokens,
            "totalTokens": row.total_tokens,
            "unknownTokenTurns": row.unknown_token_turns,
            "costUsd": row.cost_usd,
            "knownCostUsd": row.known_cost_usd,
            "costStatus": af_row_cost_status(&row.cost_status, row.turns, row.unpriced_turns, row.estimated_cost_usd),
            "estimatedCostUsd": row.estimated_cost_usd,
            "unpricedTurns": row.unpriced_turns,
            "turns": row.turns,
            "sessions": row.sessions,
            "cacheHitRate": row.cache_hit_rate,
        },
    })
}

pub(crate) fn parse_tz_offset_query(
    q: &std::collections::BTreeMap<String, String>,
) -> Result<i32, DbError> {
    let Some(raw) = q
        .get("tzOffsetMinutes")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    else {
        return Ok(0);
    };
    let parsed = raw.parse::<i32>().map_err(|_| DbError::InvalidInput {
        code: "invalid_tz_offset",
        message: "tzOffsetMinutes must be an integer between -840 and 840".to_string(),
    })?;
    if !(-840..=840).contains(&parsed) {
        return Err(DbError::InvalidInput {
            code: "invalid_tz_offset",
            message: "tzOffsetMinutes must be an integer between -840 and 840".to_string(),
        });
    }
    Ok(parsed)
}

pub(crate) fn default_usage_date_range(
    from: Option<&str>,
    to: Option<&str>,
    tz_offset_minutes: i32,
) -> (String, String) {
    let offset = FixedOffset::east_opt(tz_offset_minutes.clamp(-840, 840) * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("utc offset"));
    let local_now = Utc::now().with_timezone(&offset).date_naive();
    let default_from = (local_now - Duration::days(30))
        .format("%Y-%m-%d")
        .to_string();
    let default_to = local_now.format("%Y-%m-%d").to_string();
    let from_val = from
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or(default_from);
    let to_val = to
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or(default_to);
    (from_val, to_val)
}

fn default_range(
    q: &std::collections::BTreeMap<String, String>,
    tz_offset_minutes: i32,
) -> (String, String) {
    default_usage_date_range(
        q.get("from").map(String::as_str),
        q.get("to").map(String::as_str),
        tz_offset_minutes,
    )
}

fn sanitize_filename_part(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HostMode;
    use crate::routes_wave0::HostRuntimeState;
    use http_body_util::BodyExt;

    async fn read_json(resp: Response<Full<Bytes>>) -> (StatusCode, Value) {
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let val = serde_json::from_slice(&bytes).expect("json");
        (status, val)
    }

    #[tokio::test]
    async fn usage_http_routes_preserve_host_id_account_breakdown_and_host_mismatch() {
        let dir = std::env::temp_dir().join(format!("af-usage-http-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = std::sync::Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        db.record_turn_usage(af_desk_db::write_usage::RecordTurnUsageInput {
            session_id: "s-1".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-1".to_string(),
            provider: "acme".to_string(),
            account_id: Some("acc-acme-1".to_string()),
            model: "acme-m1".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: 100,
            output_tokens: 50,
            ts: Some("2026-12-05T10:00:00Z".to_string()),
            ..Default::default()
        })
        .expect("record turn");

        let host_state = HostRuntimeState::new(HostMode::Normal).with_host_id("mac-node-a".into());
        let setup = std::sync::Arc::new(crate::setup_status::SetupStatusCache::default());
        let ctx_with_query = |raw_query: Option<&'static str>| Batch1Context {
            grant: af_policy::ElevationGrant::Absent,
            actor: "owner",
            db: &db,
            af_attach: None,
            data_dir: &dir,
            version: "test",
            started_at: std::time::Instant::now(),
            host_state: &host_state,
            model_discovery: None,
            usage_cache: None,
            csp_host: None,
            skip_csp: true,
            host_mode: HostMode::Normal,
            raw_query,
            capability_probe: crate::capability::ProbeCtx::default(),
            recall_scope: Ok(crate::approved_recall::RecallProjectScope::Unrestricted),
            subagent_control: None,
            work_tasks: None,
            session: None,
        };

        let (st, report) = read_json(
            handle(
                "/usage/report",
                &ctx_with_query(Some("from=2026-12-05&to=2026-12-05&accountId=acc-acme-1")),
                &setup,
            )
            .await
            .expect("report response"),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(report["hostId"], "mac-node-a");
        assert_eq!(report["query"]["accountId"], "acc-acme-1");
        assert!(report["series"].get("account").is_none());
        assert_eq!(report["accountSeries"][0]["accountId"], "acc-acme-1");
        assert_eq!(report["byAccount"][0]["hostId"], "mac-node-a");
        assert_eq!(report["byAccount"][0]["accountId"], "acc-acme-1");
        assert_eq!(report["dailyByAccount"][0]["date"], "2026-12-05");
        assert_eq!(report["dailyByAccount"][0]["hostId"], "mac-node-a");

        let (st_mm, mismatch) = read_json(
            handle(
                "/usage/report",
                &ctx_with_query(Some("from=2026-12-05&to=2026-12-05&hostId=other-host")),
                &setup,
            )
            .await
            .expect("mismatch response"),
        )
        .await;
        assert_eq!(st_mm, StatusCode::OK);
        assert_eq!(mismatch["hostId"], "mac-node-a");
        assert_eq!(mismatch["query"]["hostId"], "other-host");
        assert_eq!(mismatch["totals"]["turns"], 0);
        assert_eq!(mismatch["totals"]["usageStatus"], "no_data");
        for dim in ["provider", "model", "project", "role", "source"] {
            assert_eq!(mismatch["series"][dim], json!([]));
        }
        assert!(mismatch["series"].get("account").is_none());
        assert_eq!(mismatch["accountSeries"], json!([]));

        let (st_bd, bd) = read_json(
            handle(
                "/usage/breakdown",
                &ctx_with_query(Some("from=2026-12-05&to=2026-12-05&groupBy=account_day")),
                &setup,
            )
            .await
            .expect("breakdown response"),
        )
        .await;
        assert_eq!(st_bd, StatusCode::OK);
        assert_eq!(bd["hostId"], "mac-node-a");
        assert_eq!(bd["buckets"][0]["date"], "2026-12-05");
        assert_eq!(bd["buckets"][0]["provider"], "acme");
        assert_eq!(bd["buckets"][0]["accountId"], "acc-acme-1");
        assert_eq!(bd["buckets"][0]["hostId"], "mac-node-a");

        let (st_lim, lim) = read_json(
            handle("/usage/limits", &ctx_with_query(None), &setup)
                .await
                .expect("limits response"),
        )
        .await;
        assert_eq!(st_lim, StatusCode::OK);
        assert_eq!(lim["hostId"], "mac-node-a");

        let no_host_state = HostRuntimeState::new(HostMode::Normal);
        let no_host_ctx = Batch1Context {
            host_state: &no_host_state,
            ..ctx_with_query(Some("headroom=new_task"))
        };
        let (st_hr, hr) = read_json(
            handle("/usage/limits", &no_host_ctx, &setup)
                .await
                .expect("headroom response"),
        )
        .await;
        assert_eq!(st_hr, StatusCode::OK);
        assert!(hr.get("hostId").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
