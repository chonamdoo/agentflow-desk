//! Controller integration of joined branches (proposal parallel-fanout §3.3).
//!
//! After the join, `continue` integrates the evidenced branch candidates into
//! the run's integration branch one at a time, in `task_id` order — never in
//! completion order. A candidate based on the current integration head
//! fast-forwards it; any other is merged by the controller (`--no-ff`
//! semantics: a merge commit with the head and the candidate as parents,
//! message `af integrate <run> <task>`, the controller's fixed identity).
//!
//! Every merge runs in a fresh sterile view: a bare repository with an empty
//! configuration whose object store is the controller's, under an empty
//! global configuration — no hooks, no rerere, no user merge driver or
//! filter, attributes are data. A conflict is `integration.conflict{paths}`
//! for that branch (its retry), never resolved by preferring either side.
//!
//! Each step is ledger-first and CAS-guarded: `integration.merged{sha}` is
//! recorded before the integration ref moves, the ref moves only from the
//! head the ledger expects (`update-ref <ref> <new> <expected>`), and the
//! workspace is checked out only from exactly the previous tree. A
//! controller killed between any two of these resumes from what the ledger
//! and the ref say — a recorded merge whose ref did not move is completed, a
//! moved ref is adopted, never merged again; anything else is `int_moved`.

use std::fs;
use std::path::{Path, PathBuf};

use af_core::next::IntegrateJob;
use af_core::record::Payload;
use serde_json::{Value, json};

use crate::gitctl::{Ctl, Mode};
use crate::managed::IntegrationTree;
use crate::store::{RunDir, RunLock};
use crate::{start, verify};

type Fail = (String, u8);

fn fail(message: impl Into<String>) -> Fail {
    (message.into(), 2)
}

/// The result of one integration step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The new integration head (the candidate itself for a fast-forward).
    Merged(String),
    /// The conflicted paths (sorted, unique).
    Conflict(Vec<String>),
}

/// A sterile Git view over the controller's object store.
pub(crate) struct View {
    ctl: Ctl,
    pub(crate) dir: PathBuf,
    pub(crate) objects: PathBuf,
}

impl View {
    /// A fresh bare view at `dir` (which must not exist) over `objects`.
    pub(crate) fn create(git: &Path, dir: PathBuf, objects: PathBuf) -> Result<View, String> {
        let ctl = Ctl {
            path: git.to_path_buf(),
            gitconfig: PathBuf::from("/dev/null"),
        };
        let parent = dir.parent().ok_or("view without a parent")?;
        let target = dir.to_str().ok_or("view path is not UTF-8")?;
        let (rc, _, err) = ctl
            .run(
                parent,
                Mode::Mutate,
                &[
                    "init",
                    "--bare",
                    "--template=",
                    "--object-format=sha1",
                    target,
                ],
            )
            .map_err(|e| e.to_string())?;
        if rc != 0 {
            return Err(format!("git init: {}", String::from_utf8_lossy(&err)));
        }
        Ok(View { ctl, dir, objects })
    }

    fn run(&self, args: &[&str]) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
        let gitdir = format!("--git-dir={}", self.dir.display());
        let mut argv = vec![gitdir.as_str()];
        argv.extend_from_slice(args);
        self.ctl
            .run_with(
                &self.dir,
                Mode::Mutate,
                &argv,
                &[("GIT_OBJECT_DIRECTORY", self.objects.as_path())],
            )
            .map_err(|e| e.to_string())
    }

    fn one(&self, args: &[&str]) -> Result<String, String> {
        let (rc, out, err) = self.run(args)?;
        if rc != 0 {
            return Err(format!(
                "git {}: {}",
                args.first().copied().unwrap_or(""),
                String::from_utf8_lossy(&err).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// The tree of a commit.
    #[cfg(test)]
    pub(crate) fn tree_of(&self, commit: &str) -> Result<String, String> {
        self.one(&["rev-parse", "--verify", &format!("{commit}^{{tree}}")])
    }

    /// One integration step of `candidate` (based on `base`) onto `head`.
    pub(crate) fn step(
        &self,
        head: &str,
        candidate: &str,
        base: &str,
        message: &str,
    ) -> Result<Step, String> {
        // Based on the current head: the candidate is the head's descendant.
        if base == head {
            return Ok(Step::Merged(candidate.to_owned()));
        }
        let (rc, out, err) = self.run(&[
            "merge-tree",
            "--write-tree",
            "--no-messages",
            "--name-only",
            "-z",
            head,
            candidate,
        ])?;
        let mut fields = out.split(|b| *b == 0).filter(|f| !f.is_empty());
        let tree = fields
            .next()
            .map(|t| String::from_utf8_lossy(t).trim().to_owned())
            .unwrap_or_default();
        match rc {
            0 => {
                let commit = self.one(&[
                    "commit-tree",
                    &tree,
                    "-p",
                    head,
                    "-p",
                    candidate,
                    "-m",
                    message,
                ])?;
                Ok(Step::Merged(commit))
            }
            1 => {
                let mut paths: Vec<String> = fields
                    .map(|p| String::from_utf8_lossy(p).into_owned())
                    .collect();
                paths.sort();
                paths.dedup();
                Ok(Step::Conflict(paths))
            }
            _ => Err(format!(
                "git merge-tree: {}",
                String::from_utf8_lossy(&err).trim()
            )),
        }
    }
}

/// The integration of a set of evidenced candidates `(task, candidate,
/// base)` onto `head`, whatever order they are given in: `task_id` order,
/// each step as [`View::step`], stopping at the first conflict. Returns the
/// final head and the conflict `(task, paths)`, if any (the F4 property).
/// A conflict of an integration: `(task, paths)`.
#[cfg(test)]
type Conflicted = (String, Vec<String>);

#[cfg(test)]
pub(crate) fn merge_all(
    view: &View,
    head: &str,
    items: &[(String, String, String)],
    run: &str,
) -> Result<(String, Option<Conflicted>), String> {
    let mut ordered: Vec<&(String, String, String)> = items.iter().collect();
    ordered.sort_by(|a, b| a.0.cmp(&b.0));
    let mut head = head.to_owned();
    for (task, candidate, base) in ordered {
        match view.step(
            &head,
            candidate,
            base,
            &format!("af integrate {run} {task}"),
        )? {
            Step::Merged(next) => head = next,
            Step::Conflict(paths) => return Ok((head, Some((task.clone(), paths)))),
        }
    }
    Ok((head, None))
}

/// Fail-only deterministic crash cut of an integration step
/// (`AF_TEST_INTEGRATE_PAUSE=<recorded|moved>:<task>`); it grants nothing.
fn pause(stage: &str, task: &str) {
    if std::env::var("AF_TEST_INTEGRATE_PAUSE").ok().as_deref() == Some(&format!("{stage}:{task}"))
    {
        let _ =
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::STOP);
    }
}

/// Fail-only fault seam (`AF_TEST_INTEGRATE_CONFLICT=<task>`): that branch's
/// step is recorded as a conflict and nothing is merged. With P2 and the
/// branch scope check a real text conflict cannot arise (proposal §3.3).
fn injected_conflict(task: &str) -> bool {
    std::env::var("AF_TEST_INTEGRATE_CONFLICT").ok().as_deref() == Some(task)
}

/// What one integration job did.
pub(crate) struct Ran {
    pub appended: Vec<u64>,
    pub outcome: &'static str,
}

/// What the runner needs of the run (the caller holds the run lock).
pub(crate) struct Cx<'a> {
    pub ctl: &'a Ctl,
    pub common: &'a Path,
    pub root: &'a Path,
    pub dir: &'a RunDir,
    pub lock: &'a RunLock,
    pub run: &'a str,
    pub ws: &'a Path,
}

fn record(
    kind: &str,
    payload: Value,
    task: Option<&str>,
    attempt: Option<u64>,
) -> serde_json::Map<String, Value> {
    start::record(kind, payload, start::controller_actor(), task, attempt)
}

/// Record the int ws tree now (`evidence.tree`, when it is new).
fn observe(cx: &Cx<'_>) -> Result<Vec<u64>, Fail> {
    let records = verify::read_locked(cx.dir, cx.run)?;
    match crate::managed::observe_tree(cx.ctl, cx.dir, cx.lock, cx.root, cx.ws, &records)
        .map_err(|e| fail(format!("integration: {e}")))?
    {
        Some(evidence) if verify::tree_is_new(&records, &evidence) => verify::append_held(
            cx.dir,
            cx.lock,
            cx.run,
            vec![record("evidence.tree", evidence, None, None)],
            &[],
        ),
        _ => Ok(Vec::new()),
    }
}

/// Carry out the integration the ledger asks for, step by step, until every
/// joined branch is merged, a branch conflicts, or the integration branch is
/// not where the ledger says (`int_moved` — nothing is overwritten).
pub(crate) fn run(cx: &Cx<'_>) -> Result<Ran, Fail> {
    let mut appended = Vec::new();
    let io = |e: String| fail(format!("integration: {e}"));
    let records = verify::read_locked(cx.dir, cx.run)?;
    let identity = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::WsAllocated(w) if w.kind == af_core::record::WsKind::Integration => {
                w.identity.clone()
            }
            _ => None,
        })
        .ok_or_else(|| fail("integration workspace identity unrecorded"))?;
    let entry = cx.common.join("worktrees").join(&identity.entry);
    let meta = fs::symlink_metadata(&entry).map_err(|e| io(e.to_string()))?;
    {
        use std::os::unix::fs::MetadataExt;
        if !meta.is_dir() || meta.dev() != identity.dev || meta.ino() != identity.ino {
            return Ok(Ran {
                appended,
                outcome: "int_moved",
            });
        }
    }
    cx.dir
        .ensure_dir(cx.lock, "integrate")
        .map_err(|e| io(e.to_string()))?;
    let name = format!("v-{}", start::nonce().map_err(|e| io(e.to_string()))?);
    let view = View::create(
        &cx.ctl.path,
        cx.root.join("integrate").join(&name),
        cx.common.join("objects"),
    )
    .map_err(io)?;
    // The same ignore meaning as the tree observer's view (managed.rs).
    crate::managed::carry_exclude(cx.dir, cx.lock, cx.common, &format!("integrate/{name}"))?;
    let index = entry.join("index");
    let tree = IntegrationTree {
        ctl: &view.ctl,
        quarantine: &view.dir,
        integration: cx.ws,
        index: &index,
        objects: Some(&view.objects),
    };
    let int_ref = format!("refs/heads/int-{}", cx.run);
    let head_now = || -> Result<String, Fail> {
        let out = cx
            .ctl
            .observe(
                cx.common,
                &["--git-dir=.", "rev-parse", "--verify", &int_ref],
            )
            .map_err(|e| io(e.to_string()))?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    };
    // Compare-and-swap on the integration ref: from exactly `old` only.
    let cas = |new: &str, old: &str| -> Result<bool, Fail> {
        let (rc, _, _) = cx
            .ctl
            .run(
                cx.common,
                Mode::Mutate,
                &[
                    "--git-dir=.",
                    "update-ref",
                    "--no-deref",
                    &int_ref,
                    new,
                    old,
                ],
            )
            .map_err(|e| io(e.to_string()))?;
        Ok(rc == 0)
    };
    // Check out `new` over exactly the tree of `old`. A workspace that is not
    // clean at `old` (a non-ignored untracked file, a change) is never written.
    // An ignored untracked file (`.gitignore` or `<common>/info/exclude`, the
    // same rule as the tree observer's) at a path `new` tracks is replaced by
    // `new`'s content: `read-tree -m -u` treats ignored files as expendable.
    let materialize = |old: &str, new: &str| -> Result<bool, Fail> {
        if tree.clean(new)? {
            return Ok(true);
        }
        if !tree.clean(old)? {
            return Ok(false);
        }
        let (rc, _, _) = tree.run(Mode::Mutate, &["read-tree", "-m", "-u", old, new])?;
        Ok(rc == 0 && tree.clean(new)?)
    };
    for _ in 0..64 {
        let records = verify::read_locked(cx.dir, cx.run)?;
        let Some(IntegrateJob { chain, next }) = af_core::next::integrate_job(&records) else {
            break;
        };
        let Some(expected) = chain.last().cloned() else {
            return Err(fail("integration base unrecorded"));
        };
        let previous = chain.len().checked_sub(2).map(|i| chain[i].clone());
        let head = head_now()?;
        // Bring the int ws to the head the ledger records: a recorded merge
        // whose ref did not move yet is completed from exactly the previous
        // head; a moved ref is adopted; anything else is not ours.
        if head != expected {
            match &previous {
                Some(prev) if head == *prev && cas(&expected, prev)? => {}
                _ => {
                    return Ok(Ran {
                        appended,
                        outcome: "int_moved",
                    });
                }
            }
        }
        let from = previous.clone().unwrap_or_else(|| expected.clone());
        if !materialize(&from, &expected)? {
            return Ok(Ran {
                appended,
                outcome: "int_moved",
            });
        }
        let Some((task, attempt, candidate, base)) = next else {
            // Every branch merged: the integration tree for verify_run.
            appended.extend(observe(cx)?);
            return Ok(Ran {
                appended,
                outcome: "merged",
            });
        };
        let step = if injected_conflict(&task) {
            Step::Conflict(Vec::new())
        } else {
            view.step(
                &expected,
                &candidate,
                &base,
                &format!("af integrate {} {task}", cx.run),
            )
            .map_err(io)?
        };
        match step {
            Step::Conflict(paths) => {
                appended.extend(verify::append_held(
                    cx.dir,
                    cx.lock,
                    cx.run,
                    vec![record(
                        "integration.conflict",
                        json!({"paths": paths}),
                        Some(&task),
                        Some(attempt),
                    )],
                    &[],
                )?);
                // The branches merged so far are the int HEAD the retry
                // starts from: observed now, so the fan_out reads it.
                appended.extend(observe(cx)?);
                return Ok(Ran {
                    appended,
                    outcome: "conflict",
                });
            }
            Step::Merged(new) => {
                appended.extend(verify::append_held(
                    cx.dir,
                    cx.lock,
                    cx.run,
                    vec![record(
                        "integration.merged",
                        json!({"sha": new}),
                        Some(&task),
                        Some(attempt),
                    )],
                    &[],
                )?);
                pause("recorded", &task);
                if !cas(&new, &expected)? {
                    return Ok(Ran {
                        appended,
                        outcome: "int_moved",
                    });
                }
                pause("moved", &task);
                if !materialize(&expected, &new)? {
                    return Ok(Ran {
                        appended,
                        outcome: "int_moved",
                    });
                }
            }
        }
    }
    Ok(Ran {
        appended,
        outcome: "merged",
    })
}

/// The controller's SPEC commit (proposal parallel-fanout §10.3 decision 4).
///
/// Once the integration branch is the controller's (after the first
/// fan_out), a confirmed SPEC rev reaches it only as this commit: the
/// artifact as the workspace holds it — exactly the latest rev's items, never
/// a pending delta — on the recorded integration head, by the controller's
/// fixed identity (`agent-flow`, message `af spec <run> rev <n>`), in a fresh
/// sterile view. The same ledger-first, CAS-guarded steps as an integration:
/// `integration.merged{sha}` without a task is recorded before the ref moves,
/// the ref moves only from the recorded head, and only the index is brought
/// to the commit (the worktree already holds its bytes; nothing of the user's
/// is overwritten). Before that, the workspace is brought to the recorded
/// head: the host session's own commit of the artifact on a recorded head is
/// parked (the ref goes back to that head, the bytes stay in the index and
/// worktree) and a recorded step whose ref did not move is completed, the
/// artifact's change carried along. A controller killed between any two
/// steps resumes from what the ledger and the ref say; anything else is
/// `int_moved`.
pub(crate) fn spec_commit(cx: &Cx<'_>) -> Result<Ran, Fail> {
    let mut appended = Vec::new();
    let io = |e: String| fail(format!("SPEC commit: {e}"));
    let moved = |appended: Vec<u64>| {
        Ok(Ran {
            appended,
            outcome: "int_moved",
        })
    };
    let records = verify::read_locked(cx.dir, cx.run)?;
    let Some((recorded, chain)) = af_core::next::fold(&records).spec_commit_job() else {
        return Ok(Ran {
            appended,
            outcome: "none",
        });
    };
    let Some(spec) = records.iter().find_map(|r| match &r.payload {
        Payload::SpecBaselined(b) => Some(b.artifact_path.clone()),
        _ => None,
    }) else {
        return Err(fail("SPEC commit: no SPEC baseline"));
    };
    let identity = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::WsAllocated(w) if w.kind == af_core::record::WsKind::Integration => {
                w.identity.clone()
            }
            _ => None,
        })
        .ok_or_else(|| fail("integration workspace identity unrecorded"))?;
    let entry = cx.common.join("worktrees").join(&identity.entry);
    let meta = fs::symlink_metadata(&entry).map_err(|e| io(e.to_string()))?;
    {
        use std::os::unix::fs::MetadataExt;
        if !meta.is_dir() || meta.dev() != identity.dev || meta.ino() != identity.ino {
            return moved(appended);
        }
    }
    cx.dir
        .ensure_dir(cx.lock, "integrate")
        .map_err(|e| io(e.to_string()))?;
    let name = format!("v-{}", start::nonce().map_err(|e| io(e.to_string()))?);
    let view = View::create(
        &cx.ctl.path,
        cx.root.join("integrate").join(&name),
        cx.common.join("objects"),
    )
    .map_err(io)?;
    // The same ignore meaning as the tree observer's view (managed.rs).
    crate::managed::carry_exclude(cx.dir, cx.lock, cx.common, &format!("integrate/{name}"))?;
    let index = entry.join("index");
    let tree = IntegrationTree {
        ctl: &view.ctl,
        quarantine: &view.dir,
        integration: cx.ws,
        index: &index,
        objects: Some(&view.objects),
    };
    let int_ref = format!("refs/heads/int-{}", cx.run);
    let head_now = || -> Result<String, Fail> {
        let out = cx
            .ctl
            .observe(
                cx.common,
                &["--git-dir=.", "rev-parse", "--verify", &int_ref],
            )
            .map_err(|e| io(e.to_string()))?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    };
    let cas = |new: &str, old: &str| -> Result<bool, Fail> {
        let (rc, _, _) = cx
            .ctl
            .run(
                cx.common,
                Mode::Mutate,
                &[
                    "--git-dir=.",
                    "update-ref",
                    "--no-deref",
                    &int_ref,
                    new,
                    old,
                ],
            )
            .map_err(|e| io(e.to_string()))?;
        Ok(rc == 0)
    };
    let Some(expected) = chain.last().cloned() else {
        return Err(fail("integration base unrecorded"));
    };
    let previous = chain.len().checked_sub(2).map(|i| chain[i].clone());
    let mut head = head_now()?;
    // The host session's own commit of the artifact on a recorded head.
    if head != expected && Some(&head) != previous.as_ref() {
        let parent = tree.parents(&head)?.unwrap_or_default();
        let on = match parent.as_slice() {
            [p] if *p == expected || Some(p) == previous.as_ref() => Some(p.clone()),
            _ => None,
        };
        match on {
            Some(p)
                if tree.changed(&p, &head)?.as_deref() == Some(&[spec.clone()][..])
                    && cas(&p, &head)? =>
            {
                head = p;
            }
            _ => return moved(appended),
        }
    }
    // A recorded step whose ref did not move: from exactly the head before.
    // This SPEC commit itself (recorded before the controller stopped): its
    // index first, then the ref — the workspace is never left at the commit
    // with the artifact's old index entry.
    let own = recorded.as_ref() == Some(&expected);
    if head != expected {
        match &previous {
            Some(prev) if head == *prev => {
                if own {
                    if !tree.differs_only_at(prev, &spec)? {
                        return moved(appended);
                    }
                    let (rc, _, _) =
                        tree.run(Mode::Mutate, &["read-tree", "--reset", &expected])?;
                    if rc != 0 {
                        return moved(appended);
                    }
                }
                if !cas(&expected, prev)? {
                    return moved(appended);
                }
            }
            _ => return moved(appended),
        }
    }
    // Bring the workspace to the recorded head, the artifact's change carried
    // (a branch merge never touches the artifact: both heads hold the same).
    let from = previous.clone().unwrap_or_else(|| expected.clone());
    if !tree.differs_only_at(&expected, &spec)? {
        if !tree.differs_only_at(&from, &spec)? {
            return moved(appended);
        }
        let (rc, _, _) = tree.run(Mode::Mutate, &["read-tree", "-m", "-u", &from, &expected])?;
        if rc != 0 || !tree.differs_only_at(&expected, &spec)? {
            return moved(appended);
        }
    }
    let commit = match recorded {
        // Recorded before the controller stopped: the ref is at it now.
        Some(sha) if sha == expected => sha,
        Some(_) => return moved(appended),
        None => {
            // The artifact the workspace holds is the latest confirmed rev's
            // exactly (a newer, unconfirmed change waits for its confirmation).
            let path = cx.ws.join(&spec);
            let regular = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file());
            let bytes = if regular { fs::read(&path).ok() } else { None };
            let latest = af_core::next::spec_latest(&records).map(|(_, items)| items);
            let parsed = bytes
                .as_deref()
                .and_then(|b| std::str::from_utf8(b).ok())
                .and_then(|t| start::parse_spec(t).ok())
                .and_then(|items| {
                    items
                        .into_iter()
                        .map(serde_json::from_value::<af_core::record::SpecItem>)
                        .collect::<Result<Vec<_>, _>>()
                        .ok()
                });
            let (Some(bytes), Some(items), Some(latest)) = (bytes, parsed, latest) else {
                return Ok(Ran {
                    appended,
                    outcome: "spec_pending",
                });
            };
            if !af_core::specdelta::delta(&latest, &items).is_empty() {
                return Ok(Ran {
                    appended,
                    outcome: "spec_pending",
                });
            }
            let staged = view.dir.join("spec-artifact");
            fs::write(&staged, &bytes).map_err(|e| io(e.to_string()))?;
            let staged = staged
                .to_str()
                .ok_or_else(|| fail("view path is not UTF-8"))?;
            let blob = view
                .one(&["hash-object", "-w", "--no-filters", staged])
                .map_err(io)?;
            let scratch = view.dir.join("spec-index");
            let indexed = |args: &[&str]| -> Result<String, Fail> {
                let gitdir = format!("--git-dir={}", view.dir.display());
                let mut argv = vec![gitdir.as_str()];
                argv.extend_from_slice(args);
                let (rc, out, err) = view
                    .ctl
                    .run_with(
                        &view.dir,
                        Mode::Mutate,
                        &argv,
                        &[
                            ("GIT_OBJECT_DIRECTORY", view.objects.as_path()),
                            ("GIT_INDEX_FILE", scratch.as_path()),
                        ],
                    )
                    .map_err(|e| io(e.to_string()))?;
                if rc != 0 {
                    return Err(io(String::from_utf8_lossy(&err).trim().to_owned()));
                }
                Ok(String::from_utf8_lossy(&out).trim().to_owned())
            };
            indexed(&["read-tree", &expected])?;
            indexed(&[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{blob},{spec}"),
            ])?;
            let written = indexed(&["write-tree"])?;
            let rev = af_core::next::spec_latest(&records).map_or(0, |(rev, _)| rev);
            let sha = view
                .one(&[
                    "commit-tree",
                    &written,
                    "-p",
                    &expected,
                    "-m",
                    &format!("af spec {} rev {rev}", cx.run),
                ])
                .map_err(io)?;
            appended.extend(verify::append_held(
                cx.dir,
                cx.lock,
                cx.run,
                vec![record(
                    "integration.merged",
                    json!({"sha": sha}),
                    None,
                    None,
                )],
                &[],
            )?);
            pause("recorded", "spec");
            // The index first (the worktree already holds the commit's bytes,
            // every other path is the head's), then the ref.
            let (rc, _, _) = tree.run(Mode::Mutate, &["read-tree", "--reset", &sha])?;
            if rc != 0 || !cas(&sha, &expected)? {
                return moved(appended);
            }
            pause("moved", "spec");
            sha
        }
    };
    // The index at the commit (again after a resume; the worktree already
    // holds its bytes and every other path is the commit's): `--reset`
    // without `-u` never touches the worktree.
    if !tree.differs_only_at(&commit, &spec)? {
        return moved(appended);
    }
    let (rc, _, _) = tree.run(Mode::Mutate, &["read-tree", "--reset", &commit])?;
    if rc != 0 {
        return moved(appended);
    }
    appended.extend(observe(cx)?);
    Ok(Ran {
        appended,
        outcome: "spec_committed",
    })
}

#[cfg(test)]
mod tests {
    //! F4 (proposal parallel-fanout §6): merge order is a property of the
    //! controller, not of completion order — every permutation of up to four
    //! disjoint branches integrates to the same tree, and a conflict fixture
    //! conflicts on the same task with the same paths in every permutation.
    use super::*;
    use std::process::Command;

    const GIT: &str = "/usr/bin/git";

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new(GIT)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@e",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    struct Repo {
        root: PathBuf,
        work: PathBuf,
        base: String,
    }

    impl Repo {
        fn new(name: &str) -> Repo {
            let root =
                std::env::temp_dir().join(format!("af-integrate-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let work = root.join("work");
            fs::create_dir_all(&work).unwrap();
            git(&work, &["init", "-q", "-b", "main"]);
            fs::write(work.join("shared.txt"), "one\ntwo\nthree\n").unwrap();
            git(&work, &["add", "."]);
            git(&work, &["commit", "-q", "-m", "base"]);
            let base = git(&work, &["rev-parse", "HEAD"]);
            Repo { root, work, base }
        }

        /// A branch from base writing `files`; returns its commit.
        fn branch(&self, name: &str, files: &[(&str, &str)]) -> String {
            git(&self.work, &["checkout", "-q", "-B", name, &self.base]);
            for (path, text) in files {
                fs::write(self.work.join(path), text).unwrap();
                git(&self.work, &["add", path]);
            }
            git(&self.work, &["commit", "-q", "-m", name]);
            git(&self.work, &["rev-parse", "HEAD"])
        }

        fn view(&self, n: usize) -> View {
            View::create(
                Path::new(GIT),
                self.root.join(format!("view-{n}")),
                self.work.join(".git").join("objects"),
            )
            .unwrap()
        }
    }

    fn permutations(items: &[(String, String, String)]) -> Vec<Vec<(String, String, String)>> {
        if items.len() <= 1 {
            return vec![items.to_vec()];
        }
        let mut out = Vec::new();
        for i in 0..items.len() {
            let mut rest = items.to_vec();
            let first = rest.remove(i);
            for mut tail in permutations(&rest) {
                tail.insert(0, first.clone());
                out.push(tail);
            }
        }
        out
    }

    #[test]
    fn every_permutation_of_disjoint_branches_integrates_to_the_same_tree() {
        for k in 1..=4usize {
            let repo = Repo::new(&format!("disjoint{k}"));
            let items: Vec<(String, String, String)> = (1..=k)
                .map(|i| {
                    let file = format!("f{i}.txt");
                    let text = format!("task {i}\n");
                    let c = repo.branch(&format!("t{i}"), &[(file.as_str(), text.as_str())]);
                    (format!("t{i}"), c, repo.base.clone())
                })
                .collect();
            let mut trees = std::collections::BTreeSet::new();
            for (n, perm) in permutations(&items).iter().enumerate() {
                let view = repo.view(n);
                let (head, conflict) = merge_all(&view, &repo.base, perm, "run").unwrap();
                assert_eq!(conflict, None, "k={k} order {perm:?}");
                trees.insert(view.tree_of(&head).unwrap());
            }
            assert_eq!(trees.len(), 1, "k={k}: {trees:?}");
            let _ = fs::remove_dir_all(&repo.root);
        }
    }

    #[test]
    fn a_conflict_is_the_same_conflict_on_the_same_task_in_every_permutation() {
        for k in 3..=4usize {
            let repo = Repo::new(&format!("conflict{k}"));
            let mut items = vec![
                (
                    "t1".to_owned(),
                    repo.branch("t1", &[("a.txt", "a\n")]),
                    repo.base.clone(),
                ),
                (
                    "t2".to_owned(),
                    repo.branch("t2", &[("shared.txt", "one\nTWO-from-t2\nthree\n")]),
                    repo.base.clone(),
                ),
                (
                    "t3".to_owned(),
                    repo.branch("t3", &[("shared.txt", "one\nTWO-from-t3\nthree\n")]),
                    repo.base.clone(),
                ),
            ];
            if k == 4 {
                items.push((
                    "t4".to_owned(),
                    repo.branch("t4", &[("d.txt", "d\n")]),
                    repo.base.clone(),
                ));
            }
            let mut seen = std::collections::BTreeSet::new();
            for (n, perm) in permutations(&items).iter().enumerate() {
                let view = repo.view(n);
                let (head, conflict) = merge_all(&view, &repo.base, perm, "run").unwrap();
                seen.insert((conflict.clone(), view.tree_of(&head).unwrap()));
                assert_eq!(
                    conflict,
                    Some(("t3".to_owned(), vec!["shared.txt".to_owned()])),
                    "k={k} order {:?}",
                    perm.iter().map(|i| i.0.as_str()).collect::<Vec<_>>()
                );
            }
            assert_eq!(seen.len(), 1, "k={k}: {seen:?}");
            let _ = fs::remove_dir_all(&repo.root);
        }
    }
}
