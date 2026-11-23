#![cfg(feature = "test-seams")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

struct Repo(PathBuf);

impl Repo {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("af-resume-{}-{stamp}", std::process::id()));
        let repo = Self(path);
        fs::create_dir_all(repo.0.join("leader")).unwrap();
        fs::create_dir(repo.0.join("home")).unwrap();
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "--allow-empty",
            "-qm",
            "fixture",
        ]);
        let installed = repo.af(&["install", "--ci"], false);
        assert!(installed.status.success(), "{installed:?}");
        repo
    }

    fn command(&self, binary: &str) -> Command {
        let mut cmd = Command::new(binary);
        cmd.current_dir(self.0.join("leader"))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.0.join("home"))
            .env("AGENT_FLOW_STATE_ROOT", self.0.join("state"));
        cmd
    }

    fn git(&self, args: &[&str]) {
        let output = self.command("/usr/bin/git").args(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    fn af(&self, args: &[&str], failed_sync: bool) -> Output {
        let mut cmd = self.command(env!("CARGO_BIN_EXE_af"));
        cmd.args(args)
            .env("AF_HUMAN_SURFACE", "1")
            .env("AF_TEST_DISABLE", "sweep,guard,timer");
        if failed_sync {
            cmd.env("AF_TEST_COMMAND_FAULT", "after_rename");
        }
        cmd.output().unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn reconcile_confirms_published_resume_without_replacing_its_reservation() {
    let repo = Repo::new();
    let spec = repo.0.join("spec.md");
    fs::write(&spec, "- S1: adds a flag (verify: test test_flag)\n").unwrap();
    let started = repo.af(
        &[
            "start",
            "--composition",
            "core-stage1",
            "--spec",
            spec.to_str().unwrap(),
        ],
        false,
    );
    assert!(started.status.success(), "{started:?}");
    let start: Value =
        serde_json::from_slice(started.stdout.split(|&byte| byte == b'\n').next().unwrap())
            .unwrap();
    let run = start["run"].as_str().unwrap();
    let run_dir = repo.0.join("leader/.git/agent-flow/runs").join(run);
    let ledger = run_dir.join("ledger.jsonl");
    let initial = fs::read(&ledger).unwrap();

    let pause = repo.af(&["pause", "--run", run], true);
    assert_eq!(pause.status.code(), Some(4), "{pause:?}");
    let report: Value = serde_json::from_slice(&pause.stdout).unwrap();
    assert_eq!(report["accepted"], true);
    assert_eq!(report["state"], "paused");
    assert_eq!(report["pending"][0]["what"], "pause_durability");
    assert_eq!(report["next_command"], format!("af reconcile --run {run}"));
    let paused = fs::read(&ledger).unwrap();
    assert!(paused.starts_with(&initial));
    let read = af_core::read(&paused, run);
    assert!(read.error.is_none(), "{:?}", read.error);
    assert_eq!(read.ledger.records.last().unwrap().kind, "run.paused");
    let paused_count = read.ledger.records.len();
    let paused_attempt = af_core::next::session_reserved(&read.ledger.records)
        .unwrap()
        .attempt;
    let next_attempt = paused_attempt + 1;

    let reconcile = ["reconcile", "--run", run];
    let failed = repo.af(&reconcile, true);
    assert_eq!(failed.status.code(), Some(4), "{failed:?}");
    let report: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(report["converged"], false);
    assert_eq!(report["pending"][0]["what"], "pause_durability");
    assert_eq!(fs::read(&ledger).unwrap(), paused);
    let synced = repo.af(&reconcile, false);
    assert_eq!(synced.status.code(), Some(0), "{synced:?}");
    let report: Value = serde_json::from_slice(&synced.stdout).unwrap();
    assert_eq!(report["converged"], true);
    assert_eq!(fs::read(&ledger).unwrap(), paused);

    let resume = repo.af(&["resume", "--run", run], true);
    assert_eq!(resume.status.code(), Some(4), "{resume:?}");
    let report: Value = serde_json::from_slice(&resume.stdout).unwrap();
    assert_eq!(report["accepted"], true);
    assert_eq!(report["attempt"], next_attempt);
    assert_eq!(report["pending"][0]["what"], "resume_durability");
    assert_eq!(report["recovery"], json!(["next_af_call", "reconcile"]));
    assert!(
        report["pending"][0]["why"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert_eq!(report["next_command"], format!("af reconcile --run {run}"));
    let published = fs::read(&ledger).unwrap();
    assert!(published.starts_with(&paused));
    let read = af_core::read(&published, run);
    assert!(read.error.is_none(), "{:?}", read.error);
    let records = &read.ledger.records;
    assert_eq!(records.len(), paused_count + 2);
    assert_eq!(records[paused_count].kind, "run.resumed");
    let reservation = af_core::next::session_reserved(records).unwrap();
    assert_eq!(reservation.cause, af_core::record::AttemptCause::Resume);
    assert_eq!(reservation.attempt, next_attempt);
    assert_eq!(reservation.supersedes_attempt, Some(paused_attempt));

    let failed = repo.af(&reconcile, true);
    assert_eq!(failed.status.code(), Some(4), "{failed:?}");
    let report: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(report["pending"][0]["what"], "resume_durability");
    assert_eq!(fs::read(&ledger).unwrap(), published);

    let later = repo.af(&["continue", "--run", run], true);
    assert_eq!(later.status.code(), Some(1), "{later:?}");
    assert!(
        String::from_utf8_lossy(&later.stderr).contains("injected command directory sync failure"),
        "{later:?}"
    );
    let later_ledger = fs::read(&ledger).unwrap();
    assert!(later_ledger.starts_with(&published));
    assert!(later_ledger.len() > published.len(), "{later:?}");
    let read = af_core::read(&later_ledger, run);
    assert!(read.error.is_none(), "{:?}", read.error);
    assert_eq!(read.ledger.records.len(), paused_count + 3);
    assert_ne!(read.ledger.records.last().unwrap().kind, "attempt.reserved");

    let lock = fs::OpenOptions::new()
        .write(true)
        .open(run_dir.join("ledger.lock"))
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    let locked = repo.af(&["reconcile", "--run", run, "--timeout", "1"], false);
    assert_eq!(locked.status.code(), Some(4), "{locked:?}");
    let report: Value = serde_json::from_slice(&locked.stdout).unwrap();
    assert_eq!(report["pending"][0]["what"], "lock_holder");
    drop(lock);

    let failed = repo.af(&reconcile, true);
    assert_eq!(failed.status.code(), Some(4), "{failed:?}");
    let report: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(report["pending"][0]["what"], "resume_durability");
    assert_eq!(fs::read(&ledger).unwrap(), later_ledger);

    let reconciled = repo.af(&reconcile, false);
    assert_eq!(reconciled.status.code(), Some(0), "{reconciled:?}");
    let report: Value = serde_json::from_slice(&reconciled.stdout).unwrap();
    assert_eq!(report["done"], json!(["resume_durability"]));
    assert_eq!(fs::read(&ledger).unwrap(), later_ledger);

    let repeated = repo.af(&reconcile, false);
    assert_eq!(repeated.status.code(), Some(0), "{repeated:?}");
    assert_eq!(fs::read(&ledger).unwrap(), later_ledger);

    let conflict = repo.af(&["resume", "--run", run], false);
    assert_eq!(conflict.status.code(), Some(2), "{conflict:?}");
    assert!(conflict.stderr.starts_with(b"af: conflict_state:"));
    assert_eq!(fs::read(&ledger).unwrap(), later_ledger);
}
