use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::af_attach_worker_sessions::{
    AttachWorkerSession, AttachWorkerStart, AttachWorkerState, AttachWorkerSupervisor,
};
use af_desk_db::write::new_uuid;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::features::af_cli::attach_plan::{
    AttachOwnership, AttachTarget, BoardSnapshot, parse_run_board,
};
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, AfInvokeResult, invoke_af_with_options, is_uuidv7,
};
use crate::http_primitives::run_db;
use crate::providers::SupportedProvider;
use crate::providers::claude_auth::shell_single_quote;
use crate::publish_credential::PublishCredentialHandle;
use crate::session_cli_process::{attach_supervisor_is_gone, capture_attach_supervisor};

const TAKE_OVER_DIR: &str = "take-over";
const MAX_TAKE_OVER_TRIES: u32 = 2;

pub(super) type OwnerKey = (String, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Handover {
    Plain,
    Deliver { attempt_n: u64, prompt: String },
    Defer(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CommandOutcome {
    Applied { attempt_n: u64 },
    Superseded,
    Refused,
    Unsettled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunBinding {
    Bound,
    Unbound,
}

#[derive(Debug, Serialize, Deserialize)]
struct CommandFile {
    schema: u32,
    command_id: String,
    expected: Value,
    action: Value,
}

pub(super) struct TakeOverCall<'a> {
    pub home_dir: &'a Path,
    pub attach_dir: &'a Path,
    pub publish_credential: Option<&'a PublishCredentialHandle>,
}

pub(super) struct WorkerSessionSink {
    db: Arc<DeskDb>,
    run_id: String,
    provider: SupportedProvider,
    supervisor: AttachWorkerSupervisor,
    observed: OnceLock<String>,
}

impl WorkerSessionSink {
    pub(super) async fn capture(
        db: &Arc<DeskDb>,
        run_id: &str,
        provider: SupportedProvider,
        supervisor_pid: u32,
    ) -> Option<Self> {
        let supervisor =
            tokio::task::spawn_blocking(move || capture_attach_supervisor(supervisor_pid))
                .await
                .ok()??;
        Some(Self {
            db: Arc::clone(db),
            run_id: run_id.to_string(),
            provider,
            supervisor,
            observed: OnceLock::new(),
        })
    }

    fn worker(&self) -> Option<AttachWorkerStart> {
        Some(AttachWorkerStart {
            run_id: self.run_id.clone(),
            owner_session_id: self.observed.get()?.clone(),
            provider: self.provider.id().to_string(),
            supervisor: self.supervisor.clone(),
        })
    }

    pub(super) async fn observe(&self, line: &str) {
        if self.observed.get().is_some() {
            return;
        }
        let Some(session) = serde_json::from_str::<Value>(line.trim())
            .ok()
            .and_then(|event| self.provider.headless_worker_session_id(&event))
        else {
            return;
        };
        if self.observed.set(session).is_err() {
            return;
        }
        let Some(worker) = self.worker() else {
            return;
        };
        let recorded = run_db(&self.db, move |db| db.record_attach_worker_running(&worker)).await;
        if let Err(err) = recorded {
            eprintln!("af attach: worker session not recorded: {err}");
        }
    }

    pub(super) async fn mark_ended(&self) {
        let Some(worker) = self.worker() else {
            return;
        };
        let marked = run_db(&self.db, move |db| db.mark_attach_worker_ended(&worker)).await;
        if let Err(err) = marked {
            eprintln!("af attach: worker session end not recorded: {err}");
        }
    }
}

pub(super) fn board_is_complete(raw: &str) -> bool {
    serde_json::from_str::<Value>(raw.trim())
        .ok()
        .and_then(|board| {
            board["projects"].as_array().map(|projects| {
                projects
                    .iter()
                    .all(|project| project.get("error").is_none_or(Value::is_null))
            })
        })
        .unwrap_or(false)
}

pub(super) fn prune_commands(attach_dir: &Path, board: &BoardSnapshot, board_complete: bool) {
    let Ok(entries) = fs::read_dir(attach_dir.join(TAKE_OVER_DIR)) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let Some(run) = path
            .file_name()
            .and_then(|name| name.to_str()?.strip_suffix(".json"))
            .filter(|run| is_uuidv7(run))
        else {
            continue;
        };
        let spent = board
            .projects
            .iter()
            .flat_map(|project| &project.runs)
            .find(|row| row.run == run)
            .map_or(board_complete, |row| {
                row.owner_session_id.is_some() || row.is_done() || row.releases_lease()
            });
        if spent {
            remove_command(&path);
        }
    }
}

fn remove_command(path: &Path) {
    if let Err(err) = fs::remove_file(path)
        && err.kind() != io::ErrorKind::NotFound
    {
        eprintln!("af attach: take-over command not removed: {err}");
    }
}

pub(super) fn idle_owner_keys(board: &BoardSnapshot) -> Vec<OwnerKey> {
    board
        .projects
        .iter()
        .flat_map(|project| &project.runs)
        .filter(|run| run.card_state.as_deref() == Some("IDLE"))
        .filter_map(|run| Some((run.run.clone(), run.owner_session_id.clone()?)))
        .collect()
}

pub(super) async fn finished_workers(
    db: &Arc<DeskDb>,
    owners: Vec<OwnerKey>,
) -> BTreeSet<OwnerKey> {
    if owners.is_empty() {
        return BTreeSet::new();
    }
    run_db(db, move |db| {
        let mut finished = BTreeSet::new();
        for (run, owner) in owners {
            if let Some(row) = db.attach_worker_session(&run, &owner)?
                && settle_worker(db, &row)?
            {
                finished.insert((run, owner));
            }
        }
        Ok(finished)
    })
    .await
    .unwrap_or_default()
}

fn settle_worker(db: &DeskDb, row: &AttachWorkerSession) -> Result<bool, af_desk_db::DbError> {
    match row.state {
        AttachWorkerState::Ended => Ok(true),
        AttachWorkerState::Running if attach_supervisor_is_gone(&row.worker.supervisor) => {
            db.mark_attach_worker_ended(&row.worker)
        }
        AttachWorkerState::Running => Ok(false),
    }
}

impl TakeOverCall<'_> {
    pub(super) async fn hand_over(&self, target: &AttachTarget) -> Handover {
        if !is_uuidv7(&target.run) {
            return Handover::Plain;
        }
        match &target.ownership {
            AttachOwnership::Keep => Handover::Plain,
            AttachOwnership::Unowned => self.redeliver(target).await,
            AttachOwnership::TakeOver { owner_session_id } => {
                self.take_over(target, owner_session_id).await
            }
        }
    }

    async fn take_over(&self, target: &AttachTarget, owner_session_id: &str) -> Handover {
        for _ in 0..MAX_TAKE_OVER_TRIES {
            let Some(inspected) = self
                .call(target, &["--inspect-action", "takeover"], AfCallKind::Read)
                .await
            else {
                return Handover::Defer("take_over_unsettled");
            };
            if inspected.code == Some(2) {
                return Handover::Plain;
            }
            let Some(expected) = first_json(&inspected)
                .filter(|_| inspected.code == Some(0))
                .and_then(|body| body.get("action").cloned())
            else {
                return Handover::Defer("take_over_unsettled");
            };
            if !self.still_owned_by(target, owner_session_id).await {
                return Handover::Defer("take_over_owner_changed");
            }
            let command = CommandFile {
                schema: 1,
                command_id: new_uuidv7(),
                expected,
                action: json!({ "kind": "takeover" }),
            };
            let path = self.command_path(&target.run);
            if write_command(&path, &command).is_err() {
                return Handover::Plain;
            }
            let Some(result) = self
                .call(
                    target,
                    &["--command", &path.display().to_string()],
                    AfCallKind::Write,
                )
                .await
            else {
                return Handover::Defer("take_over_unsettled");
            };
            match command_outcome(&result) {
                CommandOutcome::Applied { attempt_n } => return deliver(target, attempt_n, &path),
                CommandOutcome::Superseded => {}
                CommandOutcome::Refused => return Handover::Plain,
                CommandOutcome::Unsettled => return Handover::Defer("take_over_unsettled"),
            }
        }
        Handover::Defer("take_over_superseded")
    }

    async fn redeliver(&self, target: &AttachTarget) -> Handover {
        let path = self.command_path(&target.run);
        let Some(command) = read_command(&path) else {
            return Handover::Plain;
        };
        let rotated = command.expected["attempt"]
            .as_u64()
            .and_then(|attempt| attempt.checked_add(1));
        if rotated != Some(target.attempt_n) {
            return Handover::Plain;
        }
        match self.binding(target).await {
            Some(RunBinding::Unbound) => {}
            Some(RunBinding::Bound) => {
                remove_command(&path);
                return Handover::Plain;
            }
            None => return Handover::Defer("take_over_unsettled"),
        }
        let Some(result) = self
            .call(
                target,
                &["--resolve-command", &command.command_id],
                AfCallKind::Read,
            )
            .await
        else {
            return Handover::Defer("take_over_unsettled");
        };
        match command_outcome(&result) {
            CommandOutcome::Applied { attempt_n } if attempt_n == target.attempt_n => {
                deliver(target, attempt_n, &path)
            }
            CommandOutcome::Unsettled => Handover::Defer("take_over_unsettled"),
            CommandOutcome::Applied { .. }
            | CommandOutcome::Superseded
            | CommandOutcome::Refused => Handover::Plain,
        }
    }

    async fn binding(&self, target: &AttachTarget) -> Option<RunBinding> {
        let argv = ["status", "--run", &target.run].map(ToString::to_string);
        let out = self
            .invoke(target, &argv, AfCallKind::Read)
            .await
            .filter(|out| out.code == Some(0))?;
        let body = first_json(&out)?;
        let row = body["runs"]
            .as_array()?
            .iter()
            .find(|row| row["run"] == target.run.as_str())?;
        match row["binding"].as_str()? {
            "bound" => Some(RunBinding::Bound),
            "unbound" => Some(RunBinding::Unbound),
            _ => None,
        }
    }

    async fn still_owned_by(&self, target: &AttachTarget, owner_session_id: &str) -> bool {
        let argv = ["status", "--board", "--run", &target.run].map(ToString::to_string);
        self.invoke(target, &argv, AfCallKind::Read)
            .await
            .filter(|out| out.code == Some(0))
            .and_then(|out| parse_run_board(&out.stdout, &target.run))
            .is_some_and(|run| {
                run.card_state.as_deref() == Some("IDLE")
                    && run.attempt_n == target.attempt_n
                    && run.owner_session_id.as_deref() == Some(owner_session_id)
            })
    }

    async fn call(
        &self,
        target: &AttachTarget,
        mode: &[&str],
        kind: AfCallKind,
    ) -> Option<AfInvokeResult> {
        let worktree = integration_worktree(&target.run);
        let argv: Vec<String> = ["continue", "--worktree", &worktree]
            .iter()
            .chain(mode)
            .map(ToString::to_string)
            .collect();
        self.invoke(target, &argv, kind).await
    }

    async fn invoke(
        &self,
        target: &AttachTarget,
        argv: &[String],
        kind: AfCallKind,
    ) -> Option<AfInvokeResult> {
        invoke_af_with_options(AfInvokeOptions {
            home_dir: self.home_dir,
            cwd: Path::new(&target.worktree),
            argv,
            kind,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: self.publish_credential,
        })
        .await
        .ok()
        .filter(|out| !out.timed_out)
    }

    fn command_path(&self, run: &str) -> PathBuf {
        self.attach_dir
            .join(TAKE_OVER_DIR)
            .join(format!("{run}.json"))
    }
}

fn integration_worktree(run: &str) -> String {
    format!("int-{run}")
}

fn deliver(target: &AttachTarget, attempt_n: u64, path: &Path) -> Handover {
    Handover::Deliver {
        attempt_n,
        prompt: format!(
            "Take up the existing run in this worktree using the agent-flow entry skill. As your first tool call, run exactly this command on its own, with no pipe, redirect or other command around it: `af continue --worktree {} --command {}`. Then run `af status`, run its `next_command` on its own to receive this attempt's instructions, and follow them.",
            integration_worktree(&target.run),
            shell_single_quote(&path.display().to_string()),
        ),
    }
}

fn first_json(out: &AfInvokeResult) -> Option<Value> {
    serde_json::from_str(out.stdout.lines().next()?).ok()
}

fn command_outcome(out: &AfInvokeResult) -> CommandOutcome {
    let body = first_json(out).unwrap_or(Value::Null);
    match (out.code, body["state"].as_str()) {
        (Some(0), Some("applied")) => body
            .pointer("/receipt/result")
            .filter(|result| result["kind"] == "takeover")
            .and_then(|result| result["attempt"].as_u64())
            .map_or(CommandOutcome::Unsettled, |attempt_n| {
                CommandOutcome::Applied { attempt_n }
            }),
        (Some(2), Some("superseded")) => CommandOutcome::Superseded,
        (Some(2), _) | (Some(0), Some("not_started")) => CommandOutcome::Refused,
        _ => CommandOutcome::Unsettled,
    }
}

fn new_uuidv7() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() & 0xffff_ffff_ffff);
    let time = format!("{millis:012x}");
    format!("{}-{}-7{}", &time[..8], &time[8..], &new_uuid()[15..])
}

fn write_command(path: &Path, command: &CommandFile) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no command directory"))?;
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Err(io::Error::other("command directory is not a directory"));
    }
    let staged = dir.join(format!(".{}.tmp", command.command_id));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .and_then(|mut file| {
            file.write_all(&serde_json::to_vec(command)?)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&staged, path));
    if written.is_err() {
        let _ = fs::remove_file(&staged);
    }
    written
}

fn read_command(path: &Path) -> Option<CommandFile> {
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    serde_json::from_slice::<CommandFile>(&fs::read(path).ok()?)
        .ok()
        .filter(|command| is_uuidv7(&command.command_id))
}
