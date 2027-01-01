//! `af gc [--apply]` — collection of controller records nothing reads any
//! more (design §6 `gc`, §32.x `feat/1b-install-maint`).
//!
//! In this release the only collected record is the binding log
//! `<common>/agent-flow/runs/<run>/bindings.jsonl` of an **ended** run: a
//! clean ledger whose tail is `run.done`/`run.aborted`, judged again under
//! the run's ledger lock (the bind hook refuses to append to an ended run
//! under the same lock). Every binding of such a run is not live, so no
//! projection reads it. Active runs (the durable judgement of install),
//! runs whose ledger cannot be verified and runs with a replaced path are
//! never touched; nothing else is removed. The default is a dry run.
//! An active run's superseded binding lines (earlier attempts) are counted
//! and kept, and lifecycle receipts are never stored (design §32.x
//! `feat/1b-multi` 4).
//!
//! Each collected item is one unlink re-proved under the lock, so a crash
//! anywhere leaves either the log or not: the next `gc --apply` converges
//! without a journal.

use std::io;
use std::path::Path;

use crate::fsutil::Root;
use crate::kitjson::Layout;
use crate::{active, fsutil, install, target};

pub const USAGE: &str = "usage: af gc [--apply]";

/// stdout, stderr and the exit code of one gc.
#[derive(Debug, Default)]
pub struct Outcome {
    pub stdout: String,
    pub stderr: String,
    pub code: u8,
}

impl Outcome {
    fn refuse(mut self, message: impl AsRef<str>) -> Outcome {
        self.stderr
            .push_str(&format!("af gc: {}\n", message.as_ref()));
        self.code = 2;
        self
    }
    fn say(&mut self, line: impl AsRef<str>) {
        self.stdout.push_str(line.as_ref());
        self.stdout.push('\n');
    }
}

/// `gc` arguments: `None` = usage error.
pub fn parse(args: &[&str]) -> Option<bool> {
    match args {
        [] => Some(false),
        ["--apply"] => Some(true),
        _ => None,
    }
}

/// The tail kind of a clean, ended ledger (`None` otherwise).
fn ended(common: &Path, run: &str) -> Option<String> {
    let path = common
        .join("agent-flow")
        .join("runs")
        .join(run)
        .join("ledger.jsonl");
    let bytes = fsutil::read_regular(&path).ok()??;
    let read = af_core::read(&bytes, run);
    if read.error.is_some() {
        return None;
    }
    let kind = read.ledger.records.last()?.kind.clone();
    (kind == "run.done" || kind == "run.aborted").then_some(kind)
}

/// The binding lines of an active run whose attempt is not the latest
/// reserved one (design §32.x `feat/1b-multi` 4: the `.superseded` bindings
/// of U1 — reported, never collected: owner, carried owner, host usage and
/// the spool's session set still read them). `None` = not countable.
fn superseded_lines(common: &Path, run: &str) -> Option<usize> {
    let dir = common.join("agent-flow").join("runs").join(run);
    let ledger = fsutil::read_regular(&dir.join("ledger.jsonl")).ok()??;
    let read = af_core::read(&ledger, run);
    if read.error.is_some() {
        return None;
    }
    let latest = af_boundary::binding::latest_attempt(&read.ledger.records).attempt;
    let log = fsutil::read_regular(&dir.join(af_boundary::binding::LOG)).ok()??;
    Some(
        log.split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok())
            .filter(|v| {
                v.get("attempt")
                    .and_then(serde_json::Value::as_u64)
                    .is_some_and(|a| a < latest)
            })
            .count(),
    )
}

/// Run one gc from `cwd`. `lock` takes the ledger lock of a run (held
/// while the returned guard lives).
pub fn gc<G>(cwd: &Path, apply: bool, lock: impl Fn(&Path, &str) -> io::Result<G>) -> Outcome {
    let mut out = Outcome::default();
    // Any checkout of the repository (§6 `gc`, 2026-11-02): gc writes only
    // the runtime root, so a session bound to a linked worktree — whose
    // boundary keeps its shell in that worktree — still reaches it.
    let (leader, common) = match target::resolve(None, cwd, None) {
        Ok(
            target::Target::Leader { leader, common }
            | target::Target::Linked { leader, common, .. },
        ) => (leader, common),
        Err(e) => return out.refuse(e),
    };
    let layout = Layout::new(&leader, &common);
    let root = match Root::open(&leader) {
        Ok(r) => r,
        Err(e) => return out.refuse(format!("{}: {e}", leader.display())),
    };
    // The install lease: no install, run creation or other gc meanwhile.
    let _lease = match install::take_lease(&root, &layout) {
        Ok(l) => l,
        Err(e) => return out.refuse(format!("{e} — nothing was removed")),
    };
    let runs = match active::runs(&leader, &layout.runtime()) {
        Ok(r) => r,
        Err(e) => {
            return out.refuse(format!(
                "cannot judge active runs: {e} — nothing was removed"
            ));
        }
    };
    let common_root = match Root::open(&common) {
        Ok(r) => r,
        Err(e) => return out.refuse(format!("{}: {e}", common.display())),
    };
    let mut collected = 0;
    for run in &runs {
        if run.active() {
            out.say(format!("kept: run {} (active)", run.run));
            if run.replaced.is_none()
                && let Some(n) = superseded_lines(&common, &run.run)
                && n > 0
            {
                out.say(format!(
                    "kept: {} (run {} active: {n} superseded binding lines of earlier attempts — the run still reads them)",
                    common
                        .join("agent-flow")
                        .join("runs")
                        .join(&run.run)
                        .join(af_boundary::binding::LOG)
                        .display(),
                    run.run
                ));
            }
            continue;
        }
        if run.damaged || run.tail.is_none() {
            out.say(format!("kept: run {} (ledger cannot be verified)", run.run));
            continue;
        }
        let rel = Path::new("agent-flow")
            .join("runs")
            .join(&run.run)
            .join(af_boundary::binding::LOG);
        let shown = common.join(&rel);
        let present = match std::fs::symlink_metadata(&shown) {
            Err(_) => continue,
            Ok(m) if !m.is_file() => {
                out.say(format!("kept: {} (not a regular file)", shown.display()));
                continue;
            }
            Ok(_) => true,
        };
        if !present {
            continue;
        }
        let Some(kind) = ended(&common, &run.run) else {
            out.say(format!("kept: run {} (ledger cannot be verified)", run.run));
            continue;
        };
        if !apply {
            out.say(format!(
                "would remove: {} (run {} ended: {kind})",
                shown.display(),
                run.run
            ));
            collected += 1;
            continue;
        }
        let _guard = match lock(&common, &run.run) {
            Ok(g) => g,
            Err(e) => {
                out.say(format!("kept: run {} (run lock: {e})", run.run));
                continue;
            }
        };
        // Judged again under the lock.
        let Some(kind) = ended(&common, &run.run) else {
            out.say(format!("kept: run {} (ledger cannot be verified)", run.run));
            continue;
        };
        match common_root.read(&rel) {
            Ok(Some(bytes)) => {
                if let Err(e) = common_root.remove_checked(&rel, &fsutil::sha256_hex(&bytes)) {
                    out.code = 1;
                    out.stderr.push_str(&format!(
                        "af gc: cannot remove {}: {e} (run `af gc --apply` again)\n",
                        shown.display()
                    ));
                    return out;
                }
                out.say(format!(
                    "removed: {} (run {} ended: {kind})",
                    shown.display(),
                    run.run
                ));
                collected += 1;
            }
            Ok(None) => {}
            Err(e) => out.say(format!("kept: {} ({e})", shown.display())),
        }
    }
    // Lifecycle receipts (#327) are never stored: nothing to collect.
    out.say("receipts: none stored (lifecycle receipts live only in the tool output)");
    out.say(if apply {
        format!("gc: removed {collected} binding log(s) of ended runs")
    } else {
        format!(
            "gc: {collected} binding log(s) of ended runs can be removed (dry run; pass --apply)"
        )
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::faults;
    use std::fs;
    use std::path::PathBuf;

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        crate::fsutil::faults::serial()
    }

    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("af-gc-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".git/objects")).unwrap();
        fs::create_dir_all(dir.join(".git/refs")).unwrap();
        fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::canonicalize(&dir).unwrap()
    }

    /// A sealed ledger whose last record is `tail` (`None` = a damaged one).
    fn ledger(run: &str, tail: Option<&str>) -> Vec<u8> {
        let Some(tail) = tail else {
            return b"{damaged\n".to_vec();
        };
        let rec = |kind: &str, payload: serde_json::Value| {
            serde_json::json!({"ts": "t", "type": kind, "run": run, "schema": 1,
                               "actor": {"kind": "controller"}, "payload": payload})
            .as_object()
            .unwrap()
            .clone()
        };
        let created = rec(
            "run.created",
            serde_json::json!({
                "kit_version": "v", "render_format": "r", "pricing_digest": "p",
                "prompt_protocol_digest": "q", "providers": [],
                "host_compat": {"host": "generic", "registered": false, "roles": []},
                "enforcement": "none", "integration_base_oid": "a",
                "cost": {"coverage": "controller_spawned_only"}}),
        );
        let mut bytes = af_core::ledger::seal_genesis(run, created).unwrap();
        let last = match tail {
            "run.done" => rec(tail, serde_json::json!({"sha": "a"})),
            "run.aborted" => rec(
                tail,
                serde_json::json!({
                    "authorized_by": {"kind": "human", "channel": "chat", "session_id": null, "turn_ref": null},
                    "recorded_by": {"kind": "controller"}}),
            ),
            other => rec(other, serde_json::json!({"reason": "io"})),
        };
        let line = af_core::seal_next(&bytes, run, last).unwrap();
        bytes.extend(line);
        bytes
    }

    fn add_run(leader: &Path, n: u8, tail: Option<&str>) -> (String, PathBuf) {
        let run = format!("0192f3a4-5b6c-7000-8000-0000000000{n:02}");
        let dir = leader.join(".git/agent-flow/runs").join(&run);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ledger.jsonl"), ledger(&run, tail)).unwrap();
        if tail.is_none() {
            fs::write(dir.join("aborted.json"), "{}").unwrap();
        }
        let log = dir.join("bindings.jsonl");
        fs::write(&log, b"{\"schema\":1}\n").unwrap();
        (run, log)
    }

    fn apply(leader: &Path) -> Outcome {
        let _serial = serial();
        gc(leader, true, |_, _| Ok(()))
    }

    #[test]
    fn gc_never_touches_active_or_unverifiable_runs() {
        let leader = repo("judge");
        let (_, done) = add_run(&leader, 1, Some("run.done"));
        let (_, aborted) = add_run(&leader, 2, Some("run.aborted"));
        let (active, live) = add_run(&leader, 3, Some("run.blocked"));
        let (damaged, kept) = add_run(&leader, 4, None);
        faults::arm(None);
        let dry = {
            let _serial = serial();
            gc(&leader, false, |_, _| Ok(()))
        };
        assert_eq!(dry.code, 0, "{}", dry.stderr);
        assert!(done.exists() && aborted.exists(), "a dry run removed");
        let out = apply(&leader);
        assert_eq!(out.code, 0, "{}", out.stderr);
        assert!(!done.exists() && !aborted.exists());
        assert!(live.exists() && kept.exists());
        assert!(out.stdout.contains(&format!("kept: run {active} (active)")));
        assert!(
            out.stdout
                .contains(&format!("kept: run {damaged} (ledger cannot be verified)"))
        );
        let refused = {
            let _serial = serial();
            gc(&leader, true, |_, _| -> io::Result<()> {
                Err(io::Error::other("held"))
            })
        };
        assert_eq!(refused.code, 0);
        fs::remove_dir_all(&leader).unwrap();
    }

    /// A crash before each durable mutation of `gc --apply`: the next one
    /// converges, and nothing but ended runs' binding logs is ever gone.
    #[test]
    fn every_gc_crash_point_converges_on_rerun() {
        let setup = |name: &str| {
            let leader = repo(name);
            let a = add_run(&leader, 1, Some("run.done")).1;
            let b = add_run(&leader, 2, Some("run.aborted")).1;
            let c = add_run(&leader, 3, Some("run.blocked")).1;
            fs::write(leader.join(".git/agent-flow/install.lock"), b"").unwrap();
            (leader, [a, b], c)
        };
        let (counting, _, _) = setup("gc-count");
        faults::arm(None);
        assert_eq!(apply(&counting).code, 0);
        let total = faults::count();
        assert!(total >= 2, "{total}");
        fs::remove_dir_all(&counting).unwrap();
        for n in 1..=total {
            let (leader, ended, live) = setup(&format!("gc-crash-{n}"));
            faults::arm(Some(n));
            assert_ne!(apply(&leader).code, 0, "crash point {n}");
            assert!(live.exists(), "crash point {n}");
            faults::arm(None);
            let again = apply(&leader);
            assert_eq!(again.code, 0, "crash point {n}: {}", again.stderr);
            assert!(ended.iter().all(|p| !p.exists()), "crash point {n}");
            assert!(live.exists(), "crash point {n}");
            for p in &ended {
                assert!(p.with_file_name("ledger.jsonl").exists(), "crash point {n}");
            }
            fs::remove_dir_all(&leader).unwrap();
        }
    }
}
