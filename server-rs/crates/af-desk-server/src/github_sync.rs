use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use af_desk_db::automation_events::GithubItemFacts;
use af_desk_db::{DbError, DeskDb, ProjectRecord};
use serde_json::Value;
use tokio::sync::watch;

use crate::automation_engine::{
    AutomationRuntime, resolve_project_schedule_state, target_project_id,
};
use crate::automation_events::listens_to_github;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::factory::github_gh::GhCli;
use crate::factory::loop_task::resolve_project_repo;
use crate::factory::ports::{PortError, RepoRef};
use crate::routes_batch1::run_db;
use crate::workflow_runtime::triggers::github_event_workflow_scopes;

const SYNC_INTERVAL_MS: u64 = 60_000;
const SYNC_INTERVAL_ENV: &str = "AFDESK_TEST_GITHUB_SYNC_INTERVAL_MS";

static PROJECT_LOCKS: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Mutex::default);

pub enum GithubSyncError {
    Github(PortError),
    Db(DbError),
}

impl From<DbError> for GithubSyncError {
    fn from(err: DbError) -> Self {
        Self::Db(err)
    }
}

impl From<PortError> for GithubSyncError {
    fn from(err: PortError) -> Self {
        Self::Github(err)
    }
}

pub struct GithubSyncResult {
    pub issues: Vec<Value>,
    pub prs: Vec<Value>,
    pub status: Option<Value>,
}

fn project_lock(project_id: &str) -> Result<Arc<tokio::sync::Mutex<()>>, DbError> {
    let mut locks = PROJECT_LOCKS.lock().map_err(|_| DbError::Poisoned)?;
    Ok(Arc::clone(locks.entry(project_id.to_string()).or_default()))
}

async fn item_facts(
    gh: &GhCli,
    repo: &RepoRef,
    numbers: Vec<i64>,
) -> Result<HashMap<i64, GithubItemFacts>, PortError> {
    let mut facts = HashMap::new();
    for number in numbers {
        match gh.item_facts(repo, number).await {
            Ok(found) => {
                facts.insert(number, found);
            }
            Err(
                PortError::NotFound(_) | PortError::CommandFailed { .. } | PortError::ParseError(_),
            ) => {}
            Err(err) => return Err(err),
        }
    }
    Ok(facts)
}

async fn sync_locked(
    db: &Arc<DeskDb>,
    realtime: Option<&Arc<Batch4State>>,
    gh: &GhCli,
    project_id: &str,
    repo: &RepoRef,
) -> Result<GithubSyncResult, GithubSyncError> {
    let issues = gh.sync_project_issues(repo).await?;
    let prs = gh.sync_project_prs(repo).await?;
    let pid = project_id.to_string();
    let (issues, prs, saved, numbers) = run_db(db, move |db| {
        let saved = db.sync_github_cache(&pid, &issues, &prs)?;
        let numbers = db.pending_github_event_numbers(&pid, &issues, &prs)?;
        Ok((issues, prs, saved, numbers))
    })
    .await?;
    let facts = item_facts(gh, repo, numbers).await?;
    let pid = project_id.to_string();
    let (emitted, status) = run_db(db, move |db| {
        let emitted = db.record_github_automation_events(&pid, &issues, &prs, &facts)?;
        Ok((emitted, db.get_github_sync_status(&pid)?))
    })
    .await?;
    if emitted > 0
        && let Some(realtime) = realtime
    {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(GithubSyncResult {
        issues: saved.0,
        prs: saved.1,
        status,
    })
}

pub async fn sync_project_github(
    db: &Arc<DeskDb>,
    realtime: Option<&Arc<Batch4State>>,
    gh: &GhCli,
    project_id: &str,
    repo: &RepoRef,
) -> Result<GithubSyncResult, GithubSyncError> {
    let lock = project_lock(project_id)?;
    let _guard = lock.lock().await;
    let result = sync_locked(db, realtime, gh, project_id, repo).await;
    if let Err(GithubSyncError::Github(err)) = &result {
        let (pid, message) = (project_id.to_string(), err.to_string());
        run_db(db, move |db| db.record_github_sync_error(&pid, &message)).await?;
    }
    result
}

fn split_github_consumers(db: &DeskDb) -> Result<(Vec<ProjectRecord>, Vec<String>), DbError> {
    let snapshot = db.load_automation_schedule_snapshot()?;
    let listeners: Vec<_> = db
        .list_automations()?
        .into_iter()
        .filter(|auto| listens_to_github(&auto.trigger))
        .collect();
    let scopes = github_event_workflow_scopes(db)?;
    let every_project = scopes.iter().any(Option::is_none);
    let scoped: HashSet<&str> = scopes.iter().flatten().map(String::as_str).collect();
    let (mut active, mut idle) = (Vec::new(), Vec::new());
    for project in db.list_projects(false)? {
        let wanted = every_project
            || scoped.contains(project.id.as_str())
            || listeners.iter().any(|auto| {
                target_project_id(&auto.target).is_none_or(|target| target == project.id)
                    && resolve_project_schedule_state(auto, Some(&project.id), &snapshot)
                        .effective_auto_enabled
            });
        if wanted {
            active.push(project);
        } else {
            idle.push(project.id);
        }
    }
    Ok((active, idle))
}

pub async fn run_github_sync_tick(runtime: &AutomationRuntime, gh: &GhCli) -> Result<(), DbError> {
    let active = run_db(&runtime.db, |db| {
        let (active, idle) = split_github_consumers(db)?;
        for project_id in idle {
            db.clear_github_event_baseline(&project_id)?;
        }
        Ok(active)
    })
    .await?;
    for project in active {
        let Some(repo) = resolve_project_repo(&project) else {
            continue;
        };
        if let Err(GithubSyncError::Db(err)) =
            sync_project_github(&runtime.db, Some(&runtime.realtime), gh, &project.id, &repo).await
        {
            return Err(err);
        }
    }
    Ok(())
}

fn sync_interval() -> Duration {
    let millis = std::env::var(SYNC_INTERVAL_ENV)
        .ok()
        .and_then(|raw| raw.parse().ok())
        .filter(|&millis| millis > 0)
        .unwrap_or(SYNC_INTERVAL_MS);
    Duration::from_millis(millis)
}

pub fn spawn_github_sync_loop(runtime: AutomationRuntime, mut shutdown_rx: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let gh = GhCli::new();
        let mut ticker = tokio::time::interval(sync_interval());
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() { break; }
                    if runtime.state.current_host_mode() != crate::config::HostMode::Normal {
                        continue;
                    }
                    if let Err(err) = run_github_sync_tick(&runtime, &gh).await {
                        eprintln!("github sync tick failed: {err}");
                    }
                }
                changed = shutdown_rx.changed() => if changed.is_err() || *shutdown_rx.borrow() { break; }
            }
        }
    });
}
