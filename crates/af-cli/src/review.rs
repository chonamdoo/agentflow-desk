//! The controller review job (design §9 `evidence.review`·multi_review,
//! §13 (iv), §16.2, R14 (A2); §20.2 PR 12).
//!
//! On a `review` Decision (or the re-evaluated `blocked(review_unavailable)`)
//! `continue` runs every reviewer of the pool itself:
//!
//! 1. **Pool** — the provider CLIs the installation pinned (`kit.json`
//!    `providers.<name>{path, version, sha256}`) that have a launcher
//!    (`claude`, `codex`), narrowed by the pinned profile's
//!    `execution.reviewers` (#179: never expanded), and only when the
//!    Landlock backend is there (no unconfined fallback). Fewer than the
//!    node's `min_approvals` (≥ 2) launchable reviewers: each missing slot is
//!    an `evidence.review{verdict: unavailable}` fact, so `next()` blocks
//!    `review_unavailable` from the ledger alone (INV-1) and the next
//!    `continue` re-evaluates (resume-closed).
//! 2. **Checkout** — the reviewed sha materialized with a private index under
//!    the run's verify root (no worktree registration; live ws never read —
//!    `tree_hash = sha`).
//! 3. **Prompt** — the two-layer reviewer render ([`af_review::prompt`]) is
//!    written to the run directory, then `render.emitted{role: reviewer,
//!    delivery: guaranteed, channel: argv}` and `cost.call{kind: reviewer,
//!    status: incomplete}` are appended before the spawn.
//! 4. **Launch** — the launcher argv ([`af_review::launch`]) under the
//!    reviewer profile (`/` read; scratch and the provider state home
//!    write; `HOME` = that home), supervised (pgid, timeout, subreaper).
//! 5. **Facts** — one `evidence.review` per reviewer, judged by
//!    [`af_review::parse`] only when the process exited 0 by itself with its
//!    whole group gone and nothing escaped; otherwise `unavailable` (#33·
//!    #244·#246). The output is kept as `review/<seq>.txt` (a diagnostic copy:
//!    its failure changes nothing, #234); the ledger holds no argv.

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_core::graph::Kind;
use af_core::ledger::{Record, sha256_hex};
use af_core::record::{Payload, StackPin, VerifierKind};
use af_install::kitjson::KitRecord;
use af_review::launch::{self, Reviewer, Rule};
use af_review::parse::{self, Verdict};
use af_review::prompt;
use af_sandbox::{Backend, Limits, ReviewerPaths};
use serde_json::{Map, Value, json};

use crate::gitctl::{Ctl, Mode};
use crate::store::RunDir;
use crate::verify::{self, Context};
use crate::{VERSION, decl};

type Fail = (String, u8);

/// One reviewer's `(evidence.review, output, cost.call)`.
type Collected = (Map<String, Value>, Option<Vec<u8>>, Map<String, Value>);

/// The kit generalist angle (R14 V26: `review:<angle>` ∈ profile angles ∪
/// this one) and its template asset.
pub const GENERALIST: &str = "correctness";
const TEMPLATE: &str = "templates/_shared/review/correctness.md";
const SPEC_ARTIFACT: &str = ".agent-flow/spec.md";
const TIMEOUT: Duration = Duration::from_secs(1800);
const OUTPUT_LIMIT: usize = 1024 * 1024;
const PHASE: &str = "review";

/// A pinned provider CLI: `(name, path, version, sha256)`.
pub struct Pinned {
    pub name: String,
    pub path: PathBuf,
    pub version: String,
    pub sha256: String,
}

/// The provider CLIs the installation pinned (design §13 (iv)).
pub fn pinned(record: &KitRecord) -> Vec<Pinned> {
    let mut out = Vec::new();
    for name in launch::PROVIDERS {
        let Some(p) = record.value.get("providers").and_then(|p| p.get(name)) else {
            continue;
        };
        let (Some(path), Some(sha)) = (p["path"].as_str(), p["sha256"].as_str()) else {
            continue;
        };
        if !Path::new(path).is_absolute() {
            continue;
        }
        out.push(Pinned {
            name: name.to_owned(),
            path: PathBuf::from(path),
            version: p["version"].as_str().unwrap_or("").to_owned(),
            sha256: sha.to_owned(),
        });
    }
    out
}

/// The `execution.reviewers[]` rules of a resolved profile.
pub fn rules(profile: &Value) -> Vec<Rule> {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    profile["execution"]["reviewers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| Rule {
            phase: text(&r["match"]["phase"]),
            angle: text(&r["match"]["angle"]),
            candidates: r["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| {
                    Some(Reviewer {
                        provider: c["provider"].as_str()?.to_owned(),
                        model: text(&c["model"]),
                        effort: text(&c["effort"]),
                    })
                })
                .collect(),
        })
        .collect()
}

/// Whether the reviewer backend is there (test seam: §19 T3
/// `AF_TEST_CONTINUE_FAULT=sandbox_backend_absent`).
pub fn backend() -> Backend {
    if std::env::var("AF_TEST_CONTINUE_FAULT").is_ok_and(|v| v == "sandbox_backend_absent") {
        Backend::Unavailable { abi: None }
    } else {
        af_sandbox::probe()
    }
}

/// The launchable pool: pinned ∩ launchers ∩ declaration, empty without a
/// backend (§9: no unconfined fallback).
pub fn available(record: &KitRecord, profile: &Value, backend: Backend) -> Vec<Reviewer> {
    if !backend.is_available() {
        return Vec::new();
    }
    let pins = pinned(record);
    let names: Vec<&str> = pins.iter().map(|p| p.name.as_str()).collect();
    launch::pool(&names, &rules(profile), PHASE, GENERALIST)
}

/// The resolved profile of the run's first pinned stack (1a pins one).
fn run_profile(dir: &RunDir, records: &[Record]) -> Value {
    let pin: Option<StackPin> = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => b.profile.stacks.first().cloned(),
        _ => None,
    });
    let Some(pin) = pin else {
        return Value::Null;
    };
    let Some(bytes) = dir
        .read_in("bundle", &verify::profile_copy_name(&pin.id))
        .ok()
        .flatten()
    else {
        return Value::Null;
    };
    let Ok(copy) = serde_json::from_slice::<Value>(&bytes) else {
        return Value::Null;
    };
    match decl::resolve_copy(&pin.profile, &copy) {
        Ok(r) if r.digest == pin.digest => r.profile,
        _ => Value::Null,
    }
}

/// The review job of the current Decision: `(invocation, sha, min)`.
pub fn job(records: &[Record]) -> Option<(String, String, u64)> {
    let state = af_core::next::fold(records);
    let exp = state.graph()?;
    let inv = state.active()?;
    let node = exp.node(&inv.path)?;
    if node.kind != Kind::Review {
        return None;
    }
    let sha = records.iter().rev().find_map(|r| match &r.payload {
        Payload::EvidenceTree(t) => Some(t.sha.clone()),
        _ => None,
    })?;
    let min = node.param_u64("min_approvals").unwrap_or(2).max(2);
    Some((inv.id.clone(), sha, min))
}

fn verifier_line(kind: &VerifierKind, target: Option<&str>) -> String {
    let k = match kind {
        VerifierKind::Test => "test",
        VerifierKind::Symbol => "symbol",
        VerifierKind::Manual => "manual",
    };
    match target {
        Some(t) if *kind != VerifierKind::Manual => format!("{k} {t}"),
        _ => k.to_owned(),
    }
}

fn unavailable(sha: &str, reviewer: &str, prov: Value) -> Map<String, Value> {
    verify::rec(
        "evidence.review",
        json!({"sha": sha, "tree_hash": sha, "verdict": "unavailable", "reviewer": reviewer,
               "angle": GENERALIST, "provenance": prov}),
    )
}

fn empty_provenance(template_digest: &str) -> Value {
    json!({"provider_path": "", "provider_version": "", "provider_digest": "",
           "template_digest": template_digest, "render_format": af_core::render::RENDER_FORMAT,
           "managed_hooks_present": null})
}

fn file_sha(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(path).ok()?.read_to_end(&mut bytes).ok()?;
    Some(sha256_hex(&bytes))
}

/// Materialize `sha` into `checkout` with a private index (no worktree
/// registration, §7.1 v2.10.13).
fn materialize(
    ctl: &Ctl,
    leader: &Path,
    ctl_dir: &Path,
    checkout: &Path,
    sha: &str,
) -> Result<(), String> {
    fs::create_dir_all(checkout).map_err(|e| e.to_string())?;
    fs::create_dir_all(ctl_dir).map_err(|e| e.to_string())?;
    let index = ctl_dir.join("index-review");
    let _ = fs::remove_file(&index);
    let env = [("GIT_INDEX_FILE", index.as_path())];
    let run = |args: &[&str]| -> Result<(), String> {
        let (code, _, err) = ctl
            .run_with(leader, Mode::Observe, args, &env)
            .map_err(|e| e.to_string())?;
        if code == 0 {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&err).trim().to_owned())
        }
    };
    run(&["read-tree", sha])?;
    let prefix = format!("--prefix={}/", checkout.to_string_lossy());
    run(&["checkout-index", "-a", "-f", &prefix])?;
    let _ = fs::remove_file(&index);
    Ok(())
}

/// What [`run`] appended.
pub struct Ran {
    pub appended: Vec<u64>,
}

struct Slot {
    reviewer: Reviewer,
    pin: Pinned,
    call_id: String,
}

/// Run the review job `(invocation, sha, min)` (the run lock is not held by
/// the caller; it is taken for each append).
pub fn run(cx: &Context<'_>, invocation: &str, sha: &str, min: u64) -> Result<Ran, Fail> {
    let mut appended = Vec::new();
    let template = af_install::asset_bytes(TEMPLATE).unwrap_or_default();
    let template_digest = sha256_hex(template);
    let lock = cx.dir.lock().map_err(|e| (format!("run lock: {e}"), 1))?;
    let records = verify::read_locked(cx.dir, cx.run)?;
    if verify::ended(&records) || job(&records).map(|j| j.0) != Some(invocation.to_owned()) {
        return Ok(Ran { appended });
    }
    let profile = run_profile(cx.dir, &records);
    let pool = available(cx.record, &profile, backend());
    let pins = pinned(cx.record);
    let mut slots: Vec<Slot> = Vec::new();
    for r in pool {
        let Some(pin) = pins.iter().find(|p| p.name == r.provider) else {
            continue;
        };
        slots.push(Slot {
            reviewer: r,
            pin: Pinned {
                name: pin.name.clone(),
                path: pin.path.clone(),
                version: pin.version.clone(),
                sha256: pin.sha256.clone(),
            },
            call_id: crate::start::nonce().map_err(|e| (format!("random: {e}"), 1))?,
        });
    }
    // A pool below `min` cannot reach the approvals: nobody is launched and
    // every slot is an `unavailable` fact now, so the Decision blocks from
    // the ledger alone (§9; the next `continue` re-evaluates).
    if (slots.len() as u64) < min {
        let why = if !backend().is_available() {
            "unavailable:no_sandbox_backend"
        } else if slots.is_empty() {
            "unavailable:no_reviewer"
        } else {
            "unavailable:pool_below_min"
        };
        let facts: Vec<_> = (0..min)
            .map(|_| unavailable(sha, why, empty_provenance(&template_digest)))
            .collect();
        let n = facts.len();
        appended.extend(verify::append_held(
            cx.dir,
            &lock,
            cx.run,
            facts,
            &vec![None; n],
        )?);
        return Ok(Ran { appended });
    }

    // The checkout and the prompts, under the run's verify root.
    let root = verify::run_root(&records, cx.run)?;
    verify::sweep(&root, false);
    let base_dir = root.join(format!("review-{}", records.len() + 1));
    let _ = fs::remove_dir_all(&base_dir);
    fs::create_dir_all(&base_dir).map_err(|e| (format!("review directory: {e}"), 1))?;
    verify::own(&base_dir).map_err(|e| (format!("review directory: {e}"), 1))?;
    let checkout = base_dir.join("checkout");
    let materialized = materialize(cx.ctl, cx.leader, &base_dir.join("ctl"), &checkout, sha);
    let base = verify::base_oid(&records).unwrap_or_default();
    let spec: Vec<(String, String)> = af_evidence::spec::latest(&records)
        .map(|(_, items)| {
            items
                .iter()
                .map(|i| {
                    (
                        i.spec_id.clone(),
                        verifier_line(&i.verifier.kind, i.verifier.target.as_deref()),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let bundle = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b.clone()),
        _ => None,
    });
    let review_path = af_core::next::fold(&records)
        .active()
        .map(|i| i.path.clone())
        .unwrap_or_else(|| "review".into());
    let mut skill_bodies: Vec<(String, String, Vec<u8>, String)> = Vec::new();
    if let Some(b) = &bundle {
        for key in [review_path.clone(), format!("{review_path}:{GENERALIST}")] {
            for (name, sha256, _, _) in b.skills_placements.get(&key).cloned().unwrap_or_default() {
                if skill_bodies.iter().any(|s| s.0 == name) {
                    continue;
                }
                let body = cx
                    .dir
                    .read_in("bundle", &format!("skill-{name}.md"))
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let cause = b
                    .skills
                    .get(&name)
                    .and_then(|p| {
                        p.attached_to
                            .iter()
                            .find(|a| a.path == key)
                            .map(|a| a.cause.clone())
                    })
                    .unwrap_or_else(|| "graph".into());
                skill_bodies.push((name, sha256, body, cause));
            }
        }
    }
    let render = prompt::render(&prompt::Inputs {
        angle: GENERALIST,
        template,
        skills: skill_bodies
            .iter()
            .map(|(name, sha256, body, _)| prompt::Skill { name, sha256, body })
            .collect(),
        sha,
        base: &base,
        spec,
        spec_artifact: SPEC_ARTIFACT,
    });
    let bytes = render.bytes();
    let prefix_file = base_dir.join("prompt-prefix.md");
    let suffix_file = base_dir.join("prompt-suffix.md");
    let written = fs::write(&prefix_file, render.prefix.as_bytes())
        .and_then(|()| fs::write(&suffix_file, render.suffix.as_bytes()));

    // Pre-records: the render file, `render.emitted` and `cost.call` per slot.
    let mut pre = Vec::new();
    for slot in &slots {
        let name = format!(
            "{invocation}-review-{}-{}.md",
            slot.reviewer.provider,
            records.len() + 1
        );
        cx.dir
            .write_in(&lock, "render", &name, bytes.as_bytes())
            .map_err(|e| (format!("cannot keep the reviewer render: {e}"), 1))?;
        let skills: Vec<Value> = skill_bodies
            .iter()
            .map(|(n, s, b, cause)| json!({"name": n, "sha256": s, "bytes": b.len(), "cause": cause}))
            .collect();
        let used: u64 = skill_bodies.iter().map(|s| s.2.len() as u64).sum();
        pre.push(verify::rec(
            "render.emitted",
            json!({
                "invocation": invocation, "attempt": null, "role": "reviewer",
                "render_digest": render.digest(), "prefix_digest": render.prefix_digest(),
                "suffix_digest": render.suffix_digest(), "prefix_bytes": render.prefix.len(),
                "suffix_bytes": render.suffix.len(), "est_tokens": render.est_tokens(),
                "placement": "system_append", "delivery": "guaranteed", "channel": "argv",
                "render_ref": {"path": format!("runs/{}/render/{name}", cx.run), "sha256": render.digest()},
                "prompt_ref": {"ref": TEMPLATE, "sha256": template_digest},
                "skills": skills,
                "budget": {"per_node_max": 128 * 1024, "used": used, "over": used > 128 * 1024},
                "truncated": [], "kit_version": VERSION,
            }),
        ));
        pre.push(verify::rec(
            "cost.call",
            json!({
                "call_id": slot.call_id, "kind": "reviewer",
                "model_requested": slot.reviewer.model, "kit_version": VERSION,
                "effort": slot.reviewer.effort, "status": "incomplete",
                "node_invocation": invocation,
            }),
        ));
    }
    let n = pre.len();
    appended.extend(verify::append_held(
        cx.dir,
        &lock,
        cx.run,
        pre,
        &vec![None; n],
    )?);
    drop(lock);

    // Outside the lock: each reviewer, one after the other (the supervisor
    // supervises one command per process).
    let backend = backend();
    let mut results: Vec<Collected> = Vec::new();
    for slot in &slots {
        let digest = file_sha(&slot.pin.path).unwrap_or_default();
        let prov = json!({
            "provider_path": slot.pin.path.to_string_lossy(), "provider_version": slot.pin.version,
            "provider_digest": digest, "template_digest": template_digest,
            "render_format": af_core::render::RENDER_FORMAT, "managed_hooks_present": null,
        });
        let started = crate::now_rfc3339();
        let outcome = match (&materialized, &written) {
            (Ok(()), Ok(())) => {
                let scratch = base_dir.join(format!("scratch-{}", slot.reviewer.provider));
                let home = base_dir.join(format!("home-{}", slot.reviewer.provider));
                let made = fs::create_dir_all(&scratch).and_then(|()| fs::create_dir_all(&home));
                match made {
                    Err(_) => None,
                    Ok(()) => {
                        let mut profile = af_sandbox::reviewer_profile(&ReviewerPaths {
                            checkout: checkout.clone(),
                            scratch: scratch.clone(),
                            provider_state: home.clone(),
                        });
                        let home_s = home.to_string_lossy().into_owned();
                        profile.env.push(("HOME".into(), home_s.clone()));
                        for key in [
                            "XDG_CONFIG_HOME",
                            "XDG_CACHE_HOME",
                            "XDG_DATA_HOME",
                            "XDG_STATE_HOME",
                        ] {
                            profile.env.push((key.into(), home_s.clone()));
                        }
                        profile
                            .env
                            .push(("TMPDIR".into(), scratch.to_string_lossy().into_owned()));
                        let mut argv: Vec<OsString> = vec![slot.pin.path.clone().into_os_string()];
                        argv.extend(
                            launch::argv(
                                &slot.reviewer,
                                &checkout.to_string_lossy(),
                                &prefix_file.to_string_lossy(),
                                &suffix_file.to_string_lossy(),
                            )
                            .into_iter()
                            .map(OsString::from),
                        );
                        let limits = Limits {
                            timeout: TIMEOUT,
                            grace: af_sandbox::KILL_GRACE,
                            output_limit: OUTPUT_LIMIT,
                        };
                        af_sandbox::execute(backend, &profile, &cx.protect, &argv, limits).ok()
                    }
                }
            }
            _ => None,
        };
        let ended = crate::now_rfc3339();
        // Judged only when the process ended by itself, cleanly, with its
        // whole group gone and nothing left behind (#33·#244·#246).
        let clean = outcome.as_ref().is_some_and(|o| {
            o.exit_code == Some(0)
                && o.signal.is_none()
                && !o.timed_out
                && !o.unreaped
                && !o.escaped
                && !o.output_truncated
                && o.spawn_errno.is_none()
        });
        let verdict = if clean {
            match parse::parse(&outcome.as_ref().expect("clean").stdout).verdict {
                Ok(Verdict::Approve) => "approve",
                Ok(Verdict::RequestChanges) => "request-changes",
                Err(_) => "unavailable",
            }
        } else {
            "unavailable"
        };
        let fact = verify::rec(
            "evidence.review",
            json!({"sha": sha, "tree_hash": sha, "verdict": verdict,
                   "reviewer": slot.reviewer.provider, "angle": GENERALIST, "provenance": prov}),
        );
        let call = verify::rec(
            "cost.call",
            json!({
                "call_id": slot.call_id, "kind": "reviewer",
                "model_requested": slot.reviewer.model, "model_observed": null, "fallback": null,
                "kit_version": VERSION, "effort": slot.reviewer.effort,
                "input_tokens": null, "cache_creation_input_tokens": null,
                "cache_read_input_tokens": null, "output_tokens": null, "usd": null,
                "status": "unobserved", "node_invocation": invocation,
                "started": started, "ended": ended,
            }),
        );
        results.push((fact, outcome.map(|o| o.stdout), call));
    }
    // The checkout and the scratch go; the provider homes stay with the
    // job directory until the next sweep (a dead owner) or `abort`.
    let _ = fs::remove_dir_all(&checkout);
    for slot in &slots {
        let _ = fs::remove_dir_all(base_dir.join(format!("scratch-{}", slot.reviewer.provider)));
    }

    // Under the lock again: append only if the job still stands.
    let lock = cx.dir.lock().map_err(|e| (format!("run lock: {e}"), 1))?;
    let records = verify::read_locked(cx.dir, cx.run)?;
    if verify::ended(&records) || job(&records).map(|j| j.0) != Some(invocation.to_owned()) {
        return Ok(Ran { appended });
    }
    for (fact, output, call) in results {
        let seq = verify::append_held(cx.dir, &lock, cx.run, vec![fact], &[None])?;
        if let (Some(seq), Some(out)) = (seq.first(), output) {
            // A diagnostic copy: its failure changes no fact (#234).
            let _ = cx
                .dir
                .write_in(&lock, "review", &format!("{seq}.txt"), &out);
        }
        appended.extend(seq);
        appended.extend(verify::append_held(
            cx.dir,
            &lock,
            cx.run,
            vec![call],
            &[None],
        )?);
    }
    Ok(Ran { appended })
}
