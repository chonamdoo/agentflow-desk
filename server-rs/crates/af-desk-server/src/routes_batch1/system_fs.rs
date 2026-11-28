use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::DbError;
use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use http::{HeaderName, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::routes_batch1::{
    Batch1Context, db_error_response, parse_query_map, resolve_contained_path, run_db,
};
use crate::routes_wave0::{json_error_opts, json_response_opts};

const MAX_DIR_ENTRIES: usize = 2_000;
const MAX_CONFIG_READ_BYTES: u64 = 2 * 1024 * 1024;

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    if path == "/execution/backends" {
        let payload = json!({
            "backends": [
                {
                    "id": "local",
                    "available": true,
                    "label": "Local",
                    "reason": Value::Null,
                    "fix": Value::Null
                },
                {
                    "id": "docker",
                    "available": false,
                    "label": "Docker",
                    "reason": "Docker backend check disabled in standalone read mode",
                    "fix": Value::Null
                }
            ]
        });
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/images/engines" {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "engines": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics" {
        let payload = json!({
            "enabled": false,
            "traces": []
        });
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/retro/incidents" {
        let tracking = read_incident_tracking(ctx.data_dir);
        let count = tracking.as_object().map(|m| m.len()).unwrap_or(0);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "readOnly": true,
                "trackedCount": count,
                "tracking": tracking,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/artifacts" {
        let q = parse_query_map(ctx.raw_query);
        let session_id = q.get("sessionId").cloned();
        let project_id = q.get("projectId").cloned();
        let res = run_db(ctx.db, move |db| {
            db.list_artifacts(session_id.as_deref(), project_id.as_deref())
        })
        .await;
        return Some(match res {
            Ok(list) => json_response_opts(StatusCode::OK, &list, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if let Some(rest) = path.strip_prefix("/artifacts/") {
        if let Some(id) = rest.strip_suffix("/meta") {
            if id.is_empty() || id.contains('/') {
                return None;
            }
            let aid = id.to_string();
            let res = run_db(ctx.db, move |db| db.get_artifact(&aid)).await;
            return Some(match res {
                Ok(art) => json_response_opts(StatusCode::OK, &art, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, ctx),
            });
        }
        if !rest.is_empty() && !rest.contains('/') {
            let aid = rest.to_string();
            let res = run_db(ctx.db, move |db| db.get_artifact(&aid)).await;
            let artifact = match res {
                Ok(a) => a,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            return Some(serve_artifact_file(
                &artifact.path,
                &artifact.media_type,
                &artifact.name,
                ctx,
            ));
        }
    }

    if path == "/fs/list" {
        let q = parse_query_map(ctx.raw_query);
        let req_path = q.get("path").cloned();
        let show_hidden = q.get("showHidden").is_some_and(|v| v == "1" || v == "true");
        return Some(list_fs_directories(req_path.as_deref(), show_hidden, ctx));
    }

    if path == "/files" {
        let q = parse_query_map(ctx.raw_query);
        return Some(read_config_file(&q, ctx).await);
    }

    None
}

fn serve_artifact_file(
    rel_or_abs: &str,
    media_type: &str,
    name: &str,
    ctx: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    if Path::new(rel_or_abs).is_absolute() {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Artifact path must stay within data directory",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let resolved = match resolve_contained_path(ctx.data_dir, rel_or_abs) {
        Ok(p) => p,
        Err((code, msg)) => {
            let status = if code == "invalid_path" {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::NOT_FOUND
            };
            return json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp);
        }
    };
    let Ok(bytes) = fs::read(&resolved) else {
        return json_error_opts(
            StatusCode::NOT_FOUND,
            "artifact_not_found",
            "Artifact file not found",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let inline = matches!(
        media_type,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    );
    let ct = if inline {
        media_type
    } else {
        "application/octet-stream"
    };
    let disp_kind = if inline { "inline" } else { "attachment" };
    let safe_name = name.replace(['"', '\\', '\r', '\n'], "_");
    let disp = format!("{disp_kind}; filename=\"{safe_name}\"");
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, ct)
        .header(CONTENT_LENGTH, bytes.len().to_string())
        .header(CONTENT_DISPOSITION, disp)
        .header(HeaderName::from_static("x-content-type-options"), "nosniff")
        .header(
            HeaderName::from_static("content-security-policy"),
            "default-src 'none'; sandbox",
        )
        .header(CACHE_CONTROL, "private, max-age=31536000, immutable")
        .body(Full::new(Bytes::from(bytes)))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

fn list_fs_directories(
    requested: Option<&str>,
    show_hidden: bool,
    ctx: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let home = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".to_string());
    let target = match requested.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(&home),
    };
    let Ok(meta) = fs::metadata(&target) else {
        return json_error_opts(
            StatusCode::NOT_FOUND,
            "folder_not_found",
            &format!("Folder not found: {}", target.display()),
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    if !meta.is_dir() {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "not_a_folder",
            &format!("Not a folder: {}", target.display()),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let Ok(read_dir) = fs::read_dir(&target) else {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "folder_unreadable",
            &format!("Cannot read {}", target.display()),
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let full = entry.path();
        let is_dir = fs::metadata(&full).map(|m| m.is_dir()).unwrap_or(false);
        if !is_dir {
            continue;
        }
        let hidden =
            name.starts_with('.') || name == "$RECYCLE.BIN" || name == "System Volume Information";
        if hidden && !show_hidden {
            continue;
        }
        let is_git_repo = full.join(".git").exists();
        entries.push(json!({
            "name": name,
            "path": full.display().to_string(),
            "hidden": hidden,
            "isGitRepo": is_git_repo,
        }));
        if entries.len() >= MAX_DIR_ENTRIES {
            truncated = true;
            break;
        }
    }
    entries.sort_by(|a, b| {
        let an = a.get("name").and_then(Value::as_str).unwrap_or("");
        let bn = b.get("name").and_then(Value::as_str).unwrap_or("");
        an.to_lowercase().cmp(&bn.to_lowercase())
    });

    let parent = target.parent().map(|p| p.display().to_string());
    let payload = json!({
        "path": target.display().to_string(),
        "parent": parent,
        "home": home,
        "roots": [{ "name": "/", "path": "/" }],
        "entries": entries,
        "truncated": truncated,
    });
    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
}

async fn read_config_file(
    q: &std::collections::BTreeMap<String, String>,
    ctx: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let Some(root_kind) = q.get("root").map(String::as_str) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing root parameter",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(rel_path) = q.get("path").map(String::as_str).filter(|s| !s.is_empty()) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing path parameter",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let home = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".to_string());

    let (base_dir, blocked): (PathBuf, &[&str]) = match root_kind {
        "claude" => (PathBuf::from(home).join(".claude"), &[".credentials.json"]),
        "codex" => (PathBuf::from(home).join(".codex"), &["auth.json"]),
        "project" => {
            let Some(pid) = q.get("projectId").filter(|s| !s.is_empty()).cloned() else {
                return json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Missing projectId parameter",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            let proj = match run_db(ctx.db, move |db| db.get_project(&pid)).await {
                Ok(p) => p,
                Err(err) => return db_error_response(err, ctx),
            };
            (PathBuf::from(proj.path), &[])
        }
        _ => {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Invalid root parameter",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    let normalized_rel = rel_path.trim_start_matches(['/', '\\']).replace('\\', "/");
    let file_name = Path::new(&normalized_rel)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if blocked.contains(&file_name) {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading credential files is not allowed",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let resolved = match resolve_contained_path(&base_dir, &normalized_rel) {
        Ok(p) => p,
        Err((code, msg)) => {
            let status = if code == "invalid_path" {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::NOT_FOUND
            };
            return json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp);
        }
    };

    if !resolved.exists() {
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "root": root_kind,
                "path": normalized_rel,
                "absolutePath": resolved.display().to_string(),
                "exists": false,
                "content": "",
                "sha256": Value::Null,
                "sizeBytes": 0,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let Ok(meta) = fs::metadata(&resolved) else {
        return db_error_response(
            DbError::NotFound {
                code: "file_not_found",
                message: "No such file".to_string(),
            },
            ctx,
        );
    };
    if meta.len() > MAX_CONFIG_READ_BYTES {
        return json_error_opts(
            StatusCode::PAYLOAD_TOO_LARGE,
            "file_too_large",
            "File exceeds 2 MiB read limit",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let Ok(bytes) = fs::read(&resolved) else {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "file_unreadable",
            "Cannot read file",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let sha = format!("{:x}", hasher.finalize());
    let content = String::from_utf8_lossy(&bytes).into_owned();
    json_response_opts(
        StatusCode::OK,
        &json!({
            "root": root_kind,
            "path": normalized_rel,
            "absolutePath": resolved.display().to_string(),
            "exists": true,
            "content": content,
            "sha256": sha,
            "sizeBytes": bytes.len(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn read_incident_tracking(data_dir: &Path) -> Value {
    for candidate in ["af-incidents-tracking.json", "incident-tracking.json"] {
        let p = data_dir.join(candidate);
        if let Ok(raw) = fs::read_to_string(p)
            && let Ok(val) = serde_json::from_str::<Value>(&raw)
            && val.is_object()
        {
            return val;
        }
    }
    json!({})
}
