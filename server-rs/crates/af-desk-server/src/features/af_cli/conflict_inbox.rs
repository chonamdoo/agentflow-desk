use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::write::now_iso;
use af_desk_db::{InboxItemRecord, ProjectionReader};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::config::HostMode;
use crate::features::af_cli::attach_plan::{BoardSnapshot, parse_all_board_snapshot};
use crate::orchestration::run_start::run_start_commits;
use crate::orchestration::scope_runtime::{measure_run_path_conflicts, released_runs_in_project};
use crate::routes_wave0::HostModeHandle;

pub const CONFLICT_KIND: &str = "conflict";
const BOARD_CHECK_INTERVAL: Duration = Duration::from_secs(5);
const REMEASURE_INTERVAL: Duration = Duration::from_secs(30);
const BODY_NAME_LIMIT: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
struct LiveCard {
    card_key: String,
    request_id: Option<String>,
    worktree: PathBuf,
    started_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectCards {
    root: PathBuf,
    by_run: BTreeMap<String, LiveCard>,
}

type BoardCards = BTreeMap<String, ProjectCards>;
type RunPair = (String, String);
type ProjectPairs = BTreeMap<RunPair, BTreeSet<String>>;

#[derive(Default)]
struct ConflictState {
    pairs: BTreeMap<String, ProjectPairs>,
    items: BTreeMap<String, InboxItemRecord>,
}

pub struct ConflictInbox {
    state: Mutex<ConflictState>,
    changes: watch::Sender<u64>,
}

impl ConflictInbox {
    pub fn new(changes: watch::Sender<u64>) -> Self {
        Self {
            state: Mutex::new(ConflictState::default()),
            changes,
        }
    }

    pub fn items(&self) -> Vec<InboxItemRecord> {
        self.lock_state().items.values().cloned().collect()
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, ConflictState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn refresh(&self, board: &BoardCards) {
        let previous = self.lock_state().pairs.clone();
        let pairs: BTreeMap<String, ProjectPairs> = board
            .iter()
            .map(|(project, cards)| {
                let known = previous.get(project);
                (project.clone(), measure_project(cards, known))
            })
            .collect();
        let changed = {
            let mut state = self.lock_state();
            let items = build_items(board, &pairs, &state.items);
            let changed = shown(&items) != shown(&state.items);
            *state = ConflictState { pairs, items };
            changed
        };
        if changed {
            self.changes.send_modify(|v| *v = v.wrapping_add(1));
        }
    }
}

fn shown(items: &BTreeMap<String, InboxItemRecord>) -> Vec<(&str, Option<&Value>)> {
    items
        .iter()
        .map(|(id, item)| (id.as_str(), item.resolution.as_ref()))
        .collect()
}

fn read_board(data_dir: &Path) -> Option<BoardSnapshot> {
    let reader = ProjectionReader::for_data_dir(data_dir);
    if !reader.is_initialized() {
        return None;
    }
    parse_all_board_snapshot(&reader.build_af_state_json(None).to_string()).ok()
}

fn cards_to_compare(board: &BoardSnapshot) -> BoardCards {
    let mut out = BoardCards::new();
    for project in &board.projects {
        let Some(root) = project.path.as_deref() else {
            continue;
        };
        let released = released_runs_in_project(project);
        let worktrees: BTreeMap<&str, &str> = project
            .runs
            .iter()
            .filter(|run| !released.contains(&run.run))
            .filter_map(|run| Some((run.run.as_str(), run.worktree.as_deref()?)))
            .collect();
        let by_run: BTreeMap<String, LiveCard> = project
            .cards
            .iter()
            .filter_map(|card| {
                let run = card.run.as_deref()?;
                let worktree = worktrees.get(run)?;
                Some((
                    run.to_string(),
                    LiveCard {
                        card_key: card.key.clone(),
                        request_id: card.request_id.clone(),
                        worktree: PathBuf::from(worktree),
                        started_at: None,
                    },
                ))
            })
            .collect();
        if by_run.len() > 1 {
            out.insert(
                project.id.clone(),
                ProjectCards {
                    root: PathBuf::from(root),
                    by_run,
                },
            );
        }
    }
    out
}

async fn with_start_commits(data_dir: &Path, mut board: BoardCards) -> BoardCards {
    let runs = board
        .values()
        .flat_map(|cards| {
            cards
                .by_run
                .keys()
                .map(|run| (cards.root.clone(), run.clone()))
        })
        .collect();
    let started_at = run_start_commits(data_dir, runs).await;
    for cards in board.values_mut() {
        for (run, card) in &mut cards.by_run {
            card.started_at = started_at.get(&(cards.root.clone(), run.clone())).cloned();
        }
    }
    board
}

fn measure_project(cards: &ProjectCards, known: Option<&ProjectPairs>) -> ProjectPairs {
    let worktrees: BTreeMap<String, PathBuf> = cards
        .by_run
        .iter()
        .map(|(run, card)| (run.clone(), card.worktree.clone()))
        .collect();
    let started_at = cards
        .by_run
        .iter()
        .filter_map(|(run, card)| Some((run.clone(), card.started_at.clone()?)))
        .collect();
    let measured = measure_run_path_conflicts(&cards.root, &worktrees, &started_at);
    let mut pairs: ProjectPairs = measured
        .conflicts
        .into_iter()
        .filter(|c| worktrees.get(&c.run_a) != worktrees.get(&c.run_b))
        .map(|c| {
            (
                (c.run_a, c.run_b),
                c.overlapping_paths.into_iter().collect(),
            )
        })
        .collect();
    for ((run_a, run_b), paths) in known.into_iter().flatten() {
        let both_live = worktrees.contains_key(run_a) && worktrees.contains_key(run_b);
        let not_measured =
            measured.unmeasured.contains(run_a) || measured.unmeasured.contains(run_b);
        if both_live && not_measured {
            pairs.insert((run_a.clone(), run_b.clone()), paths.clone());
        }
    }
    pairs
}

fn build_items(
    board: &BoardCards,
    pairs: &BTreeMap<String, ProjectPairs>,
    previous: &BTreeMap<String, InboxItemRecord>,
) -> BTreeMap<String, InboxItemRecord> {
    let mut items = BTreeMap::new();
    for (project, cards) in board {
        let Some(project_pairs) = pairs.get(project) else {
            continue;
        };
        for (run, card) in &cards.by_run {
            let mut other_runs = BTreeSet::new();
            let mut paths = BTreeSet::new();
            for ((run_a, run_b), overlap) in project_pairs {
                let other = if run_a == run {
                    run_b
                } else if run_b == run {
                    run_a
                } else {
                    continue;
                };
                other_runs.insert(other.clone());
                paths.extend(overlap.iter().cloned());
            }
            if other_runs.is_empty() {
                continue;
            }
            let other_cards: BTreeSet<String> = other_runs
                .iter()
                .filter_map(|other| cards.by_run.get(other))
                .map(|other| other.card_key.clone())
                .collect();
            let body = conflict_body(&other_cards, &paths);
            let item = conflict_item(project, run, card, body, &other_runs, &paths);
            let item = keep_times(item, previous);
            items.insert(item.id.clone(), item);
        }
    }
    items
}

fn keep_times(
    mut item: InboxItemRecord,
    previous: &BTreeMap<String, InboxItemRecord>,
) -> InboxItemRecord {
    if let Some(old) = previous.get(&item.id) {
        item.created_at.clone_from(&old.created_at);
        if item.resolution == old.resolution {
            item.updated_at.clone_from(&old.updated_at);
        }
    }
    item
}

fn shortened(names: &BTreeSet<String>) -> String {
    let listed = names
        .iter()
        .take(BODY_NAME_LIMIT)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    match names.len().saturating_sub(BODY_NAME_LIMIT) {
        0 => listed,
        n => format!("{listed} 외 {n}개"),
    }
}

fn conflict_body(other_cards: &BTreeSet<String>, paths: &BTreeSet<String>) -> String {
    format!(
        "다른 작업과 같은 파일을 고쳤습니다. 겹친 작업: {}. 겹친 파일: {}. 작업은 멈추지 않았습니다. 한쪽에서 겹치는 변경을 빼거나, 어느 작업을 먼저 합칠지 정하세요.",
        shortened(other_cards),
        shortened(paths)
    )
}

fn conflict_item(
    project: &str,
    run: &str,
    card: &LiveCard,
    body: String,
    other_runs: &BTreeSet<String>,
    paths: &BTreeSet<String>,
) -> InboxItemRecord {
    let now = now_iso();
    InboxItemRecord {
        id: format!("af:{project}:{}:{CONFLICT_KIND}", card.card_key),
        kind: CONFLICT_KIND.to_string(),
        status: "open".to_string(),
        priority: "high".to_string(),
        notify: "needs_you".to_string(),
        title: format!("같은 파일을 고치는 작업: {}", card.card_key),
        body: Some(body),
        project_id: Some(project.to_string()),
        session_id: None,
        thread_id: None,
        item_id: None,
        request_id: card.request_id.clone(),
        issue: None,
        pr: None,
        automation_run_id: None,
        attempts: 1,
        created_at: now.clone(),
        updated_at: now,
        resolved_at: None,
        resolution: Some(json!({
            "af": {
                "project": project,
                "cardKey": card.card_key,
                "run": run,
                "overlappingRuns": other_runs,
                "overlappingPaths": paths,
            }
        })),
        questions: None,
    }
}

pub fn spawn_conflict_watch(
    inbox: Arc<ConflictInbox>,
    data_dir: PathBuf,
    host_mode: HostModeHandle,
    mut shutdown_rx: watch::Receiver<bool>,
    mut stop_rx: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(BOARD_CHECK_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        let mut last: Option<(BoardCards, Instant)> = None;
        while !*shutdown_rx.borrow() && !*stop_rx.borrow() {
            tokio::select! {
                _ = ticker.tick() => {}
                _ = shutdown_rx.wait_for(|stop| *stop) => break,
                _ = stop_rx.wait_for(|stop| *stop) => break,
            }
            if host_mode.current_mode() != HostMode::Normal {
                continue;
            }
            let dir = data_dir.clone();
            let Ok(Some(board)) = tokio::task::spawn_blocking(move || read_board(&dir)).await
            else {
                continue;
            };
            let cards = cards_to_compare(&board);
            if last
                .as_ref()
                .is_some_and(|(seen, at)| *seen == cards && at.elapsed() < REMEASURE_INTERVAL)
            {
                continue;
            }
            let target = Arc::clone(&inbox);
            let measured = tokio::select! {
                measured = with_start_commits(&data_dir, cards.clone()) => measured,
                _ = shutdown_rx.wait_for(|stop| *stop) => break,
                _ = stop_rx.wait_for(|stop| *stop) => break,
            };
            if tokio::task::spawn_blocking(move || target.refresh(&measured))
                .await
                .is_ok()
            {
                last = Some((cards, Instant::now()));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    use super::*;
    use crate::orchestration::run_start::fake_retro;
    use crate::routes_wave0::HostRuntimeState;

    const SHARED: &str = "src/shared.rs";

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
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
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    struct Fixture {
        base: PathBuf,
        provider: String,
        runs: Vec<(String, String)>,
        started_at: BTreeMap<String, String>,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    impl Fixture {
        fn new(runs: &[&str]) -> Self {
            let base =
                std::env::temp_dir().join(format!("af-conflict-inbox-{}", uuid::Uuid::new_v4()));
            let mut fx = Self {
                base,
                provider: "never-seen-cli".to_string(),
                runs: Vec::new(),
                started_at: BTreeMap::new(),
            };
            let repo = fx.repo();
            fs::create_dir_all(repo.join("src")).expect("mkdir repo");
            fs::write(repo.join(SHARED), "pub fn shared() {}\n").expect("write shared");
            fs::write(repo.join("src/other.rs"), "pub fn other() {}\n").expect("write other");
            git(&repo, &["init", "-q", "-b", "main"]);
            git(&repo, &["config", "user.name", "Test"]);
            git(&repo, &["config", "user.email", "test@example.com"]);
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "-q", "-m", "init"]);
            for run in runs {
                fx.start_run(run);
            }
            fx
        }

        fn start_run(&mut self, run: &str) {
            let path = self.worktree(run).display().to_string();
            let branch = format!("int-{run}");
            git(
                &self.repo(),
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &branch,
                    "--no-track",
                    &path,
                    "main",
                ],
            );
            self.add_run(run);
        }

        fn add_run(&mut self, run: &str) {
            let base = git(
                &self.worktree(run),
                &["merge-base", "HEAD", "refs/heads/main"],
            );
            self.started_at.insert(run.to_string(), base);
            self.runs.push((run.to_string(), "WORKING".to_string()));
        }

        fn reuse_worktree(&mut self, run: &str, branch: &str) {
            let path = self.worktree(run).display().to_string();
            git(&self.repo(), &["worktree", "add", "-q", &path, branch]);
            self.add_run(run);
        }

        fn repo(&self) -> PathBuf {
            self.base.join("repo")
        }

        fn worktree(&self, run: &str) -> PathBuf {
            self.base.join(run)
        }

        fn edit(&self, run: &str, path: &str) {
            let file = self.worktree(run).join(path);
            fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
            fs::write(file, format!("changed by {run}\n")).expect("edit");
        }

        fn set_card_state(&mut self, run: &str, state: &str) {
            for (id, card_state) in &mut self.runs {
                if id == run {
                    *card_state = state.to_string();
                }
            }
        }

        fn board(&self) -> BoardCards {
            self.board_with(&[])
        }

        fn board_with(&self, other_projects: &[Value]) -> BoardCards {
            let mut board = self.board_without_start_commits(other_projects);
            for cards in board.values_mut() {
                for (run, card) in &mut cards.by_run {
                    card.started_at = self.started_at.get(run).cloned();
                }
            }
            board
        }

        fn board_without_start_commits(&self, other_projects: &[Value]) -> BoardCards {
            let runs: Vec<Value> = self
                .runs
                .iter()
                .map(|(run, state)| {
                    json!({
                        "run": run,
                        "origin": format!("card:{run}"),
                        "desired": "live",
                        "card_state": state,
                        "provider": self.provider,
                        "worktree": self.worktree(run).display().to_string(),
                    })
                })
                .collect();
            let cards: Vec<Value> = self
                .runs
                .iter()
                .map(|(run, state)| {
                    json!({
                        "key": format!("card:{run}"),
                        "origin": format!("card:{run}"),
                        "title": run,
                        "provider": self.provider,
                        "host": "host-1",
                        "request_id": format!("req-{run}"),
                        "run": run,
                        "card_state": state,
                    })
                })
                .collect();
            let mut projects = vec![project_json("proj-c", &self.repo(), &runs, &cards)];
            projects.extend_from_slice(other_projects);
            let snapshot = json!({
                "schema": "af-board/1",
                "state_root": "/tmp/state",
                "global": { "hold": null, "roles": [] },
                "self": { "version": "2.0.0-alpha.2" },
                "projects": projects,
            });
            let data_dir = self.base.join("data");
            fs::create_dir_all(&data_dir).expect("mkdir data");
            assert!(
                af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
                    .apply_snapshot_json(&snapshot.to_string())
                    .expect("apply snapshot")
                    .is_complete()
            );
            cards_to_compare(&read_board(&data_dir).expect("board"))
        }
    }

    fn project_json(id: &str, path: &Path, runs: &[Value], cards: &[Value]) -> Value {
        json!({
            "id": id,
            "path": path.display().to_string(),
            "kit": { "version": "2.0.0-alpha.2" },
            "board": {
                "schema": "af-board/1",
                "runs": runs,
                "requests": [],
                "cards": cards,
                "prs": [],
                "roles": [],
                "scope": null,
                "control": { "hold": null },
                "project": { "id": id },
                "capacity": { "max_live_runs": 4, "counted": 1 }
            }
        })
    }

    fn ids(inbox: &ConflictInbox) -> Vec<String> {
        inbox.items().into_iter().map(|item| item.id).collect()
    }

    fn id(run: &str) -> String {
        format!("af:proj-c:card:{run}:conflict")
    }

    #[test]
    fn the_same_changed_file_gives_one_contract_item_per_card_until_it_is_undone() {
        let fx = Fixture::new(&["run-a", "run-b", "run-c"]);
        fx.edit("run-a", SHARED);
        git(&fx.worktree("run-a"), &["commit", "-q", "-am", "a"]);
        fx.edit("run-b", SHARED);
        fx.edit("run-c", "src/other.rs");
        let (sender, mut changes) = watch::channel(0);
        let inbox = ConflictInbox::new(sender);

        inbox.refresh(&fx.board());
        assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")]);
        assert!(changes.has_changed().expect("sender alive"));
        changes.borrow_and_update();
        let first = inbox.items();
        assert_eq!(first[0].kind, "conflict");
        assert_eq!(first[0].notify, "needs_you");
        assert_eq!(first[0].status, "open");
        assert_eq!(first[0].priority, "high");
        assert_eq!(first[0].project_id.as_deref(), Some("proj-c"));
        assert_eq!(
            first[0].resolution,
            Some(json!({ "af": {
                "project": "proj-c",
                "cardKey": "card:run-a",
                "run": "run-a",
                "overlappingRuns": ["run-b"],
                "overlappingPaths": [SHARED],
            } }))
        );
        let body = first[0].body.as_deref().expect("body");
        assert!(body.contains("겹친 작업: card:run-b."), "{body}");
        assert!(body.contains(&format!("겹친 파일: {SHARED}.")), "{body}");

        inbox.refresh(&fx.board());
        assert!(!changes.has_changed().expect("sender alive"));
        assert_eq!(inbox.items()[0].created_at, first[0].created_at);

        let restarted = ConflictInbox::new(watch::channel(0).0);
        restarted.refresh(&fx.board());
        assert_eq!(ids(&restarted), ids(&inbox));

        git(&fx.worktree("run-b"), &["checkout", "-q", "--", SHARED]);
        inbox.refresh(&fx.board());
        assert_eq!(ids(&inbox), Vec::<String>::new());
        assert!(changes.has_changed().expect("sender alive"));
        assert!(fx.worktree("run-a").join(SHARED).is_file());
    }

    #[test]
    fn a_finished_run_leaves_the_comparison() {
        for state in ["MERGED", "CANCELLED", "FAILED"] {
            let mut fx = Fixture::new(&["run-a", "run-b"]);
            fx.edit("run-a", SHARED);
            fx.edit("run-b", SHARED);
            let inbox = ConflictInbox::new(watch::channel(0).0);
            inbox.refresh(&fx.board());
            assert_eq!(inbox.items().len(), 2, "{state}");
            fx.set_card_state("run-b", state);
            inbox.refresh(&fx.board());
            assert_eq!(ids(&inbox), Vec::<String>::new(), "{state}");
        }
    }

    #[test]
    fn a_finished_run_of_another_project_with_the_same_id_does_not_hide_a_conflict() {
        let fx = Fixture::new(&["run-a", "run-b"]);
        fx.edit("run-a", SHARED);
        fx.edit("run-b", SHARED);
        let finished = json!({
            "run": "run-a",
            "origin": "card:old",
            "desired": "live",
            "card_state": "MERGED",
            "worktree": fx.base.join("elsewhere").display().to_string(),
        });
        let other = project_json("proj-other", &fx.base, &[finished], &[]);
        let inbox = ConflictInbox::new(watch::channel(0).0);
        inbox.refresh(&fx.board_with(&[other]));
        assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")]);
    }

    #[test]
    fn every_registered_provider_and_an_unknown_one_get_the_same_items() {
        let mut fx = Fixture::new(&["run-a", "run-b"]);
        fx.edit("run-a", SHARED);
        fx.edit("run-b", SHARED);
        for provider in af_desk_db::settings::KNOWN_PROVIDER_IDS
            .iter()
            .chain(&["never-seen-cli"])
        {
            fx.provider = (*provider).to_string();
            let inbox = ConflictInbox::new(watch::channel(0).0);
            inbox.refresh(&fx.board());
            assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")], "{provider}");
        }
    }

    #[tokio::test]
    async fn stopping_the_supervisor_ends_the_watch() {
        let dir = std::env::temp_dir().join(format!("af-conflict-stop-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("mkdir");
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let (stop_tx, stop_rx) = watch::channel(false);
        let watch_task = spawn_conflict_watch(
            Arc::new(ConflictInbox::new(watch::channel(0).0)),
            dir.clone(),
            HostRuntimeState::new(HostMode::Normal).mode_handle(),
            shutdown_rx,
            stop_rx,
        );
        stop_tx.send(true).expect("send stop");
        tokio::time::timeout(Duration::from_secs(5), watch_task)
            .await
            .expect("watch ends after the stop signal")
            .expect("watch task");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_failed_measurement_keeps_the_item_and_a_removed_worktree_clears_it() {
        let fx = Fixture::new(&["run-a", "run-b"]);
        fx.edit("run-a", SHARED);
        fx.edit("run-b", SHARED);
        let inbox = ConflictInbox::new(watch::channel(0).0);
        inbox.refresh(&fx.board());
        assert_eq!(inbox.items().len(), 2);

        fs::write(fx.worktree("run-b").join(".git"), "broken").expect("break worktree");
        inbox.refresh(&fx.board());
        assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")]);

        fs::remove_dir_all(fx.worktree("run-b")).expect("remove worktree");
        inbox.refresh(&fx.board());
        assert_eq!(ids(&inbox), Vec::<String>::new());
    }

    #[test]
    fn a_project_folder_on_an_older_branch_does_not_make_a_conflict() {
        let mut fx = Fixture::new(&[]);
        let repo = fx.repo();
        git(&repo, &["branch", "old-feature"]);
        fs::write(repo.join(SHARED), "pub fn moved_on() {}\n").expect("advance main");
        git(&repo, &["commit", "-q", "-am", "main moves on"]);
        git(&repo, &["checkout", "-q", "old-feature"]);
        fx.start_run("run-a");
        fx.start_run("run-b");
        let inbox = ConflictInbox::new(watch::channel(0).0);
        inbox.refresh(&fx.board());
        assert_eq!(ids(&inbox), Vec::<String>::new());

        fx.edit("run-a", SHARED);
        fx.edit("run-b", SHARED);
        inbox.refresh(&fx.board());
        assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")]);
    }

    #[test]
    fn commits_already_on_a_reused_worktree_still_make_a_conflict() {
        let mut fx = Fixture::new(&["run-b"]);
        let repo = fx.repo();
        git(&repo, &["checkout", "-q", "-b", "feature-a"]);
        fs::write(repo.join(SHARED), "pub fn feature() {}\n").expect("edit feature");
        git(&repo, &["commit", "-q", "-am", "feature work"]);
        git(&repo, &["checkout", "-q", "main"]);
        fx.reuse_worktree("run-a", "feature-a");
        fx.edit("run-b", SHARED);
        let inbox = ConflictInbox::new(watch::channel(0).0);
        inbox.refresh(&fx.board());
        assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")]);
    }

    #[test]
    fn a_worker_that_changes_branches_does_not_hide_its_commits() {
        let fx = Fixture::new(&["run-a", "run-b"]);
        for run in ["run-a", "run-b"] {
            fx.edit(run, SHARED);
            git(&fx.worktree(run), &["commit", "-q", "-am", run]);
        }
        let worktree = fx.worktree("run-a");
        for step in [
            vec!["checkout", "-q", "-b", "my-own-branch"],
            vec!["checkout", "-q", "int-run-a"],
            vec!["branch", "-m", "renamed-by-the-worker"],
            vec!["reflog", "expire", "--expire=now", "--all"],
        ] {
            git(&worktree, &step);
            let inbox = ConflictInbox::new(watch::channel(0).0);
            inbox.refresh(&fx.board());
            assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")], "{step:?}");
        }

        let log = fx.repo().join(".git/logs/refs/heads/int-run-b");
        for broken in [format!("{} \n", "0".repeat(40)), "0 not-hex\n".to_string()] {
            fs::write(&log, &broken).expect("break log");
            let inbox = ConflictInbox::new(watch::channel(0).0);
            inbox.refresh(&fx.board());
            assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")], "{broken:?}");
        }

        git(&worktree, &["checkout", "-q", "--detach"]);
        git(&worktree, &["branch", "int-run-a"]);
        let head = git(&worktree, &["rev-parse", "HEAD"]);
        let made_again =
            fs::read_to_string(fx.repo().join(".git/logs/refs/heads/int-run-a")).expect("read log");
        assert!(made_again.contains(&head), "{made_again}");
        for board in [fx.board(), fx.board_without_start_commits(&[])] {
            let inbox = ConflictInbox::new(watch::channel(0).0);
            inbox.refresh(&board);
            assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")]);
        }
    }

    #[tokio::test]
    async fn start_commits_come_from_af_and_are_read_once_per_run() {
        let mut fx = Fixture::new(&[]);
        let repo = fx.repo();
        git(&repo, &["branch", "old-feature"]);
        fs::write(repo.join(SHARED), "pub fn moved_on() {}\n").expect("advance main");
        git(&repo, &["commit", "-q", "-am", "main moves on"]);
        git(&repo, &["checkout", "-q", "old-feature"]);
        fx.start_run("run-a");
        fx.start_run("run-b");
        fake_retro::install(&fx.base);
        let board = fx.board_without_start_commits(&[]);

        let inbox = ConflictInbox::new(watch::channel(0).0);
        inbox.refresh(&with_start_commits(&fx.base, board.clone()).await);
        assert_eq!(ids(&inbox), vec![id("run-a"), id("run-b")]);

        fake_retro::answer_base(&fx.base, &fx.started_at["run-a"]);
        for _ in 0..2 {
            inbox.refresh(&with_start_commits(&fx.base, board.clone()).await);
            assert_eq!(ids(&inbox), Vec::<String>::new());
        }
        assert_eq!(fake_retro::calls(&fx.base).len(), 4);
    }

    #[test]
    fn changes_merged_from_the_remote_default_branch_do_not_make_a_conflict() {
        let fx = Fixture::new(&["run-a", "run-b"]);
        let repo = fx.repo();
        let remote = fx.base.join("remote");
        let remote_path = remote.display().to_string();
        git(&repo, &["clone", "-q", ".", &remote_path]);
        git(&remote, &["config", "user.name", "Test"]);
        git(&remote, &["config", "user.email", "test@example.com"]);
        fs::write(remote.join("src/other.rs"), "pub fn newer() {}\n").expect("advance remote");
        git(&remote, &["commit", "-q", "-am", "remote moves on"]);
        git(&repo, &["remote", "add", "origin", &remote_path]);
        git(&repo, &["fetch", "-q", "origin"]);
        git(&repo, &["remote", "set-head", "origin", "main"]);
        for run in ["run-a", "run-b"] {
            fx.edit(run, &format!("src/{run}.rs"));
            git(&fx.worktree(run), &["add", "."]);
            git(&fx.worktree(run), &["commit", "-q", "-m", run]);
            git(
                &fx.worktree(run),
                &["merge", "-q", "--no-edit", "origin/main"],
            );
        }
        let inbox = ConflictInbox::new(watch::channel(0).0);
        inbox.refresh(&fx.board());
        assert_eq!(ids(&inbox), Vec::<String>::new());

        fx.edit("run-a", SHARED);
        fx.edit("run-b", SHARED);
        inbox.refresh(&fx.board());
        let items = inbox.items();
        assert_eq!(items.len(), 2);
        let resolution = items[0].resolution.as_ref().expect("resolution");
        assert_eq!(resolution["af"]["overlappingPaths"], json!([SHARED]));
    }

    #[test]
    fn harness_folders_and_system_files_do_not_count_as_the_same_file() {
        let fx = Fixture::new(&["run-a", "run-b"]);
        for run in ["run-a", "run-b"] {
            fx.edit(run, ".claude/settings.json");
            fx.edit(run, "src/.DS_Store");
        }
        let inbox = ConflictInbox::new(watch::channel(0).0);
        inbox.refresh(&fx.board());
        assert_eq!(ids(&inbox), Vec::<String>::new());
    }
}
