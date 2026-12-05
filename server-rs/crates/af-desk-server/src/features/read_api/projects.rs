use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::project_config::diagnose_project_config;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;
use serde_json::{Value, json};

use crate::providers::SupportedProvider;
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_wave0::{json_error_opts, json_response_opts};

const MAX_LISTED_FILES: usize = 5_000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderFileEntry {
    pub path: String,
    pub kind: &'static str,
    pub size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderFilesResponse {
    pub root: String,
    pub entries: Vec<FolderFileEntry>,
    pub truncated: bool,
}

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    if path == "/projects" {
        let q = parse_query_map(ctx.raw_query);
        let include_archived = q.get("archived").is_some_and(|v| v == "true");
        let res = run_db(ctx.db, move |db| db.list_projects(include_archived)).await;
        return Some(match res {
            Ok(list) => json_response_opts(StatusCode::OK, &list, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/projects/config-schema" {
        return None;
    }

    let rest = path.strip_prefix("/projects/")?;
    let mut parts = rest.splitn(2, '/');
    let id = parts.next()?.to_string();
    if id.is_empty() {
        return None;
    }
    let sub = parts.next();

    match sub {
        None => {
            let res = run_db(ctx.db, move |db| db.get_project(&id)).await;
            let proj = match res {
                Ok(proj) => proj,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let project_path = PathBuf::from(&proj.path);
            let diag = tokio::task::spawn_blocking(move || diagnose_project_config(&project_path))
                .await
                .ok();
            let mut payload = match serde_json::to_value(&proj) {
                Ok(val) => val,
                Err(_) => {
                    return Some(json_response_opts(
                        StatusCode::OK,
                        &proj,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            if let Some(diag) = diag
                && (!diag.errors.is_empty() || !diag.warnings.is_empty())
                && let Some(obj) = payload.as_object_mut()
                && let Ok(diag_val) = serde_json::to_value(&diag)
            {
                obj.insert("projectConfigDiagnostics".to_string(), diag_val);
            }
            Some(json_response_opts(
                StatusCode::OK,
                &payload,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Some("sessions/archived") => {
            let q = parse_query_map(ctx.raw_query);
            let limit = q
                .get("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(50);
            let cursor = q.get("cursor").cloned();
            let res = run_db(ctx.db, move |db| {
                let _ = db.get_project(&id)?;
                db.archived_sessions_page(&id, limit, cursor.as_deref())
            })
            .await;
            Some(match res {
                Ok(page) => json_response_opts(StatusCode::OK, &page, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("files") => {
            let res = run_db(ctx.db, move |db| db.get_project(&id)).await;
            let project = match res {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let listed = list_folder_tree(Path::new(&project.path));
            Some(match listed {
                Ok(resp) => json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp),
                Err((code, msg)) => json_error_opts(
                    StatusCode::NOT_FOUND,
                    code,
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
        Some("checks") => {
            let res = run_db(ctx.db, move |db| db.get_project(&id)).await;
            let project = match res {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let checks = read_project_checks(Path::new(&project.path));
            Some(json_response_opts(
                StatusCode::OK,
                &json!({ "checks": checks }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Some("commands") => {
            let q = parse_query_map(ctx.raw_query);
            let provider = q
                .get("provider")
                .cloned()
                .unwrap_or_else(|| SupportedProvider::ALL[0].id().to_string());
            let res = run_db(ctx.db, move |db| db.get_project(&id)).await;
            let project = match res {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let cmds = read_project_slash_commands(Path::new(&project.path), &provider);
            Some(json_response_opts(
                StatusCode::OK,
                &json!({ "commands": cmds }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        _ => None,
    }
}

pub fn list_folder_tree(root: &Path) -> Result<FolderFilesResponse, (&'static str, String)> {
    let canon_root = fs::canonicalize(root).map_err(|_| {
        (
            "folder_not_found",
            "The session folder no longer exists".to_string(),
        )
    })?;
    if !canon_root.is_dir() {
        return Err((
            "folder_not_found",
            "The session folder no longer exists".to_string(),
        ));
    }

    let mut entries = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(canon_root.clone(), String::new())];
    let mut truncated = false;

    while let Some((dir, prefix)) = stack.pop() {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for item in read_dir.flatten() {
            let name = item.file_name().to_string_lossy().to_string();
            if name == ".git" || name == "node_modules" {
                continue;
            }
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(ftype) = item.file_type() else {
                continue;
            };
            if ftype.is_symlink() {
                entries.push(FolderFileEntry {
                    path: rel,
                    kind: "file",
                    size: 0,
                });
            } else if ftype.is_dir() {
                dirs.push((item.path(), rel));
            } else if ftype.is_file() {
                let size = item.metadata().map(|m| m.len()).unwrap_or(0);
                files.push(FolderFileEntry {
                    path: rel,
                    kind: "file",
                    size,
                });
            }
        }
        dirs.sort_by(|a, b| a.1.cmp(&b.1));
        files.sort_by(|a, b| a.path.cmp(&b.path));
        for (_, rel) in &dirs {
            if entries.len() >= MAX_LISTED_FILES {
                truncated = true;
                break;
            }
            entries.push(FolderFileEntry {
                path: rel.clone(),
                kind: "directory",
                size: 0,
            });
        }
        for file_entry in files {
            if entries.len() >= MAX_LISTED_FILES {
                truncated = true;
                break;
            }
            entries.push(file_entry);
        }
        if truncated {
            break;
        }
        for d in dirs.into_iter().rev() {
            stack.push(d);
        }
    }

    Ok(FolderFilesResponse {
        root: root.display().to_string(),
        entries,
        truncated,
    })
}

fn read_project_checks(project_path: &Path) -> Vec<Value> {
    let diag = diagnose_project_config(project_path);
    if let Some(cfg) = diag.config
        && !cfg.checks.is_empty()
        && let Ok(Value::Array(arr)) = serde_json::to_value(&cfg.checks)
    {
        return arr;
    }
    for candidate in [
        ".agentflow/config.json",
        ".codeden/config.json",
        "codeden.json",
    ] {
        let full = project_path.join(candidate);
        if let Ok(raw) = fs::read_to_string(full)
            && let Ok(val) = serde_json::from_str::<Value>(&raw)
            && let Some(arr) = val.get("checks").and_then(Value::as_array)
        {
            return arr.clone();
        }
    }
    Vec::new()
}

fn read_project_slash_commands(project_path: &Path, _provider: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let dir = project_path.join(".claude").join("commands");
    if let Ok(read_dir) = fs::read_dir(dir) {
        for entry in read_dir.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) == Some("md")
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            {
                out.push(json!({
                    "name": stem,
                    "description": "",
                    "source": "project"
                }));
            }
        }
    }
    out.sort_by(|a, b| {
        a.get("name")
            .and_then(Value::as_str)
            .cmp(&b.get("name").and_then(Value::as_str))
    });
    out
}
