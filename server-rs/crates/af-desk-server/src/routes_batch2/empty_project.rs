use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use af_desk_db::models::ProjectMode;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use serde_json::{Value, json};

use super::projects_settings::parse_optional_clone_path;
use super::{Batch2Context, af_cli, parse_json_body};
use crate::features::af_cli::access;
use crate::routes_batch1::run_db;
use crate::routes_wave0::{json_error_opts, json_response_opts};

const PROJECT_ADD: &str = "/af/project-add";
const DEFAULT_PLACE: &str = "AgentFlow";
const MAX_NAME_BYTES: usize = 255;
const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const MACOS_WITHOUT_DEVELOPER_TOOLS: [&str; 2] = ["xcrun: error:", "xcode-select:"];
const REGISTRATION_FILES: [&str; 2] = ["project.json", "project-pending.json"];
const INIT: [&str; 5] = [
    "-c",
    "core.hooksPath=/dev/null",
    "init",
    "--quiet",
    "--template=",
];
const FIRST_COMMIT: [&str; 9] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "commit.gpgSign=false",
    "commit",
    "--quiet",
    "--allow-empty",
    "--message",
    "Start project",
];
const FIRST_COMMIT_AUTHOR: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "Nara"),
    ("GIT_AUTHOR_EMAIL", "desk@agentflow.invalid"),
    ("GIT_COMMITTER_NAME", "Nara"),
    ("GIT_COMMITTER_EMAIL", "desk@agentflow.invalid"),
];

type Failure = (StatusCode, &'static str, String);

pub struct NewFolder {
    path: PathBuf,
    keep: bool,
}

impl NewFolder {
    pub fn create(path: PathBuf) -> Result<Self, Failure> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| unavailable(&path, &err))?;
        }
        match fs::create_dir(&path) {
            Ok(()) => Ok(Self { path, keep: false }),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => Err((
                StatusCode::CONFLICT,
                "project_folder_exists",
                format!(
                    "같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: {}",
                    path.display()
                ),
            )),
            Err(err) => Err(unavailable(&path, &err)),
        }
    }
}

impl Drop for NewFolder {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn parse_empty_project_mode(body: &Value) -> Result<ProjectMode, Failure> {
    match body.get("projectMode") {
        None => Ok(ProjectMode::Coding),
        Some(Value::String(raw)) if raw == "coding" => Ok(ProjectMode::Coding),
        Some(Value::String(raw)) if raw == "general" => Ok(ProjectMode::General),
        Some(_) => Err((
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "projectMode must be 'coding' or 'general' when creating an empty project.".to_string(),
        )),
    }
}

#[cfg(unix)]
fn dir_identity(meta: &fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn dir_identity(_meta: &fs::Metadata) -> Option<(u64, u64)> {
    None
}

fn remove_created_empty_dir_if_same(path: &Path, expected_id: Option<(u64, u64)>) {
    let Some(expected_id) = expected_id else {
        return;
    };
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return;
    }
    if dir_identity(&meta) != Some(expected_id) {
        return;
    }
    let Ok(mut entries) = fs::read_dir(path) else {
        return;
    };
    if entries.next().is_some() {
        return;
    }
    let _ = fs::remove_dir(path);
}

fn create_exclusive_empty_dir(path: &Path) -> Result<Option<(u64, u64)>, Failure> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| unavailable(path, &err))?;
    }
    match fs::create_dir(path) {
        Ok(()) => {
            let id = fs::symlink_metadata(path)
                .ok()
                .and_then(|meta| dir_identity(&meta));
            Ok(id)
        }
        Err(err) if err.kind() == ErrorKind::AlreadyExists => Err((
            StatusCode::CONFLICT,
            "project_folder_exists",
            format!(
                "같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: {}",
                path.display()
            ),
        )),
        Err(err) => Err(unavailable(path, &err)),
    }
}

pub async fn create(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if let Some(refusal) = access::refuse(&Method::POST, PROJECT_ADD, &ctx.as_af()).await {
        return refusal;
    }
    let body = match parse_json_body(ctx.body, ctx) {
        Ok(body) => body,
        Err(refusal) => return *refusal,
    };
    let mode = match parse_empty_project_mode(&body) {
        Ok(mode) => mode,
        Err((status, code, message)) => {
            return json_error_opts(status, code, &message, ctx.csp_host, ctx.skip_csp);
        }
    };
    if mode == ProjectMode::General {
        return create_general(&body, ctx).await;
    }
    match prepare(&body).await {
        Ok(folder) => register(folder, ctx).await,
        Err((status, code, message)) => {
            json_error_opts(status, code, &message, ctx.csp_host, ctx.skip_csp)
        }
    }
}

async fn create_general(body: &Value, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let target = match target_dir(body) {
        Ok(path) => path,
        Err((status, code, message)) => {
            return json_error_opts(status, code, &message, ctx.csp_host, ctx.skip_csp);
        }
    };
    let name = project_name(body).unwrap_or("project").to_string();
    let created_id = match create_exclusive_empty_dir(&target) {
        Ok(id) => id,
        Err((status, code, message)) => {
            return json_error_opts(status, code, &message, ctx.csp_host, ctx.skip_csp);
        }
    };
    let path_str = target.display().to_string();
    let create_input = json!({
        "name": name,
        "path": path_str,
        "kind": "local",
        "projectMode": "general",
    });
    let target_for_check = target.clone();
    let db_res = run_db(ctx.db, move |db| {
        let registry = crate::features::read_api::registry::Registry::aliases(db)?;
        let (mut project, created) = db.create_project(&create_input)?;
        if !created {
            let matches_same_path =
                fs::canonicalize(&project.path).ok() == fs::canonicalize(&target_for_check).ok();
            return Ok((project, false, matches_same_path));
        }
        registry.public_id(&mut project.id);
        Ok((project, true, true))
    })
    .await;
    match db_res {
        Ok((project, true, _)) => {
            if let Some(ref srv) = ctx.server_state {
                crate::event_hub::sync_db_events_and_notify(ctx.db, &srv.batch4_state).await;
            }
            json_response_opts(
                StatusCode::CREATED,
                &json!({
                    "project": {
                        "id": project.id,
                        "path": project.path,
                        "isGitRepo": false,
                        "projectMode": "general",
                        "codeScopeGlobs": Value::Null,
                    },
                    "created": true,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Ok((_, false, matches_same_path)) => {
            if !matches_same_path {
                remove_created_empty_dir_if_same(&target, created_id);
            }
            json_error_opts(
                StatusCode::CONFLICT,
                "project_folder_exists",
                &format!(
                    "같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: {}",
                    target.display()
                ),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(_) => {
            let target_check = target.clone();
            let confirmed_unregistered = run_db(ctx.db, move |db| {
                let projects = db.list_projects(true)?;
                Ok(is_confirmed_unregistered_dir(&target_check, &projects))
            })
            .await
            .unwrap_or(false);
            if confirmed_unregistered {
                remove_created_empty_dir_if_same(&target, created_id);
            }
            let message = if target.exists() {
                format!(
                    "일반 프로젝트를 저장하지 못했어요. 폴더는 그대로 보존했어요({}): 목록에서 경로와 ID를 다시 확인해 주세요.",
                    target.display()
                )
            } else {
                "일반 프로젝트를 저장하지 못했어요.".to_string()
            };
            json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "project_create_failed",
                &message,
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
    }
}

fn is_confirmed_unregistered_dir(target: &Path, projects: &[af_desk_db::ProjectRecord]) -> bool {
    let Ok(target_canon) = fs::canonicalize(target) else {
        return false;
    };
    let target_str = target.to_string_lossy();
    for project in projects {
        if project.path == target_str {
            return false;
        }
        let Ok(proj_canon) = fs::canonicalize(&project.path) else {
            return false;
        };
        if proj_canon == target_canon {
            return false;
        }
    }
    true
}

pub async fn prepare(body: &Value) -> Result<NewFolder, Failure> {
    let folder = NewFolder::create(target_dir(body)?)?;
    run_git(&folder.path, &INIT, &[]).await?;
    run_git(&folder.path, &FIRST_COMMIT, &FIRST_COMMIT_AUTHOR).await?;
    Ok(folder)
}

fn target_dir(body: &Value) -> Result<PathBuf, Failure> {
    let name = project_name(body).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "invalid_project_name",
            "프로젝트 이름을 다시 정해 주세요. 비워 두거나, 점(.)으로 시작하거나, /, \\, .., 줄바꿈을 넣을 수 없고 255바이트까지 쓸 수 있어요.".to_string(),
        )
    })?;
    let parent = parse_optional_clone_path(body, "parentDir")
        .ok()
        .filter(|parent| parent.is_none_or(|dir| Path::new(dir).is_absolute()))
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "프로젝트를 둘 폴더는 절대 경로로 적어 주세요.".to_string(),
            )
        })?;
    let parent = match parent {
        Some(dir) => PathBuf::from(dir),
        None => default_place(std::env::var_os("HOME"))?,
    };
    Ok(parent.join(name))
}

fn default_place(home: Option<OsString>) -> Result<PathBuf, Failure> {
    let place = home
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "project_folder_unavailable",
                "이 컴퓨터의 홈 폴더를 찾지 못했어요. 이미 있는 폴더를 등록하거나 Git에서 복제해 주세요."
                    .to_string(),
            )
        })?
        .join(DEFAULT_PLACE);
    match fs::symlink_metadata(&place) {
        Ok(found) if !found.is_dir() => Err((
            StatusCode::BAD_REQUEST,
            "project_folder_unavailable",
            format!(
                "{}가 폴더가 아니라 파일이나 링크예요. 이름을 바꾸거나 이미 있는 폴더를 등록해 주세요.",
                place.display()
            ),
        )),
        Ok(_) => Ok(place),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(place),
        Err(err) => Err(unavailable(&place, &err)),
    }
}

fn project_name(body: &Value) -> Option<&str> {
    let raw = body.get("name")?.as_str()?;
    let name = raw.trim();
    let unusable = name.is_empty()
        || name.len() > MAX_NAME_BYTES
        || name.starts_with('.')
        || name.contains("..")
        || raw.contains(['/', '\\'])
        || raw.chars().any(char::is_control);
    (!unusable).then_some(name)
}

fn unavailable(path: &Path, err: &std::io::Error) -> Failure {
    (
        StatusCode::BAD_REQUEST,
        "project_folder_unavailable",
        format!(
            "이 자리에 폴더를 만들 수 없어요: {} ({err})",
            path.display()
        ),
    )
}

fn git_not_found() -> Failure {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "git_not_found",
        "이 컴퓨터에 Git이 없어 프로젝트를 만들 수 없어요. Git을 설치한 뒤 다시 시도해 주세요."
            .to_string(),
    )
}

async fn run_git(folder: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<(), Failure> {
    let mut cmd = crate::git_env::git_tokio_command();
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    let output = cmd
        .current_dir(folder)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove(crate::config::TOKEN_ENV_VAR)
        .envs(env.iter().copied())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let reason = match tokio::time::timeout(GIT_TIMEOUT, output).await {
        Ok(Ok(out)) if out.status.success() => return Ok(()),
        Ok(Ok(out)) => String::from_utf8_lossy(&out.stderr).trim().to_string(),
        Ok(Err(err)) if err.kind() == ErrorKind::NotFound => return Err(git_not_found()),
        Ok(Err(err)) => err.to_string(),
        Err(_) => format!("{}초 안에 끝나지 않았어요", GIT_TIMEOUT.as_secs()),
    };
    if MACOS_WITHOUT_DEVELOPER_TOOLS
        .iter()
        .any(|sign| reason.starts_with(sign))
    {
        return Err(git_not_found());
    }
    Err((
        StatusCode::BAD_GATEWAY,
        "git_init_failed",
        format!("Git으로 새 프로젝트를 준비하지 못했어요: {reason}"),
    ))
}

async fn register(mut folder: NewFolder, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let body = json!({ "path": folder.path.display().to_string() }).to_string();
    let add = Batch2Context {
        body: body.as_bytes(),
        server_state: ctx.server_state.clone(),
        ..*ctx
    };
    folder.keep = true;
    let response = af_cli::handle(&Method::POST, PROJECT_ADD, &add.as_af())
        .await
        .unwrap_or_else(|| {
            json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "프로젝트를 등록하지 못했어요.",
                ctx.csp_host,
                ctx.skip_csp,
            )
        });
    let (parts, reply) = response.into_parts();
    let Ok(collected) = reply.collect().await;
    let reply = collected.to_bytes();
    folder.keep = may_be_registered(&reply, &folder.path);
    Response::from_parts(parts, Full::new(reply))
}

fn may_be_registered(reply: &[u8], folder: &Path) -> bool {
    let added = serde_json::from_slice::<Value>(reply).is_ok_and(|reply| reply["code"] == 0);
    let records = folder.join(".git/agent-flow");
    added
        || REGISTRATION_FILES
            .iter()
            .any(|file| records.join(file).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_usable_home_the_place_must_be_chosen() {
        for home in [None, Some(""), Some("relative/home")] {
            let refused = default_place(home.map(OsString::from)).expect_err("no home");
            assert_eq!(
                (refused.0, refused.1),
                (StatusCode::BAD_REQUEST, "project_folder_unavailable"),
                "{home:?}"
            );
            assert_eq!(
                refused.2,
                "이 컴퓨터의 홈 폴더를 찾지 못했어요. 이미 있는 폴더를 등록하거나 Git에서 복제해 주세요.",
                "{home:?}"
            );
        }
        let home = std::env::temp_dir().join("af-home-that-does-not-exist");
        assert_eq!(
            default_place(Some(home.clone().into_os_string())).expect("place"),
            home.join(DEFAULT_PLACE)
        );
        assert!(!home.exists());
    }

    #[test]
    fn project_mode_empty_project_validation_and_safe_cleanup() {
        for bad in [
            json!({ "name": "doc", "projectMode": "mixed" }),
            json!({ "name": "doc", "projectMode": Value::Null }),
            json!({ "name": "doc", "projectMode": "unknown" }),
            json!({ "name": "doc", "projectMode": 42 }),
        ] {
            let err = parse_empty_project_mode(&bad).expect_err("must reject invalid mode");
            assert_eq!((err.0, err.1), (StatusCode::BAD_REQUEST, "invalid_request"));
        }
        assert_eq!(
            parse_empty_project_mode(&json!({ "name": "c" })).unwrap(),
            ProjectMode::Coding
        );
        assert_eq!(
            parse_empty_project_mode(&json!({ "name": "c", "projectMode": "coding" })).unwrap(),
            ProjectMode::Coding
        );
        assert_eq!(
            parse_empty_project_mode(&json!({ "name": "g", "projectMode": "general" })).unwrap(),
            ProjectMode::General
        );

        let root = std::env::temp_dir().join(format!(
            "af-empty-cleanup-{}",
            af_desk_db::write::new_uuid()
        ));
        let empty = root.join("empty");
        let id = create_exclusive_empty_dir(&empty).unwrap();
        assert!(empty.is_dir());
        remove_created_empty_dir_if_same(&empty, id);
        assert!(!empty.exists());

        let non_empty = root.join("non-empty");
        let id2 = create_exclusive_empty_dir(&non_empty).unwrap();
        fs::write(non_empty.join("keep.txt"), "keep").unwrap();
        remove_created_empty_dir_if_same(&non_empty, id2);
        assert!(non_empty.join("keep.txt").exists());

        let unknown_id_dir = root.join("unknown-id");
        let _ = create_exclusive_empty_dir(&unknown_id_dir).unwrap();
        remove_created_empty_dir_if_same(&unknown_id_dir, None);
        assert!(unknown_id_dir.is_dir());

        let db =
            af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .unwrap();
        let other_dir = root.join("other-project");
        fs::create_dir_all(&other_dir).unwrap();
        let (other_proj, _) = db
            .create_project(&json!({
                "id": "proj-other",
                "name": "Other",
                "path": other_dir,
                "projectMode": "general"
            }))
            .unwrap();
        assert!(is_confirmed_unregistered_dir(
            &unknown_id_dir,
            std::slice::from_ref(&other_proj)
        ));
        assert!(!is_confirmed_unregistered_dir(
            &root.join("missing-target"),
            std::slice::from_ref(&other_proj)
        ));
        assert!(!is_confirmed_unregistered_dir(
            &other_dir,
            std::slice::from_ref(&other_proj)
        ));
        let mut unreadable_proj = other_proj.clone();
        unreadable_proj.path = root.join("gone-project").display().to_string();
        assert!(!is_confirmed_unregistered_dir(
            &unknown_id_dir,
            &[unreadable_proj]
        ));

        let _ = fs::remove_dir_all(&root);
    }
}
