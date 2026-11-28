use bytes::Bytes;
use chrono::{Duration, Utc};
use http::StatusCode;
use http::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use http_body_util::Full;
use hyper::Response;

use crate::auth::with_csp_header;
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_wave0::json_response_opts;

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    if path == "/usage/report" {
        let q = parse_query_map(ctx.raw_query);
        let (from, to) = default_range(&q);
        let project_id = q.get("projectId").cloned();
        let res = run_db(ctx.db, move |db| {
            db.usage_report(&from, &to, project_id.as_deref())
        })
        .await;
        return Some(match res {
            Ok(report) => json_response_opts(StatusCode::OK, &report, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/usage/export.csv" {
        let q = parse_query_map(ctx.raw_query);
        let (from, to) = default_range(&q);
        let project_id = q.get("projectId").cloned();
        let from_disp = from.clone();
        let to_disp = to.clone();
        let res = run_db(ctx.db, move |db| {
            db.usage_csv(&from, &to, project_id.as_deref())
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
                if ctx.skip_csp {
                    resp
                } else {
                    with_csp_header(resp, ctx.csp_host)
                }
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    if let Some(session_id) = path.strip_prefix("/usage/sessions/") {
        if session_id.is_empty() || session_id.contains('/') {
            return None;
        }
        let sid = session_id.to_string();
        let res = run_db(ctx.db, move |db| db.usage_session(&sid)).await;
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
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| Ok(db.usage_budgets(Some(&data_dir)))).await;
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

fn default_range(q: &std::collections::BTreeMap<String, String>) -> (String, String) {
    let now = Utc::now();
    let from = q
        .get("from")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| (now - Duration::days(30)).format("%Y-%m-%d").to_string());
    let to = q
        .get("to")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| now.format("%Y-%m-%d").to_string());
    (from, to)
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
