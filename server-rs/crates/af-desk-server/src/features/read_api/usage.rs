use af_desk_db::DbError;
use bytes::Bytes;
use chrono::{Duration, FixedOffset, Utc};
use http::StatusCode;
use http::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use http_body_util::Full;
use hyper::Response;

use crate::artifact_security::with_sandboxed_artifact_headers;
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_wave0::json_response_opts;

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    if path == "/usage/report" {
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
            db.usage_report_with_filters(
                &from,
                &to,
                tz_offset,
                af_desk_db::read::UsageReportFilters {
                    project_id: project_id.as_deref(),
                    provider: provider.as_deref(),
                    model: model.as_deref(),
                    role: role.as_deref(),
                    source: source.as_deref(),
                },
            )
        })
        .await;
        return Some(match res {
            Ok(report) => json_response_opts(StatusCode::OK, &report, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/usage/export.csv" {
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
            db.usage_csv_with_tz(&from, &to, project_id.as_deref(), tz_offset)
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
        let sid = session_id.to_string();
        let res = run_db(ctx.db, move |db| {
            db.usage_session_in_range(&sid, from.as_deref(), to.as_deref(), tz_offset)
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
        let pid = project_id.to_string();
        let res = run_db(ctx.db, move |db| db.usage_project(&pid)).await;
        return Some(match res {
            Ok(summary) => json_response_opts(StatusCode::OK, &summary, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/usage/limits" {
        let res = run_db(ctx.db, |db| db.usage_limits()).await;
        return Some(match res {
            Ok(limits) => json_response_opts(StatusCode::OK, &limits, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/usage/budgets" {
        let q = parse_query_map(ctx.raw_query);
        let tz_offset = match parse_tz_offset_query(&q) {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, ctx)),
        };
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            db.usage_budgets_with_tz(Some(&data_dir), tz_offset)
        })
        .await;
        return Some(match res {
            Ok(budgets) => json_response_opts(StatusCode::OK, &budgets, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/usage/settings" {
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| Ok(db.usage_settings(Some(&data_dir)))).await;
        return Some(match res {
            Ok(settings) => {
                json_response_opts(StatusCode::OK, &settings, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    None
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
