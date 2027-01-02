use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::Arc;

use af_desk_db::{DeskDb, is_known_provider_id, normalize_provider_id};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::approved_recall::recall_scope_unverified;
pub use crate::model_discovery::read_json_line_matching;
use crate::providers::SupportedProvider;
pub use crate::providers::codex::initialize_codex_metadata;
use crate::routes_batch1::run_db;
use crate::routes_batch2::smalls::{
    CODEX_RPC_TIMEOUT, apply_probe_command_env, b2_db_err, b2_err, b2_ok, b2_probe_env,
    write_jsonrpc_line,
};
use crate::routes_batch2::{Batch2Context, parse_json_body};
pub use crate::setup_status::{SetupProbeEnv, find_executable};

const PROVIDER_HISTORY_MAX_ROWS: usize = 500;
const CODEX_HISTORY_LIST_PAGE: usize = 200;
const CODEX_HISTORY_MAX_PAGES: usize = 100;
const CODEX_HISTORY_PREVIEW_MAX: usize = 160;

/// Handles `GET /providers/:id/history` and `POST /providers/:id/history/hide`.
pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let rest = path.strip_prefix("/providers/")?;
    if let Some(provider_id) = rest.strip_suffix("/history")
        && !provider_id.is_empty()
        && !provider_id.contains('/')
        && *method == Method::GET
    {
        return Some(handle_provider_history_preview(provider_id, ctx).await);
    }
    if let Some(provider_id) = rest.strip_suffix("/history/hide")
        && !provider_id.is_empty()
        && !provider_id.contains('/')
        && *method == Method::POST
    {
        return Some(handle_provider_history_hide(provider_id, ctx).await);
    }
    None
}

fn is_busy_session_status(status: &str) -> bool {
    matches!(status, "starting" | "running" | "waiting")
}

struct RecordedHistorySession {
    session_id: String,
    title: Option<String>,
}

async fn load_recorded_history_target(
    db: &Arc<DeskDb>,
    provider_id: &str,
) -> Result<(usize, HashMap<String, RecordedHistorySession>), af_desk_db::DbError> {
    let pid = provider_id.to_string();
    let scope = crate::mobile_project_guard::read_scope(&recall_scope_unverified());
    run_db(db, move |conn| {
        let rows = conn.list_recorded_provider_sessions(
            &pid,
            scope.allowed_in(conn)?.as_deref(),
            PROVIDER_HISTORY_MAX_ROWS,
        )?;
        let recorded = rows.len();
        let mut by_token = HashMap::new();
        for row in rows {
            if is_busy_session_status(&row.status) || by_token.contains_key(&row.resume_token) {
                continue;
            }
            by_token.insert(
                row.resume_token.clone(),
                RecordedHistorySession {
                    session_id: row.session_id,
                    title: row.title,
                },
            );
        }
        Ok((recorded, by_token))
    })
    .await
}

async fn handle_provider_history_preview(
    raw_provider: &str,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    if !is_known_provider_id(raw_provider) {
        return b2_err(
            ctx,
            StatusCode::BAD_REQUEST,
            "unknown_provider",
            "Unknown provider",
        );
    }
    let provider_id = normalize_provider_id(raw_provider);
    let Some(provider) = history_owner(provider_id) else {
        let (status, code, msg) = unsupported_history_response(provider_id);
        return b2_err(ctx, status, code, &msg);
    };

    let (recorded, by_token) = match load_recorded_history_target(ctx.db, provider_id).await {
        Ok(res) => res,
        Err(err) => return b2_db_err(err, ctx),
    };
    if provider.descriptor().capabilities.isolated_history || by_token.is_empty() {
        return b2_ok(
            ctx,
            &json!({
                "providerId": provider_id,
                "recorded": recorded,
                "entries": [],
            }),
        );
    }

    let probe_env = b2_probe_env(ctx);
    let wanted: HashSet<String> = by_token.keys().cloned().collect();
    let listed = match list_codex_history(provider, &probe_env, &wanted).await {
        Ok(items) => items,
        Err((status, code, msg)) => return b2_err(ctx, status, code, &msg),
    };

    let mut entries: Vec<Value> = listed
        .into_iter()
        .filter_map(|item| {
            let sess = by_token.get(&item.resume_token)?;
            Some(json!({
                "resumeToken": item.resume_token,
                "preview": item.preview,
                "updatedAt": item.updated_at,
                "sessionId": sess.session_id,
                "sessionTitle": sess.title,
            }))
        })
        .collect();
    entries.sort_by(|a, b| {
        let ta = a.get("updatedAt").and_then(Value::as_str).unwrap_or("");
        let tb = b.get("updatedAt").and_then(Value::as_str).unwrap_or("");
        tb.cmp(ta)
    });

    b2_ok(
        ctx,
        &json!({
            "providerId": provider_id,
            "recorded": recorded,
            "entries": entries,
        }),
    )
}

async fn handle_provider_history_hide(
    raw_provider: &str,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    if !is_known_provider_id(raw_provider) {
        return b2_err(
            ctx,
            StatusCode::BAD_REQUEST,
            "unknown_provider",
            "Unknown provider",
        );
    }
    let body = match parse_json_body(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let valid_confirm = body.as_object().is_some_and(|obj| {
        obj.len() == 1 && obj.get("confirm").and_then(Value::as_bool) == Some(true)
    });
    if !valid_confirm {
        return b2_err(
            ctx,
            StatusCode::BAD_REQUEST,
            "confirmation_required",
            "Confirm the list before hiding it",
        );
    }

    let provider_id = normalize_provider_id(raw_provider);
    let Some(provider) = history_owner(provider_id) else {
        let (status, code, msg) = unsupported_history_response(provider_id);
        return b2_err(ctx, status, code, &msg);
    };

    let (_, by_token) = match load_recorded_history_target(ctx.db, provider_id).await {
        Ok(res) => res,
        Err(err) => return b2_db_err(err, ctx),
    };
    if provider.descriptor().capabilities.isolated_history || by_token.is_empty() {
        return b2_ok(
            ctx,
            &json!({
                "providerId": provider_id,
                "hidden": [],
                "missing": [],
                "failed": [],
            }),
        );
    }

    let probe_env = b2_probe_env(ctx);
    let wanted: HashSet<String> = by_token.keys().cloned().collect();
    let listed = match list_codex_history(provider, &probe_env, &wanted).await {
        Ok(items) => items,
        Err((status, code, msg)) => return b2_err(ctx, status, code, &msg),
    };
    if listed.is_empty() {
        return b2_ok(
            ctx,
            &json!({
                "providerId": provider_id,
                "hidden": [],
                "missing": [],
                "failed": [],
            }),
        );
    }

    let tokens: Vec<String> = listed.into_iter().map(|e| e.resume_token).collect();
    let (hidden, missing, failed) = match hide_codex_history(provider, &probe_env, &tokens).await {
        Ok(res) => res,
        Err((status, code, msg)) => return b2_err(ctx, status, code, &msg),
    };

    b2_ok(
        ctx,
        &json!({
            "providerId": provider_id,
            "hidden": hidden,
            "missing": missing,
            "failed": failed,
        }),
    )
}

struct CodexListedHistoryEntry {
    resume_token: String,
    preview: String,
    updated_at: Option<String>,
}

fn unsupported_history_response(provider_id: &str) -> (StatusCode, &'static str, String) {
    (
        StatusCode::CONFLICT,
        "unsupported",
        format!("{provider_id} has no history of its own that Nara can hide"),
    )
}

fn history_owner(provider_id: &str) -> Option<SupportedProvider> {
    SupportedProvider::from_id(provider_id)
        .ok()
        .filter(|provider| provider.descriptor().capabilities.history_hide_enabled())
}

fn history_binary(
    provider: SupportedProvider,
    probe_env: &SetupProbeEnv,
) -> Result<std::path::PathBuf, (StatusCode, &'static str, String)> {
    let descriptor = provider.descriptor();
    find_executable(descriptor.binary_name, probe_env).ok_or_else(|| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "provider_history_unavailable",
            format!("{} CLI is not installed", descriptor.display_name),
        )
    })
}

async fn spawn_codex_app_server(
    provider: SupportedProvider,
    probe_env: &SetupProbeEnv,
) -> Result<
    (
        tokio::process::Child,
        tokio::process::ChildStdin,
        tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    ),
    (StatusCode, &'static str, String),
> {
    let bin = history_binary(provider, probe_env)?;
    let mut cmd = Command::new(&bin);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    apply_probe_command_env(&mut cmd, probe_env);
    cmd.arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            "provider_history_failed",
            format!("Failed to spawn codex app-server: {e}"),
        )
    })?;
    let stdin = child.stdin.take().ok_or_else(|| {
        (
            StatusCode::BAD_GATEWAY,
            "provider_history_failed",
            "Failed to open codex stdin".to_string(),
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        (
            StatusCode::BAD_GATEWAY,
            "provider_history_failed",
            "Failed to open codex stdout".to_string(),
        )
    })?;
    Ok((child, stdin, BufReader::new(stdout).lines()))
}

async fn list_codex_history(
    provider: SupportedProvider,
    probe_env: &SetupProbeEnv,
    wanted: &HashSet<String>,
) -> Result<Vec<CodexListedHistoryEntry>, (StatusCode, &'static str, String)> {
    let (mut child, mut stdin, mut lines) = spawn_codex_app_server(provider, probe_env).await?;
    let outcome = tokio::time::timeout(CODEX_RPC_TIMEOUT, async {
        initialize_codex_metadata(&mut stdin, &mut lines, false)
            .await
            .map_err(|e| (StatusCode::BAD_GATEWAY, "provider_history_failed", e))?;
        let mut found = Vec::new();
        let mut cursor: Option<String> = None;
        for page in 0..CODEX_HISTORY_MAX_PAGES {
            let req_id = (page as i64) + 2;
            let params = match &cursor {
                Some(c) => json!({ "limit": CODEX_HISTORY_LIST_PAGE, "cursor": c }),
                None => json!({ "limit": CODEX_HISTORY_LIST_PAGE }),
            };
            let req = json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "thread/list",
                "params": params,
            });
            write_jsonrpc_line(&mut stdin, &req)
                .await
                .map_err(|(_, msg)| (StatusCode::BAD_GATEWAY, "provider_history_failed", msg))?;
            let resp = read_json_line_matching(&mut lines, |v| {
                v.get("id").and_then(Value::as_i64) == Some(req_id)
            })
            .await
            .map_err(|e| (StatusCode::BAD_GATEWAY, "provider_history_failed", e))?;
            if let Some(err_obj) = resp.get("error") {
                let msg = err_obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Codex thread/list failed");
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "provider_history_failed",
                    msg.to_string(),
                ));
            }
            let result = &resp["result"];
            if let Some(arr) = result.get("data").and_then(Value::as_array) {
                for t in arr {
                    let Some(id) = t.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    if !wanted.contains(id) {
                        continue;
                    }
                    let raw_preview = t
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| t.get("preview").and_then(Value::as_str))
                        .unwrap_or("")
                        .trim();
                    let preview: String = raw_preview
                        .chars()
                        .take(CODEX_HISTORY_PREVIEW_MAX)
                        .collect();
                    let updated_at = t
                        .get("updatedAt")
                        .and_then(Value::as_f64)
                        .filter(|v| v.is_finite())
                        .and_then(|secs| DateTime::<Utc>::from_timestamp(secs as i64, 0))
                        .map(|dt| dt.to_rfc3339());
                    found.push(CodexListedHistoryEntry {
                        resume_token: id.to_string(),
                        preview,
                        updated_at,
                    });
                }
            }
            cursor = result
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(found)
    })
    .await;

    let _ = child.kill().await;
    match outcome {
        Ok(res) => res,
        Err(_) => Err((
            StatusCode::GATEWAY_TIMEOUT,
            "provider_history_timeout",
            "Timed out reading Codex history".to_string(),
        )),
    }
}

async fn hide_codex_history(
    provider: SupportedProvider,
    probe_env: &SetupProbeEnv,
    thread_ids: &[String],
) -> Result<(Vec<String>, Vec<String>, Vec<Value>), (StatusCode, &'static str, String)> {
    let bin = history_binary(provider, probe_env)?;
    let mut cmd = Command::new(&bin);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    apply_probe_command_env(&mut cmd, probe_env);
    cmd.arg("app-server");
    let outcome = crate::providers::codex::set_codex_threads_archived(
        cmd,
        thread_ids,
        true,
        CODEX_RPC_TIMEOUT,
    )
    .await?;
    Ok((outcome.hidden, outcome.missing, outcome.failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_hide_reports_unsupported_for_providers_without_history_flag() {
        for provider in SupportedProvider::ALL {
            let expected = provider.descriptor().capabilities.history_hide_enabled();
            assert!(is_known_provider_id(provider.id()), "{}", provider.id());
            assert_eq!(
                history_owner(provider.id()).is_some(),
                expected,
                "{}",
                provider.id()
            );
            if !expected {
                let (status, code, message) = unsupported_history_response(provider.id());
                assert_eq!(status, StatusCode::CONFLICT, "{}", provider.id());
                assert_eq!(code, "unsupported", "{}", provider.id());
                assert!(message.contains(provider.id()), "{message}");
                assert!(message.contains("no history"), "{message}");
            }
        }
        assert!(!is_known_provider_id("newcli"));
        assert!(history_owner("newcli").is_none());
        for retired in ["cursor", "gemini"] {
            assert!(is_known_provider_id(retired), "{retired}");
            assert!(history_owner(retired).is_none(), "{retired}");
            let (status, code, message) = unsupported_history_response(retired);
            assert_eq!(status, StatusCode::CONFLICT, "{retired}");
            assert_eq!(code, "unsupported", "{retired}");
            assert!(message.contains(retired), "{message}");
        }
    }
}
