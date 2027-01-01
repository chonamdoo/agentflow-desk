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
        display_kit_path(from)
    )
}

pub(crate) fn display_kit_path(path: &Path) -> &str {
    path.to_str()
        .filter(|text| !af_core::secret::secret_shaped_path(text))
        .unwrap_or("path withheld")
}

/// The managed projection a host registration file holds now (design
/// §32.x `feat/1b-codex-omp-adapters`: one rule for the three hosts —
/// Claude and Codex compare their managed entries, OMP and Pi the bytes of
/// the generated extension). `Err` = the file is missing or unreadable.
/// A Claude row is read in the form it records (§32.x `feat/1b-multi` 1:
/// `registration: "shared"` = the portable entries of `.claude/settings.json`).
pub fn current_projection(
    host: &str,
    leader: &Path,
    binary: &Path,
) -> Result<(&'static str, Vec<Value>), String> {
    current_projection_as(host, false, leader, binary)
}

fn read_json(leader: &Path, file: &str) -> Option<Value> {
    crate::fsutil::read_regular(&leader.join(file))
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
}

fn current_projection_as(
    host: &str,
    shared: bool,
    leader: &Path,
    binary: &Path,
) -> Result<(&'static str, Vec<Value>), String> {
    let json = |spec: &'static claude::Spec| {
        let value = read_json(leader, spec.file)
            .ok_or_else(|| format!("{} is missing or not JSON", spec.file))?;
        Ok((
            spec.file,
            claude::managed_projection_for(spec, &value, binary),
        ))
    };
    match host {
        "claude" if shared => json(&claude::CLAUDE_SHARED),
        "claude" => json(&claude::CLAUDE),
        "codex" => json(&claude::CODEX),
        "agy" => {
            let value = read_json(leader, crate::agy::FILE)
                .ok_or_else(|| format!("{} is missing or not JSON", crate::agy::FILE))?;
            Ok((
                crate::agy::FILE,
                crate::agy::managed_projection(&value, binary),
            ))
        }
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

/// Whether a kit.json host row records the shared (portable) form.
pub fn is_shared(reg: &Value) -> bool {
    reg.get("registration").and_then(Value::as_str) == Some("shared")
}

/// The portable entries' post-substitution check (§32.x `feat/1b-multi` 1,
/// multi r1 §8): the leader link `.agent-flow/bin/af` must resolve to the
/// installed binary's inode — a byte-identical copy or another file is not it.
pub fn portable_link_problem(leader: &Path, binary: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let link = leader.join(claude::PORTABLE_LINK);
    let resolved = std::fs::metadata(&link);
    let installed = std::fs::metadata(binary);
    match (resolved, installed) {
        (Ok(a), Ok(b)) if a.dev() == b.dev() && a.ino() == b.ino() => None,
        _ => Some(format!(
            "{}: does not resolve to the installed binary (portable registration)",
            claude::PORTABLE_LINK
        )),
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
/// shares (#295; also `doctor`'s verifier). Empty = it matches. A Claude
/// row also checks that the other Claude file holds no managed entry (one
/// file per clone — two would run every hook twice) and, when shared, that
/// the portable link resolves to the installed inode.
pub fn registration_problems(host: &str, layout: &Layout, record: &KitRecord) -> Vec<String> {
    let Some(reg) = record.value["host_registrations"].get(host) else {
        return vec![format!("kit.json has no {host} registration record")];
    };
    let shared = host == "claude" && is_shared(reg);
    let recorded = reg.get("digest").and_then(Value::as_str).unwrap_or("");
    let binary = record.binary_path();
    let mut problems = match current_projection_as(host, shared, &layout.leader, &binary) {
        Err(e) => vec![e],
        Ok((file, projection)) if claude::projection_digest(&projection) != recorded => {
            vec![format!(
                "{file}: managed hook entries differ from the recorded registration"
            )]
        }
        Ok(_) => Vec::new(),
    };
    if host == "claude" {
        let other = if shared {
            &claude::CLAUDE
        } else {
            &claude::CLAUDE_SHARED
        };
        if let Some(value) = read_json(&layout.leader, other.file)
            && !claude::managed_projection_for(other, &value, &binary).is_empty()
        {
            problems.push(format!(
                "{}: also holds managed agent-flow hooks (the clone's Claude registration is {}) — every hook would run twice; run `af install` to repair",
                other.file,
                if shared { claude::SHARED_SETTINGS } else { claude::SETTINGS }
            ));
        }
        if shared && let Some(problem) = portable_link_problem(&layout.leader, &binary) {
            problems.push(problem);
        }
    }
    problems
}

/// The managed projection of the recorded Claude registration as it is now
/// (the form kit.json records); `None` without a Claude row or file.
pub fn claude_projection_now(leader: &Path, record: &KitRecord) -> Option<Vec<Value>> {
    let reg = record.value["host_registrations"].get("claude")?;
    current_projection_as("claude", is_shared(reg), leader, &record.binary_path())
        .ok()
        .map(|(_, p)| p)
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
            let records = (r.replaced.is_none() && r.io_error.is_none())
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
    if (state.tail.is_some() || state.io_error.is_some()) && lock_replaced(dir) {
        return json!({"class": "abort_only", "exits": ["abort"], "state": "runtime_replaced"});
    }
    let Some(decision) = &state.decision else {
        return Value::Null;
    };
    match af_core::recovery::of_decision(records.unwrap_or(&[]), decision) {
        None => Value::Null,
        Some((class, exits)) => {
            let mut out = json!({"class": class, "exits": exits});
            let records = records.unwrap_or(&[]);
            if let Some((tag, detail)) = managed_unknown_detail(
                af_core::recovery::managed_unknown_unproven(records),
                af_core::recovery::provider_closed(records),
                class == af_core::recovery::Class::AbortOnly,
                result_unread(records),
            ) {
                if tag {
                    out["state"] = json!("managed_unknown");
                }
                out["detail"] = json!(detail);
            }
            if *decision == af_core::Decision::Blocked(af_core::Blocked::LedgerCorrupt) {
                out["state"] = json!("ledger_corrupt");
            }
            if let Some(err) = &state.io_error
                && out.get("detail").is_none()
            {
                out["detail"] = json!(format!(
                    "cannot read ledger ({err}); fix the permissions or device error and re-run `af status` or `af continue --run {}`",
                    state.run
                ));
            }
            out
        }
    }
}

/// A single managed attempt the collector closed `task.failed{cause: unknown}`
/// (the boot changed after its stop receipt; its result was never read).
fn result_unread(records: &[af_core::ledger::Record]) -> bool {
    use af_core::record::Payload;
    use af_core::taxonomy::FailedCause;
    let fans_out = af_core::next::fold(records).graph().is_some_and(|g| {
        g.graph
            .nodes
            .iter()
            .any(|n| n.kind == af_core::graph::Kind::FanOut)
    });
    !fans_out
        && records.iter().any(
            |r| matches!(&r.payload, Payload::TaskFailed(f) if f.cause == FailedCause::Unknown),
        )
        && records
            .iter()
            .any(|r| matches!(r.payload, Payload::ManagedAllocated(_)))
}

/// The `recovery.state` tag and `recovery.detail` of a run with a generation
/// the controller cannot advance (proposal parallel-fanout §10.5): `unproven` —
/// a stop authority nobody proved, or the bounded generation is exhausted (the
/// single managed path's own state, tagged whatever block the run shows, as
/// before the fan-out rules); `provider` — a branch a worker's provider error
/// closed Unknown (its stop is proven). The class and exits are the shown
/// block's own; a closed branch is named in the detail, and tagged only when
/// the recovery is abort-only (`unknown_unresolved`).
fn managed_unknown_detail(
    unproven: bool,
    provider: bool,
    abort_only: bool,
    unread: bool,
) -> Option<(bool, String)> {
    let unproven_text = if unread && !provider {
        // The stop is proven; the collector closed the attempt without
        // reading the generation because the boot epoch changed.
        "the worker's result was not read: the boot changed after its stop was recorded, so the collector closed the attempt (task.failed, cause unknown) without reading the generation (the stop is proven; the generation is preserved); abort preserves generation and owner; abort is not stop or cleanup proof"
    } else {
        "managed stop authority is unproven or the bounded generation is exhausted; abort preserves generation and owner; abort is not stop or cleanup proof"
    };
    let provider_text = "a branch worker's provider error closed its generation as unknown (that stop is proven; no automatic provider retry of a worker exists); unless a SPEC or plan revision gives the branch a new attempt (or drops it), the run ends at unknown_unresolved, where abort is the only exit";
    match (unproven, provider) {
        (true, true) => Some((true, format!("{provider_text}; also {unproven_text}"))),
        (true, false) => Some((true, unproven_text.to_owned())),
        (false, true) => Some((abort_only, provider_text.to_owned())),
        (false, false) => None,
    }
}

#[cfg(test)]
mod managed_unknown_detail_tests {
    use super::managed_unknown_detail;

    #[test]
    fn each_cause_is_named_and_none_hides_another() {
        let (tag, both) = managed_unknown_detail(true, true, true, false).unwrap();
        assert!(tag);
        assert!(
            both.contains("provider error closed its generation")
                && both.contains("also managed stop authority is unproven"),
            "{both}"
        );
        let (tag, provider) = managed_unknown_detail(false, true, true, false).unwrap();
        assert!(
            tag && provider.contains("that stop is proven") && !provider.contains("unproven"),
            "{provider}"
        );
        let (tag, unproven) = managed_unknown_detail(true, false, true, false).unwrap();
        assert!(
            tag && unproven.starts_with("managed stop authority is unproven")
                && !unproven.contains("provider error"),
            "{unproven}"
        );
    }

    #[test]
    fn an_unproven_stop_keeps_its_state_beside_any_block_as_the_single_path_always_had() {
        let (tag, text) = managed_unknown_detail(true, false, false, false).unwrap();
        assert!(
            tag && text.starts_with("managed stop authority is unproven"),
            "{text}"
        );
    }

    #[test]
    fn a_closed_branch_beside_another_block_is_detailed_without_the_tag_and_says_what_releases_it()
    {
        let (tag, text) = managed_unknown_detail(false, true, false, false).unwrap();
        assert!(
            !tag && text.contains(
                "unless a SPEC or plan revision gives the branch a new attempt (or drops it)"
            ),
            "{text}"
        );
        assert_eq!(managed_unknown_detail(false, false, true, false), None);
        assert_eq!(managed_unknown_detail(false, false, false, false), None);
    }
}

#[cfg(test)]
mod portable_tests {
    use super::*;

    /// §32.x feat/1b-multi 1: the portable link resolves to the installed
    /// inode — a byte-identical copy, another file or no link is not it.
    #[test]
    fn the_portable_link_must_resolve_to_the_installed_inode() {
        let dir = std::env::temp_dir().join(format!("af-portable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".agent-flow/bin")).unwrap();
        let binary = dir.join("kit-af");
        std::fs::write(&binary, b"af").unwrap();
        let link = dir.join(claude::PORTABLE_LINK);
        assert!(portable_link_problem(&dir, &binary).is_some(), "no link");
        std::os::unix::fs::symlink(&binary, &link).unwrap();
        assert_eq!(portable_link_problem(&dir, &binary), None);
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, b"af").unwrap();
        assert!(portable_link_problem(&dir, &binary).is_some(), "a copy");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_classifies_ledger_io_error_as_resume_closed_without_corrupt_state() {
        let dir = std::env::temp_dir().join(format!("af-status-io-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let io_state = active::RunState {
            run: "0194b8c0-1234-7000-8000-000000000145".into(),
            claim: true,
            tail: None,
            damaged: false,
            io_error: Some("Permission denied (os error 13)".into()),
            abort_marker: false,
            decision: Some(af_core::Decision::Blocked(af_core::Blocked::Io)),
            replaced: None,
        };
        let rec = recovery(&io_state, None, &dir);
        assert_eq!(rec["class"], json!("resume_closed"));
        assert_eq!(rec["exits"], json!(["env", "continue"]));
        assert!(rec.get("state").is_none());
        let detail = rec["detail"].as_str().unwrap();
        assert!(detail.contains("Permission denied") && detail.contains(&io_state.run));

        let mut marker_state = io_state.clone();
        marker_state.abort_marker = true;
        assert_eq!(recovery(&marker_state, None, &dir), Value::Null);

        let corrupt_state = active::RunState {
            run: io_state.run.clone(),
            claim: false,
            tail: Some(String::new()),
            damaged: true,
            io_error: None,
            abort_marker: false,
            decision: Some(af_core::Decision::Blocked(af_core::Blocked::LedgerCorrupt)),
            replaced: None,
        };
        assert_eq!(
            recovery(&corrupt_state, None, &dir),
            json!({"class": "abort_only", "exits": ["abort"], "state": "ledger_corrupt"})
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
