use std::collections::BTreeSet;
use std::path::Path;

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
use crate::factory::ports::{BoardSnapshot, PortError, RepoRef, RunId};
use crate::routes_batch1::run_db;
use crate::routes_batch2::Batch2Context;
use crate::routes_wave0::json_error_opts;

pub(crate) const GC_RUN_KIT_CAPABILITY: &str = "afdesk/11";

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
        "workspace_unverified",
        format!("{what} 확인하지 못해 워크트리를 지우지 않았습니다: {why}"),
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
    if !kit_has_capability(&root, GC_RUN_KIT_CAPABILITY) || !cli_supports(ctx, &root).await {
        return unavailable_response(
            Capability::AfGcRun,
            Reason::MissingDependency,
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if let Err(refusal) = check(ctx, &root, run).await {
        return json_error_opts(
            refusal.status,
            refusal.code,
            &refusal.message,
            ctx.csp_host,
            ctx.skip_csp,
        );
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

async fn cli_supports(ctx: &Batch2Context<'_>, root: &Path) -> bool {
    let isolation = ctx_publish_credential(ctx).is_some();
    let (Some(state), Ok((exe, state_root))) = (
        ctx.server_state.as_deref(),
        resolve_af_launch_for_probe(ctx.data_dir, root, None, isolation).await,
    ) else {
        return false;
    };
    let caps = state
        .af_cli_probe
        .probe_or_cached_with_launch(ctx.data_dir, root, &exe, state_root.as_deref(), isolation)
        .await;
    caps.executable_path == exe && caps.gc_run == FeatureSupport::Supported
}

async fn check(ctx: &Batch2Context<'_>, root: &Path, run: &str) -> Result<(), Refusal> {
    let board = read_board(ctx, root).await?;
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
    let target = run.to_string();
    if run_db(ctx.db, move |db| {
        db.has_open_session_in_run_workspace(&target)
    })
    .await
    .map_err(|err| unknown("이 폴더를 쓰는 세션이 있는지", err))?
    {
        return Err(conflict(
            "worktree_active_session",
            "이 폴더를 쓰는 세션이 있어 지우지 않았습니다. 세션을 보관한 뒤 다시 시도해 주세요.",
        ));
    }
    match open_pull_request(root, &board, run).await {
        Ok(None) => Ok(()),
        Ok(Some(number)) => Err(conflict(
            "pull_request_open",
            format!("열린 PR #{number} 이 있어 워크트리를 지우지 않았습니다."),
        )),
        Err(err) => Err(unknown("열린 PR이 있는지", err)),
    }
}

async fn read_board(ctx: &Batch2Context<'_>, root: &Path) -> Result<BoardSnapshot, Refusal> {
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
    parse_board_snapshot(&out.stdout).map_err(|err| unknown("작업이 끝났는지", err))
}

async fn open_pull_request(
    root: &Path,
    board: &BoardSnapshot,
    run: &str,
) -> Result<Option<u64>, PortError> {
    let remotes = github_remotes(root)?;
    if remotes.is_empty()
        && board
            .pr_for_run(&RunId::new(run))
            .is_some_and(|pr| !pr.merged)
    {
        return Err(PortError::InvalidInput(
            "PR을 확인할 원격 저장소가 없습니다".to_string(),
        ));
    }
    let gh = GhCli::new();
    for repo in &remotes {
        for branch in [format!("af/{run}"), format!("int-{run}")] {
            if let Some(number) = gh.open_pr_from_branch(repo, &branch).await? {
                return Ok(Some(number));
            }
        }
    }
    Ok(None)
}

fn github_remotes(root: &Path) -> Result<Vec<RepoRef>, PortError> {
    let config = std::fs::read_to_string(root.join(".git").join("config"))
        .map_err(|err| PortError::Io(format!(".git/config: {err}")))?;
    let mut urls = BTreeSet::new();
    let mut in_remote = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_remote = line.starts_with("[remote \"");
        } else if in_remote
            && let Some((key, value)) = line.split_once('=')
            && matches!(key.trim().to_ascii_lowercase().as_str(), "url" | "pushurl")
        {
            urls.insert(value.trim());
        }
    }
    urls.into_iter()
        .map(|url| {
            parse_github_remote_url(url).ok_or_else(|| {
                PortError::InvalidInput("원격 저장소가 GitHub가 아닙니다".to_string())
            })
        })
        .collect()
}
