use std::collections::HashMap;
use std::path::Path;

use af_desk_db::budget_periods::BudgetPeriods;
use af_desk_db::settings::read_usage_settings_json;
use af_desk_db::{
    AfRunUsageRow, AfTaskUsageRow, DbError, DeskDb, TokenCountsSummary, UsageBucket,
    UsageReportResponse,
};
use bytes::Bytes;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use http::StatusCode;
use http::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use super::registry::Registry;
use crate::approved_recall::RecallProjectScope;
use crate::artifact_security::with_sandboxed_artifact_headers;
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_wave0::json_response_opts;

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
        let project_id = q
            .get("projectId")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let provider = q
            .get("provider")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let model = q
            .get("model")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let role = q
            .get("role")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let source = q
            .get("source")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let res = run_db(ctx.db, move |db| {
            let projects = ScopedUsageProjects::resolve(db, &scope, project_id.as_deref())?;
            let mut report = db.usage_report_with_filters(
                &from,
                &to,
                tz_offset,
                af_desk_db::read::UsageReportFilters {
                    project_id: projects.requested.as_deref(),
                    allowed_project_ids: projects.allowed.as_deref(),
                    provider: provider.as_deref(),
                    model: model.as_deref(),
                    role: role.as_deref(),
                    source: source.as_deref(),
                },
            )?;
            projects.publish_report(&mut report);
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
            project_id: opt_param("projectId"),
            provider: opt_param("provider"),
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
                let (limits, _) = db.usage_limits_with_accounts()?;
                let (window_meta, _) =
                    crate::quota_summary::load_active_window_meta_and_generations(db)?;
                let enriched_windows =
                    crate::quota_summary::enrich_windows(limits.windows, &window_meta);
                let now = Utc::now();
                let headroom = crate::provider_headroom::evaluate_new_task_headroom_from_db(
                    db,
                    &data_dir_db,
                    storage_project_id.as_deref(),
                    &std::collections::BTreeMap::new(),
                    now,
                )?;
                Ok(json!({
                    "windows": enriched_windows,
                    "warnPercent": limits.warn_percent,
                    "billing": limits.billing,
                    "headroom": headroom,
                }))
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
        let host_providers: Vec<crate::providers::SupportedProvider> =
            crate::providers::SupportedProvider::ALL
                .into_iter()
                .filter(
                    |&provider| match setup.cached_host_provider_ready(provider) {
                        Some(ready) => ready,
                        None => ctx
                            .model_discovery
                            .is_some_and(|cache| cache.has_verified_host_provider(provider)),
                    },
                )
                .collect();
        let data_dir_db = data_dir.clone();
        let res = run_db(ctx.db, move |db| {
            let (mut limits, accounts) = db.usage_limits_with_accounts()?;
            let (mut window_meta, account_generations) =
                crate::quota_summary::load_active_window_meta_and_generations(db)?;
            if let Some(observation) =
                crate::providers::agy_usage_probe::host_usage_for_limits(&data_dir_db, &setup)
            {
                let obs_at = observation.observed_at.clone();
                let appended = crate::providers::agy_usage_probe::append_host_usage(
                    &mut limits,
                    db,
                    observation,
                );
                for window_id in appended {
                    window_meta.insert(
                        ("agy".to_string(), "default:agy".to_string(), window_id),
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
            Ok((limits, accounts, window_meta, account_generations)) => {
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
                    limits,
                    accounts,
                    &data_dir,
                    &host_providers,
                    ctx.usage_cache.map(std::sync::Arc::as_ref),
                    &window_meta,
                    &account_generations,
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
    pub project_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub role: Option<String>,
    pub source: Option<String>,
    pub tz_offset: i32,
}

struct ScopedUsageProjects {
    requested: Option<String>,
    allowed: Option<Vec<String>>,
    aliases: Registry,
}

impl ScopedUsageProjects {
    fn resolve(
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
        project_id,
        provider,
        model,
        role,
        source,
        tz_offset,
    } = params;
    let res = run_db(ctx.db, move |db| {
        let projects = ScopedUsageProjects::resolve(db, &scope, project_id.as_deref())?;
        let filters = af_desk_db::read::UsageReportFilters {
            project_id: projects.requested.as_deref(),
            allowed_project_ids: projects.allowed.as_deref(),
            provider: provider.as_deref(),
            model: model.as_deref(),
            role: role.as_deref(),
            source: source.as_deref(),
        };
        let mut report = db.usage_report_with_filters(&from, &to, tz_offset, filters.clone())?;
        let af = db.usage_af_run_breakdown_with_filters(&from, &to, tz_offset, filters)?;
        projects.publish_report(&mut report);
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
        "totalTokens": totals.total_tokens,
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

pub(crate) fn budget_storage_ids(
    db: &DeskDb,
    data_dir: &Path,
) -> Result<HashMap<String, String>, DbError> {
    let settings = read_usage_settings_json(data_dir);
    let names_a_project = settings["budgets"].as_array().is_some_and(|budgets| {
        budgets.iter().any(|budget| {
            budget["projectId"]
                .as_str()
                .is_some_and(|id| !id.trim().is_empty())
        })
    });
    if !names_a_project {
        return Ok(HashMap::new());
    }
    Ok(Registry::aliases(db)?.storage_ids().clone())
}

pub(crate) fn budget_periods_in(
    data_dir: &Path,
    now: DateTime<Utc>,
) -> Result<BudgetPeriods, DbError> {
    let settings = read_usage_settings_json(data_dir);
    crate::schedule::budget_periods(settings.get("timezone").and_then(Value::as_str), now)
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
