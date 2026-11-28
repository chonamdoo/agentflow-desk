use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use af_desk_db::ProjectionReader;
use af_desk_db::write::{new_uuid, now_iso, sha256_lower_hex, write_json_atomic};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::routes_batch1::parse_query_map;
use crate::routes_batch2::{Batch2Context, parse_json_body, parse_json_body_or_empty_obj};
use crate::routes_wave0::{json_error_opts, json_response_opts};

const AF_OP_TIMEOUT: Duration = Duration::from_secs(60);

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/af/diagnostics" && *method == Method::GET {
        let payload = if let Ok(guard) = ctx.state.diagnostics.lock() {
            json!({
                "enabled": guard.enabled,
                "traces": guard.traces,
            })
        } else {
            json!({ "enabled": false, "traces": [] })
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics/toggle" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let enabled = body
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Ok(mut guard) = ctx.state.diagnostics.lock() {
            guard.enabled = enabled;
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "enabled": enabled }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics/render" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let trace = json!({
            "id": new_uuid(),
            "ts": now_iso(),
            "payload": body,
        });
        if let Ok(mut guard) = ctx.state.diagnostics.lock() {
            if guard.traces.len() >= 200 {
                guard.traces.remove(0);
            }
            guard.traces.push(trace.clone());
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "trace": trace }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics/compare" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let project_id = body
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let cwd = resolve_af_project_cwd(ctx.data_dir, project_id)
            .unwrap_or_else(|| ctx.data_dir.to_path_buf());
        let res = invoke_af_subprocess(&["board".to_string(), "--json".to_string()], &cwd).await;
        return Some(af_result_response(res, ctx));
    }

    if path == "/af/compositions" && *method == Method::GET {
        let dir = compositions_dir(ctx.data_dir);
        let list = list_compositions(&dir);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "compositions": list }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/compositions/check" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let valid = body.get("steps").and_then(Value::as_array).is_some()
            || body.get("nodes").and_then(Value::as_array).is_some()
            || body.is_object();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": valid, "issues": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(id) = path.strip_prefix("/af/compositions/") {
        if id.is_empty() || id.contains('/') || id.contains("..") {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Invalid composition id",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let dir = compositions_dir(ctx.data_dir);
        let file = dir.join(format!("{id}.json"));
        return match *method {
            Method::GET => {
                let Ok(raw) = fs::read(&file) else {
                    return Some(json_error_opts(
                        StatusCode::NOT_FOUND,
                        "composition_not_found",
                        "Composition not found",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let val: Value = serde_json::from_slice(&raw).unwrap_or(json!({}));
                let sha = sha256_lower_hex(&raw);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "id": id, "sha256": sha, "composition": val }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::PUT => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let expected = body.get("expectedSha256").and_then(Value::as_str);
                if let Some(exp) = expected
                    && let Ok(cur_raw) = fs::read(&file)
                {
                    let cur_sha = sha256_lower_hex(&cur_raw);
                    if cur_sha != exp {
                        return Some(json_error_opts(
                            StatusCode::CONFLICT,
                            "composition_conflict",
                            "Composition changed concurrently",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                }
                let content = body.get("composition").unwrap_or(&body);
                if write_json_atomic(&file, content).is_err() {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "write_failed",
                        "Failed to save composition",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let saved_raw = fs::read(&file).unwrap_or_default();
                let sha = sha256_lower_hex(&saved_raw);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "id": id, "sha256": sha, "composition": content }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::DELETE => {
                let _ = fs::remove_file(&file);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/af/incidents" && *method == Method::GET {
        let store = read_incidents_store(ctx.data_dir);
        return Some(json_response_opts(
            StatusCode::OK,
            &store,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(draft_id) = path.strip_prefix("/af/incidents/drafts/")
        && *method == Method::GET
    {
        let store = read_incidents_store(ctx.data_dir);
        let found = store.get("drafts").and_then(|d| d.get(draft_id)).cloned();
        return Some(match found {
            Some(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            None => json_error_opts(
                StatusCode::NOT_FOUND,
                "draft_not_found",
                "Incident draft not found",
                ctx.csp_host,
                ctx.skip_csp,
            ),
        });
    }

    if let Some(action) = path.strip_prefix("/af/incidents/")
        && *method == Method::POST
        && matches!(
            action,
            "report"
                | "forward-diagnostic"
                | "reassign"
                | "merge"
                | "split"
                | "link"
                | "publish-config"
                | "approve"
                | "publish"
                | "evaluate-reopen"
                | "tracking"
        )
    {
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let mut store = read_incidents_store(ctx.data_dir);
        let id = body
            .get("id")
            .or_else(|| body.get("draftId"))
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let record = json!({
            "id": id,
            "action": action,
            "updatedAt": now_iso(),
            "data": body,
        });
        if action == "tracking" {
            let mut tracking = read_json_object(&ctx.data_dir.join("af-incidents-tracking.json"));
            if let Some(obj) = tracking.as_object_mut() {
                obj.insert(id.clone(), record.clone());
            }
            let _ = write_json_atomic(&ctx.data_dir.join("af-incidents-tracking.json"), &tracking);
        }
        if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
            drafts.insert(id.clone(), record.clone());
        }
        let _ = write_json_atomic(&ctx.data_dir.join("af-incidents.json"), &store);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "id": id, "record": record }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/retro/proposals" {
        return match *method {
            Method::GET => {
                let q = parse_query_map(ctx.raw_query);
                let project = q.get("project").cloned().unwrap_or_default();
                let cwd = resolve_af_project_cwd(ctx.data_dir, &project)
                    .unwrap_or_else(|| ctx.data_dir.to_path_buf());
                let res =
                    invoke_af_subprocess(&["retro".to_string(), "--json".to_string()], &cwd).await;
                Some(af_result_response(res, ctx))
            }
            Method::POST => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "projectId": body.get("projectId").cloned().unwrap_or(Value::Null),
                        "proposals": [],
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/af/retro/incident-cohort" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let tracking = read_json_object(&ctx.data_dir.join("af-incidents-tracking.json"));
        let count = tracking.as_object().map(|m| m.len()).unwrap_or(0);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "links": [],
                "input": body,
                "trackedIncidentStoreCount": count,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(op) = path.strip_prefix("/af/")
        && *method == Method::POST
        && !op.is_empty()
        && !op.contains('/')
    {
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let Some((argv, needs_project)) = build_af_op_argv(op, &body) else {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "unknown_af_op",
                &format!("Unsupported af operation: {op}"),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        };
        let cwd = if needs_project {
            let pid = body.get("project").and_then(Value::as_str).unwrap_or("");
            match resolve_af_project_cwd(ctx.data_dir, pid) {
                Some(p) => p,
                None if !pid.is_empty() => PathBuf::from(pid),
                None => ctx.data_dir.to_path_buf(),
            }
        } else {
            ctx.data_dir.to_path_buf()
        };
        let res = invoke_af_subprocess(&argv, &cwd).await;
        return Some(af_result_response(res, ctx));
    }

    None
}

fn build_af_op_argv(op: &str, body: &Value) -> Option<(Vec<String>, bool)> {
    let mut args = vec![op.to_string()];
    let mut needs_project = true;
    match op {
        "hold-global" | "install" | "reconcile" | "doctor" | "board" => {
            needs_project = false;
        }
        "start" | "pm-start" | "publish" | "abort" | "pause" | "resume" | "hold" | "unhold"
        | "approve" | "decide" | "act" | "merge" | "project-add" | "project-remove" | "retro" => {}
        _ => return None,
    }
    if let Some(run) = body.get("run").and_then(Value::as_str) {
        args.push("--run".to_string());
        args.push(run.to_string());
    }
    if let Some(card) = body.get("card").and_then(Value::as_str) {
        args.push("--card".to_string());
        args.push(card.to_string());
    }
    if let Some(reason) = body.get("reason").and_then(Value::as_str) {
        args.push("--reason".to_string());
        args.push(reason.to_string());
    }
    if let Some(decision) = body.get("decision").and_then(Value::as_str) {
        args.push("--decision".to_string());
        args.push(decision.to_string());
    }
    if let Some(extra) = body.get("argv").and_then(Value::as_array) {
        for item in extra {
            if let Some(s) = item.as_str() {
                args.push(s.to_string());
            }
        }
    }
    Some((args, needs_project))
}

async fn invoke_af_subprocess(
    argv: &[String],
    cwd: &Path,
) -> Result<(Option<i32>, String, String, bool), String> {
    let af_bin = std::env::var("AF_BIN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "af".to_string());

    let mut cmd = Command::new(&af_bin);
    cmd.args(argv)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd
        .spawn()
        .map_err(|err| format!("Failed to invoke {af_bin}: {err}"))?;
    match tokio::time::timeout(AF_OP_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(out)) => Ok((
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
            false,
        )),
        Ok(Err(err)) => Err(format!("af process error: {err}")),
        Err(_) => Ok((None, String::new(), "Timed out".to_string(), true)),
    }
}

fn af_result_response(
    res: Result<(Option<i32>, String, String, bool), String>,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    match res {
        Ok((code, stdout, stderr, timed_out)) => {
            let status = if timed_out {
                StatusCode::GATEWAY_TIMEOUT
            } else {
                StatusCode::OK
            };
            json_response_opts(
                status,
                &json!({
                    "code": code,
                    "stdout": stdout,
                    "stderr": stderr,
                    "timedOut": timed_out,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(msg) => json_error_opts(
            StatusCode::BAD_GATEWAY,
            "af_invoke_failed",
            &msg,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

fn resolve_af_project_cwd(data_dir: &Path, project_id: &str) -> Option<PathBuf> {
    if project_id.is_empty() {
        return None;
    }
    let reader = ProjectionReader::for_data_dir(data_dir);
    let conn = reader.open_readonly()?;
    let path: Option<String> = conn
        .query_row(
            "SELECT path FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |r| r.get(0),
        )
        .ok();
    path.map(PathBuf::from).filter(|p| p.is_dir())
}

fn compositions_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("compositions")
}

fn list_compositions(dir: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("json")
            && let Some(id) = p.file_stem().and_then(|s| s.to_str())
            && let Ok(raw) = fs::read(&p)
        {
            let val: Value = serde_json::from_slice(&raw).unwrap_or(json!({}));
            out.push(json!({
                "id": id,
                "sha256": sha256_lower_hex(&raw),
                "composition": val,
            }));
        }
    }
    out
}

fn read_json_object(path: &Path) -> Value {
    if let Ok(raw) = fs::read_to_string(path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && val.is_object()
    {
        return val;
    }
    json!({})
}

fn read_incidents_store(data_dir: &Path) -> Value {
    let path = data_dir.join("af-incidents.json");
    if let Ok(raw) = fs::read_to_string(path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && val.is_object()
    {
        return val;
    }
    json!({ "incidents": [], "drafts": {} })
}
