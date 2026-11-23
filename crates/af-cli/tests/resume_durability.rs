use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use af_core::ledger::seal_genesis;
use serde_json::{Map, Value, json};

const RUN: &str = "0192f3a4-5b6c-7000-8000-000000000078";

struct Repo(PathBuf);

impl Repo {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("af-resume-{}-{stamp}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let repo = Self(path);
        let output = Command::new("/usr/bin/git")
            .args(["init", "-q"])
            .current_dir(&repo.0)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &repo.0)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        repo
    }

    fn af(&self, verb: &str, failed_sync: bool, extra: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_af"));
        cmd.args([verb, "--run", RUN])
            .args(extra)
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.0)
            .env("AGENT_FLOW_STATE_ROOT", self.0.join("state"))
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

fn record(kind: &str, payload: Value) -> Map<String, Value> {
    json!({
        "run": RUN,
        "schema": af_core::record::SCHEMA,
        "ts": "2026-11-23T00:00:00Z",
        "actor": {"kind": "controller", "user": {"uid": rustix::process::getuid().as_raw()}},
        "type": kind,
        "payload": payload,
    })
    .as_object()
    .unwrap()
    .clone()
}

#[test]
fn reconcile_confirms_published_resume_without_replacing_its_reservation() {
    let repo = Repo::new();
    let run_dir = repo.0.join(".git/agent-flow/runs").join(RUN);
    fs::create_dir_all(&run_dir).unwrap();
    let ledger = run_dir.join("ledger.jsonl");
    let mut paused = seal_genesis(
        RUN,
        record(
            "run.created",
            json!({
                "kit_version": "v",
                "render_format": "r",
                "pricing_digest": "p",
                "prompt_protocol_digest": "q",
                "providers": [],
                "host_compat": {"host": "generic", "registered": false, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "aaaa",
                "cost": {"coverage": "controller_spawned_only"},
            }),
        ),
    )
    .unwrap();
    let mut reserved = record(
        "attempt.reserved",
        json!({"task": "t1", "attempt": 1, "nonce": "fixture", "cause": "initial"}),
    );
    reserved.insert("task".into(), json!("t1"));
    reserved.insert("attempt".into(), json!(1));
    for fact in [reserved, record("run.paused", json!({"cause": "user"}))] {
        let line = af_core::seal_next(&paused, RUN, fact).unwrap();
        paused.extend_from_slice(&line);
    }
    fs::write(&ledger, &paused).unwrap();

    let resume = repo.af("resume", true, &[]);
    assert_eq!(resume.status.code(), Some(4), "{resume:?}");
    let report: Value = serde_json::from_slice(&resume.stdout).unwrap();
    assert_eq!(report["accepted"], true);
    assert_eq!(report["attempt"], 2);
    assert_eq!(report["pending"][0]["what"], "resume_durability");
    assert_eq!(report["recovery"], json!(["reconcile"]));
    assert!(
        report["pending"][0]["why"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert_eq!(report["next_command"], format!("af reconcile --run {RUN}"));
    let published = fs::read(&ledger).unwrap();
    assert!(published.starts_with(&paused));
    let read = af_core::read(&published, RUN);
    assert!(read.error.is_none(), "{:?}", read.error);
    let records = &read.ledger.records;
    assert_eq!(records.len(), 5);
    assert_eq!(records[3].kind, "run.resumed");
    let reservation = af_core::next::session_reserved(records).unwrap();
    assert_eq!(reservation.cause, af_core::record::AttemptCause::Resume);
    assert_eq!(reservation.attempt, 2);
    assert_eq!(reservation.supersedes_attempt, Some(1));

    let lock = fs::OpenOptions::new()
        .write(true)
        .open(run_dir.join("ledger.lock"))
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    let locked = repo.af("reconcile", false, &["--timeout", "1"]);
    assert_eq!(locked.status.code(), Some(4), "{locked:?}");
    let report: Value = serde_json::from_slice(&locked.stdout).unwrap();
    assert_eq!(report["pending"][0]["what"], "lock_holder");
    drop(lock);

    let failed = repo.af("reconcile", true, &[]);
    assert_eq!(failed.status.code(), Some(4), "{failed:?}");
    let report: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(report["pending"][0]["what"], "resume_durability");
    assert_eq!(fs::read(&ledger).unwrap(), published);

    let reconciled = repo.af("reconcile", false, &[]);
    assert_eq!(reconciled.status.code(), Some(0), "{reconciled:?}");
    let report: Value = serde_json::from_slice(&reconciled.stdout).unwrap();
    assert_eq!(report["done"], json!(["resume_durability"]));
    assert_eq!(fs::read(&ledger).unwrap(), published);

    let conflict = repo.af("resume", false, &[]);
    assert_eq!(conflict.status.code(), Some(2), "{conflict:?}");
    assert!(conflict.stderr.starts_with(b"af: conflict_state:"));
    assert_eq!(fs::read(&ledger).unwrap(), published);
}
