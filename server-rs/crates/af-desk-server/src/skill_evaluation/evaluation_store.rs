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

pub(super) struct Bundles {
    pub skill: Outcome<String>,
    pub qa: Outcome<String>,
}

fn signals_with(
    db: &DeskDb,
    pid: &str,
    state: &State,
    discovered: &Signals,
    bundles: Bundles,
) -> Outcome<Signals> {
    let mut signals = Signals {
        skill: bundles.skill?,
        qa: bundles.qa.ok(),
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

fn view_signals(state: &State, discovered: &Signals, bundles: Bundles) -> Option<Signals> {
    let mut current = Signals {
        skill: bundles.skill.ok()?,
        qa: bundles.qa.ok(),
        ..Default::default()
    };
    for &p in &state.config.providers {
        if let Some(cli) = discovered.cli.get(&p).or_else(|| state.signals.cli.get(&p)) {
            current.cli.insert(p, cli.clone());
        }
        if let Some(names) = discovered
            .models
            .get(&p)
            .or_else(|| state.signals.models.get(&p))
        {
            current.models.insert(p, names.clone());
        }
    }
    Some(current)
}

pub(super) fn access(
    dir: &Path,
    db: &DeskDb,
    pid: &str,
    discovered: Signals,
    request: Option<Request>,
    automatic: bool,
) -> Outcome<Value> {
    access_with(dir, db, pid, discovered, request, automatic, || Bundles {
        skill: skill_hash(),
        qa: qa_hash(),
    })
}

pub(super) fn access_with(
    dir: &Path,
    db: &DeskDb,
    pid: &str,
    discovered: Signals,
    request: Option<Request>,
    automatic: bool,
    bundles: impl FnOnce() -> Bundles,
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
    let mut has_current = false;
    if let Some(req) = request {
        if state.revision != req.revision {
            return Err("stale_revision");
        }
        let change = matches!(req.action, Action::Save { .. } | Action::Restore {});
        if change {
            state.apply(pid, req.action, now)?;
            if state.config.enabled {
                state.signals = signals_with(db, pid, &state, &discovered, bundles())?;
                has_current = true;
            } else if let Some(observed) = view_signals(&state, &discovered, bundles()) {
                state.signals = observed;
                has_current = true;
            }
        } else {
            let next = signals_with(db, pid, &state, &discovered, bundles())?;
            if state.config.enabled
                && matches!(
                    &req.action,
                    Action::Import { plan_id, .. }
                        if state.plan.as_ref().is_some_and(|p| {
                            p.axis == Some(Axis::Cli)
                                && p.id == *plan_id
                                && p.project_id == pid
                                && p.expires_at > now
                                && p.providers == state.config.providers
                        })
                )
                && !next.qa.as_deref().is_some_and(score::valid_hash)
            {
                return Err("qa_missing");
            }
            state.observe(next);
            state.apply(pid, req.action, now)?;
            has_current = true;
        }
    } else if automatic {
        if !state.config.enabled {
            return Ok(Value::Null);
        }
        let next = signals_with(db, pid, &state, &discovered, bundles())?;
        let changed = state.signals != next;
        let had_plan = state.plan.is_some();
        state.observe(next);
        let changed = changed || (had_plan && state.plan.is_none());
        if let Some(reason) = state.pending
            && state.has_capacity()
            && idle(db, pid, state.config.idle_minutes, now)?
        {
            state.run(reason, now)?;
        } else if !changed {
            return Ok(Value::Null);
        }
    } else {
        let current = view_signals(&state, &discovered, bundles());
        return Ok(state.response_for(current.as_ref(), now));
    }
    state.revision = state.revision.checked_add(1).ok_or("storage_error")?;
    let result = if automatic {
        Value::Null
    } else {
        state.response_for(has_current.then_some(&state.signals), now)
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
