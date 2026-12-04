use std::fs;
use std::path::{Component, Path, PathBuf};

use af_desk_db::DbError;
use bytes::Bytes;
use http::StatusCode;
use http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::artifact_security::{
    content_disposition_header, safe_inline_content_type, with_sandboxed_artifact_headers,
};
use crate::providers::SupportedProvider;

use crate::routes_batch1::{
    Batch1Context, db_error_response, parse_query_map, resolve_contained_path, run_db,
};
use crate::routes_wave0::{json_error_opts, json_response_opts};

const MAX_DIR_ENTRIES: usize = 2_000;
const MAX_CONFIG_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SYMLINK_HOPS: usize = 16;

const FORBIDDEN_CONFIG_FILENAMES: &[&str] = &[
    ".credentials.json",
    "auth.json",
    "credentials.json",
    "oauth_creds.json",
    "secrets.json",
    "remote-access.json",
    ".env",
    ".netrc",
    ".npmrc",
    ".pypirc",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
];

const FORBIDDEN_CONFIG_EXTENSIONS: &[&str] = &[".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"];

const FORBIDDEN_CONFIG_DIR_SEGMENTS: &[&str] = &[".agent-flow", ".ssh", ".aws"];

pub(crate) fn resolve_path_for_guard(path: &Path) -> PathBuf {
    resolve_path_with_hops(path, 0)
}

fn resolve_path_with_hops(path: &Path, depth: usize) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut current = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(p) => current.push(p.as_os_str()),
            Component::RootDir => current.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if let Ok(canon) = fs::canonicalize(&current) {
                    current = canon;
                }
                current.pop();
            }
            Component::Normal(seg) => {
                current.push(seg);
                if let Ok(canon) = fs::canonicalize(&current) {
                    current = canon;
                } else if depth < MAX_SYMLINK_HOPS
                    && let Ok(meta) = fs::symlink_metadata(&current)
                    && meta.file_type().is_symlink()
                    && let Ok(link_target) = fs::read_link(&current)
                {
                    let next = if link_target.is_absolute() {
                        link_target
                    } else {
                        current
                            .parent()
                            .unwrap_or_else(|| Path::new("/"))
                            .join(link_target)
                    };
                    current = resolve_path_with_hops(&next, depth + 1);
                }
            }
        }
    }
    current
}

pub(crate) fn is_daemon_state_path(resolved: &Path, data_dir: &Path, home: &str) -> bool {
    let canon_data = resolve_path_for_guard(data_dir);
    if resolved.starts_with(&canon_data) {
        return true;
    }
    let canon_home_af = resolve_path_for_guard(&PathBuf::from(home).join(".agent-flow"));
    if resolved.starts_with(&canon_home_af) {
        return true;
    }
    resolved.components().any(|comp| {
        matches!(
            comp,
            Component::Normal(seg) if seg.to_string_lossy().eq_ignore_ascii_case(".agent-flow")
        )
    })
}

pub(crate) fn is_forbidden_config_relative_path(rel: &Path) -> bool {
    for comp in rel.components() {
        if let Component::Normal(seg) = comp {
            let lower = seg.to_string_lossy().to_ascii_lowercase();
            if FORBIDDEN_CONFIG_DIR_SEGMENTS.contains(&lower.as_str()) {
                return true;
            }
        }
    }
    let Some(file_name) = rel.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = file_name.to_ascii_lowercase();
    if FORBIDDEN_CONFIG_FILENAMES.contains(&lower.as_str()) || lower.starts_with(".env.") {
        return true;
    }
    FORBIDDEN_CONFIG_EXTENSIONS
        .iter()
        .any(|ext| lower.ends_with(ext))
}

pub(crate) fn is_forbidden_config_target(
    base_dir: &Path,
    normalized_rel: &str,
    data_dir: &Path,
    home: &str,
) -> bool {
    if is_forbidden_config_relative_path(Path::new(normalized_rel)) {
        return true;
    }
    let resolved_target = resolve_path_for_guard(&base_dir.join(normalized_rel));
    if is_daemon_state_path(&resolved_target, data_dir, home) {
        return true;
    }
    let canon_base = resolve_path_for_guard(base_dir);
    if let Ok(canon_rel) = resolved_target.strip_prefix(&canon_base) {
        return is_forbidden_config_relative_path(canon_rel);
    }
    resolved_target
        .file_name()
        .is_some_and(|name| is_forbidden_config_relative_path(Path::new(name)))
}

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
    let normalized_artifact_rel = rel_or_abs
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    if is_forbidden_config_relative_path(Path::new(&normalized_artifact_rel)) {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading daemon state or credential files is not allowed",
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
    let canon_data_dir = resolve_path_for_guard(ctx.data_dir);
    if let Ok(canon_rel) = resolved.strip_prefix(&canon_data_dir)
        && is_forbidden_config_relative_path(canon_rel)
    {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading daemon state or credential files is not allowed",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let Ok(bytes) = fs::read(&resolved) else {
        return json_error_opts(
            StatusCode::NOT_FOUND,
            "artifact_not_found",
            "Artifact file not found",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let (ct, inline) = safe_inline_content_type(media_type, &bytes);
    let disp = content_disposition_header(inline, name);
    let resp = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, ct)
        .header(CONTENT_LENGTH, bytes.len().to_string())
        .header(CONTENT_DISPOSITION, disp)
        .header(CACHE_CONTROL, "private, max-age=31536000, immutable")
        .body(Full::new(Bytes::from(bytes)))
        .unwrap_or_else(|_| {
            json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "response_build_failed",
                "Failed to build artifact response",
                ctx.csp_host,
                ctx.skip_csp,
            )
        });
    with_sandboxed_artifact_headers(resp)
}

#[cfg(target_os = "macos")]
const MACOS_TCC_PROTECTED_HOME_DIRS: &[&str] = &[
    "Desktop",
    "Downloads",
    "Documents",
    "Pictures",
    "Movies",
    "Music",
    "Library",
];

#[cfg(target_os = "macos")]
fn skip_git_probe_for_macos_tcc(resolved_entry: &Path, resolved_home: &Path) -> bool {
    let Ok(rel) = resolved_entry.strip_prefix(resolved_home) else {
        return false;
    };
    let Some(std::path::Component::Normal(first)) = rel.components().next() else {
        return false;
    };
    let first_str = first.to_string_lossy();
    MACOS_TCC_PROTECTED_HOME_DIRS
        .iter()
        .any(|dir| first_str.eq_ignore_ascii_case(dir))
}

#[cfg(not(target_os = "macos"))]
fn skip_git_probe_for_macos_tcc(_resolved_entry: &Path, _resolved_home: &Path) -> bool {
    false
}

fn list_fs_directories_payload(
    requested: Option<&str>,
    show_hidden: bool,
    home: &str,
    data_dir: &Path,
) -> Result<Value, (StatusCode, &'static str, String)> {
    let target = match requested.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(home),
    };
    let resolved_target = resolve_path_for_guard(&target);
    let resolved_home = resolve_path_for_guard(Path::new(home));
    if is_daemon_state_path(&resolved_target, data_dir, home) {
        return Err((
            StatusCode::FORBIDDEN,
            "forbidden_path",
            "Access to daemon state directory is not allowed".to_string(),
        ));
    }
    let Ok(meta) = fs::metadata(&resolved_target) else {
        return Err((
            StatusCode::NOT_FOUND,
            "folder_not_found",
            format!("Folder not found: {}", target.display()),
        ));
    };
    if !meta.is_dir() {
        return Err((
            StatusCode::BAD_REQUEST,
            "not_a_folder",
            format!("Not a folder: {}", target.display()),
        ));
    }
    let Ok(read_dir) = fs::read_dir(&resolved_target) else {
        return Err((
            StatusCode::FORBIDDEN,
            "folder_unreadable",
            format!("Cannot read {}", resolved_target.display()),
        ));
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
        let resolved_entry = resolve_path_for_guard(&full);
        if name.eq_ignore_ascii_case(".agent-flow")
            || is_daemon_state_path(&resolved_entry, data_dir, home)
        {
            continue;
        }
        let hidden =
            name.starts_with('.') || name == "$RECYCLE.BIN" || name == "System Volume Information";
        if hidden && !show_hidden {
            continue;
        }
        let is_git_repo = if skip_git_probe_for_macos_tcc(&resolved_entry, &resolved_home) {
            false
        } else {
            resolved_entry.join(".git").exists()
        };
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

    let parent = resolved_target.parent().map(|p| p.display().to_string());
    Ok(json!({
        "path": resolved_target.display().to_string(),
        "parent": parent,
        "home": home,
        "roots": [{ "name": "/", "path": "/" }],
        "entries": entries,
        "truncated": truncated,
    }))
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
    match list_fs_directories_payload(requested, show_hidden, &home, ctx.data_dir) {
        Ok(payload) => json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp),
        Err((status, code, message)) => {
            json_error_opts(status, code, &message, ctx.csp_host, ctx.skip_csp)
        }
    }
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

    let base_dir: PathBuf = if root_kind == "project" {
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
        PathBuf::from(proj.path)
    } else if let Some((_, cr)) = SupportedProvider::by_config_root(root_kind) {
        PathBuf::from(&home).join(cr.dir)
    } else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid root parameter",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let normalized_rel = rel_path.trim_start_matches(['/', '\\']).replace('\\', "/");
    if is_forbidden_config_target(&base_dir, &normalized_rel, ctx.data_dir, &home) {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading credential or daemon state files is not allowed",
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
    let canon_base = resolve_path_for_guard(&base_dir);
    if is_daemon_state_path(&resolved, ctx.data_dir, &home)
        && !canon_base.starts_with(resolve_path_for_guard(ctx.data_dir))
        && resolved
            .strip_prefix(&canon_base)
            .ok()
            .is_none_or(is_forbidden_config_relative_path)
    {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading credential or daemon state files is not allowed",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn list_fs_directories_skips_git_probe_on_macos_tcc_protected_home_subdirs() {
        let root = std::env::temp_dir().join(format!(
            "af-tcc-fs-test-{}",
            af_desk_db::write::new_uuid()
        ));
        let fake_home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");

        for protected in MACOS_TCC_PROTECTED_HOME_DIRS {
            fs::create_dir_all(fake_home.join(protected).join(".git")).expect("protected git dir");
        }
        fs::create_dir_all(fake_home.join("Projects").join(".git")).expect("projects git dir");
        fs::create_dir_all(fake_home.join("Projects").join("Desktop").join(".git"))
            .expect("nested desktop git dir");

        let home_str = fake_home.display().to_string();
        let home_payload = list_fs_directories_payload(None, false, &home_str, &data_dir)
            .expect("list home");
        let entries = home_payload["entries"].as_array().expect("entries array");

        for protected in MACOS_TCC_PROTECTED_HOME_DIRS {
            let entry = entries
                .iter()
                .find(|e| e["name"].as_str() == Some(*protected))
                .unwrap_or_else(|| panic!("missing entry for {protected}"));
            assert_eq!(
                entry["isGitRepo"].as_bool(),
                Some(false),
                "expected .git probe to be skipped for $HOME/{protected}"
            );
        }
        let projects = entries
            .iter()
            .find(|e| e["name"].as_str() == Some("Projects"))
            .expect("Projects entry");
        assert_eq!(projects["isGitRepo"].as_bool(), Some(true));

        let projects_path = fake_home.join("Projects").display().to_string();
        #[cfg(unix)]
        {
            let symlink_to_desktop = fake_home.join("Projects").join("link-desktop");
            std::os::unix::fs::symlink(fake_home.join("Desktop"), &symlink_to_desktop)
                .expect("symlink to Desktop");
            let nested_library_sub = fake_home.join("Library").join("NestedApp");
            fs::create_dir_all(nested_library_sub.join(".git")).expect("nested library git");
            let library_path = fake_home.join("Library").display().to_string();
            let lib_payload =
                list_fs_directories_payload(Some(&library_path), false, &home_str, &data_dir)
                    .expect("list library");
            let nested_lib_entry = lib_payload["entries"]
                .as_array()
                .expect("library entries")
                .iter()
                .find(|e| e["name"].as_str() == Some("NestedApp"))
                .expect("NestedApp entry");
            assert_eq!(nested_lib_entry["isGitRepo"].as_bool(), Some(false));
        }
        let nested_payload =
            list_fs_directories_payload(Some(&projects_path), false, &home_str, &data_dir)
                .expect("list nested");
        let nested_entries = nested_payload["entries"]
            .as_array()
            .expect("nested entries");
        let nested_desktop = nested_entries
            .iter()
            .find(|e| e["name"].as_str() == Some("Desktop"))
            .expect("nested Desktop");
        assert_eq!(nested_desktop["isGitRepo"].as_bool(), Some(true));
        #[cfg(unix)]
        {
            let link_entry = nested_entries
                .iter()
                .find(|e| e["name"].as_str() == Some("link-desktop"))
                .expect("symlink entry");
            assert_eq!(link_entry["isGitRepo"].as_bool(), Some(false));
        }

        let missing_path = fake_home.join("does-not-exist").display().to_string();
        assert_eq!(
            list_fs_directories_payload(Some(&missing_path), false, &home_str, &data_dir)
                .unwrap_err()
                .1,
            "folder_not_found"
        );
        let file_path = fake_home.join("plain.txt");
        fs::write(&file_path, b"hello").expect("write plain file");
        let file_str = file_path.display().to_string();
        assert_eq!(
            list_fs_directories_payload(Some(&file_str), false, &home_str, &data_dir)
                .unwrap_err()
                .1,
            "not_a_folder"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked_dir = fake_home.join("locked");
            fs::create_dir_all(&locked_dir).expect("locked dir");
            fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o000))
                .expect("chmod 000");
            let locked_str = locked_dir.display().to_string();
            let err = list_fs_directories_payload(Some(&locked_str), false, &home_str, &data_dir);
            fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o755))
                .expect("restore perms");
            assert_eq!(err.unwrap_err().1, "folder_unreadable");
        }

        let _ = fs::remove_dir_all(&root);
    }
}
