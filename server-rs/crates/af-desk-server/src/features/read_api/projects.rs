use std::fs;
use std::io::Read;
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
const MAX_SLASH_COMMANDS: usize = 500;
const MAX_SLASH_COMMAND_DEPTH: usize = 8;
const MAX_COMMAND_HEAD_BYTES: u64 = 8_192;
const MAX_SLASH_DESCRIPTION_CHARS: usize = 200;
const MAX_ARGUMENT_HINT_CHARS: usize = 80;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlashCommandEntry {
    pub name: String,
    pub description: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
}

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
            let res = run_db(ctx.db, move |db| db.get_project(&id)).await;
            let project = match res {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let project_path = PathBuf::from(&project.path);
            let cmds = tokio::task::spawn_blocking(move || read_slash_commands(&project_path))
                .await
                .unwrap_or_default();
            Some(json_response_opts(
                StatusCode::OK,
                &cmds,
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

pub(super) fn read_slash_commands(root: &Path) -> Vec<SlashCommandEntry> {
    let mut out = Vec::new();
    let claude_dir = root.join(".claude");
    if !is_missing_or_symlink_dir(&claude_dir) {
        let commands_dir = claude_dir.join("commands");
        if !is_missing_or_symlink_dir(&commands_dir) {
            scan_provider_commands_dir(&commands_dir, SupportedProvider::Claude.id(), &mut out);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

fn scan_provider_commands_dir(
    commands_dir: &Path,
    provider: &'static str,
    out: &mut Vec<SlashCommandEntry>,
) {
    let mut stack = vec![(commands_dir.to_path_buf(), String::new(), 0usize)];

    while let Some((dir, prefix, depth)) = stack.pop() {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs = Vec::new();
        let mut files = Vec::new();
        for entry in read_dir.flatten() {
            let Ok(ftype) = entry.file_type() else {
                continue;
            };
            if ftype.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ftype.is_dir() {
                if depth < MAX_SLASH_COMMAND_DEPTH
                    && let Some(seg) = entry.file_name().to_str()
                    && !seg.is_empty()
                {
                    let next_prefix = if prefix.is_empty() {
                        seg.to_string()
                    } else {
                        format!("{prefix}:{seg}")
                    };
                    subdirs.push((path, next_prefix, depth + 1));
                }
            } else if ftype.is_file()
                && path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                let name = if prefix.is_empty() {
                    stem.to_string()
                } else {
                    format!("{prefix}:{stem}")
                };
                if !name.is_empty() && !name.chars().any(char::is_whitespace) {
                    files.push((name, path));
                }
            }
        }
        subdirs.sort_by(|a, b| a.1.cmp(&b.1));
        files.sort_by(|a, b| a.0.cmp(&b.0));

        for (name, path) in files {
            if out.len() >= MAX_SLASH_COMMANDS {
                break;
            }
            let (description, argument_hint) = read_command_metadata(&path);
            out.push(SlashCommandEntry {
                name,
                description,
                kind: "command",
                provider: Some(provider),
                argument_hint,
            });
        }
        if out.len() >= MAX_SLASH_COMMANDS {
            break;
        }
        for subdir in subdirs.into_iter().rev() {
            stack.push(subdir);
        }
    }
}

fn is_missing_or_symlink_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink() || !m.is_dir())
        .unwrap_or(true)
}

fn read_command_metadata(path: &Path) -> (String, Option<String>) {
    let Ok(file) = fs::File::open(path) else {
        return (String::new(), None);
    };
    let mut buf = Vec::new();
    let _ = file.take(MAX_COMMAND_HEAD_BYTES).read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    parse_command_metadata(&text)
}

fn parse_command_metadata(text: &str) -> (String, Option<String>) {
    let (front_matter, body) = split_front_matter(text);
    let fm_desc = front_matter.and_then(|fm| extract_front_matter_field(fm, "description"));
    let first_body_line = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.trim_start_matches('#').trim_start())
        .unwrap_or("");
    let raw_desc = fm_desc.as_deref().unwrap_or(first_body_line);
    let description = one_line_truncated(raw_desc, MAX_SLASH_DESCRIPTION_CHARS);
    let argument_hint = front_matter
        .and_then(|fm| extract_front_matter_field(fm, "argument-hint"))
        .map(|hint| one_line_truncated(&hint, MAX_ARGUMENT_HINT_CHARS))
        .filter(|hint| !hint.is_empty());
    (description, argument_hint)
}

fn split_front_matter(text: &str) -> (Option<&str>, &str) {
    let rest = if let Some(stripped) = text.strip_prefix("---\r\n") {
        stripped
    } else if let Some(stripped) = text.strip_prefix("---\n") {
        stripped
    } else {
        return (None, text);
    };
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" {
            let fm = &rest[..offset];
            let body = &rest[offset + line.len()..];
            return (Some(fm), body);
        }
        offset += line.len();
    }
    (None, text)
}

fn is_yaml_block_scalar_header(value: &str) -> bool {
    matches!(value, "|" | ">" | "|-" | ">-" | "|+" | ">+")
}

fn strip_matching_outer_quotes(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .or_else(|| {
            value
                .strip_prefix('\'')
                .and_then(|inner| inner.strip_suffix('\''))
        })
        .unwrap_or(value)
}

fn extract_front_matter_field(front_matter: &str, key: &str) -> Option<String> {
    let mut lines = front_matter.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(after_key) = line.strip_prefix(key) else {
            continue;
        };
        let Some(after_colon) = after_key.strip_prefix(':') else {
            continue;
        };
        let value = after_colon.trim();
        if value.is_empty() || is_yaml_block_scalar_header(value) {
            let mut block_lines = Vec::new();
            while let Some(next_line) = lines.peek() {
                if next_line.starts_with(' ') || next_line.starts_with('\t') {
                    block_lines.push(next_line.trim());
                    lines.next();
                } else if next_line.trim().is_empty() {
                    block_lines.push("");
                    lines.next();
                } else {
                    break;
                }
            }
            let joined = block_lines.join("\n");
            if !joined.trim().is_empty() {
                return Some(joined);
            }
            continue;
        }
        let unquoted = strip_matching_outer_quotes(value).trim();
        if !unquoted.is_empty() {
            return Some(unquoted.to_string());
        }
    }
    None
}

fn one_line_truncated(text: &str, max_chars: usize) -> String {
    let line = text.trim().lines().next().unwrap_or("").trim();
    if line.chars().count() <= max_chars {
        return line.to_string();
    }
    let prefix: String = line.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", prefix.trim_end())
}
