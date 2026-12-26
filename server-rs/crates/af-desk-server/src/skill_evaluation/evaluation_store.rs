use super::{
    Action, Axis, DeskDb, Outcome, Provider, Request, Signals, State, digest, qa_hash, score,
    skill_hash,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, io::Read, path::Path, sync::Mutex};

pub(super) const ROOT: &str = "skill-evaluation";
const LIMIT: u64 = 4 * 1024 * 1024;
static WRITE: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
struct Saved {
    project: String,
    state: State,
    checksum: String,
}

fn location(root: &Path, pid: &str) -> std::path::PathBuf {
    root.join(format!("{}.json", digest(&pid)))
}

fn load(root: &Path, pid: &str) -> Outcome<State> {
    let path = location(root, pid);
    if !path.try_exists().map_err(|_| "storage_error")? {
        return Ok(State::default());
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(path).map_err(|_| "storage_error")?;
    let meta = file.metadata().map_err(|_| "storage_error")?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err("storage_error");
    }
    let saved: Saved = serde_json::from_reader(file.take(LIMIT)).map_err(|_| "storage_error")?;
    if saved.project != pid
        || saved.checksum != digest(&(pid, &saved.state))
        || !saved.state.config.valid()
        || saved.state.history.len() > 12
        || saved.state.batches.iter().filter(|b| !b.is_cli()).count() > 32
        || saved.state.batches.iter().filter(|b| b.is_cli()).count() > 32
        || saved.state.batches.iter().any(|b| !b.sealed())
        || saved.state.plan.as_ref().is_some_and(|plan| {
            plan.axis == Some(Axis::Cli) && !plan.qa_hash.as_deref().is_some_and(score::valid_hash)
        })
    {
        return Err("storage_error");
    }
    Ok(saved.state)
}

fn save(root: &Path, pid: &str, state: State) -> Outcome<()> {
    let record = Saved {
        project: pid.into(),
        checksum: digest(&(pid, &state)),
        state,
    };
    if serde_json::to_vec_pretty(&record)
        .map_err(|_| "storage_error")?
        .len() as u64
        > LIMIT
    {
        return Err("storage_error");
    }
    crate::durable_json::write_json_atomic_durable(&location(root, pid), &record, true)
        .map_err(|_| "storage_error")
}

fn idle(db: &DeskDb, pid: &str, minutes: u16, now: DateTime<Utc>) -> Outcome<bool> {
    db.with_conn(|conn|{
        let busy:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE project_id=?1 AND archived_at IS NULL AND (status IN ('running','starting','queued') OR julianday(updated_at) >= julianday(?2)))",
            (pid,(now-chrono::Duration::minutes(minutes.into())).to_rfc3339()),|r|r.get(0))?;
        Ok(!busy)
    }).map_err(|_|"storage_error")
}

pub(super) fn repeated(db: &DeskDb, pid: &str, provider: Provider) -> Outcome<Option<String>> {
    db.with_conn(|conn|{
        let mut stmt=conn.prepare("SELECT t.id,t.status FROM turns t JOIN sessions s ON t.session_id=s.id WHERE s.project_id=?1 AND s.provider=?2 AND s.archived_at IS NULL ORDER BY t.started_at DESC,t.rowid DESC LIMIT 2")?;
        let rows=stmt.query_map((pid,provider.id()),|row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
        Ok((rows.len()==2 && rows.iter().all(|(_,s)|s=="failed")).then(||digest(&rows)))
    }).map_err(|_|"storage_error")
}

fn signals(db: &DeskDb, pid: &str, state: &State, discovered: &Signals) -> Outcome<Signals> {
    let mut signals = Signals {
        skill: skill_hash()?,
        qa: Some(qa_hash()?),
        ..Default::default()
    };
    for &p in &state.config.providers {
        if let Some(cli) = discovered.cli.get(&p).or_else(|| state.signals.cli.get(&p)) {
            signals.cli.insert(p, cli.clone());
        }
        if let Some(names) = discovered
            .models
            .get(&p)
            .or_else(|| state.signals.models.get(&p))
        {
            signals.models.insert(p, names.clone());
        }
        if state.config.on_failure
            && let Some(key) = repeated(db, pid, p)?
        {
            signals.failures.insert(p, key);
        }
    }
    Ok(signals)
}

pub(super) fn access(
    dir: &Path,
    db: &DeskDb,
    pid: &str,
    discovered: Signals,
    request: Option<Request>,
    automatic: bool,
) -> Outcome<Value> {
    let root = dir.join(ROOT);
    let project = db.get_project(pid).map_err(|_| "project_missing")?;
    if project.archived_at.is_some() {
        return Err("project_missing");
    }
    if project.kill_switch && (request.is_some() || automatic) {
        return Err("project_paused");
    }
    let _guard = WRITE.lock().map_err(|_| "storage_error")?;
    if root.is_symlink() {
        return Err("storage_error");
    }
    let mut state = load(&root, pid)?;
    let now = Utc::now();
    state.refresh(now);
    if let Some(req) = request {
        if state.revision != req.revision {
            return Err("stale_revision");
        }
        let change = matches!(req.action, Action::Save { .. } | Action::Restore {});
        if !change {
            state.observe(signals(db, pid, &state, &discovered)?);
        }
        state.apply(pid, req.action, now)?;
        if change && state.config.enabled {
            state.signals = signals(db, pid, &state, &discovered)?;
        }
    } else if automatic {
        if !state.config.enabled {
            return Ok(Value::Null);
        }
        let next = signals(db, pid, &state, &discovered)?;
        let changed = state.signals != next;
        state.observe(next);
        if let Some(reason) = state.pending
            && state.has_capacity()
            && idle(db, pid, state.config.idle_minutes, now)?
        {
            state.run(reason, now)?;
        } else if !changed {
            return Ok(Value::Null);
        }
    } else {
        return Ok(state.response());
    }
    state.revision = state.revision.checked_add(1).ok_or("storage_error")?;
    let result = if automatic {
        Value::Null
    } else {
        state.response()
    };
    save(&root, pid, state)?;
    Ok(result)
}

pub(super) fn tick(dir: &Path, db: &DeskDb, observed: Signals) {
    let root = dir.join(ROOT);
    if root.is_symlink() || !root.is_dir() {
        return;
    }
    if let Ok(projects) = db.list_projects(false) {
        for p in projects {
            if !p.kill_switch
                && location(&root, &p.id).is_file()
                && let Err(code) = access(dir, db, &p.id, observed.clone(), None, true)
            {
                eprintln!("skill evaluation deferred ({code})");
            }
        }
    }
}
