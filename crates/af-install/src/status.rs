//! `af status` — read-only report of the installation and the runs
//! (design §6 `status`: no writes, no observation facts; §14.1: it also
//! runs from the origin when the installation is missing or damaged,
//! reading only the runtime root).
//!
//! The run projection of the start PR (claims, bindings, `next_command`)
//! extends this report; this stage reports the install state, the hook
//! integrity surface (`hook_integrity`, §14.1 v2.10.4), the state root
//! judgement and each run's ledger Decision.

use std::path::Path;

use serde_json::{Value, json};

use crate::kitjson::{Installed, KitRecord, Layout};
use crate::{active, claude, extension, kitjson, launcher, state_root, target};

/// The guidance for a moved repository (§14.1 v2.10.15 R2): a re-pin by
/// install, never a file edit.
pub fn moved(from: &Path) -> String {
    format!(
        "moved: the repository moved from {} — run `af install` here (origin) to re-pin; abort an active run first",
        from.display()
    )
}

/// The managed projection a host registration file holds now (design
/// §32.x `feat/1b-codex-omp-adapters`: one rule for the three hosts —
/// Claude and Codex compare their managed entries, OMP and Pi the bytes of
/// the generated extension). `Err` = the file is missing or unreadable.
pub fn current_projection(
    host: &str,
    leader: &Path,
    binary: &Path,
) -> Result<(&'static str, Vec<Value>), String> {
    let json = |spec: &'static claude::Spec| {
        let value = crate::fsutil::read_regular(&leader.join(spec.file))
            .ok()
            .flatten()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .ok_or_else(|| format!("{} is missing or not JSON", spec.file))?;
        Ok((
            spec.file,
            claude::managed_projection_for(spec, &value, binary),
        ))
    };
    match host {
        "claude" => json(&claude::CLAUDE),
        "codex" => json(&claude::CODEX),
        "omp" | "pi" => {
            let file = extension::file_of(host).expect("extension host");
            let bytes = crate::fsutil::read_regular(&leader.join(file))
                .ok()
                .flatten()
                .ok_or_else(|| format!("{file} is missing or not a regular file"))?;
            Ok((file, extension::projection(file, Some(&bytes))))
        }
        other => Err(format!("unknown host registration {other:?}")),
    }
}

/// Why the registered hooks cannot be trusted (empty = ok). Every host row
/// of `host_registrations` is checked the same way (#295 isomorphism).
pub fn hook_integrity(layout: &Layout, record: &KitRecord) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(from) = record.moved_from(layout) {
        problems.push(moved(&from));
    }
    if let Err(e) = launcher::verify_binary(record) {
        problems.push(format!("binary: {e}"));
    }
    if let Some(regs) = record.value["host_registrations"].as_object() {
        for host in regs.keys() {
            problems.extend(registration_problems(host, layout, record));
        }
    }
    problems
}

/// One host registration against its record — the single rule every host
/// shares (#295; also `doctor`'s verifier). Empty = it matches.
pub fn registration_problems(host: &str, layout: &Layout, record: &KitRecord) -> Vec<String> {
    let Some(reg) = record.value["host_registrations"].get(host) else {
        return vec![format!("kit.json has no {host} registration record")];
    };
    let recorded = reg.get("digest").and_then(Value::as_str).unwrap_or("");
    match current_projection(host, &layout.leader, &record.binary_path()) {
        Err(e) => vec![e],
        Ok((file, projection)) if claude::projection_digest(&projection) != recorded => {
            vec![format!(
                "{file}: managed hook entries differ from the recorded registration"
            )]
        }
        Ok(_) => Vec::new(),
    }
}

pub fn report(cwd: &Path, env: &state_root::Env) -> Result<Value, String> {
    let location = af_git::locate(cwd).map_err(|e| e.to_string())?;
    let common = location.common;
    let leader = target::leader_of(&common)
        .ok_or_else(|| format!("{}: unsupported repository layout", common.display()))?;
    let layout = Layout::new(&leader, &common);
    let recovering = std::fs::symlink_metadata(leader.join(crate::install::RECOVER)).is_ok();
    let (mut install, invocation) = match kitjson::read(&layout) {
        Installed::Missing => (
            json!({"state": "missing", "hook_integrity": null}),
            "origin",
        ),
        Installed::Damaged(detail) => (
            json!({"state": "damaged", "detail": detail,
                   "hook_integrity": {"state": "failed", "detail": ["kit.json is damaged"]}}),
            "origin",
        ),
        Installed::Present(record) => {
            let binary = match launcher::verify_binary(&record) {
                Ok(_) => "verified",
                Err(_) if !record.binary_path().exists() => "missing",
                Err(_) => "mismatch",
            };
            let journal = crate::install::read_journal(&layout);
            let receipt = crate::install::read_receipt(&layout);
            let pending = matches!(&journal, Ok(Some(j)) if !j.committed);
            let damaged = journal.is_err() || receipt.is_err();
            let state = if damaged {
                "damaged"
            } else if pending {
                "recovery_pending"
            } else {
                "installed"
            };
            let problems = hook_integrity(&layout, &record);
            let mut body = json!({
                "state": state,
                "generation": record.generation(),
                "version": record.version(),
                "binary": binary,
                "hook_integrity": if problems.is_empty() {
                    json!({"state": "ok"})
                } else {
                    json!({"state": "failed", "detail": problems})
                },
            });
            if let Ok(Some(j)) = &journal
                && pending
            {
                body["pending_generation"] = json!(j.generation);
            }
            if let (Err(e), _) | (_, Err(e)) = (&journal, &receipt) {
                body["detail"] = json!(e);
            }
            let invocation = if launcher::running_installed(&record) {
                "installed"
            } else {
                "origin"
            };
            (body, invocation)
        }
    };
    if recovering {
        install["state"] = json!("recovery_pending");
        install["recover"] = json!(true);
    }
    let state = match state_root::state_root(env) {
        Ok(path) => json!({"path": path.to_string_lossy()}),
        Err(error) => json!({"error": error}),
    };
    let states =
        active::runs(&leader, &layout.runtime()).map_err(|e| format!("cannot read runs: {e}"))?;
    // Nothing behind a replaced path component is read (G44).
    let run_ids: Vec<String> = states
        .iter()
        .filter(|r| r.replaced.is_none())
        .map(|r| r.run.clone())
        .collect();
    let bindings = af_boundary::binding::read_all(&common, &run_ids);
    let runs: Vec<Value> = states
        .into_iter()
        .map(|r| {
            // D-R5: the session bound to the run (a live binding), or none.
            let ledger = layout.runtime().join("runs").join(&r.run).join("ledger.jsonl");
            let records = r
                .replaced
                .is_none()
                .then(|| crate::fsutil::read_regular(&ledger).ok())
                .flatten()
                .flatten()
                .map(|bytes| af_core::read(&bytes, &r.run))
                .filter(|read| read.error.is_none())
                .map(|read| read.ledger.records);
            let run_bindings: Vec<_> = bindings.iter().filter(|b| b.run == r.run).cloned().collect();
            let bound = run_bindings
                .iter()
                .find(|b| {
                    af_boundary::binding::not_live(b, records.as_deref(), r.claim, &common, &run_bindings).is_none()
                })
                .map(|b| b.session_id.clone());
            let recovery = recovery(&r, records.as_deref(), &layout.runtime().join("runs").join(&r.run));
            let orphan = r.active() && r.claim && bound.is_none();
            let hint = orphan.then(|| {
                format!(
                    "no session is bound to this run — continue it from a new session \
                     (`af continue --worktree int-{0}`) or end it: `af abort --run {0}`",
                    r.run
                )
            });
            json!({
                "bound_session": bound,
                "orphan": orphan,
                "hint": hint,
                "run": r.run,
                "active": r.active(),
                "claim": r.claim,
                "stale_claim": r.stale_claim(),
                "tail": r.tail,
                "abort_marker": r.abort_marker,
                "decision": r.decision.map(|d| serde_json::to_value(d).expect("Decision serialises")),
                "recovery": recovery,
            })
        })
        .collect();
    Ok(json!({
        "root": {"leader": leader.to_string_lossy(), "common_dir": common.to_string_lossy()},
        "install": install,
        "invocation": invocation,
        "state_root": state,
        "runs": runs,
    }))
}

/// Whether the run lock names two inodes (or a non-file): a replaced
/// runtime (design G44, §32.x PR 15) — judged without taking the lock.
pub fn lock_replaced(run_dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let lock = std::fs::symlink_metadata(run_dir.join("ledger.lock"));
    let anchor = std::fs::symlink_metadata(run_dir.join("ledger.lock.anchor"));
    match (lock, anchor) {
        (Ok(a), Ok(b)) => {
            !(a.file_type().is_file()
                && b.file_type().is_file()
                && a.dev() == b.dev()
                && a.ino() == b.ino())
        }
        // One name: an interrupted initialisation (resume-closed) unless it
        // is no regular file.
        (Ok(one), Err(_)) | (Err(_), Ok(one)) => !one.file_type().is_file(),
        (Err(_), Err(_)) => false,
    }
}

/// `runs[].recovery{class, exits, state?}` (design §32.x PR 15): display of
/// the INV-9 class of an active run's state, `null` otherwise.
fn recovery(
    state: &active::RunState,
    records: Option<&[af_core::ledger::Record]>,
    dir: &Path,
) -> Value {
    if let Some(replaced) = &state.replaced {
        return json!({"class": "abort_only", "exits": ["abort"], "state": "runtime_replaced",
                      "detail": replaced.detail(&state.run)});
    }
    if !state.active() {
        return Value::Null;
    }
    if state.tail.is_some() && lock_replaced(dir) {
        return json!({"class": "abort_only", "exits": ["abort"], "state": "runtime_replaced"});
    }
    let Some(decision) = &state.decision else {
        return Value::Null;
    };
    match af_core::recovery::of_decision(records.unwrap_or(&[]), decision) {
        None => Value::Null,
        Some((class, exits)) => {
            let mut out = json!({"class": class, "exits": exits});
            if *decision == af_core::Decision::Blocked(af_core::Blocked::LedgerCorrupt) {
                out["state"] = json!("ledger_corrupt");
            }
            out
        }
    }
}
