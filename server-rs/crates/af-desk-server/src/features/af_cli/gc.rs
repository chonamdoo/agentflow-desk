use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::Value;

use super::cli::{
    AfCallKind, AfInvokeError, AfInvokeOptions, AfInvokeResult, af_result_response,
    ctx_publish_credential, invoke_af_with_options, is_uuidv7, non_empty_body_str,
    resolve_af_launch_for_probe,
};
use super::review::{kit_has_capability, resolve_start_project};
use crate::capability::{Capability, FeatureSupport, Reason, unavailable_response};
use crate::factory::af_port::parse_board_snapshot;
use crate::factory::github_gh::GhCli;
use crate::factory::loop_task::parse_github_remote_url;
use crate::factory::ports::{
    BoardRunDesired, BoardSnapshot, GithubPort, PortError, PrState, RepoRef, RunId,
};
use crate::routes_batch1::run_db;
use crate::routes_batch2::Batch2Context;
use crate::routes_wave0::json_error_opts;
use crate::worktree_retirement::{git_stdout, has_history_only_commits};

pub(crate) const GC_RUN_KIT_CAPABILITY: &str = "afdesk/11";
const GC_RUN_MARKER: &str = "gc-run.json";
const MAX_MARKER_BYTES: u64 = 64 * 1024;
const MAX_GIT_META_BYTES: u64 = 4096;

struct Refusal {
    status: StatusCode,
    code: &'static str,
    message: String,
}

fn conflict(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal {
        status: StatusCode::CONFLICT,
        code,
        message: message.into(),
    }
}

fn unknown(what: &str, why: impl std::fmt::Display) -> Refusal {
    conflict(
        "cleanup_unverified",
        format!("{what} 확인하지 못해 워크트리를 지우지 않았습니다: {why}"),
    )
}

fn refuse(refusal: Refusal, csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
    json_error_opts(
        refusal.status,
        refusal.code,
        &refusal.message,
        csp_host,
        skip_csp,
    )
}

pub(super) async fn handle(ctx: &Batch2Context<'_>, body: &Value) -> Response<Full<Bytes>> {
    let invalid = |message: &str| {
        json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            message,
            ctx.csp_host,
            ctx.skip_csp,
        )
    };
    let Some(project) = non_empty_body_str(body, &["project"]) else {
        return invalid("Project is required.");
    };
    let Some(run) = non_empty_body_str(body, &["run"]).filter(|run| is_uuidv7(run)) else {
        return invalid("Run must be a full run id.");
    };
    let root = match resolve_start_project(project, ctx).await {
        Ok((_, root)) => root,
        Err(resp) => return resp,
    };
    let git_dir = match common_git_dir(&root) {
        Ok(git_dir) => git_dir,
        Err(err) => {
            return refuse(
                unknown("저장소의 git 폴더를", err),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let supported = if kit_has_capability(&git_dir, GC_RUN_KIT_CAPABILITY) {
        core_support(ctx, &root).await
    } else {
        FeatureSupport::Unsupported
    };
    if supported != FeatureSupport::Supported {
        return unavailable_response(
            Capability::AfGcRun,
            Reason::MissingDependency,
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if let Err(refusal) = check(ctx, &root, &git_dir, run).await {
        return refuse(refusal, ctx.csp_host, ctx.skip_csp);
    }
    let argv = ["gc", "--run", run].map(str::to_string);
    let out = invoke(ctx, &root, &argv, AfCallKind::Write).await;
    if out
        .as_ref()
        .is_ok_and(|out| !out.timed_out && out.code == Some(0))
        && let Some(projector) = ctx
            .server_state
            .as_deref()
            .and_then(|state| state.af_projector.as_ref())
    {
        projector.notify_refresh();
    }
    af_result_response(out, ctx)
}

async fn invoke(
    ctx: &Batch2Context<'_>,
    root: &Path,
    argv: &[String],
    kind: AfCallKind,
) -> Result<AfInvokeResult, AfInvokeError> {
    invoke_af_with_options(AfInvokeOptions {
        home_dir: ctx.data_dir,
        cwd: root,
        argv,
        kind,
        human: kind == AfCallKind::Write,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: ctx_publish_credential(ctx),
    })
    .await
}

async fn core_support(ctx: &Batch2Context<'_>, root: &Path) -> FeatureSupport {
    let isolation = ctx_publish_credential(ctx).is_some();
    let (Some(state), Ok((exe, state_root))) = (
        ctx.server_state.as_deref(),
        resolve_af_launch_for_probe(ctx.data_dir, root, None, isolation).await,
    ) else {
        return FeatureSupport::ProbeFailed;
    };
    let caps = state
        .af_cli_probe
        .probe_or_cached_with_launch(ctx.data_dir, root, &exe, state_root.as_deref(), isolation)
        .await;
    if caps.executable_path == exe {
        caps.gc_run
    } else {
        FeatureSupport::ProbeFailed
    }
}

fn common_git_dir(root: &Path) -> std::io::Result<PathBuf> {
    let entry = root.join(".git");
    if std::fs::metadata(&entry)?.is_dir() {
        return Ok(entry);
    }
    let link = std::fs::read_to_string(&entry)?;
    let target = link.trim().strip_prefix("gitdir:").ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            ".git 파일을 읽을 수 없습니다",
        )
    })?;
    let admin = root.join(target.trim());
    match std::fs::read_to_string(admin.join("commondir")) {
        Ok(common) => Ok(admin.join(common.trim())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(admin),
        Err(err) => Err(err),
    }
}

async fn check(
    ctx: &Batch2Context<'_>,
    root: &Path,
    git_dir: &Path,
    run: &str,
) -> Result<(), Refusal> {
    let (board, folders) = read_board(ctx, root).await?;
    let Some(entry) = board.find_run(Some(&RunId::new(run)), None, None) else {
        return Err(Refusal {
            status: StatusCode::NOT_FOUND,
            code: "run_not_found",
            message: format!("이 프로젝트에 run {run} 이 없어 지우지 않았습니다."),
        });
    };
    if !entry.is_live_free() {
        return Err(conflict(
            "run_not_ended",
            "작업이 아직 끝나지 않아 워크트리를 지우지 않았습니다.",
        ));
    }
    let Some(folder) = folders.get(run).cloned() else {
        return Err(unknown(
            "지울 폴더의 경로를",
            "af status --board에 이 run의 worktree가 없습니다",
        ));
    };
    let sharers: Vec<(String, BoardRunDesired)> = board
        .runs
        .iter()
        .filter(|other| {
            other.run.as_str() != run
                && folders
                    .get(other.run.as_str())
                    .is_some_and(|path| uses_folder(path, run, &folder))
        })
        .map(|other| (other.run.as_str().to_string(), other.desired))
        .collect();
    if sharers.iter().any(|(_, desired)| !desired.is_live_free()) {
        return Err(conflict(
            "worktree_active_session",
            "끝나지 않았거나 상태를 확인하지 못한 작업이 이 폴더를 써서 워크트리를 지우지 않았습니다.",
        ));
    }
    let users: BTreeSet<String> = sharers
        .into_iter()
        .map(|(other, _)| other)
        .chain([run.to_string()])
        .collect();
    let branch = inspect_folder(git_dir, run, &folder).await?;
    match blocking_pull_request(root, &board, &users, branch.as_deref()).await {
        Ok(None) => {}
        Ok(Some(Block::Open(number))) => {
            return Err(conflict(
                "pull_request_open",
                format!("열린 PR #{number} 이 있어 워크트리를 지우지 않았습니다."),
            ));
        }
        Ok(Some(Block::ClosedUnsaved(number))) => {
            return Err(conflict(
                "cleanup_unverified",
                format!(
                    "병합 없이 닫힌 PR #{number} 의 커밋을 원격 브랜치에서 확인하지 못해 워크트리를 지우지 않았습니다."
                ),
            ));
        }
        Err(err) => return Err(unknown("열린 PR이 있는지", err)),
    }
    refuse_if_in_use(ctx, run, folder).await
}

async fn refuse_if_in_use(
    ctx: &Batch2Context<'_>,
    run: &str,
    folder: String,
) -> Result<(), Refusal> {
    let target = run.to_string();
    let workspace = folder.clone();
    if run_db(ctx.db, move |db| {
        db.has_open_session_in_run_workspace(&target, &workspace)
    })
    .await
    .map_err(|err| unknown("이 폴더를 쓰는 세션이 있는지", err))?
    {
        return Err(conflict(
            "worktree_active_session",
            "이 폴더를 쓰는 세션이 있어 지우지 않았습니다. 세션을 보관한 뒤 다시 시도해 주세요.",
        ));
    }
    let live_terminal = ctx.server_state.as_deref().map(|state| {
        state
            .batch4_state
            .pty_sessions
            .has_live_terminal_under(Path::new(&folder))
    });
    match live_terminal {
        Some(false) => Ok(()),
        Some(true) => Err(conflict(
            "worktree_open_terminal",
            "이 폴더에 열린 터미널이 있어 지우지 않았습니다. 터미널을 닫은 뒤 다시 시도해 주세요.",
        )),
        None => Err(unknown(
            "이 폴더에 열린 터미널이 있는지",
            "서버 상태가 없습니다",
        )),
    }
}

async fn git_text(dir: &Path, args: &[&str]) -> Option<String> {
    let raw = git_stdout(dir, args).await.ok().flatten()?;
    String::from_utf8(raw).ok()
}

async fn inspect_folder(
    git_dir: &Path,
    run: &str,
    folder: &str,
) -> Result<Option<String>, Refusal> {
    let path = Path::new(folder);
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(unknown("지울 폴더를", err)),
    };
    let unreadable = || {
        unknown(
            "체크아웃한 브랜치를",
            "git이 이 폴더를 작업 폴더로 읽지 못했습니다",
        )
    };
    if let Some(admin) = interrupted_admin_dir(git_dir, run, folder, path, &meta) {
        return inspect_interrupted_admin(git_dir, path, &admin).await;
    }
    let top = git_text(path, &["rev-parse", "--show-toplevel"])
        .await
        .ok_or_else(unreadable)?;
    if std::fs::canonicalize(top.trim_end_matches('\n')).ok() != std::fs::canonicalize(path).ok() {
        return Err(unreadable());
    }
    let history_only = has_history_only_commits(path)
        .await
        .ok_or_else(|| unknown("이 폴더의 HEAD 기록을", "git이 기록을 읽지 못했습니다"))?;
    if history_only {
        return Err(conflict(
            "cleanup_unverified",
            "이 폴더의 HEAD 기록에만 남은 커밋이 있어 워크트리를 지우지 않았습니다.",
        ));
    }
    let branch = git_text(path, &["branch", "--show-current"])
        .await
        .ok_or_else(unreadable)?;
    Ok(Some(branch.trim().to_string()).filter(|branch| !branch.is_empty()))
}

fn interrupted_admin_dir(
    git_dir: &Path,
    run: &str,
    folder: &str,
    path: &Path,
    meta: &std::fs::Metadata,
) -> Option<PathBuf> {
    if !meta.is_dir() {
        return None;
    }
    if !matches!(
        std::fs::symlink_metadata(path.join(".git")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound
    ) {
        return None;
    }
    let entry = read_matching_gc_marker(git_dir, run, folder)?;
    Some(git_dir.join("worktrees").join(entry))
}

fn read_matching_gc_marker(git_dir: &Path, run: &str, folder: &str) -> Option<String> {
    let mut dir = git_dir.to_path_buf();
    for part in ["agent-flow", "runs", run] {
        dir.push(part);
        if !matches!(std::fs::symlink_metadata(&dir), Ok(meta) if meta.is_dir()) {
            return None;
        }
    }
    let bytes = read_regular_nofollow(&dir.join(GC_RUN_MARKER), MAX_MARKER_BYTES)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let obj = value.as_object()?;
    if obj.len() != 4 {
        return None;
    }
    if obj.get("run")?.as_str()? != run || obj.get("path")?.as_str()? != folder {
        return None;
    }
    let head = obj.get("head")?.as_str()?;
    if !is_commit_sha(head) {
        return None;
    }
    let identity = obj.get("identity")?.as_object()?;
    if !identity
        .keys()
        .all(|key| matches!(key.as_str(), "entry" | "dev" | "ino" | "btime_ns"))
    {
        return None;
    }
    let expected_entry = format!("int-{run}");
    if identity.get("entry")?.as_str()? != expected_entry {
        return None;
    }
    identity.get("dev")?.as_u64()?;
    identity.get("ino")?.as_u64()?;
    if identity
        .get("btime_ns")
        .is_some_and(|value| !value.is_null() && value.as_u64().is_none())
    {
        return None;
    }
    Some(expected_entry)
}

fn is_commit_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn read_regular_nofollow(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    use std::io::Read;

    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    #[cfg(not(unix))]
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let file = options.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max_bytes).then_some(bytes)
}

async fn inspect_interrupted_admin(
    git_dir: &Path,
    path: &Path,
    admin: &Path,
) -> Result<Option<String>, Refusal> {
    let unreadable = || {
        unknown(
            "체크아웃한 브랜치를",
            "끊긴 워크트리의 git 관리 항목을 읽지 못했습니다",
        )
    };
    if !matches!(
        std::fs::symlink_metadata(git_dir.join("worktrees")),
        Ok(meta) if meta.is_dir()
    ) || !matches!(std::fs::symlink_metadata(admin), Ok(meta) if meta.is_dir())
    {
        return Err(unreadable());
    }
    if !admin_matches_folder(git_dir, path, admin) {
        return Err(unreadable());
    }
    let branch = read_admin_branch(admin).ok_or_else(unreadable)?;
    if !admin_reflog_safe(admin) {
        return Err(unknown(
            "이 폴더의 HEAD 기록을",
            "git 관리 항목의 기록 파일을 읽지 못했습니다",
        ));
    }
    let history_only = has_history_only_commits(admin)
        .await
        .ok_or_else(|| unknown("이 폴더의 HEAD 기록을", "git이 기록을 읽지 못했습니다"))?;
    if history_only {
        return Err(conflict(
            "cleanup_unverified",
            "이 폴더의 HEAD 기록에만 남은 커밋이 있어 워크트리를 지우지 않았습니다.",
        ));
    }
    Ok(branch)
}

fn admin_matches_folder(git_dir: &Path, path: &Path, admin: &Path) -> bool {
    let Some(gitdir_bytes) = read_regular_nofollow(&admin.join("gitdir"), MAX_GIT_META_BYTES)
    else {
        return false;
    };
    let listed_bytes = gitdir_bytes.trim_ascii_end();
    #[cfg(unix)]
    let listed_path = {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(listed_bytes))
    };
    #[cfg(not(unix))]
    let Some(listed_path) = std::str::from_utf8(listed_bytes).ok().map(PathBuf::from) else {
        return false;
    };
    let canonical_pointer = std::fs::canonicalize(path).ok().map(|dir| dir.join(".git"));
    if listed_path != path.join(".git") && Some(&listed_path) != canonical_pointer.as_ref() {
        return false;
    }
    let Some(common_bytes) = read_regular_nofollow(&admin.join("commondir"), MAX_GIT_META_BYTES)
    else {
        return false;
    };
    let Ok(common_text) = std::str::from_utf8(&common_bytes) else {
        return false;
    };
    let common_rel = common_text.trim();
    if common_rel.is_empty() {
        return false;
    }
    matches!(
        (
            std::fs::canonicalize(admin.join(common_rel)),
            std::fs::canonicalize(git_dir),
        ),
        (Ok(listed_common), Ok(expected_common)) if listed_common == expected_common
    )
}

fn read_admin_branch(admin: &Path) -> Option<Option<String>> {
    let bytes = read_regular_nofollow(&admin.join("HEAD"), MAX_GIT_META_BYTES)?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let content = text.trim_end_matches(['\r', '\n']);
    if let Some(target) = content.strip_prefix("ref: ") {
        let branch = target.strip_prefix("refs/heads/")?;
        if branch.is_empty() || branch.bytes().any(|byte| byte.is_ascii_control()) {
            return None;
        }
        return Some(Some(branch.to_string()));
    }
    is_commit_sha(content).then_some(None)
}

fn admin_reflog_safe(admin: &Path) -> bool {
    let logs = admin.join("logs");
    match std::fs::symlink_metadata(&logs) {
        Ok(meta) if meta.is_dir() => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return true,
        _ => return false,
    }
    match std::fs::symlink_metadata(logs.join("HEAD")) {
        Ok(meta) => meta.is_file(),
        Err(err) => err.kind() == std::io::ErrorKind::NotFound,
    }
}

async fn read_board(
    ctx: &Batch2Context<'_>,
    root: &Path,
) -> Result<(BoardSnapshot, BTreeMap<String, String>), Refusal> {
    let argv = ["status", "--board"].map(str::to_string);
    let out = invoke(ctx, root, &argv, AfCallKind::Read)
        .await
        .map_err(|err| unknown("작업이 끝났는지", err.message))?;
    if out.timed_out || out.code != Some(0) {
        return Err(unknown(
            "작업이 끝났는지",
            format!("af status --board (code {:?})", out.code),
        ));
    }
    let board = parse_board_snapshot(&out.stdout).map_err(|err| unknown("작업이 끝났는지", err))?;
    Ok((board, run_folders(&out.stdout)))
}

fn run_folders(stdout: &str) -> BTreeMap<String, String> {
    let board: Value = serde_json::from_str(stdout.trim()).unwrap_or_default();
    board["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let run = row["run"].as_str()?;
            let folder = row["worktree"].as_str().filter(|path| !path.is_empty())?;
            Some((run.to_string(), folder.to_string()))
        })
        .collect()
}

fn uses_folder(other: &str, run: &str, folder: &str) -> bool {
    let name = format!("int-{run}");
    let resolved = |path: &str| std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let other = resolved(other);
    other
        .components()
        .any(|part| part.as_os_str() == name.as_str())
        || other.starts_with(resolved(folder))
}

enum Block {
    Open(u64),
    ClosedUnsaved(u64),
}

async fn blocking_pull_request(
    root: &Path,
    board: &BoardSnapshot,
    users: &BTreeSet<String>,
    checked_out: Option<&str>,
) -> Result<Option<Block>, PortError> {
    let remotes = github_remotes(root).await?;
    let gh = GhCli::new();
    for pr in board
        .prs
        .iter()
        .filter(|pr| users.contains(pr.run.as_str()))
    {
        let repo = pr
            .url
            .rsplit_once("/pull/")
            .and_then(|(repo, _)| parse_github_remote_url(repo))
            .ok_or_else(|| PortError::InvalidInput("PR 주소를 읽지 못했습니다".to_string()))?;
        let status = gh.pr_status(&repo, pr.number).await?;
        match status.state {
            PrState::Open => return Ok(Some(Block::Open(pr.number))),
            PrState::Closed if !gh.commit_is_branch_head(&repo, &status.head_sha).await? => {
                return Ok(Some(Block::ClosedUnsaved(pr.number)));
            }
            PrState::Closed | PrState::Merged => {}
        }
    }
    let branches: BTreeSet<String> = users
        .iter()
        .flat_map(|user| [format!("af/{user}"), format!("int-{user}")])
        .chain(checked_out.map(str::to_string))
        .collect();
    for repo in &remotes {
        for branch in &branches {
            if let Some(number) = gh.open_pr_from_branch(repo, branch).await? {
                return Ok(Some(Block::Open(number)));
            }
        }
    }
    Ok(None)
}

async fn github_remotes(root: &Path) -> Result<Vec<RepoRef>, PortError> {
    let unreadable = || PortError::Io("git이 원격 저장소 설정을 읽지 못했습니다".to_string());
    let config = git_text(root, &["config", "--null", "--list"])
        .await
        .ok_or_else(unreadable)?;
    let names: BTreeSet<&str> = config
        .split('\0')
        .filter_map(|entry| {
            let key = entry.split('\n').next()?.strip_prefix("remote.")?;
            key.strip_suffix(".url")
                .or_else(|| key.strip_suffix(".pushurl"))
        })
        .collect();
    let mut urls = BTreeSet::new();
    for name in names {
        for args in [
            &["remote", "get-url", "--all", "--", name][..],
            &["remote", "get-url", "--push", "--all", "--", name][..],
        ] {
            let listed = git_text(root, args).await.ok_or_else(unreadable)?;
            urls.extend(listed.lines().map(str::to_string));
        }
    }
    urls.iter()
        .map(|url| {
            parse_github_remote_url(url.trim()).ok_or_else(|| {
                PortError::InvalidInput("원격 저장소가 GitHub가 아닙니다".to_string())
            })
        })
        .collect()
}
