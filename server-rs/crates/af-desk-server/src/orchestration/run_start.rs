use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use futures_util::stream::{FuturesUnordered, StreamExt};
use serde_json::Value;
use tokio::sync::{OnceCell, Semaphore};

use crate::features::af_cli::cli::{AfCallKind, AfInvokeOptions, invoke_af_with_options};

const READ_LIMIT: Duration = Duration::from_secs(5);
const READS_AT_ONCE: usize = 4;

pub type ProjectRun = (PathBuf, String);
type StartCell = Arc<OnceCell<String>>;

static START_COMMITS: LazyLock<Mutex<HashMap<ProjectRun, StartCell>>> =
    LazyLock::new(Mutex::default);

fn start_cell((root, run_id): &ProjectRun) -> StartCell {
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
    let mut cells = START_COMMITS.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(cells.entry((root, run_id.clone())).or_default())
}

fn is_full_commit_id(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64)
        && oid.bytes().all(|b| b.is_ascii_hexdigit())
        && oid.bytes().any(|b| b != b'0')
}

fn start_commit_in_report(report: &str, run_id: &str) -> Option<String> {
    let report: Value = serde_json::from_str(report.trim()).ok()?;
    let [run] = report.get("runs")?.as_array()?.as_slice() else {
        return None;
    };
    if run.get("run")?.as_str()? != run_id {
        return None;
    }
    let oid = run.get("base_sha")?.as_str()?;
    is_full_commit_id(oid).then(|| oid.to_string())
}

async fn read_start_commit(data_dir: &Path, (root, run_id): &ProjectRun) -> Option<String> {
    let argv = ["retro", "--run", run_id.as_str(), "--json"].map(String::from);
    let out = invoke_af_with_options(AfInvokeOptions {
        home_dir: data_dir,
        cwd: root,
        argv: &argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: Some(READ_LIMIT),
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await
    .ok()?;
    if out.timed_out || out.code != Some(0) {
        return None;
    }
    start_commit_in_report(&out.stdout, run_id)
}

async fn fill_cell(
    data_dir: &Path,
    slots: &Semaphore,
    run: ProjectRun,
    cell: StartCell,
) -> Option<(ProjectRun, String)> {
    let _slot = slots.acquire().await.ok()?;
    let oid = cell
        .get_or_try_init(|| async { read_start_commit(data_dir, &run).await.ok_or(()) })
        .await
        .ok()?
        .clone();
    Some((run, oid))
}

async fn run_start_commits_within(
    data_dir: &Path,
    runs: Vec<ProjectRun>,
    limit: Duration,
) -> BTreeMap<ProjectRun, String> {
    let mut found = BTreeMap::new();
    let slots = Semaphore::new(READS_AT_ONCE);
    let mut reads = FuturesUnordered::new();
    for run in runs {
        let cell = start_cell(&run);
        if let Some(oid) = cell.get() {
            found.insert(run, oid.clone());
        } else {
            reads.push(fill_cell(data_dir, &slots, run, cell));
        }
    }
    let _ = tokio::time::timeout(limit, async {
        while let Some(read) = reads.next().await {
            found.extend(read);
        }
    })
    .await;
    found
}

pub async fn run_start_commits(
    data_dir: &Path,
    runs: Vec<ProjectRun>,
) -> BTreeMap<ProjectRun, String> {
    run_start_commits_within(data_dir, runs, READ_LIMIT).await
}

#[cfg(test)]
pub(crate) mod fake_retro {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use serde_json::json;

    pub(crate) fn install(data_dir: &Path) {
        let exe = data_dir.join("fake-af");
        let dir = data_dir.display();
        fs::write(
            &exe,
            format!(
                "#!/bin/sh\nif [ \"$1\" = state-root ]; then\n  printf '{{\"resolved\":\"{dir}/state-root\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\n[ \"$1\" = retro ] || exit 1\necho \"$*\" >> '{dir}/retro-calls'\n. '{dir}/retro-answer'\n"
            ),
        )
        .expect("write fake af");
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        fs::write(
            data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": exe.display().to_string() } }).to_string(),
        )
        .expect("write tools lock");
        answer(data_dir, "exit 2");
    }

    pub(crate) fn answer(data_dir: &Path, shell: &str) {
        fs::write(data_dir.join("retro-answer"), format!("{shell}\n")).expect("write answer");
    }

    pub(crate) fn answer_base(data_dir: &Path, base_sha: &str) {
        answer(
            data_dir,
            &format!(
                "printf '{{\"format\":\"af-retro/1\",\"runs\":[{{\"run\":\"%s\",\"base_sha\":\"{base_sha}\"}}]}}\\n' \"$3\""
            ),
        );
    }

    pub(crate) fn calls(data_dir: &Path) -> Vec<String> {
        fs::read_to_string(data_dir.join("retro-calls"))
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    const OID: &str = "1111111111111111111111111111111111111111";

    struct DataDir(PathBuf);

    impl DataDir {
        pub fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("af-run-start-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).expect("mkdir");
            fake_retro::install(&dir);
            Self(dir)
        }

        fn run(&self, run_id: &str) -> ProjectRun {
            (self.0.clone(), run_id.to_string())
        }
    }

    impl Drop for DataDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn a_run_is_read_once_even_when_two_callers_ask_together() {
        let dir = DataDir::new();
        fake_retro::answer_base(&dir.0, OID);
        let run = dir.run("run-a");
        let (first, second) = tokio::join!(
            run_start_commits(&dir.0, vec![run.clone(), run.clone()]),
            run_start_commits(&dir.0, vec![run.clone()]),
        );
        let again = run_start_commits(&dir.0, vec![run.clone()]).await;
        for found in [first, second, again] {
            assert_eq!(found.get(&run).map(String::as_str), Some(OID));
        }
        assert_eq!(fake_retro::calls(&dir.0), ["retro --run run-a --json"]);
    }

    #[tokio::test]
    async fn a_failed_read_is_not_remembered() {
        let dir = DataDir::new();
        let run = dir.run("run-a");
        assert!(
            run_start_commits(&dir.0, vec![run.clone()])
                .await
                .is_empty()
        );
        fake_retro::answer_base(&dir.0, OID);
        assert_eq!(
            run_start_commits(&dir.0, vec![run.clone()]).await,
            BTreeMap::from([(run, OID.to_string())])
        );
        assert_eq!(fake_retro::calls(&dir.0).len(), 2);
    }

    #[tokio::test]
    async fn a_slow_read_ends_at_the_limit_and_keeps_what_is_known() {
        let dir = DataDir::new();
        fake_retro::answer_base(&dir.0, OID);
        let known = dir.run("run-known");
        run_start_commits(&dir.0, vec![known.clone()]).await;
        fake_retro::answer(&dir.0, "exec sleep 30");
        let mut runs: Vec<ProjectRun> = (0..=READS_AT_ONCE)
            .map(|n| dir.run(&format!("run-{n}")))
            .collect();
        runs.push(known.clone());
        let asked = Instant::now();
        let found = run_start_commits_within(&dir.0, runs, Duration::from_millis(300)).await;
        assert!(asked.elapsed() < Duration::from_secs(15));
        assert_eq!(found, BTreeMap::from([(known, OID.to_string())]));
    }

    #[test]
    fn only_a_full_commit_id_of_the_asked_run_is_accepted() {
        let report = |run: &str, base: &str| {
            serde_json::json!({ "runs": [{ "run": run, "base_sha": base }] }).to_string()
        };
        assert_eq!(
            start_commit_in_report(&report("run-a", OID), "run-a").as_deref(),
            Some(OID)
        );
        for bad in [
            report("run-b", OID),
            report("run-a", "unknown"),
            report("run-a", "HEAD"),
            report("run-a", &OID[..12]),
            report("run-a", &"0".repeat(40)),
            report("run-a", &format!("{OID} ")),
            "{\"runs\":[]}".to_string(),
            "{\"runs\":[{\"run\":\"run-a\"}]}".to_string(),
            "{\"runs\":[{\"run\":\"run-a\",\"base_sha\":null}]}".to_string(),
            "not json".to_string(),
            String::new(),
        ] {
            assert_eq!(start_commit_in_report(&bad, "run-a"), None, "{bad}");
        }
    }
}
