use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use af_desk_db::project_config::diagnose_project_config;
use af_skill_bundle::auto_resolve::MANDATORY_CODING_PRINCIPLES_SKILL_ID;
use af_skill_bundle::registry::reviewed_releases;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;
use serde_json::{Value, json};

use super::registry::Registry;
use crate::providers::SupportedProvider;
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_wave0::{json_error_opts, json_response_opts};

const MAX_LISTED_FILES: usize = 5_000;
const MAX_SLASH_COMMANDS: usize = 500;
const MAX_SLASH_COMMAND_DEPTH: usize = 8;
const MAX_SLASH_DESCRIPTION_CHARS: usize = 200;
const MAX_ARGUMENT_HINT_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CommandProviderFilter {
    All,
    Only(SupportedProvider),
    SharedOnly,
}

impl CommandProviderFilter {
    pub(super) fn from_session_provider(raw: &str) -> Self {
        match SupportedProvider::from_id(raw.trim()) {
            Ok(provider) => Self::Only(provider),
            Err(_) => Self::SharedOnly,
        }
    }

    pub(super) fn from_query_override(raw_query: Option<&str>) -> Result<Option<Self>, String> {
        let q = parse_query_map(raw_query);
        let Some(raw) = q
            .get("provider")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        SupportedProvider::from_id(raw)
            .map(Self::Only)
            .map(Some)
            .map_err(|_| format!("Unsupported provider `{raw}`"))
    }

    fn allows_dir(self, predicate: impl FnOnce(SupportedProvider) -> bool) -> bool {
        match self {
            Self::All => true,
            Self::Only(provider) => predicate(provider),
            Self::SharedOnly => false,
        }
    }
}

pub(super) fn resolve_command_home_dir(ctx: &Batch1Context<'_>) -> PathBuf {
    ctx.model_discovery
        .and_then(|cache| cache.isolated_probe_env(ctx.data_dir))
        .map(|env| env.home)
        .unwrap_or_else(|| crate::agy_account::resolve_user_home_dir(ctx.data_dir))
}

fn parse_provider_filter_query(raw_query: Option<&str>) -> Result<CommandProviderFilter, String> {
    CommandProviderFilter::from_query_override(raw_query)
        .map(|filter| filter.unwrap_or(CommandProviderFilter::All))
}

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
    #[serde(rename = "sizeBytes")]
    pub size: u64,
    pub is_executable: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderFilesResponse {
    pub root: String,
    pub entries: Vec<FolderFileEntry>,
    pub truncated: bool,
}

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
    let is_restricted = scope.is_restricted();
    if path == "/projects" {
        let q = parse_query_map(ctx.raw_query);
        let include_archived = q.get("archived").is_some_and(|v| v == "true");
        let res = run_db(ctx.db, move |db| {
            let registry = Registry::load(db, include_archived)?;
            let mut projects = registry.projects;
            if scope.is_restricted() {
                let aliases = Registry::aliases(db)?;
                projects.retain(|project| scope.allows(Some(&project.id), &aliases));
            }
            Ok(projects)
        })
        .await;
        return Some(match res {
            Ok(list) => {
                let mut resp =
                    json_response_opts(StatusCode::OK, &list, ctx.csp_host, ctx.skip_csp);
                super::etag::mark(&mut resp, true, Vec::new());
                resp
            }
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
            let res = run_db(ctx.db, move |db| Registry::project(db, &id)).await;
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
            let data_dir = ctx.data_dir.to_path_buf();
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            let res = run_db(ctx.db, move |db| {
                let registry = Registry::aliases(db)?;
                let mut id = id;
                registry.storage_id(&mut id);
                db.get_project(&id)?;
                let mut page = db.archived_sessions_page(&id, limit, cursor.as_deref())?;
                crate::policy_shadow::populate_sessions_effective_autonomy_on_db(
                    db,
                    &data_dir,
                    &mut page.sessions,
                );
                for session in &mut page.sessions {
                    registry.session(session);
                }
                let mut body = serde_json::to_value(&page)?;
                if let Some(sessions_val) = body.get_mut("sessions") {
                    crate::policy_shadow::enrich_sessions_host_login_in_use_on_db(
                        db,
                        page.sessions
                            .iter()
                            .map(|s| (s.id.as_str(), s.provider.as_str(), s.account_id.as_deref())),
                        sessions_val,
                    );
                    db.enrich_sessions_array_context_handoff(sessions_val, is_owner)?;
                    db.enrich_sessions_array_pm_pending_wake(sessions_val)?;
                }
                Ok(body)
            })
            .await;
            Some(match res {
                Ok(page) => json_response_opts(StatusCode::OK, &page, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("review-outcomes") => {
            if !matches!(
                ctx.grant,
                af_policy::ElevationGrant::Owner | af_policy::ElevationGrant::MobileStandard
            ) {
                return Some(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Project access required",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let project = match run_db(ctx.db, move |db| {
                Registry::load(db, false)?
                    .projects
                    .into_iter()
                    .find(|p| p.id == id)
                    .ok_or_else(|| af_desk_db::DbError::NotFound {
                        code: "project_not_found",
                        message: format!("No registered project {id}"),
                    })
            })
            .await
            {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let data = ctx.data_dir.to_owned();
            let result = tokio::task::spawn_blocking(move || {
                let base = std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|h| {
                        h.is_absolute()
                            && (data == h.join(".agentflow-desk")
                                || data == h.join(".codeden")
                                || data == h.join("Library/Application Support/AgentFlow"))
                    })
                    .map(|h| h.join("Library/Application Support/AgentFlow"))
                    .unwrap_or(data);
                af_review_gate::outcomes::read_project(
                    Path::new(&project.path),
                    &base.join("OuterLoop"),
                )
                .map_err(|_| ())
            })
            .await;
            Some(match result {
                Ok(Ok(Some(payload))) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Ok(Ok(None)) => json_error_opts(
                    StatusCode::NOT_FOUND,
                    "review_not_connected",
                    "No project report connected",
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                _ => json_error_opts(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "review_unavailable",
                    "No fresh project report",
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
        Some("files") => {
            let res = run_db(ctx.db, move |db| Registry::project(db, &id)).await;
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
            let res = run_db(ctx.db, move |db| Registry::project(db, &id)).await;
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
        Some("worktree-conflicts") => {
            let project_req_id = id.clone();
            let loaded = run_db(ctx.db, move |db| {
                let aliases = Registry::aliases(db)?;
                let mut storage_id = id.clone();
                aliases.storage_id(&mut storage_id);
                if scope.is_restricted() && !scope.allows(Some(&storage_id), &aliases) {
                    return Err(af_desk_db::DbError::NotFound {
                        code: "project_not_found",
                        message: format!("No project {project_req_id}"),
                    });
                }
                let project = db.get_project(&storage_id)?;
                let mut public_id = project.id.clone();
                aliases.public_id(&mut public_id);
                let sessions = db.list_sessions(Some(&storage_id), None, None, false)?;
                let session_ids: Vec<String> =
                    sessions.iter().map(|session| session.id.clone()).collect();
                let edited = db.recorded_edit_paths(&session_ids)?;
                Ok((public_id, project, sessions, edited))
            })
            .await;
            let (public_id, project, sessions, edited) = match loaded {
                Ok(data) => data,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let project_root = PathBuf::from(&project.path);
            let default_branch = project.default_branch.clone();
            let include_worktree_paths = !is_restricted
                && !ctx.actor.starts_with("mobile:")
                && ctx.grant == af_policy::ElevationGrant::Owner;
            let report = tokio::task::spawn_blocking(move || {
                crate::worktree_conflict::detect_project_worktree_conflicts(
                    &public_id,
                    &project_root,
                    default_branch.as_deref(),
                    &sessions,
                    &edited,
                    include_worktree_paths,
                )
            })
            .await;
            Some(match report {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "conflict_scan_failed",
                    &err.to_string(),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
        Some("commands") => {
            let provider_filter = match parse_provider_filter_query(ctx.raw_query) {
                Ok(filter) => filter,
                Err(msg) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let res = run_db(ctx.db, move |db| Registry::project(db, &id)).await;
            let project = match res {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let project_path = crate::session_runner::real_project_folder(&project.path)
                .unwrap_or_else(|| PathBuf::from(&project.path));
            let approved_project = project.archived_at.is_none().then_some(project.id);
            let home_dir = (!is_restricted).then(|| resolve_command_home_dir(ctx));
            let data_dir = ctx.data_dir.to_path_buf();
            let cmds = tokio::task::spawn_blocking(move || {
                let approved_ref = approved_project
                    .as_deref()
                    .map(|pid| (pid, project_path.as_path()));
                read_slash_commands_for_context(
                    Some(&project_path),
                    home_dir.as_deref(),
                    Some(&data_dir),
                    approved_ref,
                    provider_filter,
                    false,
                )
            })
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

pub async fn handle_global_commands(ctx: &Batch1Context<'_>) -> Response<Full<Bytes>> {
    let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
    let is_restricted = scope.is_restricted();
    let provider_filter = match parse_provider_filter_query(ctx.raw_query) {
        Ok(filter) => filter,
        Err(msg) => {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let q = parse_query_map(ctx.raw_query);
    let project_id = q
        .get("projectId")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let project_info = if let Some(pid) = project_id {
        match run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            if scope.is_restricted() && !scope.allows(Some(&pid), &aliases) {
                return Err(af_desk_db::DbError::NotFound {
                    code: "project_not_found",
                    message: format!("No project {pid}"),
                });
            }
            Registry::project(db, &pid)
        })
        .await
        {
            Ok(project) => Some((
                project.id,
                crate::session_runner::real_project_folder(&project.path)
                    .unwrap_or_else(|| PathBuf::from(&project.path)),
                project.archived_at.is_none(),
            )),
            Err(err) => return db_error_response(err, ctx),
        }
    } else {
        None
    };
    let home_dir = (!is_restricted).then(|| resolve_command_home_dir(ctx));
    let data_dir = ctx.data_dir.to_path_buf();
    let cmds = tokio::task::spawn_blocking(move || {
        let project_path = project_info.as_ref().map(|(_, p, _)| p.as_path());
        let approved_ref = project_info
            .as_ref()
            .filter(|(_, _, active)| *active)
            .map(|(pid, p, _)| (pid.as_str(), p.as_path()));
        read_slash_commands_for_context(
            project_path,
            home_dir.as_deref(),
            Some(&data_dir),
            approved_ref,
            provider_filter,
            true,
        )
    })
    .await
    .unwrap_or_default();
    json_response_opts(StatusCode::OK, &cmds, ctx.csp_host, ctx.skip_csp)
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
                let is_executable = af_protocol::is_executable_name_and_mode(&rel, None, false);
                entries.push(FolderFileEntry {
                    path: rel,
                    kind: "file",
                    size: 0,
                    is_executable,
                });
            } else if ftype.is_dir() {
                dirs.push((item.path(), rel));
            } else if ftype.is_file() {
                let (size, unix_mode) = match item.metadata() {
                    Ok(meta) => {
                        #[cfg(unix)]
                        let mode =
                            Some(std::os::unix::fs::PermissionsExt::mode(&meta.permissions()));
                        #[cfg(not(unix))]
                        let mode = None;
                        (meta.len(), mode)
                    }
                    Err(_) => (0, None),
                };
                let is_executable = af_protocol::is_executable_name_and_mode(&rel, unix_mode, true);
                files.push(FolderFileEntry {
                    path: rel,
                    kind: "file",
                    size,
                    is_executable,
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
            let is_executable = af_protocol::is_executable_name_and_mode(rel, None, false);
            entries.push(FolderFileEntry {
                path: rel.clone(),
                kind: "dir",
                size: 0,
                is_executable,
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

pub(super) fn read_slash_commands_for_context(
    root: Option<&Path>,
    home_dir: Option<&Path>,
    data_dir: Option<&Path>,
    approved_project: Option<(&str, &Path)>,
    provider_filter: CommandProviderFilter,
    include_bundled: bool,
) -> Vec<SlashCommandEntry> {
    let mut out = Vec::new();
    let mut blocked_commands = std::collections::HashSet::new();
    let mut approved_project_skills = Vec::new();
    let mut user_skills = Vec::new();
    let mut data_dir_skills = Vec::new();
    if let Some(root) = root {
        for (dir, _) in crate::providers::feature_flags::project_command_dirs() {
            if !provider_filter
                .allows_dir(|provider| provider.descriptor().skills.reads_project_command_dir(dir))
            {
                continue;
            }
            let commands_dir = root.join(dir);
            if !has_symlinked_provider_root(root, dir) && !is_missing_or_symlink_dir(&commands_dir)
            {
                scan_provider_commands_dir(
                    &commands_dir,
                    crate::providers::feature_flags::sole_reader_of_project_command_dir(dir),
                    Some(&mut blocked_commands),
                    &mut out,
                );
            }
        }
    }
    if let (Some(dir), Some((project_id, project_root))) = (data_dir, approved_project)
        && let Ok(snapshot) =
            crate::agent_instructions::project_skill_trust::allowed_catalog_snapshot(
                dir,
                project_id,
                project_root,
            )
    {
        for pin in snapshot.pins {
            if pin.approval.slug == MANDATORY_CODING_PRINCIPLES_SKILL_ID
                || !af_desk_routes::slash_skill::is_safe_skill_slug(&pin.approval.slug)
            {
                continue;
            }
            let description = one_line_truncated(&pin.description, MAX_SLASH_DESCRIPTION_CHARS);
            approved_project_skills.push(SlashCommandEntry {
                name: pin.approval.slug,
                description,
                kind: "skill",
                provider: None,
                argument_hint: None,
            });
        }
    }
    if let Some(home) = home_dir {
        for (dir, _) in crate::providers::feature_flags::user_command_dirs() {
            if !provider_filter
                .allows_dir(|provider| provider.descriptor().skills.reads_user_command_dir(dir))
            {
                continue;
            }
            if !has_symlinked_ancestor_under(home, dir) {
                scan_provider_commands_dir(
                    &home.join(dir),
                    crate::providers::feature_flags::sole_reader_of_user_command_dir(dir),
                    None,
                    &mut out,
                );
            }
        }
        match provider_filter {
            CommandProviderFilter::Only(provider) => {
                for dir in provider.descriptor().skills.user_skill_dirs() {
                    if !has_symlinked_ancestor_under(home, dir) {
                        scan_skills_dir(
                            &home.join(dir),
                            crate::providers::feature_flags::sole_reader_of_user_skill_dir(dir),
                            &mut user_skills,
                        );
                    }
                }
            }
            CommandProviderFilter::All => {
                for (dir, _) in crate::providers::feature_flags::user_skill_dirs() {
                    if !has_symlinked_ancestor_under(home, dir) {
                        scan_skills_dir(
                            &home.join(dir),
                            crate::providers::feature_flags::sole_reader_of_user_skill_dir(dir),
                            &mut user_skills,
                        );
                    }
                }
            }
            CommandProviderFilter::SharedOnly => {}
        }
    }
    if let Some(dir) = data_dir {
        scan_data_dir_skills(dir, &mut data_dir_skills);
    }
    if !blocked_commands.is_empty() {
        out.retain(|entry| entry.kind != "command" || !blocked_commands.contains(&entry.name));
    }
    let choices = data_dir
        .map(|dir| {
            crate::agent_instructions::read_skill_source_choices(
                dir,
                approved_project.map(|(pid, _)| pid),
            )
        })
        .unwrap_or_default();
    let mut active_products = std::collections::BTreeMap::new();
    if let Ok(releases) = reviewed_releases() {
        for (key, release) in crate::agent_instructions::latest_active_product_releases(releases) {
            if release.id.chars().any(char::is_whitespace) {
                continue;
            }
            active_products.insert(
                key,
                SlashCommandEntry {
                    name: release.id.clone(),
                    description: one_line_truncated(
                        &release.parsed.description,
                        MAX_SLASH_DESCRIPTION_CHARS,
                    ),
                    kind: "skill",
                    provider: None,
                    argument_hint: None,
                },
            );
        }
    }
    let mut push_skill = |entry: SlashCommandEntry| {
        if out.len() < MAX_SLASH_COMMANDS {
            out.push(entry);
        }
    };
    let mut user_by_slug: std::collections::BTreeMap<String, Vec<SlashCommandEntry>> =
        std::collections::BTreeMap::new();
    for entry in user_skills {
        let key = entry.name.to_ascii_lowercase();
        if active_products.contains_key(&key) {
            user_by_slug.entry(key).or_default().push(entry);
        } else {
            push_skill(entry);
        }
    }
    let mut project_by_slug: std::collections::BTreeMap<String, Vec<SlashCommandEntry>> =
        std::collections::BTreeMap::new();
    for entry in approved_project_skills {
        let key = entry.name.to_ascii_lowercase();
        if active_products.contains_key(&key) {
            project_by_slug.entry(key).or_default().push(entry);
        } else {
            push_skill(entry);
        }
    }
    let mut data_by_slug: std::collections::BTreeMap<String, Vec<SlashCommandEntry>> =
        std::collections::BTreeMap::new();
    for entry in data_dir_skills {
        let key = entry.name.to_ascii_lowercase();
        if active_products.contains_key(&key) {
            data_by_slug.entry(key).or_default().push(entry);
        } else {
            push_skill(entry);
        }
    }
    for (key, product_entry) in active_products {
        let project_entries = project_by_slug.remove(&key);
        let user_entries = user_by_slug.remove(&key);
        let data_entries = data_by_slug.remove(&key);
        let has_project = project_entries.as_ref().is_some_and(|v| !v.is_empty());
        let has_user = user_entries.as_ref().is_some_and(|v| !v.is_empty())
            || data_entries.as_ref().is_some_and(|v| !v.is_empty());
        let has_collision = has_project || has_user;
        match crate::agent_instructions::resolve_effective_skill_source(
            &choices,
            &key,
            has_project,
            has_user,
        ) {
            crate::agent_instructions::SkillSourceChoice::Project => {
                if let Some(entries) = project_entries {
                    for entry in entries {
                        push_skill(entry);
                    }
                } else if include_bundled || has_collision {
                    push_skill(product_entry);
                }
            }
            crate::agent_instructions::SkillSourceChoice::User => {
                let mut pushed_override = false;
                if let Some(entries) = user_entries {
                    for entry in entries {
                        push_skill(entry);
                        pushed_override = true;
                    }
                }
                if let Some(entries) = data_entries {
                    for entry in entries {
                        push_skill(entry);
                        pushed_override = true;
                    }
                }
                if !pushed_override && (include_bundled || has_collision) {
                    push_skill(product_entry);
                }
            }
            crate::agent_instructions::SkillSourceChoice::Product => {
                if include_bundled || has_collision {
                    push_skill(product_entry);
                }
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.kind.cmp(b.kind)));
    let mut deduped: Vec<SlashCommandEntry> = Vec::with_capacity(out.len());
    for entry in out {
        if let Some(last) = deduped.last_mut()
            && last.name == entry.name
            && last.kind == entry.kind
        {
            if matches!(provider_filter, CommandProviderFilter::All)
                && last.provider != entry.provider
            {
                last.provider = None;
            }
            continue;
        }
        deduped.push(entry);
    }
    deduped
}

fn scan_data_dir_skills(data_dir: &Path, out: &mut Vec<SlashCommandEntry>) {
    let user_skills = data_dir.join("skills");
    if !is_missing_or_symlink_dir(&user_skills) {
        scan_skills_dir(&user_skills, None, out);
    }
}

fn is_regular_non_symlink_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| !m.file_type().is_symlink() && m.is_file())
        .unwrap_or(false)
}

fn read_validated_markdown(path: &Path, max_bytes: u64) -> Option<String> {
    let (file, meta) = af_skill_bundle::fs_no_follow::open_regular_no_follow(path).ok()?;
    if meta.len() > max_bytes {
        return None;
    }
    let mut raw = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut raw).ok()?;
    if raw.len() as u64 > max_bytes {
        return None;
    }
    let text = String::from_utf8(raw).ok()?;
    let (_, body) = split_front_matter(&text);
    (!body.trim().is_empty()).then_some(text)
}

fn scan_skills_dir(
    skills_dir: &Path,
    provider: Option<&'static str>,
    out: &mut Vec<SlashCommandEntry>,
) {
    let Ok(read_dir) = fs::read_dir(skills_dir) else {
        return;
    };
    let max_skill_bytes = (af_skill_bundle::skill_md::MAX_SKILL_BODY_BYTES
        + af_skill_bundle::skill_md::MAX_FRONTMATTER_BYTES) as u64;
    let mut entries: Vec<_> = read_dir.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if out.len() >= MAX_SLASH_COMMANDS {
            break;
        }
        let Ok(ftype) = entry.file_type() else {
            continue;
        };
        if ftype.is_symlink() || !ftype.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToString::to_string) else {
            continue;
        };
        if !af_desk_routes::slash_skill::is_safe_skill_slug(&name)
            || name == MANDATORY_CODING_PRINCIPLES_SKILL_ID
        {
            continue;
        }
        let skill_md = entry.path().join("SKILL.md");
        if is_regular_non_symlink_file(&skill_md)
            && let Some(text) = read_validated_markdown(&skill_md, max_skill_bytes)
        {
            let (description, argument_hint) = parse_command_metadata(&text);
            out.push(SlashCommandEntry {
                name,
                description,
                kind: "skill",
                provider,
                argument_hint,
            });
        }
    }
}

fn scan_provider_commands_dir(
    commands_dir: &Path,
    provider: Option<&'static str>,
    mut blocked: Option<&mut std::collections::HashSet<String>>,
    out: &mut Vec<SlashCommandEntry>,
) {
    let mut stack = vec![(commands_dir.to_path_buf(), String::new(), 0usize)];
    let max_command_bytes = af_desk_routes::agent_instructions::MAX_AUTO_SKILLS_PROMPT_BYTES as u64;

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
            let path = entry.path();
            if ftype.is_symlink() {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && path.extension().and_then(|s| s.to_str()) == Some("md")
                {
                    let name = if prefix.is_empty() {
                        stem.to_string()
                    } else {
                        format!("{prefix}:{stem}")
                    };
                    if let Some(set) = blocked.as_deref_mut()
                        && af_desk_routes::slash_skill::is_safe_slash_command_name(&name)
                    {
                        set.insert(name);
                    }
                }
                continue;
            }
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
                && path.extension().and_then(|s| s.to_str()) == Some("md")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                let name = if prefix.is_empty() {
                    stem.to_string()
                } else {
                    format!("{prefix}:{stem}")
                };
                if af_desk_routes::slash_skill::is_safe_slash_command_name(&name) {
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
            let Some(text) = read_validated_markdown(&path, max_command_bytes) else {
                if let Some(set) = blocked.as_deref_mut() {
                    set.insert(name);
                }
                continue;
            };
            let (description, argument_hint) = parse_command_metadata(&text);
            out.push(SlashCommandEntry {
                name,
                description,
                kind: "command",
                provider,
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

fn has_symlinked_provider_root(base: &Path, rel_dir: &str) -> bool {
    let rel = Path::new(rel_dir);
    for provider in SupportedProvider::ALL {
        for root_dir in provider.descriptor().settings_dirs() {
            if let Ok(rest) = rel.strip_prefix(root_dir) {
                let mut current = base.to_path_buf();
                for component in Path::new(root_dir).components().chain(rest.components()) {
                    current.push(component);
                    if is_missing_or_symlink_dir(&current) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn has_symlinked_ancestor_under(base: &Path, rel_dir: &str) -> bool {
    if is_missing_or_symlink_dir(base) {
        return true;
    }
    let mut current = base.to_path_buf();
    for component in Path::new(rel_dir).components() {
        current.push(component);
        if is_missing_or_symlink_dir(&current) {
            return true;
        }
    }
    false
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

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn a_linked_agents_folder_is_still_listed_and_a_linked_claude_folder_is_not() {
        let root = std::env::temp_dir().join(format!("af-linked-skills-{}", uuid::Uuid::new_v4()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        for (shared, name) in [
            ("shared-agents", "from-agents"),
            ("shared-claude", "from-claude"),
        ] {
            let dir = root.join(shared).join("skills").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: linked\n---\nbody\n"),
            )
            .unwrap();
        }
        std::os::unix::fs::symlink(root.join("shared-agents"), repo.join(".agents")).unwrap();
        std::os::unix::fs::symlink(root.join("shared-claude"), repo.join(".claude")).unwrap();
        let names: Vec<String> = super::read_slash_commands_for_context(
            Some(&repo),
            None,
            None,
            None,
            super::CommandProviderFilter::All,
            false,
        )
        .into_iter()
        .map(|entry| entry.name)
        .collect();
        assert!(names.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn restricted_mobile_scope_hides_user_home_commands() {
        let root = temp_root("restricted-mobile-cmds");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let proj_dir = root.join("proj");
        fs::create_dir_all(home_dir.join(".claude/skills/private-home-skill")).unwrap();
        fs::write(
            home_dir.join(".claude/skills/private-home-skill/SKILL.md"),
            "---\nname: private-home-skill\ndescription: secret home skill\n---\nbody\n",
        )
        .unwrap();
        fs::create_dir_all(home_dir.join(".claude/commands")).unwrap();
        fs::write(
            home_dir.join(".claude/commands/private-home-cmd.md"),
            "---\ndescription: secret home cmd\n---\nbody\n",
        )
        .unwrap();
        fs::create_dir_all(proj_dir.join(".claude/commands")).unwrap();
        fs::write(
            proj_dir.join(".claude/commands/allowed-proj-cmd.md"),
            "---\ndescription: allowed project cmd\n---\nbody\n",
        )
        .unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&data_dir.join("desk.db"), Some(&migrations_dir())).unwrap(),
        );
        let proj_str = proj_dir.display().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-allowed', 'local', 'Allowed', 'allowed', ?1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [&proj_str],
            )?;
            Ok(())
        })
        .unwrap();
        let discovery = std::sync::Arc::new(
            crate::model_discovery::ModelDiscoveryCache::new_with_isolation(
                Some(&data_dir),
                Some(home_dir),
                None,
                true,
            ),
        );
        let host_state = crate::routes_wave0::HostRuntimeState::new(HostMode::Normal);
        let ctx = crate::routes_batch1::Batch1Context {
            grant: af_policy::ElevationGrant::Absent,
            actor: "mobile:dev-1",
            db: &db,
            af_attach: None,
            data_dir: &data_dir,
            version: "0.1.0",
            started_at: std::time::Instant::now(),
            host_state: &host_state,
            model_discovery: Some(&discovery),
            usage_cache: None,
            csp_host: None,
            skip_csp: true,
            host_mode: HostMode::Normal,
            raw_query: Some("projectId=p-allowed"),
            capability_probe: crate::capability::ProbeCtx::default(),
            recall_scope: Ok(crate::approved_recall::RecallProjectScope::Projects(vec![
                "p-allowed".to_string(),
            ])),
            subagent_control: None,
            work_tasks: None,
            session: None,
        };
        let resp = super::handle_global_commands(&ctx).await;
        assert_eq!(resp.status(), http::StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let arr: Vec<Value> = serde_json::from_slice(&bytes).unwrap();
        assert!(arr.iter().any(|v| v["name"] == "allowed-proj-cmd"));
        assert!(!arr.iter().any(|v| v["name"] == "private-home-skill"));
        assert!(!arr.iter().any(|v| v["name"] == "private-home-cmd"));
        let _ = fs::remove_dir_all(&root);
    }

    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use af_desk_db::rusqlite::params;
    use af_desk_db::{DeskDb, SessionRecord};
    use bytes::Bytes;
    use http::{Request, StatusCode};
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use tokio::net::TcpStream;

    use crate::config::{Config, HostMode};
    use crate::server::spawn_server_with_isolated_discovery;

    const TOKEN: &str = "afdesk-894-archived-worker-token-0123456789abcdef";
    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "af-894-{label}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir temp root");
        dir
    }

    fn migrations_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../af-desk-db/migrations")
    }

    fn seed_session_row(
        db: &DeskDb,
        project_id: &str,
        project_dir: &Path,
        session_id: &str,
        role: &str,
        archived_at: Option<&str>,
    ) {
        let now = "2026-12-13T06:00:00.000Z";
        let status = if archived_at.is_some() {
            "archived"
        } else {
            "idle"
        };
        let path_str = project_dir.to_string_lossy().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (
                    id, project_id, role, started_by, purpose, work_key, scope, title,
                    provider, autonomy, status, cwd, created_at, updated_at, archived_at
                ) VALUES (
                    ?1, ?2, ?3, 'user', 'test', ?1, '{}', ?1,
                    'codex', 'ask', ?4, ?5, ?6, ?6, ?7
                )",
                params![
                    session_id,
                    project_id,
                    role,
                    status,
                    path_str,
                    now,
                    archived_at
                ],
            )?;
            Ok(())
        })
        .expect("seed session row");
    }

    fn seed_project_and_session(
        db: &DeskDb,
        project_id: &str,
        project_dir: &Path,
        session_id: &str,
        role: &str,
        archived_at: Option<&str>,
    ) {
        let now = "2026-12-13T06:00:00.000Z";
        let path_str = project_dir.to_string_lossy().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT OR IGNORE INTO projects (
                    id, kind, name, slug, path, is_git_repo, default_branch, default_provider,
                    autonomy, autonomy_mode, kill_switch, timezone, agent_ci_env,
                    execution_backend, pinned, sort_order, created_at, updated_at
                ) VALUES (
                    ?1, 'local', ?1, ?1, ?2, 0, 'main', 'codex',
                    'ask', 'manual', 0, 'UTC', 0,
                    'local', 0, 0, ?3, ?3
                )",
                params![project_id, path_str, now],
            )?;
            Ok(())
        })
        .expect("seed project");
        seed_session_row(db, project_id, project_dir, session_id, role, archived_at);
    }

    fn assert_legacy_session_preserved(
        before: &SessionRecord,
        after: &SessionRecord,
        expected_role: &str,
        expected_archived_at: &str,
    ) {
        assert_eq!(after.id, before.id);
        assert_eq!(after.project_id, before.project_id);
        assert_eq!(after.role, expected_role);
        assert_eq!(after.status, "archived");
        assert_eq!(after.archived_at.as_deref(), Some(expected_archived_at));
        assert_eq!(after.created_at, before.created_at);
        assert_eq!(after.updated_at, before.updated_at);
        assert_eq!(format!("{after:?}"), format!("{before:?}"));
        assert!(after.validate_wire_role().is_err());
        assert!(serde_json::to_value(after).is_err());
    }

    async fn req_json_with_token(
        port: u16,
        method: &str,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {token}"));
        let bytes = if let Some(val) = body {
            builder = builder.header("content-type", "application/json");
            Bytes::from(serde_json::to_vec(&val).expect("serialize body"))
        } else {
            Bytes::new()
        };
        let req = builder.body(Full::new(bytes)).expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let collected = resp.into_body().collect().await.expect("collect body");
        let val: Value = serde_json::from_slice(&collected.to_bytes()).unwrap_or(Value::Null);
        (status, val)
    }

    async fn req_json(
        port: u16,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        req_json_with_token(port, method, path, TOKEN, body).await
    }

    #[test]
    fn db_archived_sessions_page_and_counts_include_worker_and_pm_and_exclude_non_archived_other_project_and_orchestrator()
     {
        let root = temp_root("db-archived-worker");
        let p1_dir = root.join("p1");
        let p2_dir = root.join("p2");
        fs::create_dir_all(&p1_dir).expect("mkdir p1");
        fs::create_dir_all(&p2_dir).expect("mkdir p2");

        let db = DeskDb::open(&root.join("agentflow.db"), Some(&migrations_dir())).expect("open");
        seed_project_and_session(
            &db,
            "p1",
            &p1_dir,
            "s-p1-worker-archived",
            "worker",
            Some("2026-12-13T09:00:00.000Z"),
        );
        seed_project_and_session(
            &db,
            "p1",
            &p1_dir,
            "s-p1-pm-archived",
            "pm",
            Some("2026-12-13T08:00:00.000Z"),
        );
        seed_project_and_session(
            &db,
            "p1",
            &p1_dir,
            "s-p1-agent-archived",
            "agent",
            Some("2026-12-13T07:00:00.000Z"),
        );
        seed_project_and_session(
            &db,
            "p1",
            &p1_dir,
            "s-p1-agent-side-chat-archived",
            "agent",
            Some("2026-12-13T08:45:00.000Z"),
        );
        seed_project_and_session(
            &db,
            "p1",
            &p1_dir,
            "s-p1-agent-fork-archived",
            "agent",
            Some("2026-12-13T07:30:00.000Z"),
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET forked_from = ?1 WHERE id = ?2",
                params![
                    r#"{"sessionId":"s-p1-agent-archived","kind":"side_chat"}"#,
                    "s-p1-agent-side-chat-archived"
                ],
            )?;
            conn.execute(
                "UPDATE sessions SET forked_from = ?1 WHERE id = ?2",
                params![
                    r#"{"sessionId":"s-p1-agent-archived","kind":"fork"}"#,
                    "s-p1-agent-fork-archived"
                ],
            )?;
            Ok(())
        })
        .expect("set forked_from");
        seed_project_and_session(&db, "p1", &p1_dir, "s-p1-worker-active", "worker", None);
        seed_project_and_session(
            &db,
            "p1",
            &p1_dir,
            "s-p1-orch-archived",
            "orchestrator",
            Some("2026-12-13T10:00:00.000Z"),
        );
        seed_project_and_session(
            &db,
            "p1",
            &p1_dir,
            "s-p1-coder-archived",
            "coder",
            Some("2026-12-13T09:45:00.000Z"),
        );
        seed_project_and_session(
            &db,
            "p1",
            &p1_dir,
            "s-p1-legacy-archived",
            "legacy-custom",
            Some("2026-12-13T08:30:00.000Z"),
        );
        seed_project_and_session(
            &db,
            "p2",
            &p2_dir,
            "s-p2-worker-archived",
            "worker",
            Some("2026-12-13T09:30:00.000Z"),
        );
        seed_project_and_session(
            &db,
            "p2",
            &p2_dir,
            "s-p2-coder-archived",
            "coder",
            Some("2026-12-13T09:40:00.000Z"),
        );

        let p1_coder_before = db
            .get_session("s-p1-coder-archived")
            .expect("p1 coder before");
        let p1_legacy_before = db
            .get_session("s-p1-legacy-archived")
            .expect("p1 legacy before");
        let p2_coder_before = db
            .get_session("s-p2-coder-archived")
            .expect("p2 coder before");

        let counts = db.archived_session_counts().expect("counts");
        assert_eq!(counts.get("p1").copied(), Some(4));
        assert_eq!(counts.get("p2").copied(), Some(1));

        let full = db
            .archived_sessions_page("p1", 50, None)
            .expect("full page");
        let ids: Vec<&str> = full.sessions.iter().map(|s| s.id.as_str()).collect();
        assert!(!ids.contains(&"s-p1-agent-side-chat-archived"));
        assert_eq!(
            ids,
            vec![
                "s-p1-worker-archived",
                "s-p1-pm-archived",
                "s-p1-agent-fork-archived",
                "s-p1-agent-archived"
            ]
        );
        assert_eq!(full.sessions[0].role, "worker");
        assert_eq!(
            full.sessions[2]
                .forked_from
                .as_ref()
                .and_then(|v| v.get("kind"))
                .and_then(Value::as_str),
            Some("fork")
        );
        assert!(full.sessions[3].forked_from.is_none());
        assert_eq!(
            db.get_session("s-p1-agent-side-chat-archived")
                .expect("side chat exists")
                .forked_from
                .as_ref()
                .and_then(|v| v.get("kind"))
                .and_then(Value::as_str),
            Some("side_chat")
        );
        assert!(full.sessions.iter().all(|s| s.validate_wire_role().is_ok()));
        assert_eq!(full.next_cursor, None);

        let page1 = db.archived_sessions_page("p1", 2, None).expect("page 1");
        let page1_ids: Vec<&str> = page1.sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(page1_ids, vec!["s-p1-worker-archived", "s-p1-pm-archived"]);
        let cursor = page1.next_cursor.as_deref().expect("next cursor");

        let page2 = db
            .archived_sessions_page("p1", 2, Some(cursor))
            .expect("page 2");
        let page2_ids: Vec<&str> = page2.sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            page2_ids,
            vec!["s-p1-agent-fork-archived", "s-p1-agent-archived"]
        );
        assert_eq!(page2.next_cursor, None);

        let mut p1_limit1_ids = Vec::new();
        let mut next_cursor: Option<String> = None;
        loop {
            let page = db
                .archived_sessions_page("p1", 1, next_cursor.as_deref())
                .expect("p1 limit=1 page");
            assert_eq!(page.sessions.len(), 1);
            p1_limit1_ids.push(page.sessions[0].id.clone());
            next_cursor = page.next_cursor;
            if next_cursor.is_none() {
                break;
            }
        }
        assert_eq!(
            p1_limit1_ids,
            vec![
                "s-p1-worker-archived",
                "s-p1-pm-archived",
                "s-p1-agent-fork-archived",
                "s-p1-agent-archived"
            ]
        );
        assert_eq!(counts.get("p1").copied(), Some(p1_limit1_ids.len() as i64));

        let mut p2_limit1_ids = Vec::new();
        let mut p2_cursor: Option<String> = None;
        loop {
            let page = db
                .archived_sessions_page("p2", 1, p2_cursor.as_deref())
                .expect("p2 limit=1 page");
            assert_eq!(page.sessions.len(), 1);
            p2_limit1_ids.push(page.sessions[0].id.clone());
            p2_cursor = page.next_cursor;
            if p2_cursor.is_none() {
                break;
            }
        }
        assert_eq!(p2_limit1_ids, vec!["s-p2-worker-archived"]);
        assert_eq!(counts.get("p2").copied(), Some(p2_limit1_ids.len() as i64));

        let p1_coder_after = db
            .get_session("s-p1-coder-archived")
            .expect("p1 coder after");
        assert_legacy_session_preserved(
            &p1_coder_before,
            &p1_coder_after,
            "coder",
            "2026-12-13T09:45:00.000Z",
        );

        let p1_legacy_after = db
            .get_session("s-p1-legacy-archived")
            .expect("p1 legacy after");
        assert_legacy_session_preserved(
            &p1_legacy_before,
            &p1_legacy_after,
            "legacy-custom",
            "2026-12-13T08:30:00.000Z",
        );

        let p2_coder_after = db
            .get_session("s-p2-coder-archived")
            .expect("p2 coder after");
        assert_legacy_session_preserved(
            &p2_coder_before,
            &p2_coder_after,
            "coder",
            "2026-12-13T09:40:00.000Z",
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn http_projects_archived_sessions_returns_worker_and_pm_and_excludes_active_and_other_project()
     {
        let root = temp_root("http-archived-worker");
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        let p1_dir = root.join("repo-p1");
        let p2_dir = root.join("repo-p2");
        for dir in [
            &lock_home,
            &data_dir,
            &discovery_home,
            &discovery_bin,
            &p1_dir,
            &p2_dir,
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }

        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.7.14-894".to_string(),
            instance_id: "894-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn server");
        let port = server.local_addr.port();

        let (st, p1_resp) = req_json(
            port,
            "POST",
            "/api/projects",
            Some(json!({ "name": "Repo One", "path": p1_dir.to_string_lossy() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{p1_resp}");
        let p1_id = p1_resp["project"]["id"]
            .as_str()
            .expect("p1 id")
            .to_string();

        let (st, p2_resp) = req_json(
            port,
            "POST",
            "/api/projects",
            Some(json!({ "name": "Repo Two", "path": p2_dir.to_string_lossy() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{p2_resp}");
        let p2_id = p2_resp["project"]["id"]
            .as_str()
            .expect("p2 id")
            .to_string();

        let (st, s_pm) = req_json(
            port,
            "POST",
            "/api/sessions",
            Some(json!({
                "projectId": p1_id,
                "role": "pm",
                "provider": "codex",
                "purpose": "pm archived check",
                "title": "PM Archived Session"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{s_pm}");
        let s_pm_id = s_pm["sessionId"].as_str().expect("pm id").to_string();

        let (st, s_worker) = req_json(
            port,
            "POST",
            "/api/sessions",
            Some(json!({
                "projectId": p1_id,
                "role": "worker",
                "provider": "codex",
                "purpose": "worker archived check",
                "title": "Worker Archived Session"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{s_worker}");
        let s_worker_id = s_worker["sessionId"]
            .as_str()
            .expect("worker id")
            .to_string();

        let (st, s_active_worker) = req_json(
            port,
            "POST",
            "/api/sessions",
            Some(json!({
                "projectId": p1_id,
                "role": "worker",
                "provider": "codex",
                "purpose": "worker active check",
                "title": "Worker Active Session"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{s_active_worker}");
        let s_active_worker_id = s_active_worker["sessionId"]
            .as_str()
            .expect("active worker id")
            .to_string();

        let (st, s_p2_worker) = req_json(
            port,
            "POST",
            "/api/sessions",
            Some(json!({
                "projectId": p2_id,
                "role": "worker",
                "provider": "codex",
                "purpose": "other project worker archived check",
                "title": "Other Project Worker Archived"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{s_p2_worker}");
        let s_p2_worker_id = s_p2_worker["sessionId"]
            .as_str()
            .expect("p2 worker id")
            .to_string();

        for sid in [&s_pm_id, &s_worker_id, &s_p2_worker_id] {
            let (st, arch_resp) =
                req_json(port, "POST", &format!("/api/sessions/{sid}/archive"), None).await;
            assert_eq!(st, StatusCode::OK, "{arch_resp}");
        }

        let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open server db");
        seed_session_row(
            &db,
            &p1_id,
            &p1_dir,
            "s-http-p1-orch-archived",
            "orchestrator",
            Some("2099-01-01T00:00:03.000Z"),
        );
        seed_session_row(
            &db,
            &p1_id,
            &p1_dir,
            "s-http-p1-coder-archived",
            "coder",
            Some("2099-01-01T00:00:02.000Z"),
        );
        seed_session_row(
            &db,
            &p1_id,
            &p1_dir,
            "s-http-p1-legacy-archived",
            "legacy-custom",
            Some("2099-01-01T00:00:01.000Z"),
        );
        seed_session_row(
            &db,
            &p2_id,
            &p2_dir,
            "s-http-p2-coder-archived",
            "coder",
            Some("2099-01-01T00:00:04.000Z"),
        );
        seed_session_row(
            &db,
            &p1_id,
            &p1_dir,
            "s-http-p1-side-chat-archived",
            "agent",
            Some("2099-01-01T00:00:06.000Z"),
        );
        seed_session_row(
            &db,
            &p1_id,
            &p1_dir,
            "s-http-p1-fork-archived",
            "agent",
            Some("2099-01-01T00:00:05.000Z"),
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET forked_from = ?1 WHERE id = ?2",
                params![
                    format!(r#"{{"sessionId":"{s_pm_id}","kind":"side_chat"}}"#),
                    "s-http-p1-side-chat-archived"
                ],
            )?;
            conn.execute(
                "UPDATE sessions SET forked_from = ?1 WHERE id = ?2",
                params![
                    format!(r#"{{"sessionId":"{s_pm_id}","kind":"fork"}}"#),
                    "s-http-p1-fork-archived"
                ],
            )?;
            Ok(())
        })
        .expect("set http forked_from");

        let http_p1_coder_before = db
            .get_session("s-http-p1-coder-archived")
            .expect("http p1 coder before");
        let http_p1_legacy_before = db
            .get_session("s-http-p1-legacy-archived")
            .expect("http p1 legacy before");
        let http_p2_coder_before = db
            .get_session("s-http-p2-coder-archived")
            .expect("http p2 coder before");

        let (st, archived_resp) = req_json(
            port,
            "GET",
            &format!("/api/projects/{p1_id}/sessions/archived"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{archived_resp}");
        let sessions = archived_resp["sessions"].as_array().expect("sessions");
        let returned_ids: Vec<&str> = sessions.iter().filter_map(|s| s["id"].as_str()).collect();
        assert_eq!(returned_ids.len(), 3, "{archived_resp}");
        assert!(returned_ids.contains(&s_worker_id.as_str()));
        assert!(returned_ids.contains(&s_pm_id.as_str()));
        assert!(returned_ids.contains(&"s-http-p1-fork-archived"));
        assert!(!returned_ids.contains(&"s-http-p1-side-chat-archived"));
        assert!(!returned_ids.contains(&s_active_worker_id.as_str()));
        assert!(!returned_ids.contains(&s_p2_worker_id.as_str()));
        assert!(!returned_ids.contains(&"s-http-p1-orch-archived"));
        assert!(!returned_ids.contains(&"s-http-p1-coder-archived"));
        assert!(!returned_ids.contains(&"s-http-p1-legacy-archived"));

        let worker_entry = sessions
            .iter()
            .find(|s| s["id"].as_str() == Some(s_worker_id.as_str()))
            .expect("worker entry");
        assert_eq!(worker_entry["role"], "worker");
        let pm_entry = sessions
            .iter()
            .find(|s| s["id"].as_str() == Some(s_pm_id.as_str()))
            .expect("pm entry");
        assert_eq!(pm_entry["role"], "pm");

        let mut paged_p1_ids = Vec::new();
        let mut cursor_opt: Option<String> = None;
        loop {
            let path = match cursor_opt.as_deref() {
                Some(cursor) => {
                    let encoded: String =
                        url::form_urlencoded::byte_serialize(cursor.as_bytes()).collect();
                    format!("/api/projects/{p1_id}/sessions/archived?limit=1&cursor={encoded}")
                }
                None => format!("/api/projects/{p1_id}/sessions/archived?limit=1"),
            };
            let (st, page) = req_json(port, "GET", &path, None).await;
            assert_eq!(st, StatusCode::OK, "{page}");
            let page_sessions = page["sessions"].as_array().expect("page sessions");
            assert_eq!(page_sessions.len(), 1, "{page}");
            paged_p1_ids.push(
                page_sessions[0]["id"]
                    .as_str()
                    .expect("paged session id")
                    .to_string(),
            );
            cursor_opt = page["nextCursor"].as_str().map(ToOwned::to_owned);
            if cursor_opt.is_none() {
                assert!(page["nextCursor"].is_null(), "{page}");
                break;
            }
        }
        assert_eq!(paged_p1_ids.len(), 3);
        assert!(paged_p1_ids.contains(&s_worker_id));
        assert!(paged_p1_ids.contains(&s_pm_id));
        assert!(
            paged_p1_ids
                .iter()
                .any(|id| id == "s-http-p1-fork-archived")
        );
        assert!(
            !paged_p1_ids
                .iter()
                .any(|id| id == "s-http-p1-side-chat-archived")
        );
        assert!(
            !paged_p1_ids
                .iter()
                .any(|id| id == "s-http-p1-coder-archived")
        );
        assert!(
            !paged_p1_ids
                .iter()
                .any(|id| id == "s-http-p1-legacy-archived")
        );
        assert!(
            !paged_p1_ids
                .iter()
                .any(|id| id == "s-http-p1-orch-archived")
        );

        let mut paged_p2_ids = Vec::new();
        let mut p2_cursor_opt: Option<String> = None;
        loop {
            let path = match p2_cursor_opt.as_deref() {
                Some(cursor) => {
                    let encoded: String =
                        url::form_urlencoded::byte_serialize(cursor.as_bytes()).collect();
                    format!("/api/projects/{p2_id}/sessions/archived?limit=1&cursor={encoded}")
                }
                None => format!("/api/projects/{p2_id}/sessions/archived?limit=1"),
            };
            let (st, page) = req_json(port, "GET", &path, None).await;
            assert_eq!(st, StatusCode::OK, "{page}");
            let page_sessions = page["sessions"].as_array().expect("p2 page sessions");
            assert_eq!(page_sessions.len(), 1, "{page}");
            paged_p2_ids.push(
                page_sessions[0]["id"]
                    .as_str()
                    .expect("p2 paged session id")
                    .to_string(),
            );
            p2_cursor_opt = page["nextCursor"].as_str().map(ToOwned::to_owned);
            if p2_cursor_opt.is_none() {
                assert!(page["nextCursor"].is_null(), "{page}");
                break;
            }
        }
        assert_eq!(paged_p2_ids, vec![s_p2_worker_id.clone()]);

        let (st, snap) = req_json(port, "GET", "/api/snapshot", None).await;
        assert_eq!(st, StatusCode::OK, "{snap}");
        assert_eq!(
            snap["archivedSessionCounts"][&p1_id],
            paged_p1_ids.len() as i64
        );
        assert_eq!(
            snap["archivedSessionCounts"][&p2_id],
            paged_p2_ids.len() as i64
        );
        let snap_session_ids: Vec<&str> = snap["sessions"]
            .as_array()
            .expect("snapshot sessions")
            .iter()
            .filter_map(|s| s["id"].as_str())
            .collect();
        assert!(snap_session_ids.contains(&s_active_worker_id.as_str()));
        assert!(!snap_session_ids.contains(&"s-http-p1-coder-archived"));
        assert!(!snap_session_ids.contains(&"s-http-p1-legacy-archived"));
        assert!(!snap_session_ids.contains(&"s-http-p2-coder-archived"));

        let (st, legacy_err) = req_json(
            port,
            "GET",
            "/api/sessions/s-http-p1-coder-archived/snapshot",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{legacy_err}");
        assert_eq!(legacy_err["error"]["code"], "invalid_session_role");

        let http_p1_coder_after = db
            .get_session("s-http-p1-coder-archived")
            .expect("http p1 coder after");
        assert_legacy_session_preserved(
            &http_p1_coder_before,
            &http_p1_coder_after,
            "coder",
            "2099-01-01T00:00:02.000Z",
        );

        let http_p1_legacy_after = db
            .get_session("s-http-p1-legacy-archived")
            .expect("http p1 legacy after");
        assert_legacy_session_preserved(
            &http_p1_legacy_before,
            &http_p1_legacy_after,
            "legacy-custom",
            "2099-01-01T00:00:01.000Z",
        );

        let http_p2_coder_after = db
            .get_session("s-http-p2-coder-archived")
            .expect("http p2 coder after");
        assert_legacy_session_preserved(
            &http_p2_coder_before,
            &http_p2_coder_after,
            "coder",
            "2099-01-01T00:00:04.000Z",
        );

        let (st, not_found) = req_json(
            port,
            "GET",
            "/api/projects/nonexistent-project/sessions/archived",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{not_found}");

        drop(db);
        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn list_folder_tree_flags_is_executable_without_flagging_plain_dirs() {
        let root = std::env::temp_dir().join(format!(
            "af-folder-tree-exec-{}-{}",
            std::process::id(),
            af_desk_db::write::new_uuid()
        ));
        let plain_dir = root.join("subdir");
        let app_dir = root.join("Sample.app");
        let sh_file = root.join("build.sh");
        let bin_file = root.join("runner");
        let txt_file = root.join("notes.txt");
        fs::create_dir_all(&plain_dir).expect("mkdir subdir");
        fs::create_dir_all(&app_dir).expect("mkdir app");
        fs::write(&sh_file, b"echo ok\n").expect("write sh");
        fs::write(&bin_file, b"#!/bin/sh\nexit 0\n").expect("write bin");
        fs::write(&txt_file, b"hello\n").expect("write txt");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&plain_dir, fs::Permissions::from_mode(0o755))
                .expect("chmod plain_dir");
            fs::set_permissions(&app_dir, fs::Permissions::from_mode(0o755))
                .expect("chmod app_dir");
            fs::set_permissions(&sh_file, fs::Permissions::from_mode(0o644)).expect("chmod sh");
            fs::set_permissions(&bin_file, fs::Permissions::from_mode(0o755)).expect("chmod bin");
            fs::set_permissions(&txt_file, fs::Permissions::from_mode(0o644)).expect("chmod txt");
        }

        let listed = super::list_folder_tree(&root).expect("list_folder_tree");
        let find_exec = |target: &str| {
            listed
                .entries
                .iter()
                .find(|entry| entry.path == target)
                .unwrap_or_else(|| panic!("missing entry {target}"))
                .is_executable
        };
        assert!(find_exec("build.sh"));
        assert!(find_exec("Sample.app"));
        assert!(!find_exec("subdir"));
        assert!(!find_exec("notes.txt"));
        if cfg!(unix) {
            assert!(find_exec("runner"));
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn http_project_worktree_conflicts_enforces_overlap_and_mobile_scope() {
        let root = temp_root("http-wt-conflicts");
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        let p1_dir = root.join("repo-p1");
        let p2_dir = root.join("repo-p2");
        let wt_a = root.join("wt-a");
        let wt_b = root.join("wt-b");
        let wt_c = root.join("wt-c");
        let wt_arch = root.join("wt-arch");
        for dir in [
            &lock_home,
            &data_dir,
            &discovery_home,
            &discovery_bin,
            &p1_dir,
            &p2_dir,
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let git = |dir: &Path, args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        for repo in [&p1_dir, &p2_dir] {
            fs::create_dir_all(repo.join("src")).expect("mkdir src");
            fs::write(repo.join("src/shared.rs"), "pub fn shared() {}\n").expect("write shared");
            fs::write(repo.join("src/other.rs"), "pub fn other() {}\n").expect("write other");
            git(repo, &["init", "-q", "-b", "main"]);
            git(repo, &["config", "user.name", "Test"]);
            git(repo, &["config", "user.email", "test@example.com"]);
            git(repo, &["add", "."]);
            git(repo, &["commit", "-q", "-m", "init"]);
        }
        for (name, wt) in [("a", &wt_a), ("b", &wt_b), ("c", &wt_c), ("arch", &wt_arch)] {
            git(
                &p1_dir,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &format!("br-{name}"),
                    &wt.display().to_string(),
                    "main",
                ],
            );
        }
        fs::write(
            wt_a.join("src/shared.rs"),
            "pub fn shared() { let _ = 1; }\n",
        )
        .expect("edit a");
        git(&wt_a, &["commit", "-q", "-am", "commit a"]);
        fs::write(
            wt_b.join("src/shared.rs"),
            "pub fn shared() { let _ = 2; }\n",
        )
        .expect("edit b");
        fs::write(wt_c.join("src/other.rs"), "pub fn other() { let _ = 3; }\n").expect("edit c");
        fs::write(
            wt_arch.join("src/shared.rs"),
            "pub fn shared() { let _ = 4; }\n",
        )
        .expect("edit arch");

        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.7.14-d28c5".to_string(),
            instance_id: "d28c5-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn server");
        let port = server.local_addr.port();

        let (st, p1_resp) = req_json(
            port,
            "POST",
            "/api/projects",
            Some(json!({ "name": "Repo One", "path": p1_dir.to_string_lossy() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{p1_resp}");
        let p1_id = p1_resp["project"]["id"]
            .as_str()
            .expect("p1 id")
            .to_string();

        let (st, p2_resp) = req_json(
            port,
            "POST",
            "/api/projects",
            Some(json!({ "name": "Repo Two Secret", "path": p2_dir.to_string_lossy() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{p2_resp}");
        let p2_id = p2_resp["project"]["id"]
            .as_str()
            .expect("p2 id")
            .to_string();

        let db = server.state().db.as_ref().expect("db").clone();
        let insert_wt_session = |project_id: &str,
                                 sid: &str,
                                 provider: &str,
                                 wt: &Path,
                                 archived_at: Option<&str>| {
            seed_session_row(&db, project_id, wt, sid, "agent", archived_at);
            let wt_str = wt.to_string_lossy().into_owned();
            db.with_conn(|conn| {
                    conn.execute(
                        "UPDATE sessions SET provider = ?1, worktree_path = ?2, title = ?3 WHERE id = ?4",
                        params![provider, wt_str, format!("Title {sid}"), sid],
                    )?;
                    Ok(())
                })
                .expect("update session worktree");
        };
        let all_providers = super::SupportedProvider::ALL;
        insert_wt_session(&p1_id, "wt-sess-a", all_providers[0].id(), &wt_a, None);
        insert_wt_session(
            &p1_id,
            "wt-sess-b",
            all_providers[1 % all_providers.len()].id(),
            &wt_b,
            None,
        );
        insert_wt_session(&p1_id, "wt-sess-c", all_providers[0].id(), &wt_c, None);
        insert_wt_session(
            &p1_id,
            "wt-sess-arch",
            all_providers[0].id(),
            &wt_arch,
            Some("2099-01-01T00:00:00.000Z"),
        );
        insert_wt_session(&p2_id, "wt-sess-p2", all_providers[0].id(), &p2_dir, None);

        let mobile_token = "cds_d28c5_p1_ro";
        let mobile_unrestricted_token = "cds_d28c5_unrestricted_std";
        fs::write(
            data_dir.join("remote-access.json"),
            json!({
                "devices": [
                    {
                        "id": "dev-d28c5-ro",
                        "tokenHash": af_desk_db::write::sha256_lower_hex(mobile_token.as_bytes()),
                        "label": "Phone RO",
                        "scope": "mobile:readonly",
                        "boundHost": format!("127.0.0.1:{port}"),
                        "expiresAt": "2099-01-01T00:00:00Z",
                        "projectIds": [p1_id]
                    },
                    {
                        "id": "dev-d28c5-unrestricted",
                        "tokenHash": af_desk_db::write::sha256_lower_hex(mobile_unrestricted_token.as_bytes()),
                        "label": "Phone Unrestricted",
                        "scope": "mobile:standard",
                        "boundHost": format!("127.0.0.1:{port}"),
                        "expiresAt": "2099-01-01T00:00:00Z",
                        "projectIds": []
                    }
                ]
            })
            .to_string(),
        )
        .expect("write remote-access");
        server.state().batch2_state.load_mobile_sessions(&data_dir);

        let (owner_st, owner_body) = req_json(
            port,
            "GET",
            &format!("/api/projects/{p1_id}/worktree-conflicts"),
            None,
        )
        .await;
        assert_eq!(owner_st, StatusCode::OK, "{owner_body}");
        assert_eq!(owner_body["classA"], true);
        assert_eq!(owner_body["activeSessionCount"], 3);
        let conflicts = owner_body["conflicts"].as_array().expect("conflicts");
        assert_eq!(conflicts.len(), 1, "{owner_body}");
        assert_eq!(conflicts[0]["sessionA"]["id"], "wt-sess-a");
        assert_eq!(conflicts[0]["sessionB"]["id"], "wt-sess-b");
        assert_eq!(conflicts[0]["overlappingPaths"], json!(["src/shared.rs"]));
        assert!(conflicts[0]["sessionA"]["worktreePath"].is_string());

        let (ro_st, ro_body) = req_json_with_token(
            port,
            "GET",
            &format!("/api/projects/{p1_id}/worktree-conflicts"),
            mobile_token,
            None,
        )
        .await;
        assert_eq!(ro_st, StatusCode::OK, "{ro_body}");
        assert_eq!(ro_body["conflicts"].as_array().expect("conflicts").len(), 1);
        assert!(
            ro_body["conflicts"][0]["sessionA"]
                .get("worktreePath")
                .is_none()
        );
        assert!(
            ro_body["conflicts"][0]["sessionB"]
                .get("worktreePath")
                .is_none()
        );
        assert!(!ro_body.to_string().contains("wt-sess-p2"));

        let (std_st, std_body) = req_json_with_token(
            port,
            "GET",
            &format!("/api/projects/{p1_id}/worktree-conflicts"),
            mobile_unrestricted_token,
            None,
        )
        .await;
        assert_eq!(std_st, StatusCode::OK, "{std_body}");
        assert!(
            std_body["conflicts"][0]["sessionA"]
                .get("worktreePath")
                .is_none()
        );
        assert!(
            std_body["conflicts"][0]["sessionB"]
                .get("worktreePath")
                .is_none()
        );

        let (foreign_st, foreign_body) = req_json_with_token(
            port,
            "GET",
            &format!("/api/projects/{p2_id}/worktree-conflicts"),
            mobile_token,
            None,
        )
        .await;
        let (missing_st, missing_body) = req_json_with_token(
            port,
            "GET",
            "/api/projects/nonexistent-project/worktree-conflicts",
            mobile_token,
            None,
        )
        .await;
        assert_eq!(foreign_st, StatusCode::NOT_FOUND, "{foreign_body}");
        assert_eq!(missing_st, StatusCode::NOT_FOUND, "{missing_body}");
        assert_eq!(foreign_body["error"]["code"], "project_not_found");
        assert_eq!(missing_body["error"]["code"], "project_not_found");

        drop(db);
        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }
}
