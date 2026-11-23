use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_core::ledger::sha256_hex;
use serde_json::{Value, json};

const LEGACY_COMPONENT: &str = "APP_TOKEN=synthetic-fixture-only";
static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

struct ProjectFixture {
    root: PathBuf,
    state: PathBuf,
    repo: PathBuf,
    id: String,
    history: Vec<u8>,
}

impl ProjectFixture {
    fn new() -> Self {
        let root = loop {
            let index = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("af-registry-cli-{}-{index}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path.canonicalize().unwrap(),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{error}"),
            }
        };
        let state = root.join("state");
        let repo = root.join("repo");
        fs::create_dir(&repo).unwrap();
        fs::create_dir(&state).unwrap();
        let git = Command::new("git")
            .args(["init", "-q"])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(git.status.success(), "{git:?}");
        let common = repo.join(".git").canonicalize().unwrap();
        let id = project_id(&common);
        let mut fixture = Self {
            root,
            state,
            repo,
            id,
            history: Vec::new(),
        };
        let added = fixture.af(&fixture.repo, &fixture.state, &["project", "add"]);
        expect_status(&added, 0);
        assert_eq!(
            body(&added)["project"],
            json!({"id": fixture.id, "path": fixture.repo})
        );
        fixture.history = fs::read(fixture.state.join("control.jsonl")).unwrap();
        fixture
    }

    fn af(&self, cwd: &Path, state: &Path, args: &[&str]) -> Output {
        let output = Command::new(env!("CARGO_BIN_EXE_af"))
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("AGENT_FLOW_STATE_ROOT", state)
            .current_dir(cwd)
            .output()
            .unwrap();
        for stream in [&output.stdout, &output.stderr] {
            assert!(
                !String::from_utf8_lossy(stream).contains(LEGACY_COMPONENT),
                "{output:?}"
            );
        }
        output
    }

    fn removal_record(&self) -> Value {
        let ledger = fs::read(self.state.join("control.jsonl")).unwrap();
        let added = ledger.strip_prefix(self.history.as_slice()).unwrap();
        let record: Value = serde_json::from_slice(added).unwrap();
        assert_eq!(record["type"], "project.removed");
        assert_eq!(record["payload"]["id"], self.id);
        assert_eq!(record["payload"]["path"], json!(self.repo));
        record
    }
}

impl Drop for ProjectFixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn project_id(common: &Path) -> String {
    sha256_hex(common.to_str().unwrap().as_bytes())[..12].to_owned()
}

fn expect_status(output: &Output, code: i32) {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
}

fn body(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn project_remove_clears_the_pin_and_can_be_retried() {
    let fixture = ProjectFixture::new();
    let output = fixture.af(
        &fixture.root,
        &fixture.state,
        &["project", "remove", &fixture.id],
    );
    expect_status(&output, 0);
    assert_eq!(
        body(&output),
        json!({"project": {"id": fixture.id, "path": fixture.repo}, "removed": true})
    );
    assert!(!fixture.repo.join(".git/agent-flow/project.json").exists());
    let removed = fixture.removal_record();
    assert_eq!(removed["seq"], 3);

    let retried = fixture.af(
        &fixture.root,
        &fixture.state,
        &["project", "remove", &fixture.id],
    );
    expect_status(&retried, 0);
    assert_eq!(fixture.removal_record(), removed);
    let listed = fixture.af(&fixture.root, &fixture.state, &["project", "list"]);
    expect_status(&listed, 0);
    assert_eq!(body(&listed)["projects"], json!([]));
}

#[test]
fn project_rebind_retires_the_prior_registration_after_a_move() {
    let fixture = ProjectFixture::new();
    let moved = fixture.root.join("moved");
    let destination = fixture.root.join("destination");
    fs::rename(&fixture.repo, &moved).unwrap();
    let output = fixture.af(
        &fixture.root,
        &destination,
        &["project", "add", "--rebind", moved.to_str().unwrap()],
    );
    expect_status(&output, 0);
    let id = project_id(&moved.join(".git"));
    assert_eq!(body(&output)["project"], json!({"id": id, "path": moved}));
    let pin: Value =
        serde_json::from_slice(&fs::read(moved.join(".git/agent-flow/project.json")).unwrap())
            .unwrap();
    assert_eq!(
        pin,
        json!({"schema": 1, "id": id, "state_root": destination})
    );
    assert_eq!(fixture.removal_record()["seq"], 3);
    let old = fixture.af(&fixture.root, &fixture.state, &["project", "list"]);
    expect_status(&old, 0);
    assert_eq!(body(&old)["projects"], json!([]));
    let new = fixture.af(&fixture.root, &destination, &["project", "list"]);
    expect_status(&new, 0);
    assert_eq!(body(&new)["projects"][0]["id"], id);
}

#[test]
fn reconcile_reports_registered_repository_errors_and_withholds_sensitive_arguments() {
    let fixture = ProjectFixture::new();
    let runs = fixture.repo.join(".git/agent-flow/runs");
    fs::create_dir(&runs).unwrap();
    let clean = fixture.af(&fixture.root, &fixture.state, &["reconcile", "--all"]);
    expect_status(&clean, 0);
    assert_eq!(body(&clean)["converged"], true);
    fs::remove_dir(&runs).unwrap();
    let target = fixture.root.join("runs-target");
    fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, &runs).unwrap();
    for (cwd, args) in [
        (fixture.root.as_path(), vec!["reconcile", "--all"]),
        (fixture.repo.as_path(), vec!["reconcile", "--all"]),
        (
            fixture.root.as_path(),
            vec!["--project", &fixture.id, "reconcile", "--all"],
        ),
    ] {
        let output = fixture.af(cwd, &fixture.state, &args);
        expect_status(&output, 4);
        let result = body(&output);
        assert_eq!(result["converged"], false);
        assert_eq!(result["pending"][0]["what"], "ledger_unreadable");
        assert!(
            result["pending"][0]["why"]
                .as_str()
                .unwrap()
                .starts_with("runs_dir:")
        );
    }
    fs::remove_file(&runs).unwrap();
    fs::write(&runs, b"not a directory").unwrap();
    let output = fixture.af(&fixture.repo, &fixture.state, &["reconcile", "--all"]);
    expect_status(&output, 2);
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("in_scope: cannot open runs directory")
    );
    let invalid = fixture.root.join("outside").join(LEGACY_COMPONENT);
    fs::create_dir_all(&invalid).unwrap();
    let output = fixture.af(
        &fixture.root,
        &fixture.state,
        &["--project", invalid.to_str().unwrap(), "reconcile", "--all"],
    );
    expect_status(&output, 2);
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
    let invalid = fixture.root.join("outside").join("Bearer\nabcdefghijk");
    fs::create_dir(&invalid).unwrap();
    for path in [&invalid, &invalid.join("missing")] {
        let output = fixture.af(
            &fixture.root,
            &fixture.state,
            &["--project", path.to_str().unwrap(), "reconcile", "--all"],
        );
        expect_status(&output, 2);
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("withheld") && !stderr.contains("abcdefghijk"),
            "{stderr}"
        );
    }
    assert_eq!(
        fs::read(fixture.state.join("control.jsonl")).unwrap(),
        fixture.history
    );
}
