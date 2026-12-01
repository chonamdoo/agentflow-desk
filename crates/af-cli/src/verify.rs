//! The controller verify (design §9 `evidence.verify`·`evidence.tree`·
//! `evidence.spec`, §5·§7.1 verify checkout, §7.2 controller git env, §13
//! executable grades, §14.1 interruption; §20.2 PR 10, v2.10.13 §32.13).
//!
//! `continue` calls three things here:
//!
//! - [`observe_tree`]: the int ws HEAD, cleanliness, its tree oid and the
//!   controller-computed `changed_paths` (fixed git options) →
//!   `evidence.tree` when `(sha, clean, tree_hash)` changed. HEAD back at the
//!   integration base is recorded as a base tree once a tree exists.
//! - [`run`]: for a `verify` Decision (or a blocked verify outcome being
//!   re-evaluated) and each unsettled stack. Under the run lock: remove the
//!   run's abandoned verify directories (their owner process is gone),
//!   pre-record `evidence.verify(incomplete)` — the job. Outside it:
//!   materialize the sha without registering a worktree (private index,
//!   `read-tree` + `checkout-index`) under the user state root
//!   `verify/<repo_id>/<run>/<seq>/`, check that the checkout's content tree
//!   is the sha's tree, provision it from the target sha (`uv.lock` → `uv
//!   sync --frozen`, or the profile's declared packages with a per-gate
//!   self-import check), run every pinned gate of the stack (all phases)
//!   under the Landlock verify profile with a scratch HOME and the env
//!   allowlist (a stack declaring `provision.gradle` is a JVM stack: the
//!   pinned `java`/`android-sdk` directories, its RO dependency cache and a
//!   run-scoped Gradle home join the read set and env, and a `java -version`
//!   probe under the same profile turns an unreadable toolchain into
//!   `unavailable(toolchain_unreadable)`, §32.x feat/1a-jvm-android-verify;
//!   its run Gradle home mirrors the declared wrapper distributions
//!   read-only and holds the init scripts `start` pinned, byte-exact from
//!   the bundle, §32.x feat/1a-gradle-home-provision),
//!   then compare the content tree and the security digest again.
//!   A `fail` is re-run `rerun_on_fail` times on a fresh checkout. Under the
//!   lock again: the results are appended only when the run did not end and
//!   no other result for `(sha, stack)` arrived after the job — otherwise
//!   they are discarded. Receipts are `runs/<run>/verify/<seq>.json`.
//! - [`remove_run_dirs`]: `abort` removes the run's verify directories.
//!
//! Gates come from the profile copy `start` put in the bundle — never from
//! the leader or the checkout (#57·#96). Executables resolve only within
//! §13's four grades (#320). Nothing an agent wrote is an input (#193·#378).

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use af_core::ledger::{Record, sha256_hex};
use af_core::record::{ObservedGateResult, Payload, StackPin, VerifyNetwork, VerifyResult};
use af_core::secret::secret_shaped;
use af_decl::profile::{gate_display_id, gate_is_required};
use af_evidence::gate::{self, GateMode, Observed, Outcome, Receipt};
use af_evidence::{changed, env as venv, junit, relativize, spec};
use af_install::kitjson::KitRecord;
use af_sandbox::{Backend, Limits, Network, SystemView, VerifyPaths};
use serde_json::{Map, Value, json};

use crate::gitctl::{Ctl, Mode};
use crate::store::{AppendError, RunDir, RunLock};
use crate::{decl, start};

/// A gate's timeout when the profile declares none (`[추정]`).
pub const DEFAULT_TIMEOUT_S: u64 = 600;
const PROVISION_TIMEOUT_S: u64 = 600;
/// The JVM stack's toolchain probe (`java -version`, §32.x).
const PROBE_TIMEOUT_S: u64 = 60;
/// The controller-owned init script in the run Gradle home (§32.x).
const GRADLE_INIT_SCRIPT: &str = "agent-flow-verify.gradle";
/// Every project's build directory goes below `$AF_VERIFY_GRADLE_BUILD_DIR`
/// (the checkout bracket has no exclusions, §9 (3)).
const GRADLE_INIT_BODY: &str = "// agent-flow verify (controller-owned; rewritten before every verify).\n\
// Build outputs go to the verify scratch, never into the checkout.\n\
def afBuildDir = System.getenv('AF_VERIFY_GRADLE_BUILD_DIR')\n\
if (afBuildDir != null) {\n\
    allprojects { p ->\n\
        def rel = p.path == ':' ? '_root' : p.path.substring(1).replace(':', '/')\n\
        if (p.gradle.parent != null) {\n\
            rel = '_included/' + p.rootProject.name + '/' + rel\n\
        }\n\
        p.layout.buildDirectory.set(new File(afBuildDir, rel))\n\
    }\n\
}\n\
allprojects { p ->\n\
    p.tasks.withType(Test).configureEach { t ->\n\
        t.doFirst {\n\
            if (!t.jvmArgs.any { it.contains('byte-buddy-agent') }) {\n\
                def agent = t.classpath.files.find {\n\
                    it.name.startsWith('byte-buddy-agent-') && it.name.endsWith('.jar')\n\
                }\n\
                if (agent != null) {\n\
                    t.jvmArgs(\"-javaagent:${agent.absolutePath}\")\n\
                }\n\
            }\n\
        }\n\
    }\n\
}\n";
const OUTPUT_LIMIT: usize = 1 << 20;
/// Bytes of each stream kept in the receipt.
const RECEIPT_OUTPUT: usize = 64 * 1024;
/// Skill companion directories never run as gates (§13 R14).
const SKILL_DIRS: [&str; 4] = [
    ".agent-flow/skills",
    ".agent-flow/team-skills",
    ".agent-flow/local-skills",
    ".agent-flow/project-skills",
];
/// The host toolchain words (§13 (ii)).
const TOOLCHAIN_WORDS: [&str; 5] = ["python", "python3", "git", "uv", "node"];

pub fn profile_copy_name(stack: &str) -> String {
    format!("profile.{stack}.json")
}

/// The bundle copy of a pinned Gradle init script (§32.x
/// feat/1a-gradle-home-provision).
pub fn gradle_init_copy_name(stack: &str, name: &str) -> String {
    format!("gradle-init.{stack}.{name}")
}

type Fail = (String, u8);

// --- gate classification (shared with `start`) -------------------------------------------

/// Whether a gate's command is a project tool (§13 (iii)): a bare word that
/// is not a host toolchain word, or `python -m <module>`.
pub fn is_project_tool(argv: &[String]) -> bool {
    let Some(word) = argv.first() else {
        return false;
    };
    if word.contains('/') {
        return false;
    }
    if matches!(word.as_str(), "python" | "python3") {
        return argv.get(1).is_some_and(|a| a == "-m");
    }
    !TOOLCHAIN_WORDS.contains(&word.as_str())
}

/// Whether a gate is a test gate whose JUnit receipt is required (§9 (4)).
pub fn is_test_gate(argv: &[String]) -> bool {
    match argv.first().map(String::as_str) {
        Some("pytest" | "py.test") => true,
        Some("python" | "python3") => {
            argv.get(1).is_some_and(|a| a == "-m") && argv.get(2).is_some_and(|m| m == "pytest")
        }
        _ => false,
    }
}

/// Gradle options whose value is the next argument (that value is not a task).
const GRADLE_VALUE_OPTIONS: [&str; 16] = [
    "-x",
    "--exclude-task",
    "-p",
    "--project-dir",
    "-I",
    "--init-script",
    "-c",
    "--settings-file",
    "-b",
    "--build-file",
    "-g",
    "--gradle-user-home",
    "--tests",
    "--console",
    "--warning-mode",
    "--include-build",
];

/// Whether a JVM stack's gate is a Gradle test gate (§32.x
/// feat/1b-stack-verify): `gradlew`/`gradle` with a task whose last `:`
/// component is `test` or `test…UnitTest`; its `test-results` JUnit files
/// are the receipt.
pub fn is_gradle_test_gate(argv: &[String]) -> bool {
    let Some(word) = argv.first() else {
        return false;
    };
    let name = word.rsplit('/').next().unwrap_or(word);
    if !matches!(name, "gradlew" | "gradle") {
        return false;
    }
    let mut skip = false;
    for arg in &argv[1..] {
        if skip {
            skip = false;
            continue;
        }
        if arg.starts_with('-') {
            skip = GRADLE_VALUE_OPTIONS.contains(&arg.as_str());
            continue;
        }
        let task = arg.rsplit(':').next().unwrap_or(arg);
        if matches!(task, "test" | "e2eTest" | "screenTest")
            || (task.starts_with("test") && task.ends_with("UnitTest"))
        {
            return true;
        }
    }
    false
}

/// At most this many Gradle result files are read (§32.x feat/1b-stack-verify).
const GRADLE_RESULTS_MAX: usize = 4096;
const GRADLE_RESULTS_DEPTH: usize = 12;

/// The `test-results/**/TEST-*.xml` files below a Gradle build directory
/// (regular files only, symlinks not followed, byte order); `Err` when there
/// are more than [`GRADLE_RESULTS_MAX`].
fn gradle_result_files(build: &Path) -> Result<Vec<PathBuf>, ()> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize, bool)> = vec![(build.to_path_buf(), 0, false)];
    while let Some((dir, depth, inside)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() && depth < GRADLE_RESULTS_DEPTH {
                stack.push((entry.path(), depth + 1, inside || name == "test-results"));
            } else if kind.is_file()
                && inside
                && name.starts_with("TEST-")
                && name.ends_with(".xml")
            {
                out.push(entry.path());
                if out.len() > GRADLE_RESULTS_MAX {
                    return Err(());
                }
            }
        }
    }
    af_core::sort::by(&mut out, &mut |a, b| {
        a.as_os_str()
            .as_encoded_bytes()
            .cmp(b.as_os_str().as_encoded_bytes())
    });
    Ok(out)
}

/// Remove every `test-results` directory below a Gradle build directory
/// (no symlink followed): an earlier gate's results never count for a later one.
fn clear_gradle_results(build: &Path) {
    let mut stack = vec![(build.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if entry.file_name() == "test-results" {
                let _ = remove_tree(&entry.path());
            } else if depth < GRADLE_RESULTS_DEPTH {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
}

// --- evidence.tree -----------------------------------------------------------------------

/// `integration_base_oid` of the run.
pub fn base_oid(records: &[Record]) -> Option<String> {
    records.iter().find_map(|r| match &r.payload {
        Payload::RunCreated(c) => Some(c.integration_base_oid.clone()),
        _ => None,
    })
}

fn changed_paths_max(records: &[Record]) -> usize {
    records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::PolicyPinned(l) => Some(l.changed_paths_max as usize),
            _ => None,
        })
        .unwrap_or(4096)
}

/// Whether `git status --porcelain -z` output shows a change other than an
/// untracked runtime record v2 itself writes (`.agent-flow-scratch/` spool).
fn dirty(status: &[u8]) -> bool {
    !dirty_paths(status).is_empty()
}

/// The paths of `git status --porcelain -z` output that make the tree
/// dirty (an unparsable item counts as `?`).
fn dirty_paths(status: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut items = status.split(|b| *b == 0).filter(|i| !i.is_empty());
    while let Some(item) = items.next() {
        if item.len() < 4 {
            out.push("?".to_owned());
            continue;
        }
        let path = String::from_utf8_lossy(&item[3..]).into_owned();
        if matches!(item[0], b'R' | b'C') {
            items.next();
        }
        let runtime = item.starts_with(b"??")
            && af_boundary::snapshot::RUNTIME_RECORD_PREFIXES
                .iter()
                .any(|p| path.starts_with(p));
        if !runtime {
            out.push(path);
        }
    }
    out
}

/// The `tree_hint:` line of `continue` (§33.13): what keeps the int ws
/// dirty now, for display only (never recorded, never a Decision input).
pub fn tree_hint(ctl: &Ctl, ws: &Path) -> Option<String> {
    let status = ctl
        .observe(
            ws,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        )
        .ok()?;
    let paths = dirty_paths(&status);
    if paths.is_empty() {
        return None;
    }
    let shown: Vec<&str> = paths.iter().take(8).map(String::as_str).collect();
    let more = paths.len().saturating_sub(shown.len());
    Some(format!(
        "tree_hint: dirty — not committed: {}{} — commit everything, `.agent-flow/spec.md` included \
         (the controller takes only a clean committed tree), then run `af continue` again",
        shown.join(", "),
        if more > 0 {
            format!(" (+{more} more)")
        } else {
            String::new()
        }
    ))
}

/// The `evidence.tree` payload of the int ws now (`None`: unborn HEAD).
pub fn observe_tree(ctl: &Ctl, ws: &Path, records: &[Record]) -> Result<Option<Value>, String> {
    let Some(base) = base_oid(records) else {
        return Ok(None);
    };
    let Some(head) = ctl.commit_of(ws, "HEAD").map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let status = ctl
        .observe(
            ws,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        )
        .map_err(|e| e.to_string())?;
    let tree = ctl
        .observe(ws, &["rev-parse", "--verify", &format!("{head}^{{tree}}")])
        .map_err(|e| e.to_string())?;
    let tree = String::from_utf8_lossy(&tree).trim().to_owned();
    let diff = ctl
        .observe(
            ws,
            &[
                "-c",
                "diff.renames=false",
                "-c",
                "core.quotePath=false",
                "diff-tree",
                "-r",
                "--name-only",
                "-z",
                "--no-renames",
                &base,
                &head,
            ],
        )
        .map_err(|e| e.to_string())?;
    let c = changed::changed_paths(&diff, changed_paths_max(records));
    Ok(Some(json!({
        "sha": head, "clean": !dirty(&status),
        "diff": {"base_oid": base, "target_oid": head},
        "changed_paths": c.paths, "changed_paths_digest": c.digest,
        "changed_paths_truncated": c.truncated, "tree_hash": tree,
    })))
}

/// Whether `payload` is worth recording: it differs from the latest tree in
/// `(sha, clean, tree_hash)`; a base tree only replaces an earlier tree.
pub fn tree_is_new(records: &[Record], payload: &Value) -> bool {
    let latest = records.iter().rev().find_map(|r| match &r.payload {
        Payload::EvidenceTree(t) => {
            Some((t.sha.clone(), t.clean, t.tree_hash.clone(), t.spec_overlay))
        }
        _ => None,
    });
    let at_base = payload["sha"] == payload["diff"]["base_oid"];
    if at_base && latest.is_none() {
        return false;
    }
    latest
        != Some((
            payload["sha"].as_str().unwrap_or("").to_owned(),
            payload["clean"].as_bool().unwrap_or(false),
            payload["tree_hash"].as_str().map(str::to_owned),
            payload["spec_overlay"].as_bool().unwrap_or(false),
        ))
}

// --- appends -------------------------------------------------------------------------------

/// The `(task, attempt)` envelope of a branch's task-scope verify while it
/// runs (proposal parallel-fanout §3.2): its receipts name their branch.
static TASK_ENVELOPE: std::sync::Mutex<Option<(String, u64)>> = std::sync::Mutex::new(None);

pub(crate) fn rec(kind: &str, payload: Value) -> Map<String, Value> {
    let envelope = TASK_ENVELOPE.lock().ok().and_then(|g| g.clone());
    start::record(
        kind,
        payload,
        start::controller_actor(),
        envelope.as_ref().map(|(t, _)| t.as_str()),
        envelope.as_ref().map(|(_, a)| *a),
    )
}

/// The task-scope verify of a branch candidate (proposal parallel-fanout
/// §3.2): the pinned gates on exactly `sha`, the same sandbox and
/// provisioning as every verify, receipts in the branch's task envelope, no
/// spec or integrity facts (those belong to the integrated tree's verify).
/// Task verifies run one at a time under the run's verify lock (§9 decision
/// 7): a verify result never depends on another branch's verify running.
pub(crate) fn task(
    cx: &Context<'_>,
    task: &str,
    attempt: u64,
    sha: &str,
    stacks: &[String],
) -> Result<Ran, Fail> {
    let path = cx
        .common
        .join("agent-flow")
        .join("runs")
        .join(cx.run)
        .join("task-verify.lock");
    let lock_dl =
        std::time::Instant::now() + crate::seams::lock_deadline(std::time::Duration::from_secs(60));
    let file = crate::control::TimedLock::acquire_until(
        &path,
        "verify-task",
        lock_dl,
        crate::control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        crate::control::LockError::Busy(m) => (format!("busy: {m}"), 3),
        crate::control::LockError::Io(ioe) => (format!("task verify lock: {ioe}"), 1),
    })?;
    if let Ok(mut g) = TASK_ENVELOPE.lock() {
        *g = Some((task.to_owned(), attempt));
    }
    let ran = run_as(cx, sha, stacks, true);
    if let Ok(mut g) = TASK_ENVELOPE.lock() {
        *g = None;
    }
    drop(file);
    ran
}

fn read_locked_tail(dir: &RunDir, run: &str) -> Result<(Vec<Record>, String), Fail> {
    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let read = af_core::read(&bytes, run);
    if read.error.is_some() {
        return Err(("the ledger became unreadable under the run lock".into(), 1));
    }
    let tail = read.ledger.tail_hash().to_owned();
    Ok((read.ledger.records, tail))
}

pub(crate) fn read_locked(dir: &RunDir, run: &str) -> Result<Vec<Record>, Fail> {
    read_locked_tail(dir, run).map(|(records, _)| records)
}

fn map_append_err(dir: &RunDir, lock: &RunLock, run: &str, err: AppendError) -> Fail {
    match err {
        AppendError::AbortedIntent => {
            let _ = crate::scope::check_intent_under_lock(dir, dir.common(), run, lock);
            (
                "run_not_live: run has pending abort intent; nothing more appended".into(),
                2,
            )
        }
        AppendError::Conflict => (
            "the ledger changed under the run lock; nothing more appended".into(),
            1,
        ),
        AppendError::Io(e) | AppendError::DurabilityPending(e) => {
            if e.kind() == std::io::ErrorKind::TimedOut {
                (format!("busy: {e}"), 3)
            } else {
                (format!("cannot append: {e}"), 1)
            }
        }
    }
}

/// Append `records` (lock held); `receipts[i]` is written as
/// `verify/<seq>.json` of record `i` before it.
pub(crate) fn append_held(
    dir: &RunDir,
    lock: &RunLock,
    run: &str,
    records: Vec<Map<String, Value>>,
    receipts: &[Option<Vec<u8>>],
) -> Result<Vec<u64>, Fail> {
    append_held_inner(dir, lock, run, records, receipts, true)
}

/// Legacy unscoped cost-retention path on SIGINT (test_budget_recovery.py):
/// still enforces `abort.intent`, but allows persisting already-observed
/// reviewer costs on unscoped runs after `af_sandbox::interrupted()` is set.
pub(crate) fn append_held_retaining_unscoped_cost(
    dir: &RunDir,
    lock: &RunLock,
    run: &str,
    records: Vec<Map<String, Value>>,
    receipts: &[Option<Vec<u8>>],
) -> Result<Vec<u64>, Fail> {
    append_held_inner(dir, lock, run, records, receipts, false)
}

fn append_held_inner(
    dir: &RunDir,
    lock: &RunLock,
    run: &str,
    records: Vec<Map<String, Value>>,
    receipts: &[Option<Vec<u8>>],
    check_interrupted: bool,
) -> Result<Vec<u64>, Fail> {
    let mut seqs = Vec::new();
    for (i, mut record) in records.into_iter().enumerate() {
        if check_interrupted && af_sandbox::interrupted() {
            return Err(("interrupted; nothing was recorded".into(), 130));
        }
        crate::scope::check_intent_under_lock(dir, dir.common(), run, lock)?;
        record.insert("run".into(), json!(run));
        let bytes = dir
            .read_ledger()
            .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
        let read = af_core::read(&bytes, run);
        if read.error.is_some() {
            return Err(("the ledger became unreadable under the run lock".into(), 1));
        }
        let next = read.ledger.records.len() as u64 + 1;
        if let Some(Some(body)) = receipts.get(i) {
            dir.write_in(lock, "verify", &format!("{next}.json"), body)
                .map_err(|e| (format!("cannot keep the verify receipt: {e}"), 1))?;
            // §35 11: the fact pins the receipt bytes written before it.
            if record.get("type").and_then(Value::as_str) == Some("evidence.verify")
                && let Some(payload) = record.get_mut("payload").and_then(Value::as_object_mut)
            {
                payload.insert(
                    "receipt".into(),
                    json!({"sha256": af_core::ledger::sha256_hex(body), "bytes": body.len()}),
                );
            }
        }
        if check_interrupted && af_sandbox::interrupted() {
            return Err(("interrupted; nothing was recorded".into(), 130));
        }
        match dir.append_locked(lock, record, read.ledger.tail_hash()) {
            Ok(seq) => seqs.push(seq),
            Err(err) => return Err(map_append_err(dir, lock, run, err)),
        }
    }
    Ok(seqs)
}

// --- the pinned profile --------------------------------------------------------------------

pub(crate) struct Gate {
    pub(crate) id: String,
    pub(crate) argv: Vec<String>,
    required: bool,
    phase: String,
    execution: String,
    timeout_s: u64,
    /// `network: required` (§9 G-P8; omitted or `none` = false).
    network_required: bool,
    mode: GateMode,
    builtin: Option<Builtin>,
}

struct Builtin {
    spec: af_evidence::lint::Spec,
    params: Value,
}

impl Gate {
    fn display_id(&self) -> &str {
        gate_display_id(&self.id, self.mode == GateMode::Observe)
    }
}

fn lint_gates(profile: &Value, observe_enabled: bool) -> Vec<Gate> {
    af_core::lint::KINDS
        .into_iter()
        .filter_map(|kind| {
            let params = profile["lint"].get(kind)?;
            let spec = af_evidence::lint::Spec::from_json(kind, params)?;
            let mode = match params.get("mode").and_then(Value::as_str) {
                Some("observe") if observe_enabled => GateMode::Observe,
                _ => GateMode::Enforce,
            };
            Some(Gate {
                id: af_core::lint::gate_id(kind),
                argv: Vec::new(),
                required: gate_is_required(params, observe_enabled),
                phase: af_decl::profile::DEFAULT_PHASE.to_owned(),
                execution: "local".to_owned(),
                timeout_s: DEFAULT_TIMEOUT_S,
                network_required: false,
                mode,
                builtin: Some(Builtin {
                    spec,
                    params: params.clone(),
                }),
            })
        })
        .collect()
}

pub(crate) struct StackProfile {
    pub(crate) pin: StackPin,
    pub(crate) gates: Vec<Gate>,
    pub(crate) packages: Vec<String>,
    pub(crate) test_paths: Vec<String>,
    pub(crate) test_config_paths: Vec<String>,
    pub(crate) judge_inputs: Vec<String>,
    pub(crate) test_paths_null: bool,
    /// `provision.gradle` (§32.x feat/1a-jvm-android-verify): `Some` makes
    /// the stack a JVM stack.
    gradle: Option<GradleDecl>,
    uses_mode: bool,
}

/// A JVM stack's `provision.gradle`, with the pinned init scripts' bundle
/// bytes (checked against the pin, §32.x feat/1a-gradle-home-provision).
struct GradleDecl {
    ro_dep_cache: Option<String>,
    wrapper_dists: Option<String>,
    /// `(init.d name, bytes)` in pin order.
    init_scripts: Vec<(String, Vec<u8>)>,
    /// `read_dirs[]`: declared read-only JVM directories (`~/.m2/repository`,
    /// §32.x feat/1b-stack-verify).
    read_dirs: Vec<String>,
    /// `prefetch: true` (§32.x feat/1b-gradle-prefetch, #103 안 A2).
    prefetch: bool,
}

pub(crate) fn pinned_stacks(records: &[Record]) -> Vec<StackPin> {
    records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::BundlePinned(b) => Some(b.profile.stacks.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// Whether `start` pinned `verify_network: none_enforced` (§32.x
/// feat/1b-network-gates): every `network: none` gate then runs isolated
/// or not at all. Runs of earlier kits record `inherit`.
fn none_enforced(records: &[Record]) -> bool {
    records.iter().any(|r| {
        matches!(&r.payload, Payload::RunCreated(c)
            if c.verify_network == Some(VerifyNetwork::NoneEnforced))
    })
}

/// Whether the run's `start` wrote profile copies into the bundle (PR 10+
/// kits mark the run with `run.created.verify_network`, §32.13).
pub fn has_profile_copies(records: &[Record]) -> bool {
    records.iter().any(|r| match &r.payload {
        Payload::RunCreated(c) => c.verify_network.is_some(),
        _ => false,
    })
}

/// The bundle state of the profile copies: `None` when they all resolve to
/// their pins, else `Some(missing)`.
pub fn profile_copies_state(dir: &RunDir, records: &[Record]) -> af_core::record::BundleState {
    use af_core::record::BundleState;
    let mut state = BundleState::Same;
    if !has_profile_copies(records) {
        return state;
    }
    for pin in pinned_stacks(records) {
        // The pinned Gradle init scripts are bundle members too (§32.x
        // feat/1a-gradle-home-provision).
        let mut init_state = BundleState::Same;
        for init in &pin.gradle_init {
            let member = match dir.read_in("bundle", &gradle_init_copy_name(&pin.id, &init.name)) {
                Ok(None) => BundleState::Missing,
                Err(e) => crate::interp::member_state(Err(e), ""),
                Ok(Some(bytes)) if sha256_hex(&bytes) != init.sha256 => BundleState::Mismatch,
                Ok(Some(_)) => BundleState::Same,
            };
            init_state = crate::interp::worse(init_state, member);
        }
        let member = match dir.read_in("bundle", &profile_copy_name(&pin.id)) {
            Ok(None) => BundleState::Missing,
            Err(e) => crate::interp::member_state(Err(e), ""),
            // A profile that resolves but whose init scripts do not: theirs is the state.
            Ok(Some(_))
                if stack_profile(dir, &pin).is_none() && init_state == BundleState::Same =>
            {
                BundleState::Mismatch
            }
            Ok(Some(_)) => init_state,
        };
        state = crate::interp::worse(state, member);
    }
    state
}

/// The stack's profile from the bundle copy, re-resolved and checked
/// against the pin's digests (`None`: missing or not the pinned profile).
fn resolve_pinned_profile(dir: &RunDir, pin: &StackPin) -> Option<af_decl::profile::Resolved> {
    let bytes = dir.read_in("bundle", &profile_copy_name(&pin.id)).ok()??;
    let copy: Value = serde_json::from_slice(&bytes).ok()?;
    let resolved = decl::resolve_copy(&pin.profile, &copy).ok()?;
    if resolved.digest != pin.digest || resolved.local_override_digest != pin.local_override_digest
    {
        return None;
    }
    Some(resolved)
}

pub(crate) fn bundle_uses_gate_mode(common: &Path, run: &str, records: &[Record]) -> bool {
    let Ok(dir) = RunDir::open(common, run) else {
        return false;
    };
    pinned_stacks(records)
        .iter()
        .any(|pin| resolve_pinned_profile(&dir, pin).is_some_and(|p| p.uses_gate_mode))
}

pub(crate) fn stack_profile(dir: &RunDir, pin: &StackPin) -> Option<StackProfile> {
    let resolved = resolve_pinned_profile(dir, pin)?;
    let p = &resolved.profile;
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let uses_mode = resolved.uses_gate_mode;
    let observe_enabled = !crate::seams::disabled("observe_mode");
    let mut gates: Vec<Gate> = p["gates"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|g| {
                    let mode = match g.get("mode").and_then(Value::as_str) {
                        Some("observe") if observe_enabled => GateMode::Observe,
                        _ => GateMode::Enforce,
                    };
                    Gate {
                        id: g["id"].as_str().unwrap_or("").to_owned(),
                        argv: strings(&g["command"]),
                        required: gate_is_required(g, observe_enabled),
                        phase: g["phase"].as_str().unwrap_or("pre-commit").to_owned(),
                        execution: g["execution"].as_str().unwrap_or("local").to_owned(),
                        timeout_s: g["timeout_s"].as_u64().unwrap_or(DEFAULT_TIMEOUT_S),
                        network_required: g["network"].as_str() == Some("required"),
                        mode,
                        builtin: None,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    gates.extend(lint_gates(p, observe_enabled));
    let gradle = match p["provision"]["gradle"].as_object() {
        None => None,
        Some(g) => {
            let path = |key: &str| g.get(key).and_then(Value::as_str).map(str::to_owned);
            // Only the bundle copies run, and only when they are the pinned bytes.
            let mut init_scripts = Vec::new();
            for init in &pin.gradle_init {
                let bytes = dir
                    .read_in("bundle", &gradle_init_copy_name(&pin.id, &init.name))
                    .ok()??;
                if sha256_hex(&bytes) != init.sha256 {
                    return None;
                }
                init_scripts.push((init.name.clone(), bytes));
            }
            Some(GradleDecl {
                ro_dep_cache: path("ro_dep_cache"),
                wrapper_dists: path("wrapper_dists"),
                init_scripts,
                read_dirs: strings(&g.get("read_dirs").cloned().unwrap_or(Value::Null)),
                prefetch: g.get("prefetch").and_then(Value::as_bool) == Some(true),
            })
        }
    };
    Some(StackProfile {
        pin: pin.clone(),
        gates,
        packages: strings(&p["provision"]["packages"]),
        test_paths: strings(&p["test_paths"]),
        test_config_paths: strings(&p["test_config_paths"]),
        judge_inputs: strings(&p["judge_inputs"]),
        test_paths_null: p["test_paths"].is_null(),
        gradle,
        uses_mode,
    })
}

/// The pinned gates, one render line each (`<stack>: <gate> <argv>`; the
/// render's S2, design §8.3). A stack whose copy is missing shows nothing.
pub fn gate_lines(dir: &RunDir, records: &[Record]) -> Vec<String> {
    let mut out = Vec::new();
    for pin in pinned_stacks(records) {
        let Some(profile) = stack_profile(dir, &pin) else {
            continue;
        };
        for gate in &profile.gates {
            let what = match &gate.builtin {
                Some(builtin) => format!("kit built-in {}", builtin.spec.kind.name()),
                None => format!("`{}`", gate.argv.join(" ")),
            };
            out.push(format!(
                "{}: {} {what}{}",
                pin.id,
                gate.display_id(),
                if gate.required { "" } else { " (optional)" }
            ));
        }
    }
    out
}

// --- toolchain and executable grades ------------------------------------------------------

/// Host toolchain pins (§13 (ii)): name → canonical path.
struct Toolchain {
    pins: Vec<(&'static str, PathBuf)>,
    /// Directory pins (`java`, `android-sdk`, §32.x): name → pin.
    dirs: Vec<(&'static str, DirPin)>,
    /// The npm of the pinned node's own distribution (§32.x
    /// feat/1b-node-npm-ci): derived, never searched on PATH.
    npm: Option<NpmPin>,
}

/// npm as the pinned node distribution carries it:
/// `<prefix>/lib/node_modules/npm` with `bin/npm-cli.js`, `bin/npx-cli.js`.
#[derive(Clone)]
struct NpmPin {
    /// The npm package directory (read-only in the verify read set).
    package: PathBuf,
    cli: PathBuf,
    npx: PathBuf,
}

impl NpmPin {
    /// The npm beside `node` (its canonical path): `<node>/../../lib/node_modules/npm`.
    fn beside(node: &Path) -> Option<NpmPin> {
        let package = node
            .parent()?
            .parent()?
            .join("lib")
            .join("node_modules")
            .join("npm");
        let package = fs::canonicalize(&package).ok()?;
        let cli = package.join("bin").join("npm-cli.js");
        let npx = package.join("bin").join("npx-cli.js");
        (fs::symlink_metadata(&cli).is_ok_and(|m| m.is_file())
            && fs::symlink_metadata(&npx).is_ok_and(|m| m.is_file()))
        .then_some(NpmPin { package, cli, npx })
    }
}

/// A directory toolchain pin: the directory and the read directories its
/// pin records (only the directory itself and top-level `/etc/java-*`
/// entries are taken, and only existing ones).
#[derive(Clone)]
struct DirPin {
    path: PathBuf,
    read_dirs: Vec<PathBuf>,
}

impl Toolchain {
    fn of(record: &KitRecord) -> Toolchain {
        let mut pins = Vec::new();
        for name in ["git", "uv", "python", "node"] {
            if let Some(path) = record.toolchain_path(name) {
                pins.push((name, fs::canonicalize(&path).unwrap_or(path)));
            }
        }
        let mut dirs = Vec::new();
        for name in af_install::toolchain::DIR_TOOLCHAIN {
            let Some(path) = record.toolchain_path(name) else {
                continue;
            };
            let listed: Vec<PathBuf> = record
                .value
                .get("toolchain")
                .and_then(|t| t.get(name))
                .and_then(|p| p.get("read_dirs"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(PathBuf::from)
                        .collect()
                })
                .unwrap_or_default();
            let mut read_dirs = vec![path.clone()];
            for dir in listed {
                if dir != path
                    && af_install::toolchain::is_etc_java(&dir)
                    && dir.is_dir()
                    && !read_dirs.contains(&dir)
                {
                    read_dirs.push(dir);
                }
            }
            dirs.push((name, DirPin { path, read_dirs }));
        }
        let npm = pins
            .iter()
            .find(|(n, _)| *n == "node")
            .and_then(|(_, node)| NpmPin::beside(node));
        Toolchain { pins, dirs, npm }
    }

    fn dir(&self, name: &str) -> Option<&DirPin> {
        self.dirs.iter().find(|(n, _)| *n == name).map(|(_, p)| p)
    }

    fn get(&self, name: &str) -> Option<&Path> {
        self.pins
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, p)| p.as_path())
    }

    fn for_word(&self, word: &str) -> Option<&Path> {
        match word {
            "python" | "python3" => self.get("python"),
            "git" | "uv" | "node" => self.get(word),
            _ => None,
        }
    }

    fn is_pin(&self, path: &Path) -> bool {
        self.pins.iter().any(|(_, p)| p == path)
    }

    fn dirs(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for (_, path) in &self.pins {
            if let Some(parent) = path.parent()
                && !out.iter().any(|d| d == parent)
            {
                out.push(parent.to_path_buf());
            }
        }
        out
    }
}

/// Whether `path` lies in the verify read set's system directories or a
/// toolchain pin directory (a PATH command must not widen the set, §9).
fn in_read_set(path: &Path, tools: &Toolchain) -> bool {
    let system = ["/usr", "/bin", "/sbin"]
        .iter()
        .any(|d| path.starts_with(d))
        || path
            .components()
            .nth(1)
            .is_some_and(|c| c.as_os_str().to_string_lossy().starts_with("lib"));
    system
        || tools
            .dirs()
            .iter()
            .any(|d| path.parent() == Some(d.as_path()))
}

/// `path` without `.`/`..` (lexical; `None` when `..` climbs above the root).
fn normalized(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

/// Roots no PATH candidate may live under (§13 (ii) exclusions).
struct Excluded {
    roots: Vec<PathBuf>,
}

impl Excluded {
    fn contains(&self, path: &Path) -> bool {
        path.components().any(|c| c.as_os_str() == "node_modules")
            || self.roots.iter().any(|r| path.starts_with(r))
    }
}

struct Resolved {
    program: PathBuf,
    /// Arguments between the program and the gate's own (`npm` → its cli script).
    lead: Vec<OsString>,
    /// The interpreter and `sys.path[0]` a self-import check runs with.
    python: Option<(PathBuf, PathBuf)>,
}

/// Where a gate's first word resolves (§13 grades, §9 v2.10.13); `Err` is
/// `unavailable` with its reason, nothing runs.
#[allow(clippy::too_many_arguments)]
fn resolve_word(
    argv: &[String],
    cwd: &Path,
    checkout: &Path,
    venv_bin: Option<&Path>,
    node_bin: Option<&Path>,
    declared: bool,
    tools: &Toolchain,
    excluded: &Excluded,
    inherited_path: &str,
) -> Result<Resolved, String> {
    let word = argv.first().ok_or("empty_command")?;
    let unclassified = || "unclassified_executable".to_owned();
    if word.contains('/') {
        let lexical = normalized(&cwd.join(word)).ok_or_else(unclassified)?;
        let real = fs::canonicalize(&lexical).unwrap_or_else(|_| lexical.clone());
        let inside = |p: &Path| {
            p.starts_with(checkout) && !SKILL_DIRS.iter().any(|d| p.starts_with(checkout.join(d)))
        };
        if !inside(&lexical) || !inside(&real) {
            return Err(unclassified());
        }
        let python = script_python(&real, tools);
        return Ok(Resolved {
            program: lexical,
            lead: Vec::new(),
            python,
        });
    }
    let project = is_project_tool(argv);
    // `npm`/`npx` of an npm-provisioned stack: the pinned node running the
    // npm of its own distribution (§32.x feat/1b-node-npm-ci), never PATH.
    if node_bin.is_some()
        && matches!(word.as_str(), "npm" | "npx")
        && let (Some(node), Some(npm)) = (tools.get("node"), &tools.npm)
    {
        let cli = if word == "npm" { &npm.cli } else { &npm.npx };
        return Ok(Resolved {
            program: node.to_path_buf(),
            lead: vec![cli.clone().into_os_string()],
            python: None,
        });
    }
    for bin in [venv_bin, node_bin].into_iter().flatten() {
        let candidate = bin.join(word);
        if candidate.exists() {
            let real = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
            if !(real.starts_with(checkout) || tools.is_pin(&real)) {
                return Err(unclassified());
            }
            return Ok(Resolved {
                program: candidate,
                lead: Vec::new(),
                python: None,
            });
        }
    }
    if let Some(pin) = tools.for_word(word) {
        if project && venv_bin.is_none() && !declared {
            return Err("undeclared_project_tool".into());
        }
        let python = matches!(word.as_str(), "python" | "python3")
            .then(|| (pin.to_path_buf(), cwd.to_path_buf()));
        return Ok(Resolved {
            program: pin.to_path_buf(),
            lead: Vec::new(),
            python,
        });
    }
    if !declared {
        return Err(if venv_bin.is_some() || node_bin.is_some() {
            unclassified()
        } else {
            "undeclared_project_tool".into()
        });
    }
    for dir in inherited_path.split(':').filter(|d| d.starts_with('/')) {
        let candidate = Path::new(dir).join(word);
        if !candidate.is_file() {
            continue;
        }
        let real = fs::canonicalize(&candidate).unwrap_or(candidate.clone());
        if excluded.contains(Path::new(dir))
            || excluded.contains(&real)
            || !in_read_set(&real, tools)
        {
            continue;
        }
        let python = script_python(&real, tools);
        return Ok(Resolved {
            program: real,
            lead: Vec::new(),
            python,
        });
    }
    Err(unclassified())
}

/// The python a script runs with (its shebang; `env python3` and the python
/// pin are the pin) and the `sys.path[0]` it gets (the script's directory).
fn script_python(script: &Path, tools: &Toolchain) -> Option<(PathBuf, PathBuf)> {
    let head = fs::read(script).ok()?;
    let first = head.split(|b| *b == b'\n').next()?;
    let line = String::from_utf8_lossy(first.strip_prefix(b"#!")?).into_owned();
    let mut words = line.split_whitespace();
    let interp = words.next()?;
    let name = Path::new(interp)
        .file_name()?
        .to_string_lossy()
        .into_owned();
    let python = if name == "env" {
        let target = words.next()?;
        target
            .starts_with("python")
            .then(|| tools.get("python"))??
            .to_path_buf()
    } else if name.starts_with("python") {
        fs::canonicalize(interp).ok()?
    } else {
        return None;
    };
    Some((python, script.parent()?.to_path_buf()))
}

// --- the sandboxed execution ---------------------------------------------------------------

#[derive(Clone)]
struct Layout {
    base: PathBuf,
    checkout: PathBuf,
    scratch: PathBuf,
    tmp: PathBuf,
    junit: PathBuf,
    ctl: PathBuf,
    cache: PathBuf,
}

impl Layout {
    fn new(base: PathBuf, cache: PathBuf) -> Layout {
        let scratch = base.join("scratch");
        Layout {
            checkout: base.join("checkout"),
            tmp: scratch.join("tmp"),
            junit: scratch.join("junit"),
            ctl: base.join("ctl"),
            scratch,
            cache,
            base,
        }
    }
}

struct Sandbox<'a> {
    backend: Backend,
    view: SystemView,
    layout: &'a Layout,
    job_dir: &'a Path,
    protect: Vec<PathBuf>,
    dir: &'a RunDir,
    leader: &'a Path,
    common: &'a Path,
    run: &'a str,
    scope_ctx: &'a crate::scope::WorkScopeContext,
    job_seq: u64,
    leaf_seq: &'a std::cell::Cell<usize>,
    leaf_cleanup_failed: &'a std::cell::Cell<bool>,
    refused: &'a std::cell::RefCell<Option<Fail>>,
    spawned: &'a std::cell::Cell<bool>,
    wait_budget: Option<&'a std::cell::RefCell<crate::attach::WaitBudget>>,
}

struct ChildReceiptGuard(Option<PathBuf>);

impl Drop for ChildReceiptGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) fn kill_session_members(pid: u32) {
    let self_pid = std::process::id();
    if pid <= 1 || pid == self_pid {
        return;
    }
    for member in af_sandbox::supervise::session_members(pid) {
        if member <= 1 || member == self_pid {
            continue;
        }
        if let Some(p) = i32::try_from(member)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
        }
    }
}

pub(crate) fn end_unscoped_children_until(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    deadline: std::time::Instant,
) -> bool {
    let pin = match pinned_state_root {
        Some(sr) => crate::scope::PinnedStateRoot::Pinned(sr.to_path_buf()),
        None => crate::scope::read_pinned_state_root_strict(common, run),
    };
    let mut live: Vec<(u32, u64)> = Vec::new();
    for root in run_roots_by_id_with_pin(&pin, run) {
        let Ok(jobs) = fs::read_dir(&root) else {
            continue;
        };
        for job in jobs.flatten() {
            let Ok(files) = fs::read_dir(job.path().join("ctl")) else {
                continue;
            };
            for f in files.flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                if !name.starts_with("verify-") && !name.starts_with("reviewer-") {
                    continue;
                }
                let Some(text) = crate::scope::read_small_regular_file(&f.path()) else {
                    continue;
                };
                if let Some((pid, start)) = text.trim().split_once(':')
                    && let (Ok(pid), Ok(start)) = (pid.parse::<u32>(), start.parse::<u64>())
                    && pid > 1
                    && pid != std::process::id()
                    && af_sandbox::still_running(pid, start)
                {
                    live.push((pid, start));
                }
            }
        }
    }
    if live.is_empty() {
        return true;
    }
    if crate::seams::disabled("cgroup_kill") || std::time::Instant::now() >= deadline {
        return false;
    }
    let wait_dl = deadline.min(std::time::Instant::now() + Duration::from_secs(5));
    loop {
        for (pid, start) in &live {
            if af_sandbox::still_running(*pid, *start) {
                kill_session_members(*pid);
            }
        }
        let any_alive = live.iter().any(|(pid, start)| {
            af_sandbox::still_running(*pid, *start)
                || !af_sandbox::supervise::session_members(*pid).is_empty()
        });
        if !any_alive {
            return true;
        }
        if std::time::Instant::now() >= wait_dl {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn leaf_refusal_reason(code: u8) -> &'static str {
    match code {
        3 => "busy",
        2 => "run_not_live",
        _ => "leaf_refused",
    }
}

enum Exec {
    Ran(af_sandbox::Outcome),
    Unavailable(String),
}

impl Sandbox<'_> {
    fn take_refused(&self) -> Option<Fail> {
        self.refused.borrow_mut().take()
    }

    fn has_refused(&self) -> bool {
        self.refused.borrow().is_some()
    }

    /// Pre-flight liveness check before resolving gate argv in `layout.checkout`
    /// so an outside `af continue` whose run was aborted returns exit 2
    /// (`run_not_live`) even if checkout files were already removed.
    /// NOTE: `gate_recheck` disables ONLY Step 6 (post-join re-check), NEVER preflight/Step 2!
    fn preflight_gate_live(&self) -> bool {
        if self.has_refused() || af_sandbox::interrupted() {
            return false;
        }
        let crate::scope::WorkScopeContext::PerInvocation { .. } = self.scope_ctx else {
            return true;
        };
        if crate::seams::disabled("spawn_gate") {
            return true;
        }
        let intent = match self.dir.read_abort_intent() {
            Ok(intent) => intent,
            Err(e) => {
                *self.refused.borrow_mut() = Some((format!("cannot read abort.intent: {e}"), 1));
                return false;
            }
        };
        if intent.is_some() || self.dir.has_checked("aborted.json").unwrap_or(false) {
            *self.refused.borrow_mut() = Some((
                format!("run_not_live: run {} has pending abort intent", self.run),
                2,
            ));
            return false;
        }
        if let Err(err) = crate::scope::check_not_held(self.common, self.run) {
            *self.refused.borrow_mut() = Some(err);
            return false;
        }
        true
    }

    fn run(
        &self,
        argv: &[OsString],
        cwd: &Path,
        env: Vec<(String, String)>,
        read_dirs: Vec<PathBuf>,
        timeout_s: u64,
    ) -> Exec {
        self.run_with_leaf(
            argv,
            cwd,
            env,
            read_dirs,
            timeout_s,
            Network::Inherit,
            "verify",
        )
    }

    fn run_provision(
        &self,
        argv: &[OsString],
        cwd: &Path,
        env: Vec<(String, String)>,
        read_dirs: Vec<PathBuf>,
        timeout_s: u64,
    ) -> Exec {
        self.run_with_leaf(
            argv,
            cwd,
            env,
            read_dirs,
            timeout_s,
            Network::Inherit,
            "provision",
        )
    }

    /// [`Sandbox::run`] with the child's network (§32.x feat/1b-network-gates:
    /// only gate executions are isolated).
    fn run_net(
        &self,
        argv: &[OsString],
        cwd: &Path,
        env: Vec<(String, String)>,
        read_dirs: Vec<PathBuf>,
        timeout_s: u64,
        network: Network,
    ) -> Exec {
        self.run_with_leaf(argv, cwd, env, read_dirs, timeout_s, network, "verify")
    }

    #[allow(clippy::too_many_arguments)]
    fn run_with_leaf(
        &self,
        argv: &[OsString],
        cwd: &Path,
        env: Vec<(String, String)>,
        read_dirs: Vec<PathBuf>,
        timeout_s: u64,
        network: Network,
        role: &str,
    ) -> Exec {
        if self.has_refused() || af_sandbox::interrupted() {
            return Exec::Unavailable("interrupted".into());
        }
        if !self.backend.is_available() {
            return Exec::Unavailable("sandbox_unavailable".into());
        }
        let paths = VerifyPaths {
            checkout: self.layout.checkout.clone(),
            cache: self.layout.cache.clone(),
            scratch: self.layout.scratch.clone(),
            toolchain_dirs: read_dirs,
        };
        let mut profile = af_sandbox::verify_profile(&paths, &self.view);
        profile.cwd = cwd.to_path_buf();
        profile.inherit_env = false;
        profile.network = network;
        for (k, v) in env {
            profile.env.retain(|(key, _)| *key != k);
            profile.env.push((k, v));
        }
        let limits = Limits {
            timeout: Duration::from_secs(timeout_s.max(1)),
            grace: af_sandbox::KILL_GRACE,
            output_limit: OUTPUT_LIMIT,
        };
        if matches!(
            self.scope_ctx,
            crate::scope::WorkScopeContext::Unscoped
                | crate::scope::WorkScopeContext::InWorkerLeaf { .. }
        ) && let Err(err) = crate::scope::check_run_live(self.dir, self.common, self.run)
        {
            *self.refused.borrow_mut() = Some(err);
            return Exec::Unavailable("run_not_live".into());
        }
        let exec_res = match self.scope_ctx {
            crate::scope::WorkScopeContext::PerInvocation {
                resolved,
                in_control_leaf,
                takeover_on_drop,
                ..
            } => {
                let inv = self.leaf_seq.get();
                self.leaf_seq.set(inv.saturating_add(1));
                let leaf_name = if inv == 0 {
                    format!("{role}-{}", self.job_seq)
                } else {
                    format!("{role}-{}-{inv}", self.job_seq)
                };
                let leaf_ctx = crate::scope::LeafRunContext {
                    dir: self.dir,
                    leader: self.leader,
                    common: self.common,
                    run: self.run,
                    resolved,
                    in_control_leaf: *in_control_leaf,
                    takeover_on_drop: takeover_on_drop.as_ref(),
                };
                let leaf_spec = crate::scope::LeafExecSpec {
                    leaf_name: &leaf_name,
                    role,
                    backend: self.backend,
                    profile: &profile,
                    protected_parents: &self.protect,
                    argv,
                    limits,
                    task_admission: None,
                };
                match crate::scope::execute_in_run_leaf(&leaf_ctx, leaf_spec, &mut |_, _| Ok(())) {
                    crate::scope::LeafExecResult::Ran {
                        outcome,
                        leaf_cleaned,
                        ..
                    } => {
                        if !leaf_cleaned {
                            self.leaf_cleanup_failed.set(true);
                        }
                        Ok(outcome)
                    }
                    crate::scope::LeafExecResult::ExecErr { err, leaf_cleaned } => {
                        if !leaf_cleaned {
                            self.leaf_cleanup_failed.set(true);
                        }
                        Err(err)
                    }
                    crate::scope::LeafExecResult::Refused {
                        msg,
                        code,
                        leaf_cleaned,
                    } => {
                        if !leaf_cleaned {
                            self.leaf_cleanup_failed.set(true);
                        }
                        *self.refused.borrow_mut() = Some((msg, code));
                        return Exec::Unavailable(leaf_refusal_reason(code).into());
                    }
                }
            }
            crate::scope::WorkScopeContext::InWorkerLeaf { scope_env } => {
                profile.env.retain(|(key, _)| {
                    !matches!(key.as_str(), "AF_RUN" | "AF_SCOPE_LEAF" | "AF_SCOPE_ORIGIN")
                });
                profile.env.extend(scope_env.iter().cloned());
                let mut on_start = |_pid: u32, _start: Option<u64>| {};
                af_sandbox::execute_observed_checked(
                    self.backend,
                    &profile,
                    &self.protect,
                    argv,
                    limits,
                    af_sandbox::ObservedLaunch {
                        in_worker_leaf: true,
                        on_start: &mut on_start,
                        before_spawn: &mut || {
                            crate::scope::check_run_live(self.dir, self.common, self.run).map_err(
                                |err| {
                                    *self.refused.borrow_mut() = Some(err);
                                    io::Error::other("verify launch refused")
                                },
                            )
                        },
                    },
                )
            }
            crate::scope::WorkScopeContext::Unscoped => {
                let mut pidfile_guard = ChildReceiptGuard(None);
                let seq = self.leaf_seq.get();
                self.leaf_seq.set(seq.saturating_add(1));
                let child_pidfile = self.job_dir.join("ctl").join(format!("verify-{seq}"));
                let mut on_start = |pid: u32, start: Option<u64>| {
                    if fs::write(&child_pidfile, format!("{pid}:{}", start.unwrap_or(0))).is_err() {
                        kill_session_members(pid);
                        *self.refused.borrow_mut() = Some((
                            "verify directory removed while run is held or paused".to_owned(),
                            2,
                        ));
                        return;
                    }
                    pidfile_guard.0 = Some(child_pidfile.clone());
                    if let Err(err) = crate::scope::check_run_live(self.dir, self.common, self.run)
                    {
                        kill_session_members(pid);
                        *self.refused.borrow_mut() = Some(err);
                    }
                };
                af_sandbox::execute_observed_checked(
                    self.backend,
                    &profile,
                    &self.protect,
                    argv,
                    limits,
                    af_sandbox::ObservedLaunch {
                        in_worker_leaf: false,
                        on_start: &mut on_start,
                        before_spawn: &mut || {
                            crate::scope::check_run_live(self.dir, self.common, self.run).map_err(
                                |err| {
                                    *self.refused.borrow_mut() = Some(err);
                                    io::Error::other("verify launch refused")
                                },
                            )
                        },
                    },
                )
            }
        };
        if self.has_refused() {
            return Exec::Unavailable("run_not_live".into());
        }
        if matches!(
            self.scope_ctx,
            crate::scope::WorkScopeContext::Unscoped
                | crate::scope::WorkScopeContext::InWorkerLeaf { .. }
        ) && let Err(err) = crate::scope::check_run_live(self.dir, self.common, self.run)
        {
            *self.refused.borrow_mut() = Some(err);
            return Exec::Unavailable("run_not_live".into());
        }
        match exec_res {
            Ok(outcome) => {
                if outcome.spawn_errno.is_none() {
                    self.spawned.set(true);
                    if let Some(budget) = self.wait_budget {
                        budget.borrow_mut().mark_launched();
                    }
                }
                Exec::Ran(outcome)
            }
            Err(af_sandbox::ExecError::Unavailable(_)) => {
                Exec::Unavailable("sandbox_unavailable".into())
            }
            Err(af_sandbox::ExecError::Protected(_)) => {
                Exec::Unavailable("sandbox_protected".into())
            }
            Err(af_sandbox::ExecError::Prepare(_)) => Exec::Unavailable("sandbox_prepare".into()),
            Err(af_sandbox::ExecError::Io(_)) => Exec::Unavailable("sandbox_io".into()),
        }
    }
}

fn path_str(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn kept(bytes: &[u8], layout: &Layout, env: &[(String, String)]) -> String {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(RECEIPT_OUTPUT)]);
    let relative = relativize::scrub(
        &text,
        &path_str(&layout.checkout),
        &path_str(&layout.scratch),
    );
    match venv::proxy::Proxies::read(env) {
        Ok(proxy) if proxy.env().iter().any(|(_, value)| !value.is_empty()) => {
            proxy.scrub(&relative)
        }
        _ => relative,
    }
}

fn rel_of(root: &str) -> String {
    if root == "." || root.is_empty() {
        ".".into()
    } else {
        root.trim_end_matches('/').to_owned()
    }
}

// --- the checkout: materialize and bracket -------------------------------------------------

/// The controller's private git directory for one checkout (`ctl/git`):
/// a bare repository whose objects fall back to the leader's object store
/// read-only. Every index and object write of the checkout lands here, never
/// in the leader's git directory (v2.10.13 re-review: split index, objects,
/// locks).
fn private_git(ctl: &Ctl, common: &Path, layout: &Layout) -> Result<PathBuf, String> {
    let git = layout.ctl.join("git");
    if !git.join("HEAD").is_file() {
        fs::create_dir_all(&layout.ctl).map_err(|e| e.to_string())?;
        let target = path_str(&git);
        let (code, _, err) = ctl
            .run(
                &layout.ctl,
                Mode::Mutate,
                &["init", "--bare", "-q", "--template=", &target],
            )
            .map_err(|e| e.to_string())?;
        if code != 0 {
            return Err(String::from_utf8_lossy(&err).trim().to_owned());
        }
    }
    let _ = common;
    Ok(git)
}

/// Run git against the private git directory with `index`.
fn private_run(
    ctl: &Ctl,
    common: &Path,
    layout: &Layout,
    index: &Path,
    work_tree: bool,
    args: &[&str],
) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    let git = private_git(ctl, common, layout)?;
    let alternate = common.join("objects");
    let mut env: Vec<(&str, &Path)> = vec![
        ("GIT_DIR", git.as_path()),
        ("GIT_INDEX_FILE", index),
        ("GIT_ALTERNATE_OBJECT_DIRECTORIES", alternate.as_path()),
    ];
    if work_tree {
        env.push(("GIT_WORK_TREE", layout.checkout.as_path()));
    }
    let mut full: Vec<&str> = vec![
        "-c",
        "core.splitIndex=false",
        "-c",
        "core.untrackedCache=false",
        "-c",
        "core.bare=false",
        "-c",
        "core.symlinks=false",
    ];
    full.extend_from_slice(args);
    let cwd = if work_tree {
        &layout.checkout
    } else {
        &layout.ctl
    };
    ctl.run_with(cwd, Mode::Observe, &full, &env)
        .map_err(|e| e.to_string())
}

/// Materialize `sha` into `layout.checkout` with a private git directory and
/// index (no worktree registration, §7.1 v2.10.13).
fn materialize(ctl: &Ctl, common: &Path, layout: &Layout, sha: &str) -> Result<(), String> {
    let _ = remove_tree(&layout.checkout);
    fs::create_dir_all(&layout.checkout).map_err(|e| e.to_string())?;
    fs::create_dir_all(&layout.ctl).map_err(|e| e.to_string())?;
    let index = layout.ctl.join("index-checkout");
    let _ = fs::remove_file(&index);
    let check = |(code, _, err): (i32, Vec<u8>, Vec<u8>)| {
        if code == 0 {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&err).trim().to_owned())
        }
    };
    check(private_run(
        ctl,
        common,
        layout,
        &index,
        false,
        &["read-tree", sha],
    )?)?;
    check(private_run(
        ctl,
        common,
        layout,
        &index,
        true,
        &["checkout-index", "-a", "-f"],
    )?)?;
    check(private_run(
        ctl,
        common,
        layout,
        &index,
        false,
        &["update-ref", "--no-deref", "HEAD", sha],
    )?)?;
    let _ = fs::remove_file(&index);
    Ok(())
}

/// The content tree of the checkout: the sha's tree with every file of the
/// checkout (tracked or not, ignored or not, caches included — no exclusion,
/// v2.10.13 re-review) added over it, as a tree oid. It equals the sha's tree
/// exactly when the content is the sha's.
fn content_tree(ctl: &Ctl, common: &Path, layout: &Layout, sha: &str, n: &str) -> Option<String> {
    tree_of(ctl, common, layout, sha, n, &["add", "-A", "-f", "--", "."])
}

/// The tree of the sha's tracked paths as they are in the checkout now
/// (`add -u`: tracked content and deletions only — provisioning outputs such
/// as `.venv` are not in it). Equal to the sha's tree exactly when no
/// tracked file changed (PR #24 review: a build backend run by `uv sync`).
fn tracked_tree(ctl: &Ctl, common: &Path, layout: &Layout, sha: &str, n: &str) -> Option<String> {
    tree_of(ctl, common, layout, sha, n, &["add", "-u", "--", "."])
}

fn tree_of(
    ctl: &Ctl,
    common: &Path,
    layout: &Layout,
    sha: &str,
    n: &str,
    add: &[&str],
) -> Option<String> {
    let index = layout.ctl.join(format!("index-{n}"));
    let _ = fs::remove_file(&index);
    let ok = |r: Result<(i32, Vec<u8>, Vec<u8>), String>| r.ok().filter(|(c, _, _)| *c == 0);
    ok(private_run(
        ctl,
        common,
        layout,
        &index,
        true,
        &["read-tree", sha],
    ))?;
    ok(private_run(ctl, common, layout, &index, true, add))?;
    let (_, out, _) = ok(private_run(
        ctl,
        common,
        layout,
        &index,
        true,
        &["write-tree"],
    ))?;
    let _ = fs::remove_file(&index);
    Some(String::from_utf8_lossy(&out).trim().to_owned())
}

// --- provisioning, gates -------------------------------------------------------------------

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct LockNeeds {
    uv: bool,
    npm: bool,
}

impl LockNeeds {
    const UV: Self = Self {
        uv: true,
        npm: false,
    };

    const NPM: Self = Self {
        uv: false,
        npm: true,
    };

    const BOTH: Self = Self {
        uv: true,
        npm: true,
    };

    fn for_gate_in_checkout(
        gate: &Gate,
        checkout: &Path,
        root: &str,
        npm_bins: &BTreeSet<String>,
    ) -> Self {
        let Some(word) = gate.argv.first() else {
            return Self::default();
        };
        let path = Path::new(word);
        if path.iter().any(|part| part == "node_modules") {
            return Self {
                uv: false,
                npm: true,
            };
        }
        if path.iter().any(|part| part == ".venv") {
            return Self {
                uv: true,
                npm: false,
            };
        }
        let name = path.file_name().and_then(|name| name.to_str());
        if matches!(name, Some("sh" | "bash" | "dash" | "zsh")) {
            let info = inspect_shell_gate_argv(&gate.argv, checkout, root, npm_bins);
            return Self::from_inspection(info);
        }
        if word.contains('/') {
            let info = inspect_gate_script(word, checkout, root, npm_bins);
            return Self::from_inspection(info);
        }
        match name {
            Some("python" | "python3") => Self::for_python_argv(&gate.argv),
            Some("node") => Self::for_node_argv(&gate.argv),
            Some(
                "uv" | "pytest" | "py.test" | "ruff" | "mypy" | "coverage" | "pylint" | "poetry"
                | "tox",
            ) => Self {
                uv: true,
                npm: false,
            },
            Some(
                "npm" | "npx" | "pnpm" | "yarn" | "playwright" | "tsc" | "eslint" | "vitest"
                | "jest" | "tsx" | "next" | "vite" | "prettier",
            ) => Self {
                uv: false,
                npm: true,
            },
            Some("git" | "gradle" | "gradlew" | "java" | "javac") => Self::default(),
            Some(name) if name.ends_with(".py") => Self::BOTH,
            Some(name)
                if name.ends_with(".js") || name.ends_with(".mjs") || name.ends_with(".cjs") =>
            {
                Self {
                    uv: false,
                    npm: true,
                }
            }
            _ if is_project_tool(&gate.argv) && npm_bins.contains(word) => Self {
                uv: false,
                npm: true,
            },
            _ if is_project_tool(&gate.argv) => Self::BOTH,
            _ => Self::default(),
        }
    }

    fn for_python_argv(argv: &[String]) -> Self {
        match python_inline_kind(argv) {
            PythonInline::Version => Self::default(),
            PythonInline::Code(code) => Self::for_python_source(&code),
            PythonInline::Other => Self::BOTH,
        }
    }

    fn for_python_source(source: &str) -> Self {
        if source
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|word| {
                matches!(
                    word,
                    "subprocess"
                        | "system"
                        | "popen"
                        | "posix_spawn"
                        | "posix_spawnp"
                        | "spawnl"
                        | "spawnle"
                        | "spawnlp"
                        | "spawnlpe"
                        | "spawnv"
                        | "spawnve"
                        | "spawnvp"
                        | "spawnvpe"
                        | "execl"
                        | "execle"
                        | "execlp"
                        | "execlpe"
                        | "execv"
                        | "execve"
                        | "execvp"
                        | "execvpe"
                )
            })
        {
            Self::BOTH
        } else if python_source_needs_uv(source) {
            Self::UV
        } else {
            Self::default()
        }
    }

    fn for_node_argv(argv: &[String]) -> Self {
        match node_invocation(argv) {
            NodeInvocation::Version => Self::default(),
            NodeInvocation::Inline(code, preloads) => {
                let source = Self::for_node_source(code);
                Self {
                    uv: source.uv || preloads.uv,
                    npm: source.npm || preloads.npm,
                }
            }
            NodeInvocation::PotentialWrapper => Self::BOTH,
            NodeInvocation::Other(preloads) => Self {
                uv: preloads.uv,
                ..Self::NPM
            },
        }
    }

    fn for_node_source(source: &str) -> Self {
        let mut needs = Self::default();
        if inspect_node_source(source, &mut needs).is_none() {
            needs.npm = true;
        }
        needs
    }

    fn add_node_module(&mut self, spec: &str) {
        if matches!(spec, "child_process" | "node:child_process") {
            *self = Self::BOTH;
        } else {
            self.npm |= !is_dependency_free_node_module(spec);
        }
    }

    fn from_inspection(info: ScriptInspection) -> Self {
        if info.opaque || info.unknown_project_tool {
            return Self::BOTH;
        }
        Self {
            uv: info.uv,
            npm: info.npm,
        }
    }
}

fn locked_npm_bins(checkout: &Path, root: &str) -> BTreeSet<String> {
    let Ok(checkout) = fs::canonicalize(checkout) else {
        return BTreeSet::new();
    };
    let Some(lock) = fs::canonicalize(checkout.join(root))
        .ok()
        .filter(|path| path.starts_with(&checkout))
        .and_then(|root| {
            af_install::fsutil::read_regular(&root.join("package-lock.json"))
                .ok()
                .flatten()
        })
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return BTreeSet::new();
    };
    lock["packages"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(path, _)| !path.is_empty())
        .filter_map(|(_, package)| package["bin"].as_object())
        .flat_map(|bin| bin.keys().cloned())
        .collect()
}

fn gate_jvm_status(gate: &Gate, checkout: &Path, root: &str) -> (bool, bool) {
    let Some(word) = gate.argv.first() else {
        return (false, false);
    };
    let jvm_word = |word| matches!(word, "gradlew" | "gradle" | "java" | "javac");
    let file_name = Path::new(word).file_name().and_then(|name| name.to_str());
    if file_name.is_some_and(jvm_word) {
        return (true, false);
    }
    if matches!(file_name, Some("sh" | "bash" | "dash" | "zsh")) {
        let empty_bins = BTreeSet::new();
        let info = inspect_shell_gate_argv(&gate.argv, checkout, root, &empty_bins);
        return (info.jvm, info.opaque);
    }
    if !word.contains('/') {
        return (false, false);
    }
    let empty_bins = BTreeSet::new();
    let info = inspect_gate_script(word, checkout, root, &empty_bins);
    (info.jvm, info.opaque)
}

fn gate_uses_jvm(gate: &Gate, checkout: &Path, root: &str) -> bool {
    gate_jvm_status(gate, checkout, root).0
}

fn gate_may_use_jvm(gate: &Gate, checkout: &Path, root: &str) -> bool {
    let (jvm, opaque) = gate_jvm_status(gate, checkout, root);
    jvm || opaque
}

fn uses_enforce_setup(stack: &StackProfile) -> bool {
    needs_setup(&stack.gates)
}

fn needs_setup(gates: &[Gate]) -> bool {
    let mut commands = gates.iter().filter(|g| g.builtin.is_none()).peekable();
    commands.peek().is_none() || commands.any(|g| g.mode == GateMode::Enforce)
}

#[derive(Clone)]
struct Provisioned {
    receipt: Value,
    ok: bool,
    venv_bin: Option<PathBuf>,
    /// `<provision_root>/node_modules/.bin` after a successful `npm ci`.
    node_bin: Option<PathBuf>,
    declared: bool,
    tools_used: Vec<&'static str>,
}

/// The lock provisioning of a provision root, once per checkout (§32.x
/// feat/1b-stack-verify: shared by the stacks of that `provision_root`):
/// `<provision_root>/uv.lock` → `uv sync --frozen`; `None` without a lock.
fn provision_lock(
    sb: &Sandbox<'_>,
    provision_root: &str,
    tools: &Toolchain,
    base_env: &[(String, String)],
) -> Option<Provisioned> {
    let root = sb.layout.checkout.join(provision_root);
    let lock = root.join("uv.lock");
    if !fs::symlink_metadata(&lock).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let (Some(uv), Some(python)) = (tools.get("uv"), tools.get("python")) else {
        return Some(Provisioned {
            receipt: json!({"kind": "uv_lock", "result": "failed", "detail": "uv_or_python_unpinned"}),
            ok: false,
            venv_bin: None,
            node_bin: None,
            declared: false,
            tools_used: vec![],
        });
    };
    let mut env = base_env.to_vec();
    venv::put(&mut env, "UV_PYTHON", path_str(python));
    venv::put(&mut env, "UV_PYTHON_DOWNLOADS", "never".into());
    venv::put(&mut env, "UV_NO_CONFIG", "1".into());
    venv::put(
        &mut env,
        "UV_CACHE_DIR",
        path_str(&sb.layout.cache.join("uv")),
    );
    let _ = fs::create_dir_all(sb.layout.cache.join("uv"));
    let argv: Vec<OsString> = vec![uv.into(), "sync".into(), "--frozen".into()];
    let detail = match sb.run_provision(&argv, &root, env, tools.dirs(), PROVISION_TIMEOUT_S) {
        Exec::Ran(o) if o.exit_code == Some(0) && !o.timed_out => None,
        Exec::Ran(o) => Some(format!(
            "uv sync exited {:?}{}: {}",
            o.exit_code,
            if o.timed_out { " (timed out)" } else { "" },
            kept(&o.stderr, sb.layout, base_env).trim()
        )),
        Exec::Unavailable(r) => Some(r),
    };
    let ok = detail.is_none();
    Some(Provisioned {
        receipt: json!({"kind": "uv_lock", "result": if ok { "ok" } else { "failed" },
                        "detail": detail}),
        ok,
        venv_bin: ok.then(|| root.join(".venv").join("bin")),
        node_bin: None,
        declared: false,
        tools_used: vec!["uv", "python"],
    })
}

/// The npm lock provisioning of a provision root (§32.x
/// feat/1b-node-npm-ci): `<provision_root>/package-lock.json` →
/// `npm ci --ignore-scripts` with the npm of the pinned node distribution;
/// `None` without a lock.
fn provision_npm(
    sb: &Sandbox<'_>,
    provision_root: &str,
    tools: &Toolchain,
    base_env: &[(String, String)],
) -> Option<Provisioned> {
    let root = sb.layout.checkout.join(provision_root);
    let lock = root.join("package-lock.json");
    if !fs::symlink_metadata(&lock).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let (Some(node), Some(npm)) = (tools.get("node"), &tools.npm) else {
        return Some(Provisioned {
            receipt: json!({"kind": "npm_lock", "result": "failed", "detail": "node_or_npm_unpinned"}),
            ok: false,
            venv_bin: None,
            node_bin: None,
            declared: false,
            tools_used: vec![],
        });
    };
    let mut env = base_env.to_vec();
    npm_env(&mut env, &sb.layout.scratch);
    venv::put(
        &mut env,
        "npm_config_cache",
        path_str(&sb.layout.cache.join("npm")),
    );
    let _ = fs::create_dir_all(sb.layout.cache.join("npm"));
    let mut read_dirs = tools.dirs();
    read_dirs.push(npm.package.clone());
    let argv: Vec<OsString> = vec![
        node.into(),
        npm.cli.clone().into(),
        "ci".into(),
        "--ignore-scripts".into(),
        "--no-audit".into(),
        "--no-fund".into(),
    ];
    let detail = match sb.run_provision(&argv, &root, env, read_dirs, PROVISION_TIMEOUT_S) {
        Exec::Ran(o) if o.exit_code == Some(0) && !o.timed_out => None,
        Exec::Ran(o) => Some(format!(
            "npm ci exited {:?}{}: {}",
            o.exit_code,
            if o.timed_out { " (timed out)" } else { "" },
            kept(&o.stderr, sb.layout, base_env).trim()
        )),
        Exec::Unavailable(r) => Some(r),
    };
    let ok = detail.is_none();
    Some(Provisioned {
        receipt: json!({"kind": "npm_lock", "result": if ok { "ok" } else { "failed" },
                        "detail": detail}),
        ok,
        venv_bin: None,
        node_bin: ok.then(|| root.join("node_modules").join(".bin")),
        declared: false,
        tools_used: vec!["node", "npm"],
    })
}

fn npm_env(env: &mut Vec<(String, String)>, scratch: &Path) {
    let npm_dir = scratch.join("npm");
    let _ = fs::create_dir_all(&npm_dir);
    let user_cfg = npm_dir.join("user.npmrc");
    let global_cfg = npm_dir.join("global.npmrc");
    let _ = fs::write(&user_cfg, b"");
    let _ = fs::write(&global_cfg, b"");
    venv::put(env, "npm_config_update_notifier", "false".into());
    venv::put(env, "npm_config_userconfig", path_str(&user_cfg));
    venv::put(env, "npm_config_globalconfig", path_str(&global_cfg));
}

/// The lock provisionings of one provision root as one: uv's receipt with
/// npm's under `npm`, failed when either failed.
fn combine(uv: Option<Provisioned>, npm: Option<Provisioned>) -> Option<Provisioned> {
    match (uv, npm) {
        (None, None) => None,
        (Some(p), None) | (None, Some(p)) => Some(p),
        (Some(mut u), Some(n)) => {
            u.receipt["npm"] = n.receipt;
            if !n.ok {
                u.ok = false;
                u.receipt["result"] = json!("failed");
            }
            u.node_bin = n.node_bin;
            u.tools_used.extend(n.tools_used);
            Some(u)
        }
    }
}

/// A stack's provisioning: the shared lock provisioning of its
/// `provision_root`, or its profile's declared packages, or none.
fn provisioned(lock: Option<&Provisioned>, stack: &StackProfile) -> Provisioned {
    if let Some(p) = lock {
        return Provisioned {
            receipt: p.receipt.clone(),
            ok: p.ok,
            venv_bin: p.venv_bin.clone(),
            node_bin: p.node_bin.clone(),
            declared: p.declared,
            tools_used: p.tools_used.clone(),
        };
    }
    let declared = !stack.packages.is_empty();
    Provisioned {
        receipt: json!({"kind": if declared { "declared" } else { "none" }, "result": "ok",
                        "detail": null}),
        ok: true,
        venv_bin: None,
        node_bin: None,
        declared,
        tools_used: if declared { vec!["python"] } else { vec![] },
    }
}

/// The declared packages that do not import from the checkout under the
/// gate's own interpreter and `sys.path[0]` (§9 self-import, M6).
fn self_import(
    sb: &Sandbox<'_>,
    stack: &StackProfile,
    python: &(PathBuf, PathBuf),
    base_env: &[(String, String)],
    tools: &Toolchain,
) -> Vec<String> {
    let prefix = format!("{}/", path_str(&sb.layout.checkout));
    let (interp, path0) = python;
    let mut outside = Vec::new();
    for package in &stack.packages {
        let argv: Vec<OsString> = vec![
            interp.into(),
            "-c".into(),
            "import importlib, sys; sys.path[0] = sys.argv[2]; m = importlib.import_module(sys.argv[1]); print(getattr(m, '__file__', None) or '')".into(),
            package.into(),
            path0.into(),
        ];
        let here = match sb.run(&argv, path0, base_env.to_vec(), tools.dirs(), 60) {
            Exec::Ran(o) if o.exit_code == Some(0) => String::from_utf8_lossy(&o.stdout)
                .trim()
                .starts_with(&prefix),
            _ => false,
        };
        if !here {
            outside.push(package.clone());
        }
    }
    outside
}

// --- the JVM stack (§21 L8, §32.x feat/1a-jvm-android-verify) -----------------------------

/// Where a declared RO dependency cache may not be: inside `inside`, or
/// equal to / an ancestor of `above`.
#[derive(Clone, Default)]
struct RoRefuse {
    inside: Vec<PathBuf>,
    above: Vec<PathBuf>,
    home: Option<PathBuf>,
}

struct Jvm {
    java_home: PathBuf,
    env: Vec<(String, String)>,
    read_dirs: Vec<PathBuf>,
    receipt: Value,
    tools_used: Vec<&'static str>,
}

/// The JVM stack's environment; `Err` is the provisioning detail.
fn jvm_setup(
    job: &Job<'_>,
    layout: &Layout,
    decl: &GradleDecl,
    stack_root: &Path,
) -> Result<Jvm, String> {
    let java = job.tools.dir("java").ok_or("java_unpinned")?;
    let sdk = job.tools.dir("android-sdk");
    let mut read_dirs = java.read_dirs.clone();
    let mut tools_used = vec!["java"];
    let mut env = vec![
        ("JAVA_HOME".to_owned(), path_str(&java.path)),
        (
            "JAVA_TOOL_OPTIONS".to_owned(),
            format!("-Djava.io.tmpdir={}", path_str(&layout.tmp)),
        ),
    ];
    let options = env
        .iter_mut()
        .find(|(key, _)| key == "JAVA_TOOL_OPTIONS")
        .expect("generated Java options");
    options.1 = venv::proxy::Proxies::read(job.inherited)
        .and_then(|proxy| proxy.java_tool_options(&options.1))
        .map_err(str::to_owned)?;
    if let Some(sdk) = sdk {
        env.push(("ANDROID_HOME".to_owned(), path_str(&sdk.path)));
        read_dirs.extend(sdk.read_dirs.iter().cloned());
        tools_used.push("android-sdk");
    }
    let ro = match &decl.ro_dep_cache {
        None => None,
        Some(raw) => {
            let real = declared_dir(raw, &job.ro_refuse, "ro_dep_cache")?;
            env.push(("GRADLE_RO_DEP_CACHE".to_owned(), path_str(&real)));
            read_dirs.push(real.clone());
            Some(real)
        }
    };
    // Declared read-only JVM directories (§32.x feat/1b-stack-verify): the
    // read set only, never a directory holding build-tool credentials.
    let mut declared_read = Vec::new();
    for raw in &decl.read_dirs {
        let real = declared_dir(raw, &job.ro_refuse, "read_dirs")?;
        if CREDENTIAL_FILES
            .iter()
            .any(|f| fs::symlink_metadata(real.join(f)).is_ok())
        {
            return Err("read_dirs_refused".into());
        }
        if !read_dirs.contains(&real) {
            read_dirs.push(real.clone());
        }
        declared_read.push(real);
    }
    // The wrapper distributions: read-only data, mirrored, never copied
    // (§32.x feat/1a-gradle-home-provision).
    let dists = match &decl.wrapper_dists {
        None => None,
        Some(raw) => {
            let real = declared_dir(raw, &job.ro_refuse, "wrapper_dists")?;
            if !read_dirs.contains(&real) {
                read_dirs.push(real.clone());
            }
            Some(real)
        }
    };
    let home = gradle_home(&layout.cache, &decl.init_scripts)
        .map_err(|_| "gradle_home_unwritable".to_owned())?;
    let mut wrapper = Value::Null;
    if let Some(source) = &dists {
        let mirrored =
            mirror_dists(&home, source).map_err(|_| "gradle_home_unwritable".to_owned())?;
        let props = stack_root
            .join("gradle")
            .join("wrapper")
            .join("gradle-wrapper.properties");
        let wanted = fs::symlink_metadata(&props)
            .is_ok_and(|m| m.is_file())
            .then(|| fs::read(&props).ok())
            .flatten()
            .and_then(|b| crate::gradle::wrapper_dist(&String::from_utf8_lossy(&b)));
        if let Some((dist, hash)) = wanted {
            let name = format!("{dist}/{hash}");
            let available = mirrored.contains(&name);
            if !available {
                return Err("wrapper_dist_missing".into());
            }
            wrapper = json!({"dist": name, "available": available});
        }
    }
    env.push(("GRADLE_USER_HOME".to_owned(), path_str(&home)));
    let build = layout.scratch.join("gradle-build");
    let _ = fs::create_dir_all(&build);
    env.push(("AF_VERIFY_GRADLE_BUILD_DIR".to_owned(), path_str(&build)));
    let receipt = json!({
        "java_home": path_str(&java.path),
        "android_home": sdk.map(|s| path_str(&s.path)),
        "ro_dep_cache": ro.as_deref().map(path_str),
        "wrapper_dists": dists.as_deref().map(path_str),
        "wrapper": wrapper,
        "init_scripts": decl.init_scripts.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
        "declared_read_dirs": declared_read.iter().map(|d| path_str(d)).collect::<Vec<_>>(),
        "read_dirs": read_dirs.iter().map(|d| path_str(d)).collect::<Vec<_>>(),
    });
    Ok(Jvm {
        java_home: java.path.clone(),
        env,
        read_dirs,
        receipt,
        tools_used,
    })
}

fn is_gradlew_gate(g: &Gate) -> bool {
    g.argv
        .first()
        .and_then(|w| Path::new(w).file_name().and_then(|n| n.to_str()))
        == Some("gradlew")
}

/// The base-commit dependency prefetch (§32.x feat/1b-gradle-prefetch, #103
/// 안 A2): the run's base commit — the tree the user started from, never
/// the agent's — is extracted under the scratch, and each `gradlew` gate of
/// the stack runs there once with the provisioning network (inherited), the
/// gates' env and read set and its own build directory, filling the run
/// Gradle home's cache. Its exit codes are recorded, never judged; a
/// prefetch that cannot run leaves the gates as they are (`not_run`).
fn gradle_prefetch(
    job: &Job<'_>,
    sb: &Sandbox<'_>,
    stack: &StackProfile,
    target_gates: &[&Gate],
    env: &[(String, String)],
    read_dirs: &[PathBuf],
) -> Value {
    let layout = sb.layout;
    let Some(base) = job.base.as_deref() else {
        return json!({"result": "not_run", "base": null, "reason": "no_base"});
    };
    let proxy = match venv::proxy::Proxies::read(env) {
        Ok(proxy) => proxy,
        Err(detail) => return json!({"result":"not_run", "base":base, "reason":detail}),
    };
    let marker = layout.cache.join(proxy.prefetch_marker(base));
    if fs::symlink_metadata(&marker).is_ok_and(|m| m.is_file()) {
        return json!({"result": "cached", "base": base});
    }
    let mut at = layout.clone();
    at.checkout = layout.scratch.join("prefetch-checkout");
    at.ctl = layout.scratch.join("prefetch-ctl");
    if let Err(e) = materialize(job.ctl, job.common, &at, base) {
        return json!({"result": "not_run", "base": base, "reason": "base_unavailable", "detail": e});
    }
    let root = at.checkout.join(&stack.pin.root);
    let build = layout.scratch.join("prefetch-build");
    let _ = fs::create_dir_all(&build);
    let mut env = env.to_vec();
    venv::put(&mut env, "AF_VERIFY_GRADLE_BUILD_DIR", path_str(&build));
    let mut gates = Vec::new();
    for g in target_gates.iter().copied().filter(|g| is_gradlew_gate(g)) {
        let Some(first) = g.argv.first() else {
            continue;
        };
        let program = root.join(first);
        let inside = fs::canonicalize(&program)
            .ok()
            .zip(fs::canonicalize(&at.checkout).ok())
            .is_some_and(|(p, top)| p.starts_with(&top) && p.is_file());
        if !inside {
            continue;
        }
        let argv: Vec<OsString> = std::iter::once(program.into_os_string())
            .chain(g.argv.iter().skip(1).map(OsString::from))
            .collect();
        match sb.run(&argv, &root, env.clone(), read_dirs.to_vec(), g.timeout_s) {
            Exec::Ran(o) => gates.push(json!({"id": g.display_id(), "exit_code": o.exit_code,
                                              "timed_out": o.timed_out})),
            Exec::Unavailable(reason) => {
                if !sb.leaf_cleanup_failed.get() {
                    let _ = remove_tree(&at.checkout);
                    let _ = remove_tree(&at.ctl);
                    let _ = remove_tree(&build);
                }
                return json!({"result": "not_run", "base": base, "reason": reason});
            }
        }
    }
    if !sb.leaf_cleanup_failed.get() {
        let _ = remove_tree(&at.checkout);
        let _ = remove_tree(&at.ctl);
        let _ = remove_tree(&build);
    }
    if gates.is_empty() {
        return json!({"result": "not_run", "base": base, "reason": "no_gradlew_gate"});
    }
    let _ = fs::write(&marker, b"");
    json!({"result": "ran", "base": base, "gates": gates})
}

/// Build-tool credential files a declared read directory may not hold
/// directly (§32.x feat/1b-stack-verify: `~/.m2` → declare `~/.m2/repository`).
const CREDENTIAL_FILES: [&str; 3] = ["settings.xml", "settings-security.xml", "gradle.properties"];

/// A declared read-only directory (`ro_dep_cache`, `wrapper_dists`, `read_dirs`),
/// resolved (`~/` against the controller's HOME) and checked; `Err` is
/// `<key>_missing` or `<key>_refused`.
fn declared_dir(raw: &str, refuse: &RoRefuse, key: &str) -> Result<PathBuf, String> {
    let missing = || format!("{key}_missing");
    let lexical = match raw.strip_prefix("~/") {
        Some(rest) => refuse.home.as_ref().ok_or_else(missing)?.join(rest),
        None => PathBuf::from(raw),
    };
    let real = fs::canonicalize(&lexical).map_err(|_| missing())?;
    if !real.is_dir() {
        return Err(missing());
    }
    if refuse.inside.iter().any(|r| real.starts_with(r))
        || refuse.above.iter().any(|r| r.starts_with(&real))
    {
        return Err(format!("{key}_refused"));
    }
    Ok(real)
}

fn attach_playwright_browsers_cache_with(
    inherited: &[(String, String)],
    ro_refuse: &RoRefuse,
    npm_provisioned: bool,
    env: &mut Vec<(String, String)>,
    read_dirs: &mut Vec<PathBuf>,
) {
    if !npm_provisioned {
        return;
    }
    let Some((_, raw)) = inherited
        .iter()
        .rev()
        .find(|(k, _)| k == "PLAYWRIGHT_BROWSERS_PATH")
    else {
        return;
    };
    let raw = raw.trim();
    if raw.is_empty()
        || raw == "0"
        || secret_shaped(raw).is_some()
        || secret_shaped(&format!("PLAYWRIGHT_BROWSERS_PATH={raw}")).is_some()
        || !(Path::new(raw).is_absolute() || raw.starts_with("~/"))
    {
        return;
    }
    let Ok(real) = declared_dir(raw, ro_refuse, "playwright_browsers") else {
        return;
    };
    if fs::symlink_metadata(real.join(".git")).is_ok()
        || CREDENTIAL_FILES
            .iter()
            .any(|f| fs::symlink_metadata(real.join(f)).is_ok())
    {
        return;
    }
    if !read_dirs.contains(&real) {
        read_dirs.push(real.clone());
    }
    venv::put(env, "PLAYWRIGHT_BROWSERS_PATH", path_str(&real));
}

fn attach_playwright_browsers_cache(
    job: &Job<'_>,
    prov: &Provisioned,
    env: &mut Vec<(String, String)>,
    read_dirs: &mut Vec<PathBuf>,
) {
    attach_playwright_browsers_cache_with(
        job.inherited,
        &job.ro_refuse,
        prov.node_bin.is_some() && job.tools.npm.is_some(),
        env,
        read_dirs,
    );
}

/// `path` as a real directory: a symlink or a file there is removed first
/// (a gate may have replaced it — the run cache is writable to gates).
fn real_dir(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => {
            fs::remove_file(path)?;
            fs::create_dir(path)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(path),
        Err(e) => Err(e),
    }
}

/// Remove whatever is at `path` without following a symlink.
fn clear_entry(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => remove_tree(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Write `dir/name` without following a symlink at either name.
fn put_file(dir: &Path, name: &str, body: &[u8]) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = dir.join(format!(".{name}.af-tmp"));
    clear_entry(&tmp)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(&tmp)?;
    file.write_all(body)?;
    drop(file);
    let dest = dir.join(name);
    if fs::symlink_metadata(&dest).is_ok_and(|m| m.is_dir()) {
        remove_tree(&dest)?;
    }
    fs::rename(&tmp, &dest)
}

/// The stack's Gradle home `<run cache>/stack/<id>/gradle-home` (§32.x
/// feat/1b-stack-verify; `cache` is the stack's gate cache) with the controller's
/// `gradle.properties` and `init.d/` (its own script and the pinned init
/// scripts' bundle bytes, nothing else; `init.gradle*` removed) — rewritten
/// before every verify, so nothing a gate left there runs in a later
/// verify as an init script.
fn gradle_home(cache: &Path, init_scripts: &[(String, Vec<u8>)]) -> io::Result<PathBuf> {
    let cache = fs::canonicalize(cache)?;
    let home = cache.join("gradle-home");
    real_dir(&home)?;
    for stray in ["init.gradle", "init.gradle.kts"] {
        clear_entry(&home.join(stray))?;
    }
    let init = home.join("init.d");
    real_dir(&init)?;
    for entry in fs::read_dir(&init)?.flatten() {
        if entry.file_name() != GRADLE_INIT_SCRIPT
            && !init_scripts
                .iter()
                .any(|(n, _)| entry.file_name() == n.as_str())
        {
            clear_entry(&entry.path())?;
        }
    }
    put_file(&init, GRADLE_INIT_SCRIPT, GRADLE_INIT_BODY.as_bytes())?;
    for (name, bytes) in init_scripts {
        put_file(&init, name, bytes)?;
    }
    let properties = format!(
        "# agent-flow verify (controller-owned; rewritten before every verify).\n\
         org.gradle.daemon=false\n\
         org.gradle.vfs.watch=false\n\
         org.gradle.projectcachedir={}\n\
         kotlin.project.persistent.dir={}\n",
        path_str(&cache.join("gradle-project-cache")),
        path_str(&cache.join("kotlin-persistent")),
    );
    put_file(&home, "gradle.properties", properties.as_bytes())?;
    Ok(home)
}

/// `gradle-home/wrapper/dists` rebuilt as a mirror of the declared
/// distributions (§32.x feat/1a-gradle-home-provision, measured with Gradle
/// 9.0.0): for each complete install `<dist>/<hash>/` of `source` (one with a
/// `*.ok` marker; real directories only) a real directory with an empty
/// marker of the same name and an absolute symlink per unpacked directory.
/// The wrapper writes its `.lck` here; the distribution stays read-only.
/// Returns the mirrored `<dist>/<hash>` names.
fn mirror_dists(home: &Path, source: &Path) -> io::Result<Vec<String>> {
    let wrapper = home.join("wrapper");
    real_dir(&wrapper)?;
    let dists = wrapper.join("dists");
    clear_entry(&dists)?;
    fs::create_dir(&dists)?;
    let real_dirs = |dir: &Path| -> Vec<(String, PathBuf)> {
        let mut out: Vec<(String, PathBuf)> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
                    .collect()
            })
            .unwrap_or_default();
        af_core::sort::ord(&mut out);
        out
    };
    let mut mirrored = Vec::new();
    for (dist, dist_path) in real_dirs(source) {
        for (hash, hashed) in real_dirs(&dist_path) {
            let mut markers: Vec<String> = fs::read_dir(&hashed)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                        .filter_map(|e| e.file_name().into_string().ok())
                        .filter(|n| n.ends_with(".ok"))
                        .collect()
                })
                .unwrap_or_default();
            if markers.is_empty() {
                continue;
            }
            af_core::sort::ord(&mut markers);
            let at = dists.join(&dist).join(&hash);
            fs::create_dir_all(&at)?;
            for marker in markers {
                put_file(&at, &marker, b"")?;
            }
            for (name, unpacked) in real_dirs(&hashed) {
                std::os::unix::fs::symlink(&unpacked, at.join(name))?;
            }
            mirrored.push(format!("{dist}/{hash}"));
        }
    }
    Ok(mirrored)
}

/// The receipt state of parsed JUnit cases (§9 (2): a skipped case is not
/// an executed test, §32.x feat/1-verify-zero-executed).
fn parsed(cases: &[junit::Case]) -> Receipt {
    let failing = cases
        .iter()
        .filter(|c| {
            matches!(
                c.outcome,
                junit::CaseOutcome::Failed | junit::CaseOutcome::Error
            )
        })
        .count();
    let executed = cases
        .iter()
        .filter(|c| c.outcome != junit::CaseOutcome::Skipped)
        .count();
    Receipt::Parsed {
        tests: cases.len(),
        executed,
        failing,
    }
}

struct GateRun {
    receipt: Value,
    required: bool,
    outcome: Outcome,
    mode: GateMode,
}

impl GateRun {
    fn into_receipt(mut self, has_observe: bool) -> Value {
        if let Some(fields) = self.receipt.as_object_mut() {
            fields.remove("env_keys");
            if has_observe {
                fields.insert("mode".to_owned(), json!(self.mode.as_str()));
                let flaky = match self.mode {
                    GateMode::Enforce => json!(false),
                    GateMode::Observe => Value::Null,
                };
                fields.insert("flaky".to_owned(), flaky);
            }
        }
        self.receipt
    }
}

struct ObserveTree<'a> {
    ctl: &'a Ctl,
    sha: &'a str,
    expected_tree: &'a str,
}

struct Ctx<'a> {
    sb: &'a Sandbox<'a>,
    stack: &'a StackProfile,
    tools: &'a Toolchain,
    excluded: &'a Excluded,
    base_env: &'a [(String, String)],
    inherited_path: &'a str,
    /// The gates' read directories: the toolchain pin directories plus a
    /// JVM stack's directory pins and RO dependency cache.
    read_dirs: Vec<PathBuf>,
    /// A JVM stack whose toolchain probe failed: no gate runs (§32.x).
    toolchain_unreadable: bool,
    /// A JVM stack's `AF_VERIFY_GRADLE_BUILD_DIR` (Gradle test results).
    gradle_build: Option<PathBuf>,
    /// The run pinned `none_enforced` (§32.x feat/1b-network-gates).
    enforced: bool,
    /// This stack's verify-time isolation probe (`None`: not probed).
    net_probe: Option<bool>,
    observe_tree: Option<ObserveTree<'a>>,
    lint: LintInput<'a>,
}

#[derive(Clone, Copy)]
struct LintInput<'a> {
    ctl: &'a Ctl,
    sha: &'a str,
    base: Option<&'a str>,
}

fn run_builtin(
    sb: &Sandbox<'_>,
    stack: &StackProfile,
    input: &LintInput<'_>,
    g: &Gate,
    builtin: &Builtin,
) -> GateRun {
    let effective_required = g.mode != GateMode::Observe && g.required;
    let root = rel_of(&stack.pin.root);
    let mut receipt = json!({
        "id": g.display_id(), "argv": [], "required": effective_required, "phase": g.phase,
        "execution": g.execution, "cwd": root, "junit_source": null,
        "exit_code": null, "signal": null, "timed_out": false, "tests": null, "cases": [],
        "stdout": "", "stderr": "", "network": "none", "network_effective": null,
    });
    let verdict = if sb.preflight_gate_live() {
        let source = crate::lint_gate::Source {
            ctl: input.ctl,
            leader: sb.leader,
            sha: input.sha,
            base: input.base,
            checkout: &sb.layout.checkout,
        };
        let verdict = crate::lint_gate::judge(&source, &builtin.spec, &builtin.params, &root);
        if let Some(fields) = receipt.as_object_mut() {
            fields.extend(verdict.detail);
        }
        (verdict.outcome, verdict.reason)
    } else {
        (Outcome::Unavailable, "run_not_live")
    };
    receipt["outcome"] = json!(verdict.0.name());
    receipt["reason"] = json!(verdict.1);
    GateRun {
        receipt,
        required: effective_required,
        outcome: verdict.0,
        mode: g.mode,
    }
}

impl Ctx<'_> {
    fn observed_checkout_change(&self, gate: &Gate) -> Option<GateRun> {
        let tree = self.observe_tree.as_ref()?;
        let observed = tracked_tree(
            tree.ctl,
            self.sb.common,
            self.sb.layout,
            tree.sha,
            "tracked",
        );
        if observed.as_deref() == Some(tree.expected_tree) {
            return None;
        }
        let mut run =
            observe_error_gate(gate, self.stack, Outcome::Error, "checkout_changed", None);
        run.receipt["observed_tree"] = json!(observed);
        run.receipt["changed_by"] = json!("provisioning");
        Some(run)
    }
}

/// The network a gate runs with, or why it cannot run (§32.x
/// feat/1b-network-gates): a `required` gate and every gate of an `inherit`
/// run inherit; a `none` gate of a `none_enforced` run is isolated when the
/// probe found isolation available, and does not run otherwise.
fn gate_network(
    network_required: bool,
    enforced: bool,
    probe: Option<bool>,
) -> Result<Network, &'static str> {
    if network_required || !enforced {
        return Ok(Network::Inherit);
    }
    match probe {
        Some(true) => Ok(Network::Isolated),
        _ => Err(gate::NETWORK_UNAVAILABLE),
    }
}

const JUNIT_MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
enum JunitFile {
    Missing,
    Bytes(Vec<u8>),
    Rejected,
    Oversized,
}

fn read_junit_file(path: &Path, mode: GateMode) -> JunitFile {
    use std::io::Read as _;
    if mode == GateMode::Enforce {
        return match fs::read(path) {
            Ok(bytes) => JunitFile::Bytes(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => JunitFile::Missing,
            Err(_) => JunitFile::Rejected,
        };
    }
    let file = match af_install::fsutil::open_nofollow(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return JunitFile::Missing,
        Err(_) => return JunitFile::Rejected,
    };
    let Ok(meta) = file.metadata() else {
        return JunitFile::Rejected;
    };
    if !meta.is_file() {
        return JunitFile::Rejected;
    }
    if meta.len() > JUNIT_MAX_BYTES {
        return JunitFile::Oversized;
    }
    let mut bytes = Vec::new();
    if file
        .take(JUNIT_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return JunitFile::Rejected;
    }
    if bytes.len() as u64 > JUNIT_MAX_BYTES {
        return JunitFile::Oversized;
    }
    JunitFile::Bytes(bytes)
}

fn run_gate(cx: &Ctx<'_>, prov: &mut Provisioned, g: &Gate, index: usize) -> GateRun {
    if let Some(builtin) = &g.builtin {
        return run_builtin(cx.sb, cx.stack, &cx.lint, g, builtin);
    }
    if let Some(changed) = cx.observed_checkout_change(g) {
        return changed;
    }
    let layout = cx.sb.layout;
    let checkout = &layout.checkout;
    let cwd = checkout.join(&cx.stack.pin.root);
    let effective_required = if g.mode == GateMode::Observe {
        false
    } else {
        g.required
    };
    let mut receipt = json!({
        "id": g.display_id(), "argv": g.argv, "required": effective_required, "phase": g.phase,
        "execution": g.execution, "cwd": rel_of(&cx.stack.pin.root), "junit_source": null,
        "exit_code": null, "signal": null, "timed_out": false, "tests": null, "cases": [],
        "stdout": "", "stderr": "",
        "network": if g.network_required { "required" } else { "none" }, "network_effective": null,
    });
    let unavailable = |mut receipt: Value, reason: &str| {
        receipt["outcome"] = json!("unavailable");
        receipt["reason"] = json!(reason);
        GateRun {
            receipt,
            required: effective_required,
            outcome: Outcome::Unavailable,
            mode: g.mode,
        }
    };
    if !prov.ok {
        return unavailable(receipt, "provisioning_failed");
    }
    if cx.toolchain_unreadable {
        return unavailable(receipt, "toolchain_unreadable");
    }
    if !cx.sb.preflight_gate_live() {
        return unavailable(receipt, "run_not_live");
    }
    let resolved = match resolve_word(
        &g.argv,
        &cwd,
        checkout,
        prov.venv_bin.as_deref(),
        prov.node_bin.as_deref(),
        prov.declared,
        cx.tools,
        cx.excluded,
        cx.inherited_path,
    ) {
        Ok(r) => r,
        Err(reason) => return unavailable(receipt, &reason),
    };
    if prov.declared {
        let python = resolved.python.clone().or_else(|| {
            cx.tools
                .get("python")
                .map(|p| (p.to_path_buf(), cwd.clone()))
        });
        let outside = match &python {
            Some(py) => self_import(cx.sb, cx.stack, py, cx.base_env, cx.tools),
            None => cx.stack.packages.clone(),
        };
        if let Some(changed) = cx.observed_checkout_change(g) {
            return changed;
        }
        if !outside.is_empty() {
            prov.ok = false;
            prov.receipt["result"] = json!("failed");
            prov.receipt["detail"] = json!({"not_in_checkout": outside});
            return unavailable(receipt, "self_import");
        }
    }
    let junit_path = layout.junit.join(format!("{index}.xml"));
    let _ = match g.mode {
        GateMode::Enforce => fs::remove_file(&junit_path),
        GateMode::Observe => clear_entry(&junit_path),
    };
    let gradle_test = cx.gradle_build.is_some() && is_gradle_test_gate(&g.argv);
    if let (true, Some(build)) = (gradle_test, &cx.gradle_build) {
        clear_gradle_results(build);
    }
    let mut env = cx.base_env.to_vec();
    let npm_bin = prov
        .node_bin
        .as_ref()
        .and(cx.tools.npm.as_ref())
        .map(|n| n.package.join("bin"));
    if prov.venv_bin.is_some() || prov.node_bin.is_some() {
        let mut parts: Vec<String> = [&prov.venv_bin, &prov.node_bin, &npm_bin]
            .into_iter()
            .flatten()
            .map(|d| path_str(d))
            .collect();
        parts.extend(cx.tools.dirs().iter().map(|d| path_str(d)));
        venv::put(&mut env, "PATH", parts.join(":"));
    }
    if let Some(root) = prov.venv_bin.as_ref().and_then(|b| b.parent()) {
        venv::put(&mut env, "VIRTUAL_ENV", path_str(root));
    }
    npm_env(&mut env, &layout.scratch);
    venv::put(&mut env, "AF_VERIFY_JUNIT", path_str(&junit_path));
    venv::put(
        &mut env,
        "PYTEST_ADDOPTS",
        format!("-p no:cacheprovider --junitxml={}", path_str(&junit_path)),
    );
    let mut argv: Vec<OsString> = vec![resolved.program.into_os_string()];
    argv.extend(resolved.lead);
    argv.extend(g.argv[1..].iter().map(OsString::from));
    receipt["env_keys"] = json!(env.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>());
    let network = match gate_network(g.network_required, cx.enforced, cx.net_probe) {
        Ok(network) => network,
        Err(reason) => return unavailable(receipt, reason),
    };
    let o = match cx
        .sb
        .run_net(&argv, &cwd, env, cx.read_dirs.clone(), g.timeout_s, network)
    {
        Exec::Unavailable(reason) => return unavailable(receipt, &reason),
        Exec::Ran(o) => o,
    };
    if o.spawn_errno != Some(af_sandbox::ISOLATION_FAILED_ERRNO) {
        receipt["network_effective"] = json!(match network {
            Network::Isolated => "none_enforced",
            Network::Inherit => "inherit",
        });
    }
    // The gate's own JUnit file, then (a Gradle test gate) the Gradle
    // `test-results` files (§32.x feat/1b-stack-verify).
    let test_gate = is_test_gate(&g.argv);
    let (own, own_rejected) = match read_junit_file(&junit_path, g.mode) {
        JunitFile::Missing => (None, false),
        JunitFile::Rejected => (None, g.mode == GateMode::Observe),
        JunitFile::Oversized => (Some(None), false),
        JunitFile::Bytes(b) => (Some(junit::parse(&String::from_utf8_lossy(&b))), false),
    };
    let gradle = gradle_test.then(|| {
        let build = cx
            .gradle_build
            .as_deref()
            .expect("a Gradle test gate has a build dir");
        gradle_result_files(build).and_then(|files| {
            let mut cases = Vec::new();
            for file in &files {
                let JunitFile::Bytes(bytes) = read_junit_file(file, g.mode) else {
                    return Err(());
                };
                cases.extend(junit::parse(&String::from_utf8_lossy(&bytes)).ok_or(())?);
            }
            Ok((files.len(), cases))
        })
    });
    receipt["junit_source"] = json!(match (&own, &gradle) {
        (Some(_), Some(Ok((n, _)))) if *n > 0 => Some("both"),
        (Some(_), _) => Some("af_verify_junit"),
        (None, Some(Ok((n, _)))) if *n > 0 => Some("gradle_test_results"),
        _ => None,
    });
    let (state, cases) = match (own, gradle) {
        (Some(None), _) | (_, Some(Err(()))) => (Receipt::Damaged, vec![]),
        (None, None) if own_rejected || test_gate => (Receipt::Absent, vec![]),
        (None, None) => (Receipt::NotRequired, vec![]),
        (own, gradle) => {
            let mut cases = own.flatten().unwrap_or_default();
            if let Some(Ok((_, more))) = gradle {
                cases.extend(more);
            }
            (parsed(&cases), cases)
        }
    };
    let tests = match state {
        Receipt::Parsed { tests, .. } => Some(tests),
        _ => None,
    };
    let observed = Observed {
        spawn_error: o.spawn_errno.map(af_sandbox::errno_name),
        exit_code: o.exit_code,
        signal: o.signal,
        timed_out: o.timed_out,
        unreaped: o.unreaped,
        receipt: state,
    };
    let (outcome, reason) = gate::classify(&observed);
    receipt["outcome"] = json!(outcome.name());
    receipt["reason"] = json!(reason);
    receipt["exit_code"] = json!(o.exit_code);
    receipt["signal"] = json!(o.signal);
    receipt["timed_out"] = json!(o.timed_out);
    receipt["tests"] = json!(tests);
    receipt["cases"] = json!(
        cases
            .iter()
            .map(|c| json!({"name": c.name, "classname": c.classname, "outcome": c.outcome.name()}))
            .collect::<Vec<_>>()
    );
    receipt["stdout"] = json!(kept(&o.stdout, layout, cx.base_env));
    receipt["stderr"] = json!(kept(&o.stderr, layout, cx.base_env));
    GateRun {
        receipt,
        required: effective_required,
        outcome,
        mode: g.mode,
    }
}

struct StackRun {
    /// `green|fail|error|unavailable|invalid`.
    result: &'static str,
    reason: Option<String>,
    tree_hash: String,
    receipt: Value,
    observed: Vec<ObservedGateResult>,
    tools_used: Vec<&'static str>,
}

struct Job<'a> {
    ctl: &'a Ctl,
    common: &'a Path,
    sha: &'a str,
    expected_tree: String,
    tools: &'a Toolchain,
    excluded: &'a Excluded,
    inherited: &'a [(String, String)],
    inherited_path: &'a str,
    /// Where a declared RO dependency cache may not live, and what it may
    /// not contain (§32.x).
    ro_refuse: RoRefuse,
    /// `run.created.verify_network: none_enforced` (§32.x
    /// feat/1b-network-gates).
    enforced: bool,
    /// The run's `integration_base_oid` (the Gradle prefetch tree, §32.x
    /// feat/1b-gradle-prefetch).
    base: Option<String>,
}

/// A verify result that never reached the gates, for one stack.
fn early(job: &Job<'_>, stack: &StackProfile, result: &'static str, reason: &str) -> StackRun {
    StackRun {
        result,
        reason: Some(reason.to_owned()),
        tree_hash: job.expected_tree.clone(),
        receipt: json!({"sha": job.sha, "stack_id": stack.pin.id, "root": rel_of(&stack.pin.root),
                        "provision_root": rel_of(&stack.pin.provision_root),
                        "provisioning": null, "env_keys": [], "result": result, "reason": reason,
                        "toolchain_probe": null, "toolchain_probes": [], "network_probe": null,
                        "gates": []}),
        observed: Vec::new(),
        tools_used: vec![],
    }
}

/// The kit env of a scratch: allowlist, scratch HOME/TMPDIR, the toolchain
/// PATH, and no tool caches in the checkout (§9 (3) v2.10.13 re-review;
/// `[추정]` list).
fn scratch_env(job: &Job<'_>, layout: &Layout) -> Vec<(String, String)> {
    let base_path = job
        .tools
        .dirs()
        .iter()
        .map(|d| path_str(d))
        .collect::<Vec<_>>()
        .join(":");
    let scratch = venv::Scratch {
        home: path_str(&layout.scratch),
        tmp: path_str(&layout.tmp),
    };
    let mut env = venv::base(job.inherited, &scratch, &base_path);
    venv::put(&mut env, "PYTHONDONTWRITEBYTECODE", "1".into());
    venv::put(&mut env, "RUFF_NO_CACHE", "true".into());
    venv::put(
        &mut env,
        "MYPY_CACHE_DIR",
        path_str(&layout.scratch.join("mypy")),
    );
    env
}

/// The stack's view of a shared checkout (§32.x feat/1b-stack-verify): the
/// same checkout and private git directory, its own scratch (HOME, TMPDIR,
/// JUnit, Gradle build dir) and its own gate cache `<run cache>/stack/<id>/`.
fn stack_layout(group: &Layout, run_cache: &Path, id: &str) -> Layout {
    let scratch = group.scratch.join("stacks").join(id);
    Layout {
        base: group.base.clone(),
        checkout: group.checkout.clone(),
        tmp: scratch.join("tmp"),
        junit: scratch.join("junit"),
        ctl: group.ctl.clone(),
        cache: run_cache.join("stack").join(id),
        scratch,
    }
}

/// The host toolchain probes of a stack (§32.x feat/1b-stack-verify):
/// `python -I -c pass` when its provisioning or a gate uses the python pin,
/// `node -e 0` when a gate runs `node` — under the gates' profile, read set,
/// env and cwd. Returns the receipts and whether one failed.
fn host_probes<'a>(
    sb: &Sandbox<'_>,
    stack: &StackProfile,
    gates: impl Iterator<Item = &'a Gate> + Clone,
    prov: &Provisioned,
    tools: &Toolchain,
    env: &[(String, String)],
    read_dirs: &[PathBuf],
) -> (Vec<Value>, bool) {
    let first = |w: &[&str]| {
        gates
            .clone()
            .any(|g| g.argv.first().is_some_and(|a| w.contains(&a.as_str())))
    };
    let mut wanted: Vec<(&str, Vec<&str>)> = Vec::new();
    if prov.tools_used.contains(&"python") || first(&["python", "python3"]) {
        wanted.push(("python", vec!["-I", "-c", "pass"]));
    }
    if prov.tools_used.contains(&"npm") || first(&["node"]) {
        wanted.push(("node", vec!["-e", "0"]));
    }
    let cwd = sb.layout.checkout.join(&stack.pin.root);
    let mut out = Vec::new();
    let mut failed = false;
    for (tool, args) in wanted {
        let Some(pin) = tools.get(tool) else {
            continue;
        };
        let mut argv: Vec<OsString> = vec![pin.into()];
        argv.extend(args.iter().map(OsString::from));
        let mut shown = vec![tool];
        shown.extend(&args);
        let mut probe = json!({"tool": tool, "argv": shown, "result": "ok", "exit_code": null,
                               "signal": null, "timed_out": false, "stderr": ""});
        match sb.run(
            &argv,
            &cwd,
            env.to_vec(),
            read_dirs.to_vec(),
            PROBE_TIMEOUT_S,
        ) {
            Exec::Ran(o) => {
                let ok = o.spawn_errno.is_none() && !o.timed_out && o.exit_code == Some(0);
                probe["exit_code"] = json!(o.exit_code);
                probe["signal"] = json!(o.signal);
                probe["timed_out"] = json!(o.timed_out);
                probe["stderr"] = json!(kept(&o.stderr, sb.layout, env));
                if !ok {
                    probe["result"] = json!("failed");
                    failed = true;
                }
            }
            Exec::Unavailable(reason) => {
                probe["result"] = json!("not_run");
                probe["reason"] = json!(reason);
                if sb.has_refused() {
                    out.push(probe);
                    break;
                }
            }
        }
        out.push(probe);
    }
    (out, failed)
}

/// One stack's gates in a provisioned checkout (§32.x feat/1b-stack-verify):
/// JVM setup and probes, the gates with cwd = its root, then the bracket
/// against `baseline` and the security digest at its start.
fn run_stack(
    job: &Job<'_>,
    group: &Sandbox<'_>,
    stack: &StackProfile,
    mut prov: Provisioned,
    baseline: &Option<String>,
    tag: &str,
    allow_observe: bool,
) -> (StackRun, bool) {
    let layout = stack_layout(group.layout, &group.layout.cache, &stack.pin.id);
    for dir in [&layout.tmp, &layout.junit] {
        let _ = fs::create_dir_all(dir);
    }
    let enforce_setup = uses_enforce_setup(stack);
    if enforce_setup {
        let _ = fs::create_dir_all(&layout.cache);
    }
    let sb = Sandbox {
        backend: group.backend,
        view: group.view.clone(),
        layout: &layout,
        job_dir: group.job_dir,
        protect: group.protect.clone(),
        dir: group.dir,
        leader: group.leader,
        common: group.common,
        run: group.run,
        scope_ctx: group.scope_ctx,
        job_seq: group.job_seq,
        leaf_seq: group.leaf_seq,
        leaf_cleanup_failed: group.leaf_cleanup_failed,
        refused: group.refused,
        spawned: group.spawned,
        wait_budget: group.wait_budget,
    };
    let mut base_env = scratch_env(job, &layout);
    let security_before = af_boundary::snapshot::security_digest(job.common);
    // A JVM stack (§32.x): pins, RO cache, run Gradle home, env, probe.
    let mut read_dirs = job.tools.dirs();
    // An npm-provisioned stack reads the npm package of the node pin.
    if let (Some(_), Some(npm)) = (&prov.node_bin, &job.tools.npm) {
        read_dirs.push(npm.package.clone());
        attach_playwright_browsers_cache(job, &prov, &mut base_env, &mut read_dirs);
    }
    let bail_stack = |reason: &str, tools_used: Vec<&'static str>| {
        (
            StackRun {
                result: "unavailable",
                reason: Some(reason.to_owned()),
                tree_hash: job.expected_tree.to_owned(),
                receipt: json!({"sha": job.sha, "stack_id": stack.pin.id, "result": "unavailable", "reason": reason}),
                observed: Vec::new(),
                tools_used,
            },
            false,
        )
    };
    let decl = stack.gradle.as_ref().filter(|_| enforce_setup);
    let (probe_receipt, mut toolchain_unreadable, gradle_build) = prepare_jvm(
        job,
        &sb,
        stack,
        decl,
        &mut prov,
        &mut base_env,
        &mut read_dirs,
    );
    if af_sandbox::interrupted() {
        return bail_stack("interrupted", prov.tools_used);
    }
    if sb.has_refused() {
        return bail_stack("run_not_live", prov.tools_used);
    }
    // The host toolchain probes (python, node), like the java one.
    let mut probes = Vec::new();
    if enforce_setup && prov.ok && !toolchain_unreadable {
        let (out, failed) = host_probes(
            &sb,
            stack,
            stack.gates.iter().filter(|g| g.mode == GateMode::Enforce),
            &prov,
            job.tools,
            &base_env,
            &read_dirs,
        );
        probes = out;
        toolchain_unreadable = failed;
        if af_sandbox::interrupted() {
            return bail_stack("interrupted", prov.tools_used);
        }
        if sb.has_refused() {
            return bail_stack("run_not_live", prov.tools_used);
        }
    }
    // §32.x feat/1b-gradle-prefetch (#103 안 A2): fill the run Gradle home
    // from the run's base commit once, before the gates.
    if let Some(decl) = &stack.gradle
        && decl.prefetch
        && prov.ok
        && !toolchain_unreadable
        && prov.receipt.get("gradle").is_some()
    {
        let enforce_targets: Vec<&Gate> = stack
            .gates
            .iter()
            .filter(|g| g.mode == GateMode::Enforce)
            .collect();
        prov.receipt["gradle"]["prefetch"] =
            gradle_prefetch(job, &sb, stack, &enforce_targets, &base_env, &read_dirs);
        if af_sandbox::interrupted() {
            return bail_stack("interrupted", prov.tools_used);
        }
        if sb.has_refused() {
            return bail_stack("run_not_live", prov.tools_used);
        }
    }
    let (enforce_gates, observe_gates): (Vec<_>, Vec<_>) = stack
        .gates
        .iter()
        .enumerate()
        .partition(|(_, g)| g.mode == GateMode::Enforce);
    let has_observe = !observe_gates.is_empty();
    // The verify-time isolation probe (§32.x feat/1b-network-gates): once
    // per stack of a `none_enforced` run that has a `none` gate.
    let mut net_probe = (job.enforced
        && enforce_gates
            .iter()
            .any(|(_, g)| !g.network_required && g.builtin.is_none()))
    .then(af_sandbox::network::probe);
    let cx = Ctx {
        sb: &sb,
        stack,
        tools: job.tools,
        excluded: job.excluded,
        base_env: &base_env,
        inherited_path: job.inherited_path,
        read_dirs,
        toolchain_unreadable,
        gradle_build,
        enforced: job.enforced,
        net_probe: net_probe.as_ref().map(Result::is_ok),
        observe_tree: None,
        lint: LintInput {
            ctl: job.ctl,
            sha: job.sha,
            base: job.base.as_deref(),
        },
    };
    let run_observations = |out: &mut Vec<(usize, GateRun)>| {
        for &(i, g) in &observe_gates {
            if af_sandbox::interrupted() || group.refused.borrow().is_some() {
                break;
            }
            out.push((i, run_observe_gate(job, group, stack, g, i)));
        }
    };
    let observe_first = allow_observe && crate::seams::disabled("observe_order");
    let mut all_gates: Vec<(usize, GateRun)> = Vec::new();
    if observe_first {
        run_observations(&mut all_gates);
        if af_sandbox::interrupted() {
            return bail_stack("interrupted", prov.tools_used);
        }
        if sb.has_refused() {
            return bail_stack("run_not_live", prov.tools_used);
        }
    }
    for (i, g) in enforce_gates {
        if af_sandbox::interrupted() || sb.has_refused() {
            break;
        }
        all_gates.push((i, run_gate(&cx, &mut prov, g, i)));
    }
    if af_sandbox::interrupted() {
        return bail_stack("interrupted", prov.tools_used);
    }
    if sb.has_refused() {
        return bail_stack("run_not_live", prov.tools_used);
    }
    let after = content_tree(
        job.ctl,
        job.common,
        &layout,
        job.sha,
        &format!("{tag}-{}-after", stack.pin.id),
    );
    let security_after = af_boundary::snapshot::security_digest(job.common);
    let triples: Vec<(bool, Outcome, GateMode)> = all_gates
        .iter()
        .map(|(_, g)| (g.required, g.outcome, g.mode))
        .collect();
    let (outcome, aggregate_reason) = gate::aggregate_with_mode(&triples);
    let mut changed = after.is_none() || after != *baseline;
    let (mut result, mut reason) = if security_before != security_after {
        ("invalid", Some("metadata_changed".to_owned()))
    } else if changed {
        ("invalid", Some("checkout_changed".to_owned()))
    } else {
        (outcome.name(), aggregate_reason.map(str::to_owned))
    };
    if allow_observe
        && !observe_first
        && result == "green"
        && !af_sandbox::interrupted()
        && !sb.has_refused()
    {
        if crate::seams::disabled("disposable_checkout") && has_observe {
            if net_probe.is_none()
                && job.enforced
                && observe_gates
                    .iter()
                    .any(|(_, g)| !g.network_required && g.builtin.is_none())
            {
                net_probe = Some(af_sandbox::network::probe());
            }
            let obs_cx = Ctx {
                sb: cx.sb,
                stack: cx.stack,
                tools: cx.tools,
                excluded: cx.excluded,
                base_env: cx.base_env,
                inherited_path: cx.inherited_path,
                read_dirs: cx.read_dirs.clone(),
                toolchain_unreadable: cx.toolchain_unreadable,
                gradle_build: cx.gradle_build.clone(),
                enforced: cx.enforced,
                net_probe: net_probe.as_ref().map(Result::is_ok),
                observe_tree: None,
                lint: cx.lint,
            };
            for (i, g) in observe_gates {
                if af_sandbox::interrupted() || sb.has_refused() {
                    break;
                }
                all_gates.push((i, run_gate(&obs_cx, &mut prov, g, i)));
            }
            if af_sandbox::interrupted() {
                return bail_stack("interrupted", prov.tools_used);
            }
            if sb.has_refused() {
                return bail_stack("run_not_live", prov.tools_used);
            }
            let after_dirty = content_tree(
                job.ctl,
                job.common,
                &layout,
                job.sha,
                &format!("{tag}-{}-after-dirty", stack.pin.id),
            );
            if after_dirty.is_none() || after_dirty != *baseline {
                result = "invalid";
                reason = Some("checkout_changed".to_owned());
                changed = true;
            }
        } else {
            run_observations(&mut all_gates);
            if af_sandbox::interrupted() {
                return bail_stack("interrupted", prov.tools_used);
            }
            if sb.has_refused() {
                return bail_stack("run_not_live", prov.tools_used);
            }
        }
    }
    let network_probe = match &net_probe {
        None => Value::Null,
        Some(Ok(())) => json!({"available": true, "errno": null}),
        Some(Err(errno)) => json!({"available": false,
            "errno": errno.map_or_else(|| "child_failed".to_owned(), af_sandbox::errno_name)}),
    };
    af_core::sort::by_key(&mut all_gates, |(i, _)| *i);
    let observed = all_gates
        .iter()
        .filter_map(|(i, g)| {
            let id = &stack.gates[*i].id;
            if g.mode != GateMode::Observe || secret_shaped(id).is_some() {
                return None;
            }
            Some(ObservedGateResult {
                gate: id.clone(),
                outcome: g.outcome,
                flaky: None,
            })
        })
        .collect();
    let gates: Vec<GateRun> = all_gates.into_iter().map(|(_, g)| g).collect();
    let env_keys = gates
        .iter()
        .filter(|g| g.mode == GateMode::Enforce)
        .find_map(|g| g.receipt.get("env_keys").cloned())
        .unwrap_or_else(|| json!(base_env.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()));
    let receipt = json!({
        "sha": job.sha, "stack_id": stack.pin.id, "root": rel_of(&stack.pin.root),
        "provision_root": rel_of(&stack.pin.provision_root),
        "provisioning": prov.receipt, "env_keys": env_keys, "tree_hash": after,
        "toolchain_probe": probe_receipt, "toolchain_probes": probes,
        "network_probe": network_probe,
        "result": result, "reason": reason,
        "gates": gates.into_iter().map(|g| g.into_receipt(has_observe)).collect::<Vec<_>>(),
    });
    (
        StackRun {
            result,
            reason,
            // A green/fail run observed exactly the job's tree; an invalid one is
            // recorded against the job's tree (the observed tree is in the receipt).
            tree_hash: job.expected_tree.clone(),
            receipt,
            observed,
            tools_used: prov.tools_used.clone(),
        },
        changed,
    )
}

/// One verify pass over the stacks of a provisioning group (§32.x
/// feat/1b-stack-verify): extract the sha once, check its content tree,
/// provision once from the shared `provision_root`, then run each stack in
/// order. Returns the runs in order and the indices (into `stacks`) left for
/// a fresh checkout because a stack before them changed this one.
fn verify_pass(
    job: &Job<'_>,
    sb: &Sandbox<'_>,
    stacks: &[&StackProfile],
    tag: &str,
    allow_observe: bool,
) -> Result<(Vec<StackRun>, Vec<usize>), Fail> {
    let layout = sb.layout;
    let all = |result: &'static str, reason: &str, extra: &dyn Fn(&mut Value)| {
        let runs = stacks
            .iter()
            .map(|s| {
                let mut run = early(job, s, result, reason);
                extra(&mut run.receipt);
                run
            })
            .collect();
        (runs, Vec::new())
    };
    let enforce_setup = stacks.iter().any(|s| uses_enforce_setup(s));
    let proxy_check = enforce_setup.then(|| {
        venv::proxy::Proxies::read(job.inherited).and_then(|proxy| {
            if stacks
                .iter()
                .any(|s| s.gradle.is_some() && uses_enforce_setup(s))
            {
                proxy
                    .java_tool_options(&format!("-Djava.io.tmpdir={}", path_str(&layout.tmp)))
                    .map(|_| ())
            } else {
                Ok(())
            }
        })
    });
    if let Some(Err(detail)) = proxy_check {
        return Ok(all("unavailable", "provisioning_failed", &|r| {
            r["provisioning"] = json!({"result": "failed", "detail": detail});
        }));
    }
    if let Err(e) = materialize(job.ctl, job.common, layout, job.sha) {
        let detail = relativize::scrub(&e, "", "");
        return Ok(all("error", "checkout_failed", &|r| {
            r["detail"] = json!(detail)
        }));
    }
    for dir in [&layout.tmp, &layout.junit] {
        let _ = fs::create_dir_all(dir);
    }
    let base_env = scratch_env(job, layout);
    let before = content_tree(
        job.ctl,
        job.common,
        layout,
        job.sha,
        &format!("{tag}-before"),
    );
    if before.as_deref() != Some(job.expected_tree.as_str()) {
        // The record binds to the job's tree; the observed one is in the receipt.
        return Ok(all("invalid", "checkout_changed", &|r| {
            r["observed_tree"] = json!(before)
        }));
    }
    let root = &stacks[0].pin.provision_root;
    let lock = if enforce_setup {
        let uv_lock = provision_lock(sb, root, job.tools, &base_env);
        if let Some(err) = sb.take_refused() {
            return Err(err);
        }
        if af_sandbox::interrupted() {
            return Err((
                "interrupted; verify stopped and nothing was recorded".into(),
                130,
            ));
        }
        combine(uv_lock, provision_npm(sb, root, job.tools, &base_env))
    } else {
        None
    };
    if let Some(err) = sb.take_refused() {
        return Err(err);
    }
    if af_sandbox::interrupted() {
        return Err((
            "interrupted; verify stopped and nothing was recorded".into(),
            130,
        ));
    }
    // Provisioning (a build backend) must not have touched tracked content.
    let tracked = tracked_tree(
        job.ctl,
        job.common,
        layout,
        job.sha,
        &format!("{tag}-tracked"),
    );
    if tracked.as_deref() != Some(job.expected_tree.as_str()) {
        let receipt = lock
            .as_ref()
            .map(|u| u.receipt.clone())
            .unwrap_or(Value::Null);
        return Ok(all("invalid", "checkout_changed", &|r| {
            r["provisioning"] = receipt.clone();
            r["observed_tree"] = json!(tracked);
            r["changed_by"] = json!("provisioning");
        }));
    }
    // The baseline the gates must leave unchanged: the checkout as
    // provisioning left it (its `.venv` is the controller's own output).
    let baseline = content_tree(
        job.ctl,
        job.common,
        layout,
        job.sha,
        &format!("{tag}-baseline"),
    );
    // CONTRACTS.md §13: fault point after provisioning finishes, before running gates.
    crate::seams::fault("verify.provisioned")?;
    let mut runs = Vec::new();
    let mut rest = Vec::new();
    for (i, stack) in stacks.iter().enumerate() {
        let prov = provisioned(lock.as_ref().filter(|_| uses_enforce_setup(stack)), stack);
        let (run, changed) = run_stack(job, sb, stack, prov, &baseline, tag, allow_observe);
        if let Some(err) = sb.take_refused() {
            return Err(err);
        }
        if af_sandbox::interrupted() {
            return Err((
                "interrupted; verify stopped and nothing was recorded".into(),
                130,
            ));
        }
        runs.push(run);
        if changed {
            rest = (i + 1..stacks.len()).collect();
            break;
        }
    }
    // Which stacks shared this provisioning (§32.x feat/1b-stack-verify).
    let ids: Vec<String> = stacks[..runs.len()]
        .iter()
        .map(|s| s.pin.id.clone())
        .collect();
    for (run, id) in runs.iter_mut().zip(&ids) {
        if let Some(p) = run.receipt["provisioning"].as_object_mut() {
            let others: Vec<&String> = ids.iter().filter(|o| *o != id).collect();
            p.insert("shared_with".into(), json!(others));
        }
    }
    Ok((runs, rest))
}

fn prepare_jvm(
    job: &Job<'_>,
    sb: &Sandbox<'_>,
    stack: &StackProfile,
    decl: Option<&GradleDecl>,
    prov: &mut Provisioned,
    base_env: &mut Vec<(String, String)>,
    read_dirs: &mut Vec<PathBuf>,
) -> (Value, bool, Option<PathBuf>) {
    let layout = sb.layout;
    let mut probe_receipt = Value::Null;
    let mut toolchain_unreadable = false;
    let mut gradle_build = None;
    if let Some(decl) = decl.filter(|_| prov.ok) {
        let stack_root = layout.checkout.join(&stack.pin.root);
        match jvm_setup(job, layout, decl, &stack_root) {
            Err(detail) => {
                prov.ok = false;
                prov.receipt["result"] = json!("failed");
                prov.receipt["detail"] = json!(detail);
            }
            Ok(jvm) => {
                for (k, v) in jvm.env {
                    venv::put(base_env, &k, v);
                }
                for dir in jvm.read_dirs {
                    if !read_dirs.contains(&dir) {
                        read_dirs.push(dir);
                    }
                }
                gradle_build = Some(layout.scratch.join("gradle-build"));
                prov.receipt["gradle"] = jvm.receipt;
                prov.tools_used.extend(jvm.tools_used);
                let argv: Vec<OsString> = vec![
                    jvm.java_home.join("bin").join("java").into(),
                    "-version".into(),
                ];
                let mut probe = json!({"tool": "java", "argv": ["$JAVA_HOME/bin/java", "-version"],
                                       "result": "ok", "exit_code": null, "signal": null,
                                       "timed_out": false, "stderr": ""});
                match sb.run(
                    &argv,
                    &stack_root,
                    base_env.clone(),
                    read_dirs.clone(),
                    PROBE_TIMEOUT_S,
                ) {
                    Exec::Ran(o) => {
                        let ok = o.spawn_errno.is_none() && !o.timed_out && o.exit_code == Some(0);
                        probe["exit_code"] = json!(o.exit_code);
                        probe["signal"] = json!(o.signal);
                        probe["timed_out"] = json!(o.timed_out);
                        probe["stderr"] = json!(kept(&o.stderr, layout, base_env));
                        if !ok {
                            probe["result"] = json!("failed");
                            toolchain_unreadable = true;
                        }
                    }
                    Exec::Unavailable(reason) => {
                        // The sandbox itself: the gates report the same reason.
                        probe["result"] = json!("not_run");
                        probe["reason"] = json!(reason);
                    }
                }
                probe_receipt = probe;
            }
        }
    }
    (probe_receipt, toolchain_unreadable, gradle_build)
}

fn observe_error_gate(
    g: &Gate,
    stack: &StackProfile,
    outcome: Outcome,
    reason: &str,
    detail: Option<&str>,
) -> GateRun {
    let mut receipt = json!({
        "id": g.display_id(), "argv": g.argv, "required": false, "phase": g.phase,
        "execution": g.execution, "cwd": rel_of(&stack.pin.root), "junit_source": null,
        "exit_code": null, "signal": null, "timed_out": false, "tests": null, "cases": [],
        "stdout": "", "stderr": "",
        "network": if g.network_required { "required" } else { "none" }, "network_effective": null,
        "outcome": outcome.name(),
        "reason": reason,
    });
    if let Some(d) = detail {
        receipt["detail"] = json!(d);
    }
    GateRun {
        receipt,
        required: false,
        outcome,
        mode: g.mode,
    }
}

fn run_observe_gate(
    job: &Job<'_>,
    group: &Sandbox<'_>,
    stack: &StackProfile,
    g: &Gate,
    index: usize,
) -> GateRun {
    if let Some(builtin) = &g.builtin {
        let input = LintInput {
            ctl: job.ctl,
            sha: job.sha,
            base: job.base.as_deref(),
        };
        return run_builtin(group, stack, &input, g, builtin);
    }
    let disp_base = group
        .layout
        .base
        .join(format!("{}-disp-{index}", stack.pin.id));
    let layout = Layout::new(disp_base.clone(), disp_base.join("scratch").join("cache"));
    let prepare = || -> Result<(), String> {
        for dir in [&layout.tmp, &layout.junit, &layout.cache] {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        materialize(job.ctl, job.common, &layout, job.sha)
    };
    if let Err(detail) = prepare() {
        let _ = remove_tree(&disp_base);
        return observe_error_gate(
            g,
            stack,
            Outcome::Error,
            "checkout_failed",
            Some(&relativize::scrub(&detail, "", "")),
        );
    }
    let refused = std::cell::RefCell::new(None);
    let leaf_cleanup_failed = std::cell::Cell::new(false);
    let sb = Sandbox {
        backend: group.backend,
        view: group.view.clone(),
        layout: &layout,
        job_dir: group.job_dir,
        protect: group.protect.clone(),
        dir: group.dir,
        leader: group.leader,
        common: group.common,
        run: group.run,
        scope_ctx: group.scope_ctx,
        job_seq: group.job_seq,
        leaf_seq: group.leaf_seq,
        leaf_cleanup_failed: &leaf_cleanup_failed,
        refused: &refused,
        spawned: group.spawned,
        wait_budget: group.wait_budget,
    };
    let mut env = scratch_env(job, &layout);
    let mut read_dirs = job.tools.dirs();
    let root = &stack.pin.provision_root;
    let npm_bins = locked_npm_bins(&layout.checkout, root);
    let needs = LockNeeds::for_gate_in_checkout(g, &layout.checkout, &stack.pin.root, &npm_bins);
    let uv_lock = needs
        .uv
        .then(|| provision_lock(&sb, root, job.tools, &env))
        .flatten();
    let lock = if sb.has_refused() || af_sandbox::interrupted() {
        uv_lock
    } else {
        combine(
            uv_lock,
            needs
                .npm
                .then(|| provision_npm(&sb, root, job.tools, &env))
                .flatten(),
        )
    };
    let mut prov = provisioned(lock.as_ref(), stack);
    if let (Some(_), Some(npm)) = (&prov.node_bin, &job.tools.npm) {
        read_dirs.push(npm.package.clone());
        attach_playwright_browsers_cache(job, &prov, &mut env, &mut read_dirs);
    }
    let decl = stack.gradle.as_ref().filter(|_| {
        gate_may_use_jvm(g, &layout.checkout, &stack.pin.root)
            || !stack
                .gates
                .iter()
                .any(|gate| gate_uses_jvm(gate, &layout.checkout, &stack.pin.root))
    });
    let (java_probe, mut unreadable, gradle_build) =
        if sb.has_refused() || af_sandbox::interrupted() {
            (Value::Null, false, None)
        } else {
            prepare_jvm(job, &sb, stack, decl, &mut prov, &mut env, &mut read_dirs)
        };
    unreadable |= java_probe["result"] == "not_run";
    let mut probes = Vec::new();
    if !java_probe.is_null() {
        probes.push(java_probe);
    }
    if prov.ok && !unreadable && !sb.has_refused() && !af_sandbox::interrupted() {
        let (out, failed) = host_probes(
            &sb,
            stack,
            std::iter::once(g),
            &prov,
            job.tools,
            &env,
            &read_dirs,
        );
        unreadable = failed || out.iter().any(|probe| probe["result"] == "not_run");
        probes.extend(out);
    }
    if let Some(decl) = decl
        && decl.prefetch
        && prov.ok
        && !unreadable
        && !sb.has_refused()
        && !af_sandbox::interrupted()
        && prov.receipt.get("gradle").is_some()
        && is_gradlew_gate(g)
    {
        prov.receipt["gradle"]["prefetch"] =
            gradle_prefetch(job, &sb, stack, &[g], &env, &read_dirs);
    }
    let mut run = if let Some((msg, code)) = sb.take_refused() {
        *group.refused.borrow_mut() = Some((msg, code));
        observe_error_gate(
            g,
            stack,
            Outcome::Unavailable,
            leaf_refusal_reason(code),
            None,
        )
    } else if af_sandbox::interrupted() {
        observe_error_gate(g, stack, Outcome::Unavailable, "interrupted", None)
    } else {
        let net_probe =
            (job.enforced && !g.network_required).then(|| af_sandbox::network::probe().is_ok());
        let cx = Ctx {
            sb: &sb,
            stack,
            tools: job.tools,
            excluded: job.excluded,
            base_env: &env,
            inherited_path: job.inherited_path,
            read_dirs,
            toolchain_unreadable: unreadable,
            gradle_build,
            enforced: job.enforced,
            net_probe,
            observe_tree: Some(ObserveTree {
                ctl: job.ctl,
                sha: job.sha,
                expected_tree: &job.expected_tree,
            }),
            lint: LintInput {
                ctl: job.ctl,
                sha: job.sha,
                base: job.base.as_deref(),
            },
        };
        let mut r = run_gate(&cx, &mut prov, g, index);
        if let Some((msg, code)) = sb.take_refused() {
            *group.refused.borrow_mut() = Some((msg, code));
            r = observe_error_gate(
                g,
                stack,
                Outcome::Unavailable,
                leaf_refusal_reason(code),
                None,
            );
        }
        r
    };
    run.receipt["provisioning"] = prov.receipt;
    run.receipt["toolchain_probes"] = json!(probes);
    if leaf_cleanup_failed.get() {
        group.leaf_cleanup_failed.set(true);
    } else {
        let _ = remove_tree(&disp_base);
    }
    run
}

fn verify_payload(
    sha: &str,
    tree_hash: &str,
    stack: &str,
    result: &str,
    reason: Option<&str>,
    flaky: bool,
    rerun: Option<u64>,
) -> Value {
    json!({"sha": sha, "tree_hash": tree_hash, "result": result, "reason": reason,
           "stack_id": stack, "flaky": flaky, "rerun_seq": rerun})
}

// --- the run --------------------------------------------------------------------------------

/// What `continue` hands to [`run`].
pub struct Context<'a> {
    pub dir: &'a RunDir,
    pub run: &'a str,
    pub leader: &'a Path,
    pub common: &'a Path,
    pub ctl: &'a Ctl,
    pub record: &'a KitRecord,
    pub delegate: &'a std::cell::Cell<bool>,
    pub protect: Vec<PathBuf>,
    pub wait_budget: Option<&'a std::cell::RefCell<crate::attach::WaitBudget>>,
}

pub struct Ran {
    pub appended: Vec<u64>,
    pub bundle_ok: bool,
    pub cleanup_failed: bool,
    pub busy: bool,
    pub timed_out: bool,
}

fn repo_id(records: &[Record]) -> String {
    records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::RunCreated(c) => c.repo_id.clone(),
            _ => None,
        })
        .unwrap_or_else(|| "unknown".into())
}

fn state_root() -> Result<PathBuf, Fail> {
    af_install::state_root::state_root(&af_install::state_root::Env::from_process())
        .map_err(|e| (format!("state root: {e}"), 1))
}

/// Compute `<state>/verify/<repo_id>/<run>` strictly read-only (zero `mkdir`),
/// preferring `<run_dir>/scope.json`'s pinned `state_root` (CONTRACTS.md §4.2).
/// Any ancestor that already exists is checked with `start::unsafe_dir`.
pub(crate) fn run_root_path(common: &Path, records: &[Record], run: &str) -> Result<PathBuf, Fail> {
    let state = match crate::scope::read_pinned_state_root_strict(common, run) {
        crate::scope::PinnedStateRoot::Pinned(sr) => sr,
        crate::scope::PinnedStateRoot::Unscoped => state_root()?,
        crate::scope::PinnedStateRoot::Invalid => {
            return Err((
                format!("pinned scope.json for run {run} is invalid or unsafe"),
                1,
            ));
        }
    };
    let repo = repo_id(records);
    let mut at = state;
    for part in ["verify", repo.as_str(), run] {
        at = at.join(part);
        if fs::symlink_metadata(&at).is_ok()
            && let Some(why) = start::unsafe_dir(&at)
        {
            return Err((format!("unsafe verify root: {why}"), 1));
        }
    }
    Ok(at)
}

/// Create `<state>/verify/<repo_id>/<run>` and validate every created component.
pub(crate) fn ensure_run_root(root: &Path) -> Result<(), Fail> {
    let mut ancestors = Vec::new();
    let mut cur = Some(root);
    for _ in 0..3 {
        if let Some(p) = cur {
            ancestors.push(p);
            cur = p.parent();
        }
    }
    ancestors.reverse();
    for dir in ancestors {
        fs::create_dir_all(dir).map_err(|e| (format!("verify root: {e}"), 1))?;
        if let Some(why) = start::unsafe_dir(dir) {
            return Err((format!("unsafe verify root: {why}"), 1));
        }
    }
    Ok(())
}

/// `<state>/verify/<repo_id>/<run>/`, after the §5 checks of the central
/// roots (no symlink, owned by us, not group/world-writable).
#[allow(dead_code)]
pub(crate) fn run_root(records: &[Record], run: &str) -> Result<PathBuf, Fail> {
    let state = state_root()?;
    let repo = repo_id(records);
    let mut at = state.clone();
    for part in ["verify", repo.as_str(), run] {
        at = at.join(part);
        fs::create_dir_all(&at).map_err(|e| (format!("verify root: {e}"), 1))?;
        if let Some(why) = start::unsafe_dir(&at) {
            return Err((format!("unsafe verify root: {why}"), 1));
        }
    }
    Ok(at)
}

/// At most this many entries get their permissions repaired per removal.
const REPAIR_LIMIT: usize = 1_000_000;

/// Remove a controller-owned tree: first give every directory back
/// `u+rwx` (a gate may have made its outputs read-only or 000), never
/// following symlinks, bounded; then delete. `Err` leaves the tree for the
/// next sweep (`continue`·`abort` retry it).
fn remove_tree(root: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if fs::symlink_metadata(root).is_err() {
        return Ok(());
    }
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        seen += 1;
        if seen > REPAIR_LIMIT {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&dir) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let mode = meta.permissions().mode();
        if mode & 0o700 != 0o700 {
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(mode | 0o700));
        }
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    stack.push(entry.path());
                }
            }
        }
    }
    fs::remove_dir_all(root)
}

/// The stacks of `sha` whose verify job runs now, each with the `ts` of the
/// job's `incomplete` pre-record: a job directory whose owner is alive,
/// named by the seq of the job's first `incomplete` pre-record; the job's
/// pre-records are that record and the `incomplete` records of `sha`
/// appended with it (consecutive seqs).
///
/// `other_than`: a job owned by that pid does not count (the status note
/// names jobs of *other* processes; the starter passes `None`).
fn next_scoped_job_seq(root: &Path, floor: u64) -> u64 {
    let mut max_seq = floor;
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Ok(n) = name.parse::<u64>() {
                max_seq = max_seq.max(n);
            } else if let Some(rest) = name.strip_prefix(".tmp-")
                && let Some((seq_str, _)) = rest.split_once('-')
                && let Ok(n) = seq_str.parse::<u64>()
            {
                max_seq = max_seq.max(n);
            }
        }
    }
    max_seq.saturating_add(1)
}

fn write_job_meta(base: &Path, sha: &str, stacks: &[String], ts: &str) -> io::Result<()> {
    let ctl = base.join("ctl");
    fs::create_dir_all(&ctl)?;
    let body = serde_json::to_vec(&json!({
        "sha": sha,
        "stacks": stacks,
        "ts": ts,
    }))
    .map_err(io::Error::other)?;
    fs::write(ctl.join("job.json"), body)
}

fn read_job_meta(dir: &Path) -> Option<(String, Vec<String>, String)> {
    let text = crate::scope::read_small_regular_file(&dir.join("ctl").join("job.json"))?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let sha = v.get("sha")?.as_str()?.to_owned();
    let ts = v.get("ts")?.as_str()?.to_owned();
    let stacks = v
        .get("stacks")?
        .as_array()?
        .iter()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    Some((sha, stacks, ts))
}

fn temp_dir_pid_alive(dir_name: &str, path: &Path) -> bool {
    if owner_of(path).is_some_and(|(pid, start)| af_sandbox::still_running(pid, start)) {
        return true;
    }
    if let Some(rest) = dir_name.strip_prefix(".tmp-")
        && let Some((_, pid_str)) = rest.rsplit_once('-')
        && let Ok(pid) = pid_str.parse::<i32>()
        && let Some(rpid) = rustix::process::Pid::from_raw(pid)
    {
        return rustix::process::test_kill_process(rpid).is_ok();
    }
    false
}

fn in_flight_for(
    common: &Path,
    root: &Path,
    records: &[Record],
    run: &str,
    sha: &str,
    other_than: Option<u32>,
) -> std::collections::BTreeMap<String, String> {
    let mut busy = in_flight(root, records, sha, other_than);
    let ctrl_exclude = other_than.or_else(|| Some(std::process::id()));
    let (_, ctrl_jobs) = crate::scope::live_control_verify_reservations(common, run, ctrl_exclude);
    let now_ts = crate::now_rfc3339();
    for (jsha, jstacks, _) in ctrl_jobs {
        if jsha == sha {
            for sid in jstacks {
                busy.entry(sid).or_insert_with(|| now_ts.clone());
            }
        }
    }
    if crate::scope::has_live_control_supervisor(common, run, ctrl_exclude) {
        let mut settled_stacks = std::collections::BTreeSet::new();
        for r in records.iter().rev() {
            if let Payload::EvidenceVerify(v) = &r.payload
                && v.sha == sha
            {
                let stack_id = v.stack_id.clone().unwrap_or_else(|| "default".to_owned());
                if v.result != VerifyResult::Incomplete {
                    settled_stacks.insert(stack_id);
                } else if !settled_stacks.contains(&stack_id) {
                    let job_dir = root.join(r.seq.to_string());
                    let dead_dir_exists = job_dir.is_dir()
                        && !owner_of(&job_dir)
                            .is_some_and(|(pid, start)| af_sandbox::still_running(pid, start));
                    if !dead_dir_exists {
                        busy.entry(stack_id).or_insert_with(|| r.ts.clone());
                    }
                }
            }
        }
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with(".tmp-") {
                    continue;
                }
                if !owner_of(&path).is_some_and(|(pid, start)| {
                    Some(pid) != ctrl_exclude && af_sandbox::still_running(pid, start)
                }) {
                    continue;
                }
                if let Some((jsha, jstacks, jts)) = read_job_meta(&path)
                    && jsha == sha
                {
                    for sid in jstacks {
                        busy.entry(sid).or_insert_with(|| jts.clone());
                    }
                }
            }
        }
    }
    busy
}

fn in_flight(
    root: &Path,
    records: &[Record],
    sha: &str,
    other_than: Option<u32>,
) -> std::collections::BTreeMap<String, String> {
    let mut busy = std::collections::BTreeMap::new();
    let Ok(entries) = fs::read_dir(root) else {
        return busy;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(first) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.parse::<u64>().ok())
        else {
            continue;
        };
        if !owner_of(&path).is_some_and(|(pid, start)| {
            Some(pid) != other_than && af_sandbox::still_running(pid, start)
        }) {
            continue;
        }
        if let Some((jsha, jstacks, jts)) = read_job_meta(&path) {
            if jsha == sha {
                for sid in jstacks {
                    busy.entry(sid)
                        .and_modify(|ts: &mut String| {
                            if crate::project::epoch_seconds(&jts)
                                .zip(crate::project::epoch_seconds(ts))
                                .is_some_and(|(new, old)| new < old)
                            {
                                ts.clone_from(&jts);
                            }
                        })
                        .or_insert_with(|| jts.clone());
                }
            }
            continue;
        }
        for r in records.iter().skip_while(|r| r.seq < first) {
            match &r.payload {
                Payload::EvidenceVerify(v)
                    if v.sha == sha && v.result == VerifyResult::Incomplete =>
                {
                    busy.entry(v.stack_id.clone().unwrap_or_else(|| "default".to_owned()))
                        .and_modify(|ts: &mut String| {
                            if crate::project::epoch_seconds(&r.ts)
                                .zip(crate::project::epoch_seconds(ts))
                                .is_some_and(|(new, old)| new < old)
                            {
                                ts.clone_from(&r.ts);
                            }
                        })
                        .or_insert_with(|| r.ts.clone());
                }
                _ => break,
            }
        }
    }
    busy
}

pub const RUNNING_ADVICE: &str = "do other work or wait before running it once";

pub(crate) fn read_root(common: Option<&Path>, records: &[Record], run: &str) -> Option<PathBuf> {
    let mut root = match common.map(|c| crate::scope::read_pinned_state_root_strict(c, run)) {
        Some(crate::scope::PinnedStateRoot::Pinned(sr)) => sr,
        Some(crate::scope::PinnedStateRoot::Unscoped) | None => state_root().ok()?,
        Some(crate::scope::PinnedStateRoot::Invalid) => return None,
    };
    for part in ["verify", repo_id(records).as_str(), run] {
        root = root.join(part);
        if fs::symlink_metadata(&root).is_ok() && start::unsafe_dir(&root).is_some() {
            return None;
        }
    }
    Some(root)
}

pub(crate) fn in_flight_owners(root: &Path, records: &[Record], sha: &str) -> Vec<(u32, u64)> {
    let me = std::process::id();
    let mut owners: Vec<(u32, u64)> = Vec::new();
    let mut push_owner = |owner: (u32, u64)| {
        if owner.0 != me && af_sandbox::still_running(owner.0, owner.1) && !owners.contains(&owner)
        {
            owners.push(owner);
        }
    };
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(owner) = owner_of(&path) else {
                continue;
            };
            if let Some((jsha, _, _)) = read_job_meta(&path) {
                if jsha == sha {
                    push_owner(owner);
                }
                continue;
            }
            if let Ok(first) = name.parse::<u64>()
                && let Some(r) = records.iter().find(|r| r.seq >= first)
                && let Payload::EvidenceVerify(v) = &r.payload
                && v.sha == sha
                && v.result == VerifyResult::Incomplete
            {
                push_owner(owner);
            }
        }
    }
    owners
}

pub(crate) fn any_in_flight_owner_alive(
    common: &Path,
    root: &Path,
    records: &[Record],
    run: &str,
    sha: &str,
) -> bool {
    if crate::attach::any_running(&in_flight_owners(root, records, sha)) {
        return true;
    }
    !in_flight_for(common, root, records, run, sha, Some(std::process::id())).is_empty()
}

pub(crate) fn all_in_flight(
    common: &Path,
    records: &[Record],
    run: &str,
    sha: &str,
    stacks: &[String],
) -> bool {
    if stacks.is_empty() {
        return false;
    }
    let Some(root) = read_root(Some(common), records, run) else {
        return false;
    };
    let busy = in_flight_for(common, &root, records, run, sha, Some(std::process::id()));
    stacks.iter().all(|id| busy.contains_key(id.as_str()))
}

pub(crate) fn running_note(
    common: Option<&Path>,
    records: &[Record],
    run: &str,
    decision: &af_core::Decision,
    next_command: Option<&str>,
) -> Option<String> {
    running_note_with_wait(common, records, run, decision, next_command, None)
}

pub(crate) fn running_note_with_wait(
    common: Option<&Path>,
    records: &[Record],
    run: &str,
    decision: &af_core::Decision,
    next_command: Option<&str>,
    waited_s: Option<u64>,
) -> Option<String> {
    let af_core::Decision::Verify { sha, stacks } = decision else {
        return None;
    };
    if stacks.is_empty() {
        return None;
    }
    let root = read_root(common, records, run)?;
    let busy = match common {
        Some(c) => in_flight_for(c, &root, records, run, sha, Some(std::process::id())),
        None => in_flight(&root, records, sha, Some(std::process::id())),
    };
    let mut oldest: Option<i64> = None;
    for id in stacks {
        let at = crate::project::epoch_seconds(busy.get(id.as_str())?)?;
        oldest = Some(oldest.map_or(at, |o| o.min(at)));
    }
    let now = crate::project::epoch_seconds(&crate::seams::clock_now_or_wall())?;
    let elapsed = (now - oldest?).max(0);
    let next = next_command.unwrap_or("af continue");
    Some(match waited_s {
        Some(waited) => format!(
            "verify is running in another process (sha {}, stack {}, started {elapsed}s ago); this call waited \
             {waited}s for it; the run is not stuck — do not end the session; {RUNNING_ADVICE}: `{next}`",
            &sha[..12.min(sha.len())],
            stacks.join(", "),
        ),
        None => format!(
            "verify is running in another process (sha {}, stack {}, started {elapsed}s ago); the run is not \
             stuck — do not end the session; run `{next}` again (wait 30-60 s between calls)",
            &sha[..12.min(sha.len())],
            stacks.join(", "),
        ),
    })
}

static NEXT_OWNER_TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn write_atomic_nofollow(dir: &Path, filename: &str, bytes: &[u8]) -> io::Result<()> {
    use rustix::fs::{AtFlags, Mode, OFlags, fsync, open, openat, renameat, unlinkat};
    use std::io::Write as _;
    use std::sync::atomic::Ordering;

    let dir_fd = open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let (tmp_name, tmp_fd) = {
        let mut attempt = 0u8;
        loop {
            let seq = NEXT_OWNER_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = format!(".{filename}.tmp.{}.{seq}", std::process::id());
            match openat(
                &dir_fd,
                &candidate,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            ) {
                Ok(fd) => break (candidate, fd),
                Err(rustix::io::Errno::EXIST) if attempt < 8 => {
                    attempt += 1;
                }
                Err(errno) => return Err(io::Error::from(errno)),
            }
        }
    };
    let write_res = (|| -> io::Result<()> {
        let mut file = fs::File::from(tmp_fd);
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = unlinkat(&dir_fd, &tmp_name, AtFlags::empty());
        return Err(err);
    }
    if let Err(errno) = renameat(&dir_fd, &tmp_name, &dir_fd, filename) {
        let _ = unlinkat(&dir_fd, &tmp_name, AtFlags::empty());
        return Err(io::Error::from(errno));
    }
    fsync(&dir_fd).map_err(io::Error::from)?;
    Ok(())
}

fn parse_owner_json(text: &str) -> Option<(u32, u64)> {
    let val: Value = serde_json::from_str(text).ok()?;
    if val.get("schema").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    let pid = u32::try_from(val.get("pid").and_then(Value::as_u64)?).ok()?;
    let start = val.get("start_time").and_then(Value::as_u64)?;
    Some((pid, start))
}

pub(crate) fn owner_of(dir: &Path) -> Option<(u32, u64)> {
    let ctl = dir.join("ctl");
    let json_path = ctl.join("owner.json");
    if let Some(text) = crate::scope::read_small_regular_file(&json_path)
        && let Some(parsed) = parse_owner_json(&text)
    {
        return Some(parsed);
    }
    let text = crate::scope::read_small_regular_file(&ctl.join("owner"))?;
    let (pid, start) = text.trim().split_once(':')?;
    Some((pid.parse().ok()?, start.parse().ok()?))
}

pub(crate) fn own(dir: &Path) -> io::Result<()> {
    let me = std::process::id();
    let start = af_sandbox::supervise::start_time_of(me).unwrap_or(0);
    let ctl = dir.join("ctl");
    fs::create_dir_all(&ctl)?;
    let json_body = format!("{{\"schema\":1,\"pid\":{me},\"start_time\":{start}}}\n");
    write_atomic_nofollow(&ctl, "owner.json", json_body.as_bytes())?;
    write_atomic_nofollow(&ctl, "owner", format!("{me}:{start}").as_bytes())
}

/// Directories of processes that are no longer running (or every directory
/// when `all`, as on `abort` once the run has ended). Unscoped legacy helper.
pub(crate) fn sweep(root: &Path, all: bool) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let live =
            owner_of(&path).is_some_and(|(pid, start)| af_sandbox::still_running(pid, start));
        if all || !live {
            let _ = remove_tree(&path);
        }
    }
}

/// Scope-aware sweep (M0.md §4 K4 #3, CONTRACTS.md §6.1): before deleting an
/// abandoned verify/review directory whose owner is dead, kills & empties any associated
/// `verify-*` / `provision-*` / `review-*` leaf under `run.lock` and confirms `populated 0`
/// + `rmdir` first. Leaves the directory intact if leaf cleanup cannot be confirmed.
pub(crate) fn sweep_scoped(
    dir: &RunDir,
    common: &Path,
    run: &str,
    lock: &RunLock,
    root: &Path,
    all: bool,
) -> bool {
    let Ok(entries) = fs::read_dir(root) else {
        return true;
    };
    let mut all_ok = true;
    for entry in entries.flatten() {
        let path = entry.path();
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        if !all && dir_name.starts_with(".tmp-") && temp_dir_pid_alive(&dir_name, &path) {
            continue;
        }
        let live =
            owner_of(&path).is_some_and(|(pid, start)| af_sandbox::still_running(pid, start));
        if all || !live {
            if crate::scope::sweep_abandoned_verify_leaves(dir, common, run, &dir_name, lock) {
                if remove_tree(&path).is_err() {
                    all_ok = false;
                }
            } else {
                all_ok = false;
            }
        }
    }
    all_ok
}

fn state_roots_from_pin(pin: &crate::scope::PinnedStateRoot) -> Vec<PathBuf> {
    // CONTRACTS.md §4.2: when a valid pinned `state_root` exists in `scope.json`, use ONLY
    // that root (NEVER also scan/clean caller env `state_root()`); fail closed on `Invalid`.
    match pin {
        crate::scope::PinnedStateRoot::Pinned(sr) => vec![sr.clone()],
        crate::scope::PinnedStateRoot::Unscoped => state_root().ok().into_iter().collect(),
        crate::scope::PinnedStateRoot::Invalid => Vec::new(),
    }
}

/// `abort`: remove every verify directory of the run using a pre-captured `PinnedStateRoot`
/// (e.g. captured before `abort_replaced` renames the run directory, `#152` M4).
pub fn remove_run_dirs_with_pin(
    pin: &crate::scope::PinnedStateRoot,
    records: &[Record],
    run: &str,
) -> io::Result<()> {
    let repo = repo_id(records);
    let mut repos = vec![repo.clone()];
    if repo != "unknown" {
        repos.push("unknown".to_owned());
    }
    let mut first_err: Option<io::Error> = None;
    for state in state_roots_from_pin(pin) {
        for r in &repos {
            if let Err(e) =
                crate::scope::remove_dir_tree_nofollow(&state, &["verify", r.as_str()], run)
            {
                first_err.get_or_insert(e);
            }
        }
    }
    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// `abort`: remove every verify directory of the run (§14.1 v2.10.13),
/// using `<run_dir>/scope.json`'s pinned `state_root` strictly (CONTRACTS.md §4.2).
#[allow(dead_code)]
pub fn remove_run_dirs(common: &Path, records: &[Record], run: &str) {
    let pin = crate::scope::read_pinned_state_root_strict(common, run);
    let _ = remove_run_dirs_with_pin(&pin, records, run);
}

/// `abort` without a readable ledger (a replaced run path, G44): the run's
/// verify directories under every repository id (run ids are unique).
#[allow(dead_code)]
pub fn remove_run_dirs_by_id_for(common: Option<&Path>, run: &str) {
    remove_by_id_for(common, run, true);
}

#[allow(dead_code)]
pub fn remove_run_dirs_by_id(run: &str) {
    remove_by_id_for(None, run, true);
}

/// `abort` of a run whose ledger path is not a regular file using a pre-captured `PinnedStateRoot`.
pub fn remove_ended_run_dirs_by_id_with_pin(
    pin: &crate::scope::PinnedStateRoot,
    run: &str,
    keep: &[PathBuf],
) {
    remove_ended_in(&run_roots_by_id_with_pin(pin, run), keep);
}

fn remove_ended_in(roots: &[PathBuf], keep: &[PathBuf]) {
    for root in roots.iter().filter(|r| !keep.contains(r)) {
        sweep(root, false);
        let _ = fs::remove_dir(root);
    }
}

pub(crate) fn run_roots_by_id_with_pin(
    pin: &crate::scope::PinnedStateRoot,
    run: &str,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for state in state_roots_from_pin(pin) {
        let Ok(repos) = fs::read_dir(state.join("verify")) else {
            continue;
        };
        for repo in repos.flatten() {
            if !repo.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let root = repo.path().join(run);
            if fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir()) {
                out.push(root);
            }
        }
    }
    out
}

/// `<state>/verify/<repo_id>/<run>/` for every repository id that has one
/// (run ids are unique; a link in its place is not one), using pinned
/// `<run_dir>/scope.json` `state_root` strictly when `common` is provided (§4.2).
pub(crate) fn run_roots_by_id_for(common: Option<&Path>, run: &str) -> Vec<PathBuf> {
    let pin = match common {
        Some(c) => crate::scope::read_pinned_state_root_strict(c, run),
        None => crate::scope::PinnedStateRoot::Unscoped,
    };
    run_roots_by_id_with_pin(&pin, run)
}

fn remove_by_id_for(common: Option<&Path>, run: &str, all: bool) {
    for root in run_roots_by_id_for(common, run) {
        if all {
            if let Some(parent) = root.parent() {
                let _ = crate::scope::remove_dir_tree_nofollow(parent, &[], run);
            }
        } else {
            sweep(&root, false);
            let _ = fs::remove_dir(&root);
        }
    }
}

pub(crate) fn ended(records: &[Record]) -> bool {
    records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunDone(_) | Payload::RunAborted(_)))
}

/// A completed result for `(sha, stack)` after `job` (another call won).
fn superseded(records: &[Record], job: u64, sha: &str, stack: &str) -> bool {
    records.iter().any(|r| {
        r.seq > job
            && matches!(&r.payload, Payload::EvidenceVerify(v)
                if v.sha == sha && v.stack_id.as_deref() == Some(stack)
                    && v.result != VerifyResult::Incomplete)
    })
}

/// `evidence.verify{unavailable, control_unavailable}` for the stacks when
/// the installation or its pinned git is missing (§9 v2.10.13, M2).
pub fn control_unavailable(sha: &str, stacks: &[String]) -> Vec<Map<String, Value>> {
    stacks
        .iter()
        .map(|s| {
            rec(
                "evidence.verify",
                verify_payload(
                    sha,
                    sha,
                    s,
                    "unavailable",
                    Some("control_unavailable"),
                    false,
                    None,
                ),
            )
        })
        .collect()
}

pub fn run(cx: &Context<'_>, sha: &str, stacks: &[String]) -> Result<Ran, Fail> {
    run_as(cx, sha, stacks, false)
}

/// The `test_first` probe's verify of `sha` (proposal
/// `bugfix-evidence-graph.md` §3.2): the same pinned gates, sandbox and
/// provisioning as [`run`], for a sha that is not the verify job's (the
/// task's base, a RED candidate, HEAD). A stack that already holds a
/// non-flaky `green|fail` receipt of `(sha, tree)` is reused, not re-run.
/// No `evidence.spec` or `evidence.integrity` is derived: those belong to
/// the verify node's job.
pub fn probe(cx: &Context<'_>, sha: &str, stacks: &[String]) -> Result<Ran, Fail> {
    run_as(cx, sha, stacks, true)
}

/// Whether `(sha, tree, stack)` holds a reusable probe result.
pub(crate) fn settled(records: &[Record], sha: &str, tree: &str, stack: &str) -> bool {
    records.iter().any(|r| {
        matches!(&r.payload, Payload::EvidenceVerify(v)
            if v.sha == sha && v.tree_hash == tree && v.stack_id.as_deref() == Some(stack)
                && !v.flaky && matches!(v.result, VerifyResult::Green | VerifyResult::Fail))
    })
}

fn run_as(cx: &Context<'_>, sha: &str, stacks: &[String], probe: bool) -> Result<Ran, Fail> {
    let mut appended = Vec::new();
    let mut cleanup_failed = false;
    let tools = Toolchain::of(cx.record);
    let inherited = venv::proxy::inherited(std::env::vars_os());
    let inherited_path = std::env::var("PATH").unwrap_or_default();
    let backend = af_sandbox::probe();
    let view = af_sandbox::system_view();
    let expected_tree = cx
        .ctl
        .observe(
            cx.leader,
            &["rev-parse", "--verify", &format!("{sha}^{{tree}}")],
        )
        .map(|o| String::from_utf8_lossy(&o).trim().to_owned())
        .map_err(|e| (format!("cannot read the tree of {sha}: {e}"), 1))?;
    let state = match crate::scope::read_pinned_state_root_strict(cx.common, cx.run) {
        crate::scope::PinnedStateRoot::Pinned(pinned) => pinned,
        crate::scope::PinnedStateRoot::Unscoped => state_root()?,
        crate::scope::PinnedStateRoot::Invalid => {
            return Err((
                format!("pinned scope.json for run {} is invalid or unsafe", cx.run),
                1,
            ));
        }
    };
    let mut excluded = Excluded {
        roots: af_install::toolchain::registered_worktrees(cx.common),
    };
    excluded.roots.extend([
        cx.leader.to_path_buf(),
        cx.common.to_path_buf(),
        state.clone(),
    ]);
    excluded.roots.extend(cx.protect.iter().cloned());
    let canonical = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute());
    let mut ro_refuse = RoRefuse {
        inside: af_install::toolchain::registered_worktrees(cx.common),
        above: Vec::new(),
        home: home.clone(),
    };
    let mut managed = vec![
        canonical(cx.leader),
        canonical(cx.common),
        canonical(&state),
    ];
    managed.extend(
        cx.protect
            .iter()
            .filter(|p| Some(*p) != home.as_ref())
            .map(|p| canonical(p)),
    );
    ro_refuse.inside.extend(managed.iter().cloned());
    ro_refuse.above.extend(managed);
    ro_refuse.above.extend(home.as_deref().map(canonical));
    let job_cx = Job {
        ctl: cx.ctl,
        common: cx.common,
        sha,
        expected_tree: expected_tree.clone(),
        tools: &tools,
        excluded: &excluded,
        inherited: &inherited,
        inherited_path: &inherited_path,
        ro_refuse,
        enforced: none_enforced(&read_locked(cx.dir, cx.run)?),
        base: base_oid(&read_locked(cx.dir, cx.run)?),
    };
    // Provisioning groups (§32.x feat/1b-stack-verify): the stacks of one
    // `provision_root`, in the order of their first member.
    let pins_now = pinned_stacks(&read_locked(cx.dir, cx.run)?);
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for id in stacks {
        let key = pins_now
            .iter()
            .find(|p| &p.id == id)
            .map_or_else(|| format!("\0{id}"), |p| rel_of(&p.provision_root));
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, ids)) => ids.push(id.clone()),
            None => groups.push((key, vec![id.clone()])),
        }
    }
    struct InterruptGuard;
    impl Drop for InterruptGuard {
        fn drop(&mut self) {
            af_sandbox::interrupt_handlers(false);
        }
    }
    af_sandbox::interrupt_handlers(true);
    let _interrupt_guard = InterruptGuard;

    let mut scope_ctx: Option<crate::scope::WorkScopeContext> = None;
    let mut used: Vec<&'static str> = Vec::new();
    let mut pre_lock_barrier_done = false;
    let mut pre_integrity_barrier_done = false;
    let spawned = std::cell::Cell::new(false);
    let mut saw_busy = false;
    for (_, group) in &groups {
        if !probe && !pre_lock_barrier_done {
            pre_lock_barrier_done = true;
            crate::seams::verify_barrier(crate::seams::VerifyBarrier::PreLock)?;
        }
        let lock_res = match cx
            .wait_budget
            .and_then(|b| b.borrow_mut().next_lock_deadline())
        {
            Some(dl) => cx.dir.try_lock_until(dl),
            None => cx.dir.lock_timeout(crate::scope::GATE_LOCK_TIMEOUT),
        };
        let lock = match lock_res {
            Ok(lock) => lock,
            Err(e) if e.kind() == io::ErrorKind::Interrupted || af_sandbox::interrupted() => {
                return Err((
                    "interrupted; verify stopped and nothing was recorded".into(),
                    130,
                ));
            }
            Err(e)
                if e.kind() == io::ErrorKind::TimedOut
                    && cx.wait_budget.is_some_and(|b| b.borrow().bounded()) =>
            {
                return Ok(Ran {
                    appended,
                    bundle_ok: true,
                    cleanup_failed,
                    busy: false,
                    timed_out: true,
                });
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                return Err((
                    format!("busy: timed out waiting for run {} lock", cx.run),
                    3,
                ));
            }
            Err(e) => return Err((format!("run lock: {e}"), 1)),
        };
        let (records, tail_hash) = read_locked_tail(cx.dir, cx.run)?;
        if ended(&records) {
            return Ok(Ran {
                appended,
                bundle_ok: true,
                cleanup_failed,
                busy: false,
                timed_out: false,
            });
        }
        let unsettled = if probe {
            stacks
                .iter()
                .filter(|id| !settled(&records, sha, &expected_tree, id))
                .cloned()
                .collect()
        } else {
            af_core::next::verify_job(&records)
                .filter(|(now, _)| now == sha)
                .map(|(_, u)| u)
                .unwrap_or_default()
        };
        let pins = pinned_stacks(&records);
        let root = run_root_path(cx.common, &records, cx.run)?;
        let busy = in_flight_for(cx.common, &root, &records, cx.run, sha, None);
        if group
            .iter()
            .any(|id| unsettled.contains(id) && busy.contains_key(id.as_str()))
        {
            saw_busy = true;
        }
        if probe
            && matches!(
                af_core::next::fold(&records).decide(),
                af_core::Decision::Blocked(af_core::Blocked::BundleInvalid | af_core::Blocked::Io)
            )
        {
            return Ok(Ran {
                appended,
                bundle_ok: false,
                cleanup_failed,
                busy: false,
                timed_out: false,
            });
        }
        let mut members: Vec<StackProfile> = Vec::new();
        for id in group {
            let needs_run = unsettled.contains(id) && !busy.contains_key(id.as_str());
            if !probe && !needs_run {
                continue;
            }
            let Some(stack) = pins
                .iter()
                .find(|p| &p.id == id)
                .and_then(|p| stack_profile(cx.dir, p))
            else {
                return Ok(Ran {
                    appended,
                    bundle_ok: false,
                    cleanup_failed,
                    busy: false,
                    timed_out: false,
                });
            };
            if needs_run {
                members.push(stack);
            }
        }
        let need_integrity = !probe
            && !records.iter().any(|r| {
                matches!(&r.payload, Payload::EvidenceIntegrity(i)
                    if i.sha == sha && i.tree_hash.as_deref() == Some(expected_tree.as_str()))
            });
        let mut pending_integrity = if need_integrity {
            if !pre_integrity_barrier_done {
                pre_integrity_barrier_done = true;
                crate::seams::verify_barrier(crate::seams::VerifyBarrier::PreIntegrity)?;
            }
            match integrity_fact(cx, &records, sha, &expected_tree) {
                Ok(fact) => Some(fact),
                Err(IntegrityErr::BundleInvalid) => {
                    return Ok(Ran {
                        appended,
                        bundle_ok: false,
                        cleanup_failed,
                        busy: false,
                        timed_out: false,
                    });
                }
                Err(IntegrityErr::Unavailable) => None,
            }
        } else {
            None
        };
        if members.is_empty() {
            if let Some(mut fact) = pending_integrity.take() {
                if af_sandbox::interrupted() {
                    return Err((
                        "interrupted; verify stopped and nothing was recorded".into(),
                        130,
                    ));
                }
                crate::scope::check_intent_under_lock(cx.dir, cx.common, cx.run, &lock)?;
                crate::scope::check_not_held(cx.common, cx.run)?;
                if crate::scope::is_run_paused(&records) {
                    return Err((format!("run_not_live: run {} is paused", cx.run), 2));
                }
                fact.insert("run".into(), json!(cx.run));
                let seqs = cx
                    .dir
                    .append_verify_reservation_locked(&lock, vec![fact], &tail_hash, pins.len())
                    .map_err(|e| map_append_err(cx.dir, &lock, cx.run, e))?;
                appended.extend(seqs);
            }
            drop(lock);
            continue;
        }
        if members.iter().any(|m| m.uses_mode) {
            crate::decl::require_afdesk4_for_record(cx.record)?;
        }
        if af_sandbox::interrupted() {
            return Err((
                "interrupted; verify stopped and nothing was recorded".into(),
                130,
            ));
        }
        // Sweep abandoned leaves/dirs BEFORE joining `control-<pid>` while still `Outside` (#165 M4).
        if scope_ctx.is_none() && root.is_dir() {
            cleanup_failed |= !sweep_scoped(cx.dir, cx.common, cx.run, &lock, &root, false);
        }
        let lock = if scope_ctx.is_none() {
            let (context, lock) = crate::scope::enter_control_scope_locked(
                cx.dir,
                cx.leader,
                cx.common,
                cx.run,
                lock,
                true,
                Some(cx.delegate),
            )?;
            scope_ctx = Some(context);
            lock
        } else {
            crate::scope::check_intent_under_lock(cx.dir, cx.common, cx.run, &lock)?;
            crate::scope::check_not_held(cx.common, cx.run)?;
            if crate::scope::is_run_paused(&records) {
                return Err((format!("run_not_live: run {} is paused", cx.run), 2));
            }
            lock
        };
        let n = members.len();
        let is_unscoped = matches!(
            scope_ctx.as_ref(),
            Some(crate::scope::WorkScopeContext::Unscoped)
        );
        let is_outside_scoped = matches!(
            scope_ctx.as_ref(),
            Some(crate::scope::WorkScopeContext::PerInvocation {
                in_worker_leaf: false,
                ..
            })
        );
        let stack_ids: Vec<String> = members.iter().map(|m| m.pin.id.clone()).collect();
        let job_ts = crate::now_rfc3339();
        let (jobs, job_seq) = if is_unscoped {
            let has_integrity = pending_integrity.is_some();
            let expected_len = usize::from(has_integrity) + n;
            let mut batch = Vec::with_capacity(expected_len);
            if let Some(mut fact) = pending_integrity.take() {
                fact.insert("run".into(), json!(cx.run));
                batch.push(fact);
            }
            for m in &members {
                let mut r = rec(
                    "evidence.verify",
                    verify_payload(sha, sha, &m.pin.id, "incomplete", None, false, None),
                );
                r.insert("run".into(), json!(cx.run));
                batch.push(r);
            }
            if batch.len() != expected_len {
                return Err((
                    "internal error: verify reservation batch mismatch".into(),
                    1,
                ));
            }
            let seqs = cx
                .dir
                .append_verify_reservation_locked(&lock, batch, &tail_hash, pins.len())
                .map_err(|e| map_append_err(cx.dir, &lock, cx.run, e))?;
            appended.extend(&seqs);
            let jobs = if has_integrity {
                seqs[1..].to_vec()
            } else {
                seqs
            };
            let seq = jobs[0];
            (jobs, seq)
        } else {
            // Scoped verify skips pre-gate `evidence.verify/incomplete` ledger writes AND
            // allocates a strictly collision-free `job_seq` above ledger, existing verify/`.tmp-*`
            // dirs, and live `control-*` Stage-3b reservations (#163 B1, #165 B1).
            let mut last_seq = records.last().map_or(0, |r| r.seq);
            if let Some(mut fact) = pending_integrity.take() {
                fact.insert("run".into(), json!(cx.run));
                let seqs = cx
                    .dir
                    .append_verify_reservation_locked(&lock, vec![fact], &tail_hash, pins.len())
                    .map_err(|e| map_append_err(cx.dir, &lock, cx.run, e))?;
                appended.extend(&seqs);
                if let Some(&seq) = seqs.last() {
                    last_seq = seq;
                }
            }
            let (ctrl_max_seq, _) =
                crate::scope::live_control_verify_reservations(cx.common, cx.run, None);
            let seq = next_scoped_job_seq(&root, last_seq.max(ctrl_max_seq));
            if is_outside_scoped {
                crate::scope::record_control_verify_reservation(
                    cx.common, cx.run, &lock, seq, sha, &stack_ids,
                )
                .map_err(|e| (format!("control verify reservation: {e}"), 1))?;
            }
            (vec![last_seq; n], seq)
        };
        if let Some(budget) = cx.wait_budget {
            budget.borrow_mut().mark_launched();
        }
        let base = root.join(job_seq.to_string());
        if !is_outside_scoped {
            // Unscoped & InWorkerLeaf create `base` under lock; scoped never deletes an existing dir (#163 B1).
            ensure_run_root(&root)?;
            if is_unscoped {
                let _ = remove_tree(&base);
                fs::create_dir_all(&base).map_err(|e| (format!("verify directory: {e}"), 1))?;
            } else {
                fs::create_dir(&base).map_err(|e| (format!("verify directory: {e}"), 1))?;
            }
            own(&base).map_err(|e| (format!("verify directory: {e}"), 1))?;
            if !is_unscoped {
                write_job_meta(&base, sha, &stack_ids, &job_ts)
                    .map_err(|e| (format!("verify directory: {e}"), 1))?;
            }
        }
        drop(lock);

        // CONTRACTS.md §13: right after releasing `run.lock`, BEFORE creating verify/cache dirs!
        crate::seams::fault("verify.unlocked")?;

        if is_outside_scoped {
            // Outside scoped: publish `base` atomically via `.tmp-<seq>-<pid>` + rename WITHOUT
            // deleting any existing `base` (unique `job_seq` prevents collision; preserved dirs stay intact!).
            ensure_run_root(&root)?;
            let base_tmp = root.join(format!(".tmp-{job_seq}-{}", std::process::id()));
            fs::create_dir(&base_tmp).map_err(|e| (format!("verify directory: {e}"), 1))?;
            own(&base_tmp).map_err(|e| (format!("verify directory: {e}"), 1))?;
            write_job_meta(&base_tmp, sha, &stack_ids, &job_ts)
                .map_err(|e| (format!("verify directory: {e}"), 1))?;
            if let Err(e) = fs::rename(&base_tmp, &base) {
                let _ = remove_tree(&base_tmp);
                return Err((format!("verify directory: {e}"), 1));
            }
        }
        let cache = cx.common.join("agent-flow").join("cache").join(cx.run);
        if members.iter().any(uses_enforce_setup) {
            fs::create_dir_all(&cache).map_err(|e| (format!("verify cache: {e}"), 1))?;
        }
        let rerun_on_fail = records
            .iter()
            .find_map(|r| match &r.payload {
                Payload::PolicyPinned(l) => Some(l.verify.rerun_on_fail),
                _ => None,
            })
            .unwrap_or(0);
        let active_scope = scope_ctx
            .as_ref()
            .expect("scope_ctx entered before verify pass");
        let leaf_seq = std::cell::Cell::new(0usize);
        let leaf_cleanup_failed = std::cell::Cell::new(false);
        let mut pass_no = 0usize;
        let mut pass = |only: &[&StackProfile],
                        allow_observe: bool|
         -> Result<(Vec<StackRun>, Vec<usize>), Fail> {
            let layout = Layout::new(base.join(format!("r{pass_no}")), cache.clone());
            let tag = pass_no.to_string();
            pass_no += 1;
            let refused = std::cell::RefCell::new(None);
            let sb = Sandbox {
                backend,
                view: view.clone(),
                layout: &layout,
                job_dir: &base,
                protect: cx.protect.clone(),
                dir: cx.dir,
                leader: cx.leader,
                common: cx.common,
                run: cx.run,
                scope_ctx: active_scope,
                job_seq,
                leaf_seq: &leaf_seq,
                leaf_cleanup_failed: &leaf_cleanup_failed,
                refused: &refused,
                spawned: &spawned,
                wait_budget: cx.wait_budget,
            };
            let out = verify_pass(&job_cx, &sb, only, &tag, allow_observe);
            if !leaf_cleanup_failed.get() {
                let _ = remove_tree(&layout.base);
            }
            out
        };
        // The first runs: one checkout and one provisioning for the group; a
        // stack that changed the checkout hands the rest a fresh one.
        let mut series: Vec<Vec<StackRun>> = (0..n).map(|_| Vec::new()).collect();
        let mut pending: Vec<usize> = (0..n).collect();
        while !pending.is_empty() {
            let only: Vec<&StackProfile> = pending.iter().map(|i| &members[*i]).collect();
            let (runs, rest) = match pass(&only, true) {
                Ok(pair) => pair,
                Err(err) => {
                    if !leaf_cleanup_failed.get() {
                        let _ = remove_tree(&base);
                    }
                    return Err(err);
                }
            };
            let ran = runs.len();
            for (k, run) in runs.into_iter().enumerate() {
                series[pending[k]].push(run);
            }
            pending = rest.iter().map(|k| pending[*k]).collect();
            if ran == 0 {
                break;
            }
        }
        // Re-run while a stack's result stays `fail`, up to `rerun_on_fail`
        // times, alone on a fresh checkout; a green or an environmental
        // outcome ends its series.
        for (i, runs) in series.iter_mut().enumerate() {
            while runs.last().is_some_and(|r| r.result == "fail")
                && runs.len() <= rerun_on_fail as usize
            {
                let (mut again, _) = match pass(&[&members[i]], false) {
                    Ok(pair) => pair,
                    Err(err) => {
                        if !leaf_cleanup_failed.get() {
                            let _ = remove_tree(&base);
                        }
                        return Err(err);
                    }
                };
                runs.push(again.remove(0));
            }
        }
        if leaf_cleanup_failed.get() {
            cleanup_failed = true;
        } else {
            cleanup_failed |= remove_tree(&base).is_err();
        }
        if af_sandbox::interrupted() {
            return Err((
                "interrupted; verify stopped and nothing was recorded".into(),
                130,
            ));
        }

        // Under the lock again (CONTRACTS.md §12: 60s non-gate run lock): append each
        // stack's result only if not interrupted and its job still stands (#152 M9).
        let lock = if !spawned.get()
            && let Some(dl) = cx.wait_budget.and_then(|b| b.borrow().strict_deadline())
        {
            match cx.dir.try_lock_until(dl) {
                Ok(lock) => lock,
                Err(e) if e.kind() == io::ErrorKind::Interrupted || af_sandbox::interrupted() => {
                    return Err((
                        "interrupted; verify stopped and nothing was recorded".into(),
                        130,
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                    return Ok(Ran {
                        appended,
                        bundle_ok: true,
                        cleanup_failed,
                        busy: false,
                        timed_out: true,
                    });
                }
                Err(e) => return Err((format!("run lock: {e}"), 1)),
            }
        } else {
            crate::scope::acquire_run_lock(cx.dir, cx.run)?
        };
        if af_sandbox::interrupted() {
            return Err((
                "interrupted; verify stopped and nothing was recorded".into(),
                130,
            ));
        }
        crate::scope::check_intent_under_lock(cx.dir, cx.common, cx.run, &lock)?;
        crate::scope::check_not_held(cx.common, cx.run)?;
        let records = read_locked(cx.dir, cx.run)?;
        if crate::scope::is_run_paused(&records) {
            return Err((format!("run_not_live: run {} is paused", cx.run), 2));
        }
        if ended(&records) {
            continue;
        }
        for (i, runs) in series.iter().enumerate() {
            let id = &members[i].pin.id;
            if runs.is_empty() || superseded(&records, jobs[i], sha, id) {
                continue;
            }
            used.extend(runs.iter().flat_map(|r| r.tools_used.clone()));
            appended.extend(append_series(cx, &lock, sha, id, runs)?);
        }
        let records = read_locked(cx.dir, cx.run)?;
        let mut facts = toolchain_facts(&records, &tools, &used);
        if !probe {
            facts.extend(spec_facts_when_settled(cx, &records, sha, &expected_tree));
        }
        if !facts.is_empty() {
            let n = facts.len();
            appended.extend(append_held(cx.dir, &lock, cx.run, facts, &vec![None; n])?);
        }
        drop(lock);
    }
    Ok(Ran {
        appended,
        bundle_ok: true,
        cleanup_failed,
        busy: saw_busy && !spawned.get(),
        timed_out: false,
    })
}

/// `test_closure = test_paths[] ∪ test_config_paths[]` of the pinned
/// profiles (§9 `evidence.test_first`), each part falling back to the kit
/// defaults when no pinned profile declares it.
pub(crate) fn test_closure(dir: &RunDir, records: &[Record]) -> Option<Vec<String>> {
    let pins = pinned_stacks(records);
    let mut profiles = Vec::with_capacity(pins.len());
    for pin in &pins {
        profiles.push(stack_profile(dir, pin)?);
    }
    let mut tests: Vec<String> = profiles.iter().flat_map(|s| s.test_paths.clone()).collect();
    if tests.is_empty() {
        tests = DEFAULT_TEST_PATHS.iter().map(|s| (*s).to_owned()).collect();
    }
    let mut config: Vec<String> = profiles
        .iter()
        .flat_map(|s| s.test_config_paths.clone())
        .collect();
    if config.is_empty() {
        config = af_evidence::test_first::DEFAULT_CONFIG_PATHS
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
    }
    tests.extend(config);
    af_core::sort::ord(&mut tests);
    tests.dedup();
    Some(tests)
}

/// The kit's default test paths when no pinned profile declares
/// `test_paths[]` (§32.14).
pub(crate) const DEFAULT_TEST_PATHS: [&str; 5] = [
    "tests/**",
    "test/**",
    "**/test_*.py",
    "**/*_test.py",
    "**/conftest.py",
];

/// The markers that skip or expect-fail a test (§9 integrity `skip_added`).
const SKIP_MARKERS: [&str; 6] = [
    "pytest.mark.skip",
    "pytest.mark.xfail",
    "unittest.skip",
    "pytest.skip(",
    "pytest.xfail(",
    "@skip",
];

struct RawDiff {
    entry: af_evidence::judge::DiffEntry,
    raw_path: Vec<u8>,
    base_oid: Option<String>,
    head_oid: Option<String>,
}

fn parse_oid(raw: &str) -> Option<String> {
    if raw.chars().all(|c| c == '0') {
        None
    } else {
        Some(raw.to_owned())
    }
}

fn parse_raw_diff_z(raw: &[u8]) -> Option<Vec<RawDiff>> {
    let fields: Vec<&[u8]> = raw.split(|b| *b == 0).filter(|f| !f.is_empty()).collect();
    if !fields.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(fields.len() / 2);
    for pair in fields.chunks_exact(2) {
        let meta = std::str::from_utf8(pair[0]).ok()?.strip_prefix(':')?;
        let mut cols = meta.split_ascii_whitespace();
        let src_mode_str = cols.next()?;
        let dst_mode_str = cols.next()?;
        let src_oid = cols.next()?;
        let dst_oid = cols.next()?;
        let status_str = cols.next()?;
        if cols.next().is_some() {
            return None;
        }
        let status = match status_str.chars().next()? {
            'A' => af_evidence::judge::EntryStatus::Added,
            'M' => af_evidence::judge::EntryStatus::Modified,
            'D' => af_evidence::judge::EntryStatus::Deleted,
            'T' => af_evidence::judge::EntryStatus::TypeChanged,
            _ => return None,
        };
        let base_mode =
            if status == af_evidence::judge::EntryStatus::Added || src_mode_str == "000000" {
                None
            } else {
                Some(af_evidence::judge::parse_git_mode(src_mode_str)?)
            };
        let head_mode =
            if status == af_evidence::judge::EntryStatus::Deleted || dst_mode_str == "000000" {
                None
            } else {
                Some(af_evidence::judge::parse_git_mode(dst_mode_str)?)
            };
        let raw_path = pair[1].to_vec();
        let path = af_core::paths::encode(&raw_path);
        out.push(RawDiff {
            entry: af_evidence::judge::DiffEntry {
                path,
                status,
                base_mode,
                head_mode,
            },
            raw_path,
            base_oid: parse_oid(src_oid),
            head_oid: parse_oid(dst_oid),
        });
    }
    Some(out)
}

fn changed_and_deleted_from_raw(
    entries: &[RawDiff],
    test_patterns: &[String],
) -> (Vec<String>, Vec<String>) {
    let mut raw_changed: Vec<&[u8]> = Vec::new();
    let mut raw_deleted: Vec<&[u8]> = Vec::new();
    for item in entries {
        if item.entry.status == af_evidence::judge::EntryStatus::Deleted
            && af_evidence::glob::any(test_patterns, &item.entry.path)
        {
            raw_deleted.push(&item.raw_path);
        }
        raw_changed.push(&item.raw_path);
    }
    af_core::sort::ord(&mut raw_changed);
    raw_changed.dedup();
    af_core::sort::ord(&mut raw_deleted);
    raw_deleted.dedup();
    (
        raw_changed
            .into_iter()
            .map(af_core::paths::encode)
            .collect(),
        raw_deleted
            .into_iter()
            .map(af_core::paths::encode)
            .collect(),
    )
}

fn parse_test_diff_flags(diff: &[u8], test_patterns: &[String]) -> (Vec<String>, Vec<String>) {
    let mut skips: Vec<String> = Vec::new();
    let mut asserts: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    let (mut file, mut in_hunk) = (String::new(), false);
    for raw_line in diff.split(|b| *b == b'\n') {
        if raw_line.starts_with(b"diff --git ") {
            in_hunk = false;
            file.clear();
            continue;
        }
        if !in_hunk {
            if let Some(path) = raw_line.strip_prefix(b"+++ b/") {
                file = af_core::paths::encode(path);
            } else if raw_line.starts_with(b"@@") {
                in_hunk = true;
            }
            continue;
        }
        let line = String::from_utf8_lossy(raw_line);
        if line.starts_with("@@")
            || file.is_empty()
            || !af_evidence::glob::any(test_patterns, &file)
        {
            continue;
        }
        if let Some(added) = line.strip_prefix('+') {
            if SKIP_MARKERS.iter().any(|m| added.contains(m)) && !skips.contains(&file) {
                skips.push(file.clone());
            }
            if added.contains("assert") {
                *asserts.entry(file.clone()).or_insert(0) += 1;
            }
        } else if let Some(removed) = line.strip_prefix('-')
            && removed.contains("assert")
        {
            *asserts.entry(file.clone()).or_insert(0) -= 1;
        }
    }
    let weakened: Vec<String> = asserts
        .into_iter()
        .filter(|(_, n)| *n < 0)
        .map(|(f, _)| f)
        .collect();
    (skips, weakened)
}

/// `evidence.integrity` for `sha` (§9 integrity, v2.10.14): the diff
/// `base_oid..sha` with fixed options — deleted test paths, skip/xfail
/// markers added in test paths, assert lines lost in test paths, changed
/// composition or team pin files, paths outside the plan's write_scope.
enum IntegrityErr {
    BundleInvalid,
    Unavailable,
}

fn integrity_fact(
    cx: &Context<'_>,
    records: &[Record],
    sha: &str,
    tree_hash: &str,
) -> Result<Map<String, Value>, IntegrityErr> {
    let base = base_oid(records).ok_or(IntegrityErr::Unavailable)?;
    let pins = pinned_stacks(records);
    let rule_inputs =
        crate::judge_rules::from_run_bundle(cx.dir, &pins).ok_or(IntegrityErr::BundleInvalid)?;
    let composed = crate::judge_rules::compose(&rule_inputs);
    let stack_rules: Vec<af_evidence::judge::JudgeRules> =
        composed.into_iter().map(|(_, r)| r).collect();
    let mut tests: Vec<String> = rule_inputs
        .iter()
        .flat_map(|s| s.test_paths.clone())
        .collect();
    if tests.is_empty() {
        tests = DEFAULT_TEST_PATHS.iter().map(|s| (*s).to_owned()).collect();
    }
    let raw = cx
        .ctl
        .observe(
            cx.leader,
            &[
                "diff",
                "--raw",
                "--full-index",
                "-z",
                "--no-renames",
                "--no-ext-diff",
                "--ignore-submodules=none",
                &base,
                sha,
            ],
        )
        .map_err(|_| IntegrityErr::Unavailable)?;
    let raw_entries = parse_raw_diff_z(&raw).ok_or(IntegrityErr::Unavailable)?;
    let (changed, deleted) = changed_and_deleted_from_raw(&raw_entries, &tests);
    let head_tree = crate::judge_rules::read_tree(cx.ctl, cx.leader, sha)
        .map_err(|_| IntegrityErr::Unavailable)?;
    let head_links = crate::judge_rules::head_links(&head_tree);
    let link_roots: Vec<&str> = pins
        .iter()
        .flat_map(|p| [p.root.as_str(), p.provision_root.as_str()])
        .collect();
    struct BlobPair {
        base: Option<Vec<u8>>,
        head: Option<Vec<u8>>,
    }
    let blobs: Vec<BlobPair> = raw_entries
        .iter()
        .map(|raw_entry| {
            let folded = af_evidence::judge::casefold(&raw_entry.entry.path);
            let needs_blobs = raw_entry.entry.status == af_evidence::judge::EntryStatus::Modified
                && raw_entry.entry.base_mode == raw_entry.entry.head_mode
                && !raw_entry
                    .entry
                    .base_mode
                    .is_some_and(af_evidence::judge::is_link)
                && stack_rules.iter().any(|r| {
                    r.keys
                        .iter()
                        .any(|kr| af_evidence::glob::matches(&kr.file, &folded))
                });
            if !needs_blobs {
                return BlobPair {
                    base: None,
                    head: None,
                };
            }
            let base = raw_entry
                .base_oid
                .as_deref()
                .and_then(|oid| cx.ctl.observe(cx.leader, &["cat-file", "blob", oid]).ok());
            let head = raw_entry
                .head_oid
                .as_deref()
                .and_then(|oid| cx.ctl.observe(cx.leader, &["cat-file", "blob", oid]).ok());
            BlobPair { base, head }
        })
        .collect();
    let diff_items: Vec<af_evidence::judge::DiffItem<'_>> = raw_entries
        .iter()
        .zip(&blobs)
        .map(|(r, pair)| (&r.entry, pair.base.as_deref(), pair.head.as_deref()))
        .collect();
    let tampered =
        af_evidence::judge::runner_tampered(&diff_items, &head_links, &stack_rules, &link_roots);
    let diff = cx
        .ctl
        .observe(
            cx.leader,
            &[
                "diff",
                "-U0",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--ignore-submodules=none",
                &base,
                sha,
            ],
        )
        .map_err(|_| IntegrityErr::Unavailable)?;
    let (skips, weakened) = parse_test_diff_flags(&diff, &tests);
    let compositions: Vec<String> = changed
        .iter()
        .filter(|p| {
            af_evidence::glob::matches(".agent-flow/compositions/**", p)
                || af_evidence::glob::matches(".agent-flow/node-types/**", p)
        })
        .cloned()
        .collect();
    // §9 `team_pin_changed` (R12 §16 + R14): the team pin file, a tracked
    // `skills.local.yaml` (a path in the commit diff is tracked by
    // definition), the project skill directory and every attached skill the
    // run read from the repository (#84).
    let attached: Vec<String> = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::BundlePinned(b) => Some(
                b.skills
                    .values()
                    .filter(|s| !s.attached_to.is_empty())
                    .filter(|s| {
                        matches!(
                            s.source.get("kind").and_then(Value::as_str),
                            Some("local" | "project")
                        )
                    })
                    .filter_map(|s| s.source.get("path").and_then(Value::as_str))
                    .map(|p| p.trim_end_matches('/').to_owned())
                    .filter(|p| !p.is_empty() && !p.starts_with('/'))
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default();
    let team: Vec<String> = changed
        .iter()
        .filter(|p| {
            p.as_str() == ".agent-flow/team.yaml"
                || p.as_str() == crate::skill_apply::LOCAL
                || p.starts_with(&format!("{}/", crate::skillset::PROJECT_DIR))
                || attached
                    .iter()
                    .any(|dir| p.as_str() == dir || p.starts_with(&format!("{dir}/")))
        })
        .cloned()
        .collect();
    let scope: Vec<String> = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::PlanValidated(p) => Some(p.rev),
            _ => None,
        })
        .and_then(|rev| {
            cx.dir
                .read_in("plan", &format!("{rev}.json"))
                .ok()
                .flatten()
        })
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .map(|plan| {
            plan["tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|t| t["write_scope"].as_array().cloned().unwrap_or_default())
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let outside = if scope.is_empty() {
        Vec::new()
    } else {
        af_evidence::write_scope::violations(&changed, &scope)
    };
    let target = af_evidence::judge::target_changed(&changed);
    let mut flags = Map::new();
    for (name, paths) in [
        ("test_deleted", deleted),
        ("skip_added", skips),
        ("assert_weakened", weakened),
        ("composition_changed", compositions),
        ("team_pin_changed", team),
        ("write_scope_violation", outside),
        ("verification_target_changed", target),
        ("runner_tampered", tampered),
    ] {
        if !paths.is_empty() {
            flags.insert(name.to_owned(), json!({"paths": paths}));
        }
    }
    Ok(rec(
        "evidence.integrity",
        json!({"sha": sha, "tree_hash": tree_hash, "ok": flags.is_empty(), "flags": flags}),
    ))
}

fn toolchain_facts(
    records: &[Record],
    tools: &Toolchain,
    used: &[&'static str],
) -> Vec<Map<String, Value>> {
    let mut out = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for name in used {
        if seen.contains(name) {
            continue;
        }
        seen.push(name);
        let (path, digest) = if let Some(pin) = tools.dir(name) {
            // A directory pin: java's digest is its `bin/java`, others none.
            let digest = if *name == "java" {
                fs::read(pin.path.join("bin").join("java"))
                    .map_or_else(|_| String::new(), |b| sha256_hex(&b))
            } else {
                String::new()
            };
            (path_str(&pin.path), digest)
        } else if let Some(path) = tools.get(name) {
            let digest = fs::read(path).map_or_else(|_| String::new(), |b| sha256_hex(&b));
            (path_str(path), digest)
        } else if let (true, Some(npm)) = (*name == "npm", &tools.npm) {
            let digest = fs::read(&npm.cli).map_or_else(|_| String::new(), |b| sha256_hex(&b));
            (path_str(&npm.cli), digest)
        } else {
            continue;
        };
        let same = records.iter().rev().find_map(|r| match &r.payload {
            Payload::ToolchainObserved(t) if t.tool == *name => {
                Some(t.path == path && t.digest == digest)
            }
            _ => None,
        });
        if same != Some(true) {
            out.push(rec(
                "toolchain.observed",
                json!({"tool": name, "path": path, "digest": digest, "version": null}),
            ));
        }
    }
    out
}

/// Append one stack's verify series (lock held): a single result, or the
/// first `fail` and the final record bound to it. A re-run that errs is an
/// environment outcome (`@blocked`), not flakiness; any other differing
/// re-run makes the `fail` flaky (G-P10).
fn append_series(
    cx: &Context<'_>,
    lock: &RunLock,
    sha: &str,
    id: &str,
    runs: &[StackRun],
) -> Result<Vec<u64>, Fail> {
    let first = &runs[0];
    let first_receipt = af_core::ledger::canonical(&first.receipt);
    let mut payload = verify_payload(
        sha,
        &first.tree_hash,
        id,
        first.result,
        first.reason.as_deref(),
        false,
        None,
    );
    if !first.observed.is_empty() {
        payload["observed"] = json!(first.observed);
    }
    if runs.len() == 1 {
        return append_held(
            cx.dir,
            lock,
            cx.run,
            vec![rec("evidence.verify", payload)],
            &[Some(first_receipt)],
        );
    }
    let mut out = Vec::new();
    let firsts = append_held(
        cx.dir,
        lock,
        cx.run,
        vec![rec("evidence.verify", payload)],
        &[Some(first_receipt)],
    )?;
    out.extend(&firsts);
    let reruns = &runs[1..];
    let last = reruns.last().expect("a re-run");
    let (result, reason, flaky) = match reruns
        .iter()
        .find(|r| !matches!(r.result, "fail" | "green"))
    {
        Some(odd) => (odd.result, odd.reason.clone(), false),
        None => (
            "fail",
            first.reason.clone(),
            reruns.iter().any(|r| r.result != "fail"),
        ),
    };
    let mut receipt = last.receipt.clone();
    receipt["result"] = json!(result);
    receipt["flaky"] = json!(flaky);
    receipt["reruns"] = json!(reruns.iter().map(|r| r.result).collect::<Vec<_>>());
    let payload = verify_payload(
        sha,
        &last.tree_hash,
        id,
        result,
        reason.as_deref(),
        flaky,
        Some(firsts[0]),
    );
    out.extend(append_held(
        cx.dir,
        lock,
        cx.run,
        vec![rec("evidence.verify", payload)],
        &[Some(af_core::ledger::canonical(&receipt))],
    )?);
    Ok(out)
}

/// The JUnit cases of the required gates that ran, from a kept receipt.
pub(crate) fn receipt_cases(dir: &RunDir, seq: u64) -> Vec<junit::Case> {
    let Some(receipt) = dir
        .read_in("verify", &format!("{seq}.json"))
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        return Vec::new();
    };
    let outcome = |name: &str| match name {
        "passed" => Some(junit::CaseOutcome::Passed),
        "failed" => Some(junit::CaseOutcome::Failed),
        "error" => Some(junit::CaseOutcome::Error),
        "skipped" => Some(junit::CaseOutcome::Skipped),
        _ => None,
    };
    receipt["gates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| {
            g["mode"].as_str() != Some("observe")
                && g["required"].as_bool() == Some(true)
                && g["outcome"] != "unavailable"
        })
        .flat_map(|g| g["cases"].as_array().cloned().unwrap_or_default())
        .filter_map(|c| {
            Some(junit::Case {
                name: c["name"].as_str()?.to_owned(),
                classname: c["classname"].as_str()?.to_owned(),
                outcome: outcome(c["outcome"].as_str()?)?,
            })
        })
        .collect()
}

/// The spec facts of `sha` once every affected stack holds a `green|fail`
/// result (§32.x feat/1b-stack-verify): `test` criteria are judged on the
/// union of those stacks' receipts (a flaky series uses its first `fail`).
fn spec_facts_when_settled(
    cx: &Context<'_>,
    records: &[Record],
    sha: &str,
    tree: &str,
) -> Vec<Map<String, Value>> {
    if af_core::next::verify_job(records).is_some() {
        return Vec::new();
    }
    let mut latest: Vec<(String, u64, &af_core::record::EvidenceVerify)> = Vec::new();
    for r in records {
        if let Payload::EvidenceVerify(v) = &r.payload
            && v.sha == sha
            && v.tree_hash == tree
            && v.result != VerifyResult::Incomplete
        {
            let id = v.stack_id.clone().unwrap_or_default();
            latest.retain(|(s, _, _)| *s != id);
            latest.push((id, r.seq, v));
        }
    }
    if latest.is_empty()
        || latest
            .iter()
            .any(|(_, _, v)| !matches!(v.result, VerifyResult::Green | VerifyResult::Fail))
    {
        return Vec::new();
    }
    let mut cases = Vec::new();
    for (_, seq, v) in &latest {
        let from = match (v.flaky, v.rerun_seq) {
            (true, Some(first)) => first,
            _ => *seq,
        };
        cases.extend(receipt_cases(cx.dir, from));
    }
    spec_facts(cx, records, sha, &cases)
}

fn spec_facts(
    cx: &Context<'_>,
    records: &[Record],
    sha: &str,
    cases: &[junit::Case],
) -> Vec<Map<String, Value>> {
    let Some((rev, items)) = spec::latest(records) else {
        return Vec::new();
    };
    let added = base_oid(records)
        .and_then(|base| {
            cx.ctl
                .observe(
                    cx.leader,
                    &[
                        "diff",
                        "-U0",
                        "--no-color",
                        "--no-ext-diff",
                        "--no-textconv",
                        &base,
                        sha,
                    ],
                )
                .ok()
        })
        .map(|d| spec::added_lines(&d))
        .unwrap_or_default();
    spec::judge(&items, cases, &added)
        .into_iter()
        .filter(|(item, _)| {
            !records.iter().any(|r| match &r.payload {
                Payload::EvidenceSpec(e) => {
                    e.spec_id == item.spec_id && e.spec_rev == rev && e.sha == sha
                }
                _ => false,
            })
        })
        .map(|(item, met)| {
            rec(
                "evidence.spec",
                json!({"spec_id": item.spec_id, "spec_rev": rev, "sha": sha,
                       "verifier": item.verifier, "met": met}),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_verify_scopes_recheck_hold_pause_and_corrupt_control_before_each_child() {
        let base =
            std::env::temp_dir().join(format!("af-verify-child-gate-{}", std::process::id()));
        let run = "0192f3a4-5b6c-7000-8000-000000000088";
        let run_dir = base.join("agent-flow/runs").join(run);
        fs::create_dir_all(&run_dir).unwrap();
        let mut genesis = rec(
            "run.created",
            json!({
                "kit_version": crate::VERSION,
                "render_format": "1",
                "pricing_digest": "0".repeat(64),
                "prompt_protocol_digest": "0".repeat(64),
                "providers": [],
                "host_compat": {"host": "claude", "registered": false, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "0".repeat(40),
                "cost": {"coverage": "controller_spawned_only"},
            }),
        );
        genesis.insert("run".into(), json!(run));
        let ledger = af_core::ledger::seal_genesis(run, genesis).unwrap();
        let mut pause = rec("run.paused", json!({"cause": "user"}));
        pause.insert("run".into(), json!(run));
        let paused = [
            ledger.clone(),
            af_core::seal_next(&ledger, run, pause).unwrap(),
        ]
        .concat();
        fs::write(run_dir.join("ledger.jsonl"), &ledger).unwrap();
        let dir = RunDir::open(&base, run).unwrap();
        let layout = Layout::new(base.join("job"), base.join("cache"));
        let ctl_path = crate::control::control_path(&base);
        let ctl_lock = crate::control::TimedLock::acquire(
            &crate::control::control_lock_path(&base),
            "verify-child-test",
            Duration::from_secs(1),
            crate::control::HolderKillPolicy::Never,
        )
        .unwrap();
        crate::control::append_under_lock(
            &base,
            &ctl_lock,
            "hold.set",
            json!({"gen": 1, "mode": "pause", "by": "human"}),
        )
        .unwrap();
        let held = fs::read(&ctl_path).unwrap();
        crate::control::append_under_lock(&base, &ctl_lock, "hold.cleared", json!({"gen": 1}))
            .unwrap();
        let cleared = fs::read(&ctl_path).unwrap();
        drop(ctl_lock);

        for scope_ctx in [
            crate::scope::WorkScopeContext::Unscoped,
            crate::scope::WorkScopeContext::InWorkerLeaf {
                scope_env: Vec::new(),
            },
        ] {
            let sb = Sandbox {
                backend: Backend::Seatbelt,
                view: af_sandbox::system_view(),
                layout: &layout,
                job_dir: &base,
                protect: Vec::new(),
                dir: &dir,
                leader: &base,
                common: &base,
                run,
                scope_ctx: &scope_ctx,
                job_seq: 1,
                leaf_seq: &std::cell::Cell::new(0),
                leaf_cleanup_failed: &std::cell::Cell::new(false),
                refused: &std::cell::RefCell::new(None),
                spawned: &std::cell::Cell::new(false),
                wait_budget: None,
            };
            for (control, records, code, message) in [
                (held.as_slice(), ledger.as_slice(), 2, "on_hold"),
                (cleared.as_slice(), paused.as_slice(), 2, "is paused"),
                (
                    b"{corrupt\n".as_slice(),
                    ledger.as_slice(),
                    1,
                    "control ledger",
                ),
            ] {
                fs::write(&ctl_path, control).unwrap();
                fs::write(run_dir.join("ledger.jsonl"), records).unwrap();
                let argv = [OsString::from("/nonexistent/verify-child")];
                let result = sb.run(&argv, &base, Vec::new(), Vec::new(), 1);
                assert!(
                    matches!(result, Exec::Unavailable(ref reason) if reason == "run_not_live")
                );
                let (msg, rc) = sb.take_refused().unwrap();
                assert_eq!(rc, code, "{msg}");
                assert!(msg.contains(message), "{msg}");
            }
        }

        fs::remove_dir_all(&base).unwrap();
    }

    /// `abort` without a ledger: a run root kept for an unconfirmed reviewer
    /// stays whole (receipt included) while another root's ended jobs go.
    #[test]
    fn a_kept_run_root_is_not_swept_and_the_others_are() {
        let base = std::env::temp_dir().join(format!("af-keep-root-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (kept, swept) = (base.join("kept"), base.join("swept"));
        for root in [&kept, &swept] {
            fs::create_dir_all(root.join("job/ctl")).unwrap();
            fs::write(root.join("job/ctl/owner"), "4194304:1").unwrap();
            fs::write(root.join("job/ctl/reviewer-claude"), "4194304:1").unwrap();
        }
        remove_ended_in(&[kept.clone(), swept.clone()], std::slice::from_ref(&kept));
        assert!(kept.join("job/ctl/reviewer-claude").is_file());
        assert!(!swept.exists());
        let _ = fs::remove_dir_all(&base);
    }

    /// §32.x feat/1b-network-gates: the effective network of a gate.
    #[test]
    fn a_none_gate_of_an_enforced_run_is_isolated_or_does_not_run() {
        let unavailable = Err(gate::NETWORK_UNAVAILABLE);
        // (network_required, enforced, probe) -> network
        let table = [
            (false, true, Some(true), Ok(Network::Isolated)),
            (false, true, Some(false), unavailable),
            (false, true, None, unavailable),
            (false, false, None, Ok(Network::Inherit)),
            (false, false, Some(true), Ok(Network::Inherit)),
            (true, true, Some(true), Ok(Network::Inherit)),
            (true, true, Some(false), Ok(Network::Inherit)),
            (true, false, None, Ok(Network::Inherit)),
        ];
        for (required, enforced, probe, want) in table {
            assert_eq!(
                gate_network(required, enforced, probe),
                want,
                "{required} {enforced} {probe:?}"
            );
        }
    }

    /// §33.14: the status note names jobs of *other* processes — a job the
    /// calling process itself owns counts as in flight for the starter
    /// (`other_than: None`) and not for the note.
    #[test]
    fn in_flight_can_leave_out_the_callers_own_job() {
        let me = std::process::id();
        let root = std::env::temp_dir().join(format!("af-in-flight-{me}"));
        let _ = fs::remove_dir_all(&root);
        own(&root.join("7")).expect("owner file");
        let record = Record {
            seq: 7,
            ts: "2026-11-14T00:00:00Z".to_owned(),
            kind: "evidence.verify".to_owned(),
            task: None,
            attempt: None,
            actor: serde_json::from_value(json!({"kind": "controller"})).expect("actor"),
            payload: Payload::EvidenceVerify(af_core::record::EvidenceVerify {
                sha: "a".repeat(40),
                tree_hash: "b".repeat(40),
                result: VerifyResult::Incomplete,
                reason: None,
                stack_id: None,
                flaky: false,
                rerun_seq: None,
                receipt: None,
                observed: Vec::new(),
            }),
            hash: String::new(),
        };
        let sha = "a".repeat(40);
        let records = [record];
        let starter = in_flight(&root, &records, &sha, None);
        let other = in_flight(&root, &records, &sha, Some(me));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(starter.keys().collect::<Vec<_>>(), ["default"]);
        assert!(other.is_empty(), "{other:?}");
    }

    /// Two live jobs of one stack: the note says how long the verify has
    /// run, so the earliest `incomplete` `ts` counts, not the one a
    /// directory listing meets first (§33.14).
    #[test]
    fn in_flight_keeps_the_earliest_ts_of_a_stack_whatever_the_listing_order() {
        let me = std::process::id();
        let root = std::env::temp_dir().join(format!("af-in-flight-ts-{me}"));
        let _ = fs::remove_dir_all(&root);
        let sha = "a".repeat(40);
        let record = |seq: u64, result: VerifyResult, ts: &str| Record {
            seq,
            ts: ts.to_owned(),
            kind: "evidence.verify".to_owned(),
            task: None,
            attempt: None,
            actor: serde_json::from_value(json!({"kind": "controller"})).expect("actor"),
            payload: Payload::EvidenceVerify(af_core::record::EvidenceVerify {
                sha: sha.clone(),
                tree_hash: "b".repeat(40),
                result,
                reason: None,
                stack_id: None,
                flaky: false,
                rerun_seq: None,
                receipt: None,
                observed: Vec::new(),
            }),
            hash: String::new(),
        };
        // Eight jobs (seq 1, 3, … 15), each ended by a record that is not
        // `incomplete`; the earliest sits at job 6, so the listing order of
        // the directories decides what a first-seen rule would return.
        let mut records = Vec::new();
        for job in 0..8u64 {
            own(&root.join((job * 2 + 1).to_string())).expect("owner file");
            let ts = if job == 5 {
                "2026-11-14T00:00:01Z".to_owned()
            } else {
                format!("2026-11-14T00:01:{:02}Z", 10 + job)
            };
            records.push(record(job * 2 + 1, VerifyResult::Incomplete, &ts));
            records.push(record(job * 2 + 2, VerifyResult::Green, &ts));
        }
        let busy = in_flight(&root, &records, &sha, None);
        let _ = fs::remove_dir_all(&root);
        assert_eq!(
            busy.get("default").map(String::as_str),
            Some("2026-11-14T00:00:01Z")
        );
    }

    #[test]
    fn receipt_cases_ignores_observe_mode_even_when_required_true() {
        let base = std::env::temp_dir().join(format!("af-rcases-obs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let common = base.join(".git");
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        let run = "0192f3a4-5b6c-7000-8000-000000000011";
        let dir = RunDir::create(&common, run).unwrap();
        let lock = dir.lock_timeout(Duration::from_secs(1)).unwrap();
        let receipt = serde_json::to_vec(&json!({
            "gates": [
                {
                    "id": "unit",
                    "mode": "enforce",
                    "required": true,
                    "outcome": "green",
                    "cases": [{"name": "t_enf", "classname": "unit", "outcome": "passed"}],
                },
                {
                    "id": "e2e",
                    "mode": "observe",
                    "required": true,
                    "outcome": "green",
                    "cases": [{"name": "t_obs", "classname": "e2e", "outcome": "passed"}],
                }
            ]
        }))
        .unwrap();
        dir.write_in(&lock, "verify", "4.json", &receipt).unwrap();
        drop(lock);

        let cases = receipt_cases(&dir, 4);
        let _ = fs::remove_dir_all(&base);
        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].name, "t_enf");
    }
}

#[cfg(test)]
mod k4_verify_seq_tests {
    use super::*;

    #[test]
    fn next_scoped_job_seq_avoids_existing_and_tmp_collisions() {
        let base = std::env::temp_dir().join(format!("af-k4-vseq-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        assert_eq!(next_scoped_job_seq(&base, 10), 11);
        fs::create_dir(base.join("11")).unwrap();
        assert_eq!(next_scoped_job_seq(&base, 10), 12);
        fs::create_dir(base.join(".tmp-15-9999")).unwrap();
        assert_eq!(next_scoped_job_seq(&base, 10), 16);
        assert_eq!(next_scoped_job_seq(&base, 20), 21);
        let _ = fs::remove_dir_all(&base);
    }
}

const SCRIPT_INSPECT_MAX_BYTES: u64 = 64 * 1024;
const SCRIPT_INSPECT_MAX_DEPTH: usize = 4;

const PYTHON_STDLIB: &[&str] = &[
    "__future__",
    "abc",
    "aifc",
    "argparse",
    "array",
    "ast",
    "asyncio",
    "atexit",
    "audioop",
    "base64",
    "bdb",
    "binascii",
    "bisect",
    "builtins",
    "bz2",
    "cProfile",
    "calendar",
    "cgi",
    "cgitb",
    "chunk",
    "cmath",
    "cmd",
    "code",
    "codecs",
    "codeop",
    "collections",
    "colorsys",
    "compileall",
    "concurrent",
    "configparser",
    "contextlib",
    "contextvars",
    "copy",
    "copyreg",
    "crypt",
    "csv",
    "ctypes",
    "curses",
    "dataclasses",
    "datetime",
    "dbm",
    "decimal",
    "difflib",
    "dis",
    "doctest",
    "email",
    "encodings",
    "enum",
    "errno",
    "faulthandler",
    "fcntl",
    "filecmp",
    "fileinput",
    "fnmatch",
    "fractions",
    "ftplib",
    "functools",
    "gc",
    "getopt",
    "getpass",
    "gettext",
    "glob",
    "graphlib",
    "grp",
    "gzip",
    "hashlib",
    "heapq",
    "hmac",
    "html",
    "http",
    "imaplib",
    "imghdr",
    "inspect",
    "io",
    "ipaddress",
    "itertools",
    "json",
    "keyword",
    "lib2to3",
    "linecache",
    "locale",
    "logging",
    "lzma",
    "mailbox",
    "mailcap",
    "marshal",
    "math",
    "mimetypes",
    "mmap",
    "modulefinder",
    "multiprocessing",
    "netrc",
    "nis",
    "nntplib",
    "numbers",
    "operator",
    "optparse",
    "os",
    "ossaudiodev",
    "pathlib",
    "pdb",
    "pickle",
    "pickletools",
    "pipes",
    "platform",
    "plistlib",
    "poplib",
    "posix",
    "posixpath",
    "pprint",
    "profile",
    "pstats",
    "pty",
    "pwd",
    "py_compile",
    "pyclbr",
    "pydoc",
    "queue",
    "quopri",
    "random",
    "re",
    "readline",
    "reprlib",
    "resource",
    "rlcompleter",
    "sched",
    "secrets",
    "select",
    "selectors",
    "shelve",
    "shlex",
    "shutil",
    "signal",
    "site",
    "smtpd",
    "smtplib",
    "sndhdr",
    "socket",
    "socketserver",
    "spwd",
    "sqlite3",
    "ssl",
    "stat",
    "statistics",
    "string",
    "stringprep",
    "struct",
    "subprocess",
    "sunau",
    "symtable",
    "sys",
    "sysconfig",
    "syslog",
    "tabnanny",
    "tarfile",
    "telnetlib",
    "tempfile",
    "termios",
    "textwrap",
    "threading",
    "time",
    "timeit",
    "tkinter",
    "token",
    "tokenize",
    "tomllib",
    "trace",
    "traceback",
    "tracemalloc",
    "tty",
    "turtle",
    "types",
    "typing",
    "unicodedata",
    "unittest",
    "urllib",
    "uu",
    "uuid",
    "venv",
    "warnings",
    "wave",
    "weakref",
    "webbrowser",
    "wsgiref",
    "xdrlib",
    "xml",
    "xmlrpc",
    "zipapp",
    "zipfile",
    "zipimport",
    "zlib",
    "zoneinfo",
];

const NODE_BUILTINS: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "sys",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

const NODE_PREFIX_ONLY_BUILTINS: &[&str] = &["sea", "sqlite", "test"];

const NODE_BARE_SUBPATHS: &[&str] = &[
    "assert/strict",
    "dns/promises",
    "fs/promises",
    "path/posix",
    "path/win32",
    "readline/promises",
    "stream/consumers",
    "stream/promises",
    "stream/web",
    "timers/promises",
    "util/types",
];

fn is_python_stdlib(name: &str) -> bool {
    PYTHON_STDLIB.contains(&name)
}

fn is_dependency_free_node_module(spec: &str) -> bool {
    if let Some(rest) = spec.strip_prefix("node:") {
        let top = rest.split('/').next().unwrap_or("");
        return NODE_BUILTINS.contains(&top) || NODE_PREFIX_ONLY_BUILTINS.contains(&top);
    }
    NODE_BUILTINS.contains(&spec) || NODE_BARE_SUBPATHS.contains(&spec)
}

enum PythonInline {
    Version,
    Code(String),
    Other,
}

fn python_inline_kind(args: &[String]) -> PythonInline {
    let mut i = 1usize;
    while let Some(arg) = args.get(i) {
        if matches!(
            arg.as_str(),
            "-B" | "-E"
                | "-I"
                | "-O"
                | "-OO"
                | "-P"
                | "-S"
                | "-s"
                | "-u"
                | "-v"
                | "-q"
                | "-b"
                | "-bb"
                | "-d"
                | "-i"
                | "-R"
        ) {
            i += 1;
            continue;
        }
        if matches!(arg.as_str(), "-W" | "-X") {
            if args.get(i + 1).is_none() {
                return PythonInline::Other;
            }
            i += 2;
            continue;
        }
        if arg.starts_with("-W")
            || arg.starts_with("-X")
            || arg.starts_with("--check-hash-based-pycs=")
        {
            i += 1;
            continue;
        }
        if matches!(arg.as_str(), "-V" | "--version") {
            return PythonInline::Version;
        }
        if arg == "-c" {
            return match args.get(i + 1) {
                Some(code) => PythonInline::Code(code.clone()),
                None => PythonInline::Other,
            };
        }
        if let Some(code) = arg.strip_prefix("-c") {
            return PythonInline::Code(code.to_owned());
        }
        return PythonInline::Other;
    }
    PythonInline::Other
}

enum PyTok<'a> {
    Ident(&'a str),
    Dot,
    Comma,
    Semi,
    Colon,
    LParen,
    RParen,
    Newline,
    Other,
}

fn skip_py_string(bytes: &[u8], mut i: usize, quote: u8, triple: bool) -> Option<(usize, bool)> {
    let mut has_brace = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 2;
            continue;
        }
        if b == b'{' {
            has_brace = true;
        }
        if triple {
            if i + 2 < bytes.len()
                && bytes[i] == quote
                && bytes[i + 1] == quote
                && bytes[i + 2] == quote
            {
                return Some((i + 3, has_brace));
            }
            i += 1;
        } else {
            if b == quote {
                return Some((i + 1, has_brace));
            }
            if b == b'\n' {
                return None;
            }
            i += 1;
        }
    }
    None
}

fn python_source_needs_uv(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b' ' || b == b'\t' || b == b'\r' {
            i += 1;
            continue;
        }
        if b == b'\\' {
            if bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            if bytes.get(i + 1) == Some(&b'\r') && bytes.get(i + 2) == Some(&b'\n') {
                i += 3;
                continue;
            }
            return true;
        }
        if b == b'\n' {
            tokens.push(PyTok::Newline);
            i += 1;
            continue;
        }
        if b == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'\'' || b == b'"' {
            let triple = bytes.get(i + 1) == Some(&b) && bytes.get(i + 2) == Some(&b);
            let start = i + if triple { 3 } else { 1 };
            let Some((next, _)) = skip_py_string(bytes, start, b, triple) else {
                return true;
            };
            tokens.push(PyTok::Other);
            i = next;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let mut j = i;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let ident = &source[i..j];
            let is_prefix = matches!(ident.len(), 1 | 2)
                && ident
                    .bytes()
                    .all(|c| matches!(c, b'r' | b'R' | b'b' | b'B' | b'u' | b'U' | b'f' | b'F'))
                && bytes.get(j).is_some_and(|c| *c == b'\'' || *c == b'"');
            if is_prefix {
                let q = bytes[j];
                let triple = bytes.get(j + 1) == Some(&q) && bytes.get(j + 2) == Some(&q);
                let start = j + if triple { 3 } else { 1 };
                let Some((next, has_brace)) = skip_py_string(bytes, start, q, triple) else {
                    return true;
                };
                if ident.bytes().any(|c| matches!(c, b'f' | b'F')) && has_brace {
                    let body = &source[start..next];
                    if body.contains("import") || body.contains("eval") || body.contains("exec") {
                        return true;
                    }
                }
                tokens.push(PyTok::Other);
                i = next;
                continue;
            }
            if matches!(
                ident,
                "__import__" | "importlib" | "exec" | "eval" | "compile" | "runpy" | "pkgutil"
            ) {
                return true;
            }
            tokens.push(PyTok::Ident(ident));
            i = j;
            continue;
        }
        let tok = match b {
            b'.' => PyTok::Dot,
            b',' => PyTok::Comma,
            b';' => PyTok::Semi,
            b':' => PyTok::Colon,
            b'(' | b'[' | b'{' => PyTok::LParen,
            b')' | b']' | b'}' => PyTok::RParen,
            _ => PyTok::Other,
        };
        tokens.push(tok);
        i += 1;
    }

    let mut idx = 0usize;
    let mut stmt_start = true;
    let mut paren_depth = 0usize;
    while idx < tokens.len() {
        match tokens[idx] {
            PyTok::Newline => {
                if paren_depth == 0 {
                    stmt_start = true;
                }
                idx += 1;
            }
            PyTok::Semi | PyTok::Colon => {
                stmt_start = true;
                idx += 1;
            }
            PyTok::LParen => {
                paren_depth += 1;
                stmt_start = false;
                idx += 1;
            }
            PyTok::RParen => {
                paren_depth = match paren_depth.checked_sub(1) {
                    Some(d) => d,
                    None => return true,
                };
                stmt_start = false;
                idx += 1;
            }
            PyTok::Ident("from") if stmt_start => {
                idx += 1;
                let Some(PyTok::Ident(top)) = tokens.get(idx) else {
                    return true;
                };
                if !is_python_stdlib(top) {
                    return true;
                }
                idx += 1;
                while matches!(tokens.get(idx), Some(PyTok::Dot)) {
                    idx += 1;
                    if !matches!(tokens.get(idx), Some(PyTok::Ident(_))) {
                        return true;
                    }
                    idx += 1;
                }
                if !matches!(tokens.get(idx), Some(PyTok::Ident("import"))) {
                    return true;
                }
                idx += 1;
                let base_depth = paren_depth;
                while idx < tokens.len() {
                    match tokens[idx] {
                        PyTok::LParen => {
                            paren_depth += 1;
                            idx += 1;
                        }
                        PyTok::RParen => {
                            paren_depth = match paren_depth.checked_sub(1) {
                                Some(d) => d,
                                None => return true,
                            };
                            idx += 1;
                        }
                        PyTok::Semi => {
                            stmt_start = true;
                            idx += 1;
                            break;
                        }
                        PyTok::Newline if paren_depth == base_depth => {
                            stmt_start = true;
                            idx += 1;
                            break;
                        }
                        _ => idx += 1,
                    }
                }
            }
            PyTok::Ident("import") => {
                idx += 1;
                loop {
                    let Some(PyTok::Ident(top)) = tokens.get(idx) else {
                        return true;
                    };
                    if !is_python_stdlib(top) {
                        return true;
                    }
                    idx += 1;
                    while matches!(tokens.get(idx), Some(PyTok::Dot)) {
                        idx += 1;
                        if !matches!(tokens.get(idx), Some(PyTok::Ident(_))) {
                            return true;
                        }
                        idx += 1;
                    }
                    if matches!(tokens.get(idx), Some(PyTok::Ident("as"))) {
                        idx += 1;
                        if !matches!(tokens.get(idx), Some(PyTok::Ident(_))) {
                            return true;
                        }
                        idx += 1;
                    }
                    if matches!(tokens.get(idx), Some(PyTok::Comma)) {
                        idx += 1;
                        continue;
                    }
                    break;
                }
                stmt_start = false;
            }
            _ => {
                stmt_start = false;
                idx += 1;
            }
        }
    }
    false
}

enum NodeInvocation<'a> {
    Version,
    Inline(&'a str, LockNeeds),
    PotentialWrapper,
    Other(LockNeeds),
}

fn node_invocation(args: &[String]) -> NodeInvocation<'_> {
    let mut args = args.iter().skip(1).map(String::as_str).peekable();
    let mut source = None;
    let mut preloads = LockNeeds::default();
    let mut check_only = false;
    let mut test_runner = false;
    while let Some(arg) = args.next() {
        if arg == "--" || !arg.starts_with('-') || arg == "-" {
            let entry = if arg == "--" { args.next() } else { Some(arg) };
            if source.is_none()
                && (!check_only || test_runner)
                && entry.is_some_and(|v| !v.is_empty() && v != "-")
            {
                return NodeInvocation::PotentialWrapper;
            }
            break;
        }
        let (flag, value) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        let normalized;
        let flag = if flag.contains('_') {
            normalized = flag.replace('_', "-");
            normalized.as_str()
        } else {
            flag
        };
        let boolean_name = flag
            .strip_prefix("--no-")
            .or_else(|| flag.strip_prefix("--"));
        let mut option_value = || match value {
            Some("") => None,
            Some(value) => Some(value),
            None => args.next_if(|arg| !arg.starts_with('-')),
        };
        match (flag, value) {
            ("-v", None) | ("--version", _) => return NodeInvocation::Version,
            ("-c", None) | ("--check", _) => check_only = true,
            ("--no-check", _) => check_only = false,
            ("--test", _) => test_runner = true,
            ("--no-test", _) => test_runner = false,
            ("--inspect", None) => {}
            (
                "--inspect"
                | "--max-old-space-size"
                | "--max-semi-space-size"
                | "--stack-trace-limit",
                Some(v),
            ) if !v.is_empty() => {}
            ("--max-old-space-size" | "--max-semi-space-size" | "--stack-trace-limit", _) => {
                return NodeInvocation::Other(preloads);
            }
            ("-C", None)
            | (
                "--conditions"
                | "--disable-warning"
                | "--inspect-port"
                | "--redirect-warnings"
                | "--title"
                | "--trace-require-module"
                | "--unhandled-rejections",
                _,
            ) => {
                if option_value().is_none() {
                    return NodeInvocation::Other(preloads);
                }
            }
            ("--input-type", _) => {
                if !matches!(
                    option_value(),
                    Some("module" | "commonjs" | "module-typescript" | "commonjs-typescript")
                ) {
                    return NodeInvocation::Other(preloads);
                }
            }
            ("-p", None) | ("--print", _) => {
                if let Some(code) = args.next_if(|v| !v.is_empty() && !v.starts_with('-')) {
                    source = Some(code);
                }
            }
            ("-e" | "-pe", None) | ("--eval", _) => {
                let Some(code) = option_value() else {
                    return NodeInvocation::Other(preloads);
                };
                source = Some(code);
            }
            ("-r", None) | ("--require" | "--import" | "--loader" | "--experimental-loader", _) => {
                let Some(module) = option_value().filter(|v| !v.is_empty()) else {
                    return NodeInvocation::Other(preloads);
                };
                preloads.add_node_module(module);
                preloads.uv |= preloads.npm;
            }
            _ if matches!(
                boolean_name,
                Some(
                    "deprecation"
                        | "enable-source-maps"
                        | "experimental-detect-module"
                        | "experimental-require-module"
                        | "experimental-strip-types"
                        | "experimental-vm-modules"
                        | "global-search-paths"
                        | "pending-deprecation"
                        | "preserve-symlinks"
                        | "preserve-symlinks-main"
                        | "strip-types"
                        | "throw-deprecation"
                        | "trace-deprecation"
                        | "trace-exit"
                        | "trace-promises"
                        | "trace-sigint"
                        | "trace-sync-io"
                        | "trace-tls"
                        | "trace-uncaught"
                        | "trace-warnings"
                        | "warnings"
                )
            ) => {}
            (_, None) if matches!(boolean_name, Some("expose-gc" | "jitless")) => {}
            _ => return NodeInvocation::PotentialWrapper,
        }
    }
    match source {
        None if test_runner => NodeInvocation::PotentialWrapper,
        Some(code) if !test_runner && !check_only => NodeInvocation::Inline(code, preloads),
        _ => NodeInvocation::Other(preloads),
    }
}

enum JsTok<'a> {
    Ident(&'a str),
    Str(String),
    LParen,
    RParen,
    Dot,
    Semi,
    Other,
}

fn inspect_node_source(source: &str, needs: &mut LockNeeds) -> Option<()> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut closed = false;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return None;
            }
            continue;
        }
        if b == b'\'' || b == b'"' {
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < bytes.len() {
                let c = bytes[i];
                if c == b'\\' {
                    let &next = bytes.get(i + 1)?;
                    if matches!(next, b'\'' | b'"' | b'\\' | b'/') {
                        value.push(next as char);
                        i += 2;
                        continue;
                    }
                    return None;
                }
                if c == b {
                    i += 1;
                    closed = true;
                    break;
                }
                if c == b'\n' {
                    return None;
                }
                value.push(c as char);
                i += 1;
            }
            if !closed {
                return None;
            }
            tokens.push(JsTok::Str(value));
            continue;
        }
        if b == b'`' {
            i += 1;
            let start = i;
            let mut has_expr = false;
            let mut has_escape = false;
            let mut closed = false;
            while i < bytes.len() {
                let c = bytes[i];
                if c == b'\\' {
                    has_escape = true;
                    i += 2;
                    continue;
                }
                if c == b'$' && bytes.get(i + 1) == Some(&b'{') {
                    has_expr = true;
                }
                if c == b'`' {
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return None;
            }
            let raw = &source[start..i];
            i += 1;
            if has_expr {
                if raw.contains("require") || raw.contains("import") || raw.contains("eval") {
                    return None;
                }
                tokens.push(JsTok::Other);
            } else if has_escape {
                tokens.push(JsTok::Other);
            } else {
                tokens.push(JsTok::Str(raw.to_owned()));
            }
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let mut j = i;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'$')
            {
                j += 1;
            }
            let ident = &source[i..j];
            if matches!(ident, "eval" | "createRequire") {
                return None;
            }
            tokens.push(JsTok::Ident(ident));
            i = j;
            continue;
        }
        let tok = match b {
            b'(' => JsTok::LParen,
            b')' => JsTok::RParen,
            b'.' => JsTok::Dot,
            b';' => JsTok::Semi,
            _ => JsTok::Other,
        };
        tokens.push(tok);
        i += 1;
    }

    let mut idx = 0usize;
    while idx < tokens.len() {
        let preceded_by_dot = idx > 0 && matches!(tokens[idx - 1], JsTok::Dot);
        match tokens[idx] {
            JsTok::Ident("require") => {
                idx += 1;
                if matches!(tokens.get(idx), Some(JsTok::Dot))
                    && matches!(tokens.get(idx + 1), Some(JsTok::Ident("resolve")))
                {
                    idx += 2;
                }
                if !matches!(tokens.get(idx), Some(JsTok::LParen)) {
                    return None;
                }
                let Some(JsTok::Str(spec)) = tokens.get(idx + 1) else {
                    return None;
                };
                if !matches!(tokens.get(idx + 2), Some(JsTok::RParen)) {
                    return None;
                }
                needs.add_node_module(spec);
                idx += 3;
            }
            JsTok::Ident("import") if !preceded_by_dot => {
                idx += 1;
                match tokens.get(idx) {
                    Some(JsTok::Dot) => {
                        idx += 1;
                    }
                    Some(JsTok::LParen) => {
                        let Some(JsTok::Str(spec)) = tokens.get(idx + 1) else {
                            return None;
                        };
                        if !matches!(tokens.get(idx + 2), Some(JsTok::RParen)) {
                            return None;
                        }
                        needs.add_node_module(spec);
                        idx += 3;
                    }
                    Some(JsTok::Str(spec)) => {
                        needs.add_node_module(spec);
                        idx += 1;
                    }
                    _ => {
                        while idx < tokens.len()
                            && !matches!(tokens[idx], JsTok::Ident("from") | JsTok::Semi)
                        {
                            idx += 1;
                        }
                        if !matches!(tokens.get(idx), Some(JsTok::Ident("from"))) {
                            return None;
                        }
                        let Some(JsTok::Str(spec)) = tokens.get(idx + 1) else {
                            return None;
                        };
                        needs.add_node_module(spec);
                        idx += 2;
                    }
                }
            }
            _ => idx += 1,
        }
    }
    Some(())
}

#[derive(Default)]
struct ScriptInspection {
    uv: bool,
    npm: bool,
    jvm: bool,
    opaque: bool,
    unknown_project_tool: bool,
}

enum PathLookup {
    Missing,
    SymlinkOrEscape,
    File(PathBuf),
}

struct InspectCtx<'a> {
    checkout_canon: &'a Path,
    stack_canon: &'a Path,
    npm_bins: &'a BTreeSet<String>,
}

fn lookup_checkout_file(checkout_canon: &Path, base_dir: &Path, rel: &str) -> PathLookup {
    if rel.is_empty() || Path::new(rel).is_absolute() || rel.starts_with('~') {
        return PathLookup::SymlinkOrEscape;
    }
    let Some(lex) = normalized(&base_dir.join(rel)) else {
        return PathLookup::SymlinkOrEscape;
    };
    let Ok(from_checkout) = lex.strip_prefix(checkout_canon) else {
        return PathLookup::SymlinkOrEscape;
    };
    if from_checkout.as_os_str().is_empty() {
        return PathLookup::SymlinkOrEscape;
    }
    let mut cur = checkout_canon.to_path_buf();
    let comps: Vec<_> = from_checkout.components().collect();
    for (idx, comp) in comps.iter().enumerate() {
        let Component::Normal(part) = comp else {
            return PathLookup::SymlinkOrEscape;
        };
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return PathLookup::SymlinkOrEscape;
                }
                if idx + 1 < comps.len() && !meta.is_dir() {
                    return PathLookup::SymlinkOrEscape;
                }
                if idx + 1 == comps.len() && !meta.is_file() {
                    return PathLookup::SymlinkOrEscape;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return PathLookup::Missing,
            Err(_) => return PathLookup::SymlinkOrEscape,
        }
    }
    PathLookup::File(cur)
}

fn classify_path_markers(word: &str, out: &mut ScriptInspection) -> bool {
    let path = Path::new(word);
    if path.iter().any(|part| part == "node_modules") {
        out.npm = true;
        return true;
    }
    if path.iter().any(|part| part == ".venv") {
        out.uv = true;
        return true;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && matches!(name, "gradlew" | "gradle" | "java" | "javac")
    {
        out.jvm = true;
        return true;
    }
    false
}

fn strip_script_dir_prefix(token: &str) -> (bool, &str) {
    for prefix in [
        "$(dirname \"$0\")/",
        "$(dirname $0)/",
        "$(dirname \"${0}\")/",
        "$(dirname ${0})/",
        "${0%/*}/",
    ] {
        if let Some(rest) = token.strip_prefix(prefix) {
            return (true, rest);
        }
    }
    (false, token)
}

fn is_shell_builtin_or_coreutil(cmd: &str) -> bool {
    matches!(
        cmd,
        "echo"
            | "printf"
            | "true"
            | "false"
            | "exit"
            | "return"
            | "test"
            | "["
            | "[["
            | "]"
            | "]]"
            | "cd"
            | "pwd"
            | "export"
            | "local"
            | "readonly"
            | "declare"
            | "typeset"
            | "set"
            | "unset"
            | "shift"
            | "trap"
            | "wait"
            | "read"
            | "break"
            | "continue"
            | "case"
            | "esac"
            | "for"
            | "in"
            | "fi"
            | "done"
            | "function"
            | ":"
            | "eval"
            | "cat"
            | "cp"
            | "mv"
            | "rm"
            | "mkdir"
            | "rmdir"
            | "touch"
            | "chmod"
            | "chown"
            | "ln"
            | "ls"
            | "find"
            | "xargs"
            | "grep"
            | "egrep"
            | "fgrep"
            | "sed"
            | "awk"
            | "tr"
            | "cut"
            | "sort"
            | "uniq"
            | "head"
            | "tail"
            | "wc"
            | "tee"
            | "sleep"
            | "kill"
            | "mkfifo"
            | "mktemp"
            | "dirname"
            | "basename"
            | "readlink"
            | "realpath"
            | "date"
            | "uname"
            | "id"
            | "which"
            | "git"
    )
}

fn is_uv_tool_name(name: &str) -> bool {
    matches!(
        name,
        "uv" | "pytest" | "py.test" | "ruff" | "mypy" | "coverage" | "pylint" | "poetry" | "tox"
    ) || name.ends_with(".py")
}

fn is_npm_tool_name(name: &str) -> bool {
    matches!(
        name,
        "npm"
            | "npx"
            | "pnpm"
            | "yarn"
            | "playwright"
            | "tsc"
            | "eslint"
            | "vitest"
            | "jest"
            | "tsx"
            | "next"
            | "vite"
            | "prettier"
    ) || name.ends_with(".js")
        || name.ends_with(".mjs")
        || name.ends_with(".cjs")
}

fn split_shell_commands(line: &str) -> Vec<Vec<String>> {
    let bytes = line.as_bytes();
    let mut cmds: Vec<Vec<String>> = Vec::new();
    let mut cur_cmd: Vec<String> = Vec::new();
    let mut cur_word = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut subshell_depth = 0usize;
    let mut skip_next = false;
    let mut i = 0usize;

    let push_word = |cur_cmd: &mut Vec<String>, cur_word: &mut String, skip_next: &mut bool| {
        if cur_word.is_empty() {
            return;
        }
        let word = std::mem::take(cur_word);
        if *skip_next {
            *skip_next = false;
        } else {
            cur_cmd.push(word);
        }
    };

    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                in_single = false;
            } else {
                cur_word.push(b as char);
            }
            i += 1;
            continue;
        }
        if in_double {
            if b == b'\\' {
                if let Some(&next) = bytes.get(i + 1) {
                    if matches!(next, b'"' | b'\\' | b'$' | b'`') {
                        cur_word.push(next as char);
                    } else {
                        cur_word.push('\\');
                        cur_word.push(next as char);
                    }
                    i += 2;
                    continue;
                }
            } else if b == b'"' {
                in_double = false;
                i += 1;
                continue;
            }
            cur_word.push(b as char);
            i += 1;
            continue;
        }
        if b == b'\\' {
            if let Some(&next) = bytes.get(i + 1) {
                cur_word.push(next as char);
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if b == b'#' && cur_word.is_empty() {
            break;
        }
        if b == b'\'' {
            in_single = true;
            i += 1;
            continue;
        }
        if b == b'"' {
            in_double = true;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            push_word(&mut cur_cmd, &mut cur_word, &mut skip_next);
            i += 1;
            continue;
        }
        if b == b'(' && cur_word.ends_with('$') {
            subshell_depth += 1;
            cur_word.push('(');
            i += 1;
            continue;
        }
        if b == b')' && subshell_depth > 0 {
            subshell_depth -= 1;
            cur_word.push(')');
            i += 1;
            continue;
        }
        if subshell_depth == 0 && matches!(b, b';' | b'|' | b'&') {
            push_word(&mut cur_cmd, &mut cur_word, &mut skip_next);
            if !cur_cmd.is_empty() {
                cmds.push(std::mem::take(&mut cur_cmd));
            }
            skip_next = false;
            if (b == b'|' || b == b'&') && bytes.get(i + 1) == Some(&b) {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if subshell_depth == 0 && (b == b'>' || b == b'<') {
            if cur_word.bytes().all(|c| c.is_ascii_digit()) {
                cur_word.clear();
            } else {
                push_word(&mut cur_cmd, &mut cur_word, &mut skip_next);
            }
            if bytes.get(i + 1) == Some(&b) {
                i += 2;
            } else {
                i += 1;
            }
            if bytes.get(i) == Some(&b'&') {
                i += 1;
                while bytes
                    .get(i)
                    .is_some_and(|c| c.is_ascii_digit() || *c == b'-')
                {
                    i += 1;
                }
            } else {
                skip_next = true;
            }
            continue;
        }
        cur_word.push(b as char);
        i += 1;
    }
    push_word(&mut cur_cmd, &mut cur_word, &mut skip_next);
    if !cur_cmd.is_empty() {
        cmds.push(cur_cmd);
    }
    cmds
}

fn is_env_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(k, _)| {
        !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn resolve_script_target(
    token: &str,
    script_dir: &Path,
    ctx: &InspectCtx<'_>,
) -> Option<PathLookup> {
    let (prefer_script_dir, rel) = strip_script_dir_prefix(token);
    if rel.is_empty() || Path::new(rel).is_absolute() || rel.starts_with('~') {
        return None;
    }
    if rel.contains('$') {
        return None;
    }
    let dirs = if prefer_script_dir {
        [script_dir, ctx.stack_canon]
    } else {
        [ctx.stack_canon, script_dir]
    };
    let mut saw_missing = false;
    for dir in dirs {
        match lookup_checkout_file(ctx.checkout_canon, dir, rel) {
            PathLookup::SymlinkOrEscape => return Some(PathLookup::SymlinkOrEscape),
            PathLookup::File(p) => return Some(PathLookup::File(p)),
            PathLookup::Missing => saw_missing = true,
        }
    }
    saw_missing.then_some(PathLookup::Missing)
}

fn inspect_shell_body(
    body: &str,
    script_dir: &Path,
    ctx: &InspectCtx<'_>,
    depth: usize,
    visited: &mut BTreeSet<PathBuf>,
    out: &mut ScriptInspection,
) {
    let mut delegated: Vec<(String, bool)> = Vec::new();
    for raw_line in body.lines() {
        for cmd_words in split_shell_commands(raw_line) {
            for token in &cmd_words {
                let _ = classify_path_markers(token, out);
                if token
                    .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                    .any(|word| {
                        matches!(
                            word,
                            "gradlew"
                                | "gradle"
                                | "java"
                                | "javac"
                                | "JAVA_HOME"
                                | "ANDROID_HOME"
                                | "GRADLE_USER_HOME"
                                | "GRADLE_RO_DEP_CACHE"
                                | "AF_VERIFY_GRADLE_BUILD_DIR"
                        )
                    })
                {
                    out.jvm = true;
                }
                if token.contains("VIRTUAL_ENV") {
                    out.uv = true;
                }
            }
            let mut idx = 0usize;
            while idx < cmd_words.len() {
                let w = cmd_words[idx].as_str();
                if matches!(
                    w,
                    "exec"
                        | "command"
                        | "time"
                        | "!"
                        | "if"
                        | "elif"
                        | "then"
                        | "else"
                        | "do"
                        | "while"
                        | "until"
                        | "nohup"
                ) || is_env_assignment(w)
                {
                    idx += 1;
                    continue;
                }
                if w == "env" || Path::new(w).file_name().and_then(|n| n.to_str()) == Some("env") {
                    idx += 1;
                    while let Some(arg) = cmd_words.get(idx) {
                        if matches!(arg.as_str(), "-u" | "-C" | "-S") {
                            idx += 2;
                        } else if arg.starts_with('-') || is_env_assignment(arg) {
                            idx += 1;
                        } else {
                            break;
                        }
                    }
                    continue;
                }
                break;
            }
            let Some(cmd) = cmd_words.get(idx) else {
                continue;
            };
            let rest = &cmd_words[idx..];
            let cmd_name = Path::new(cmd)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(cmd.as_str());
            match cmd_name {
                "python" | "python3" => {
                    let needs = LockNeeds::for_python_argv(rest);
                    out.uv |= needs.uv;
                    out.npm |= needs.npm;
                }
                "node" => {
                    let needs = LockNeeds::for_node_argv(rest);
                    out.uv |= needs.uv;
                    out.npm |= needs.npm;
                }
                name if is_uv_tool_name(name) => out.uv = true,
                name if is_npm_tool_name(name) || ctx.npm_bins.contains(name) => out.npm = true,
                "gradlew" | "gradle" | "java" | "javac" => out.jvm = true,
                "sh" | "bash" | "dash" | "zsh" => {
                    let mut j = 1usize;
                    while let Some(arg) = rest.get(j) {
                        if arg == "-c" {
                            if let Some(inline) = rest.get(j + 1) {
                                inspect_shell_body(inline, script_dir, ctx, depth, visited, out);
                            }
                            break;
                        }
                        if arg.starts_with('-') {
                            j += 1;
                            continue;
                        }
                        delegated.push((arg.clone(), false));
                        break;
                    }
                }
                "source" | "." => {
                    if let Some(target) = rest.get(1) {
                        delegated.push((target.clone(), false));
                    }
                }
                _ => {
                    let (_, stripped) = strip_script_dir_prefix(cmd);
                    if stripped.contains('/') && !Path::new(stripped).is_absolute() {
                        delegated.push((cmd.clone(), false));
                    } else if !cmd.starts_with('$') && !is_shell_builtin_or_coreutil(cmd_name) {
                        out.unknown_project_tool = true;
                    }
                }
            }
            for arg in rest.iter().skip(1) {
                let (has_dir_prefix, stripped) = strip_script_dir_prefix(arg);
                if has_dir_prefix || stripped.starts_with("./") || stripped.starts_with("../") {
                    delegated.push((arg.clone(), true));
                }
            }
        }
    }
    for (target, require_exec) in delegated {
        let (_, rel) = strip_script_dir_prefix(&target);
        if classify_path_markers(rel, out) {
            continue;
        }
        let Some(lookup) = resolve_script_target(&target, script_dir, ctx) else {
            continue;
        };
        match lookup {
            PathLookup::SymlinkOrEscape => out.opaque = true,
            PathLookup::Missing => {}
            PathLookup::File(file_path) => {
                if require_exec && !is_executable_file(&file_path) {
                    continue;
                }
                if depth >= SCRIPT_INSPECT_MAX_DEPTH {
                    out.opaque = true;
                } else {
                    inspect_script_path(&file_path, ctx, depth + 1, visited, out);
                }
            }
        }
    }
}

fn inspect_script_path(
    path: &Path,
    ctx: &InspectCtx<'_>,
    depth: usize,
    visited: &mut BTreeSet<PathBuf>,
    out: &mut ScriptInspection,
) {
    use std::io::Read as _;
    if classify_path_markers(&path_str(path), out) {
        return;
    }
    if !visited.insert(path.to_path_buf()) {
        return;
    }
    let file = match af_install::fsutil::open_nofollow(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        Err(_) => {
            out.opaque = true;
            return;
        }
    };
    let Ok(meta) = file.metadata() else {
        out.opaque = true;
        return;
    };
    if !meta.is_file() || meta.len() > SCRIPT_INSPECT_MAX_BYTES {
        out.opaque = true;
        return;
    }
    let mut bytes = Vec::new();
    if file
        .take(SCRIPT_INSPECT_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > SCRIPT_INSPECT_MAX_BYTES
    {
        out.opaque = true;
        return;
    }
    let Ok(source) = std::str::from_utf8(&bytes) else {
        out.opaque = true;
        return;
    };
    let Some(rest) = source.strip_prefix("#!") else {
        out.opaque = true;
        return;
    };
    let (shebang_line, body) = match rest.split_once('\n') {
        Some((first, rest)) => (first.trim(), rest),
        None => (rest.trim(), ""),
    };
    let mut sb_words = shebang_line.split_whitespace();
    let interp = sb_words.next().unwrap_or("");
    let interp_name = Path::new(interp)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let target_interp = if interp_name == "env" {
        sb_words
            .find(|w| !w.starts_with('-') && !is_env_assignment(w))
            .and_then(|w| Path::new(w).file_name().and_then(|n| n.to_str()))
            .unwrap_or("")
    } else {
        interp_name
    };
    if source
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .any(|word| {
            matches!(
                word,
                "gradlew"
                    | "gradle"
                    | "java"
                    | "javac"
                    | "JAVA_HOME"
                    | "ANDROID_HOME"
                    | "GRADLE_USER_HOME"
                    | "GRADLE_RO_DEP_CACHE"
                    | "AF_VERIFY_GRADLE_BUILD_DIR"
            )
        })
    {
        out.jvm = true;
    }
    if target_interp.starts_with("python") {
        let needs = LockNeeds::for_python_source(body);
        out.uv |= needs.uv;
        out.npm |= needs.npm;
        return;
    }
    if target_interp == "node" {
        let needs = LockNeeds::for_node_source(body);
        out.uv |= needs.uv;
        out.npm |= needs.npm;
        return;
    }
    if !matches!(
        target_interp,
        "sh" | "bash" | "dash" | "zsh" | "ash" | "ksh" | "mksh"
    ) {
        out.opaque = true;
        return;
    }
    let script_dir = path.parent().unwrap_or(ctx.checkout_canon);
    inspect_shell_body(body, script_dir, ctx, depth, visited, out);
}

fn inspect_gate_script(
    word: &str,
    checkout: &Path,
    root: &str,
    npm_bins: &BTreeSet<String>,
) -> ScriptInspection {
    let mut out = ScriptInspection::default();
    if classify_path_markers(word, &mut out) {
        return out;
    }
    let Ok(checkout_canon) = fs::canonicalize(checkout) else {
        out.opaque = true;
        return out;
    };
    let stack_canon = match lookup_checkout_dir(&checkout_canon, root) {
        Some(dir) => dir,
        None => {
            out.opaque = true;
            return out;
        }
    };
    match lookup_checkout_file(&checkout_canon, &stack_canon, word) {
        PathLookup::Missing => out,
        PathLookup::SymlinkOrEscape => {
            out.opaque = true;
            out
        }
        PathLookup::File(script_path) => {
            let ctx = InspectCtx {
                checkout_canon: &checkout_canon,
                stack_canon: &stack_canon,
                npm_bins,
            };
            let mut visited = BTreeSet::new();
            inspect_script_path(&script_path, &ctx, 0, &mut visited, &mut out);
            out
        }
    }
}

fn inspect_shell_gate_argv(
    args: &[String],
    checkout: &Path,
    root: &str,
    npm_bins: &BTreeSet<String>,
) -> ScriptInspection {
    let mut j = 1usize;
    while let Some(arg) = args.get(j) {
        if arg == "-c" || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('c')) {
            let mut out = ScriptInspection::default();
            if let Some(inline) = args.get(j + 1) {
                let Ok(checkout_canon) = fs::canonicalize(checkout) else {
                    out.opaque = true;
                    return out;
                };
                let Some(stack_canon) = lookup_checkout_dir(&checkout_canon, root) else {
                    out.opaque = true;
                    return out;
                };
                let ctx = InspectCtx {
                    checkout_canon: &checkout_canon,
                    stack_canon: &stack_canon,
                    npm_bins,
                };
                let mut visited = BTreeSet::new();
                inspect_shell_body(inline, &stack_canon, &ctx, 0, &mut visited, &mut out);
            }
            return out;
        }
        if arg == "--" {
            if let Some(script) = args.get(j + 1) {
                return inspect_gate_script(script, checkout, root, npm_bins);
            }
            break;
        }
        if matches!(arg.as_str(), "-o" | "+o" | "-O" | "+O") {
            if args.get(j + 1).is_none() {
                break;
            }
            j += 2;
            continue;
        }
        if arg.starts_with('-') || arg.starts_with('+') {
            j += 1;
            continue;
        }
        return inspect_gate_script(arg, checkout, root, npm_bins);
    }
    ScriptInspection::default()
}

fn lookup_checkout_dir(checkout_canon: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel == "." {
        return Some(checkout_canon.to_path_buf());
    }
    if Path::new(rel).is_absolute() || rel.starts_with('~') {
        return None;
    }
    let lex = normalized(&checkout_canon.join(rel))?;
    let from_checkout = lex.strip_prefix(checkout_canon).ok()?;
    let mut cur = checkout_canon.to_path_buf();
    for comp in from_checkout.components() {
        let Component::Normal(part) = comp else {
            return None;
        };
        cur.push(part);
        let meta = fs::symlink_metadata(&cur).ok()?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return None;
        }
    }
    Some(cur)
}

#[cfg(test)]
mod k30_r4_tests {
    use super::*;

    #[test]
    fn gate_receipts_keep_legacy_bytes_for_enforce_only_stacks() {
        let receipt = |mode, has_observe| {
            GateRun {
                receipt: json!({"id": "lint", "outcome": "green", "env_keys": ["PATH"]}),
                required: mode == GateMode::Enforce,
                outcome: Outcome::Green,
                mode,
            }
            .into_receipt(has_observe)
        };
        assert_eq!(
            af_core::ledger::canonical(&receipt(GateMode::Enforce, false)),
            br#"{"id":"lint","outcome":"green"}"#
        );
        assert_eq!(
            receipt(GateMode::Enforce, true),
            json!({"id": "lint", "outcome": "green", "mode": "enforce", "flaky": false})
        );
        assert_eq!(
            receipt(GateMode::Observe, true),
            json!({"id": "lint", "outcome": "green", "mode": "observe", "flaky": null})
        );
    }

    fn test_gate(id: &str, argv: &[&str], mode: GateMode) -> Gate {
        Gate {
            id: id.to_owned(),
            argv: argv.iter().map(|s| (*s).to_owned()).collect(),
            required: mode == GateMode::Enforce,
            phase: "pre-commit".to_owned(),
            execution: "local".to_owned(),
            timeout_s: 60,
            network_required: false,
            mode,
            builtin: None,
        }
    }

    #[test]
    fn lint_gates_follow_the_declaration_in_kind_order_with_their_modes() {
        let none = json!({"gates": []});
        assert!(lint_gates(&none, true).is_empty());
        let profile = json!({"lint": {
            "secret-scan": {"required": true, "exclude": []},
            "diff-check": {"required": true, "exclude": [], "mode": "observe",
                           "rules": ["crlf"]},
            "size-limits": {"required": false, "exclude": [], "max_line_length": 80},
        }});
        let gates = lint_gates(&profile, true);
        let shown: Vec<(&str, GateMode, bool)> = gates
            .iter()
            .map(|g| (g.id.as_str(), g.mode, g.required))
            .collect();
        assert_eq!(
            shown,
            vec![
                ("lint.diff-check", GateMode::Observe, false),
                ("lint.size-limits", GateMode::Enforce, false),
                ("lint.secret-scan", GateMode::Enforce, true),
            ]
        );
        assert!(
            gates
                .iter()
                .all(|g| g.argv.is_empty() && g.builtin.is_some())
        );
        let disabled = lint_gates(&profile, false);
        assert!(disabled.iter().all(|g| g.mode == GateMode::Enforce));
    }

    #[test]
    fn built_in_gates_never_count_toward_the_enforce_setup_decision() {
        let lint = |mode: &str| {
            lint_gates(
                &json!({"lint": {"secret-scan": {"required": true, "exclude": [], "mode": mode}}}),
                true,
            )
        };
        let only_lint = lint("enforce");
        assert!(needs_setup(&only_lint));
        let mut observe_command = vec![test_gate("e2e", &["pytest"], GateMode::Observe)];
        observe_command.extend(lint("enforce"));
        assert!(!needs_setup(&observe_command));
        let mut enforce_command = vec![test_gate("unit", &["pytest"], GateMode::Enforce)];
        enforce_command.extend(lint("observe"));
        assert!(needs_setup(&enforce_command));
    }

    fn write_exec(path: &Path, content: &[u8]) {
        use std::os::unix::fs::PermissionsExt as _;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn inline_gate_code_uses_locks_for_dependencies_and_delegated_commands() {
        let dir = std::env::temp_dir().join(format!("af-inline-needs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let bins = BTreeSet::new();
        let check = |argv: &[&str]| {
            LockNeeds::for_gate_in_checkout(
                &test_gate("g", argv, GateMode::Observe),
                &dir,
                ".",
                &bins,
            )
        };

        for argv in [
            vec!["python3", "-c", "import sys; sys.exit(0)"],
            vec![
                "python3",
                "-I",
                "-c",
                "from pathlib import Path\nimport os, json\n",
            ],
            vec!["python", "-c", "import re, math; print(1)"],
            vec!["python3", "-V"],
        ] {
            assert_eq!(check(&argv), LockNeeds::default(), "{argv:?}");
        }
        for argv in [
            vec!["python3", "-c", "import pytest"],
            vec!["python3", "-c", "import sys, thirdparty"],
            vec!["python3", "-c", "from . import helper"],
            vec!["python3", "-c", "__import__('sys')"],
            vec![
                "python3",
                "-c",
                "import importlib; importlib.import_module('sys')",
            ],
        ] {
            assert_eq!(
                check(&argv),
                LockNeeds {
                    uv: true,
                    npm: false,
                },
                "{argv:?}"
            );
        }
        for code in [
            "import subprocess; subprocess.run(['pytest'], check=True)",
            "from subprocess import run; run(['playwright'], check=True)",
            "import os as runner; runner.system('pytest')",
        ] {
            assert_eq!(check(&["python3", "-c", code]), LockNeeds::BOTH, "{code}");
        }
        assert_eq!(check(&["python3", "-m", "pytest"]), LockNeeds::BOTH);

        for argv in [
            vec!["node", "gate.cjs"],
            vec!["node", "--no-warnings", "./gate.mjs"],
            vec!["node", "--", "gate.cjs"],
            vec!["node", "--test", "gate.cjs"],
            vec!["node", "--require", "./setup.cjs", "gate.cjs"],
            vec!["node", "--require=./setup.cjs", "gate.cjs", "-e"],
        ] {
            assert_eq!(check(&argv), LockNeeds::BOTH, "{argv:?}");
        }

        for argv in [
            vec![
                "node",
                "-e",
                "const fs = require('node:fs'); process.exit(0)",
            ],
            vec![
                "node",
                "--eval",
                "const { readFile } = require('fs/promises')",
            ],
            vec![
                "node",
                "-e",
                "import path from 'path'; import os from 'node:os';",
            ],
            vec!["node", "-e", "require('node:test')"],
            vec!["node", "-e", "process.exit(0)", "--", "--user-flag"],
            vec![
                "node",
                "--disable-warning",
                "DeprecationWarning",
                "-e",
                "require('node:path')",
                "--trace_deprecation",
                "--",
                "-r",
                "node:child_process",
            ],
            vec![
                "node",
                "--conditions=development",
                "-e",
                "console.log('node:child_process')",
                "argument",
                "--title=k30",
                "-r",
                "node:child_process",
            ],
            vec!["node", "-v"],
            vec![
                "node",
                "--version=unused",
                "--eval=require('node:child_process').execFileSync('ruff')",
            ],
        ] {
            assert_eq!(check(&argv), LockNeeds::default(), "{argv:?}");
        }
        for argv in [
            vec![
                "node",
                "-e",
                "require('node:child_process').execFileSync('playwright')",
            ],
            vec![
                "node",
                "-r",
                "node:path",
                "-e",
                "require('node:child_process').execFileSync('ruff')",
            ],
            vec![
                "node",
                "--trace-deprecation",
                "-r",
                "node:path",
                "-e",
                "require('node:child_process').execFileSync('ruff')",
                "--redirect-warnings=warnings.log",
            ],
            vec![
                "node",
                "--conditions=development",
                "-r",
                "node:path",
                "-e",
                "require('node:child_process').execFileSync('ruff')",
            ],
            vec![
                "node",
                "-e",
                "require('node:child_process').execFileSync('ruff')",
                "--conditions",
                "development",
                "--require=node:path",
            ],
            vec![
                "node",
                "--title=k30",
                "--require=node:path",
                "--eval=require('node:child_process').execFileSync('ruff')",
            ],
            vec![
                "node",
                "--input-type",
                "commonjs",
                "--require=node:path",
                "--eval=require('node:child_process').execFileSync('ruff')",
            ],
            vec![
                "node",
                "--input-type=commonjs-typescript",
                "--require=node:path",
                "--eval=require('node:child_process').execFileSync('ruff')",
            ],
            vec![
                "node",
                "--require",
                "node:path",
                "-pe",
                "require('node:child_process').execFileSync('ruff')",
            ],
            vec![
                "node",
                "-e",
                "import { execFileSync } from 'child_process'; execFileSync('playwright')",
            ],
            vec![
                "node",
                "-e",
                "require('playwright'); require('node:child_process').execFileSync('ruff')",
            ],
            vec!["node", "-r", "dotenv/config", "-e", "process.exit(0)"],
            vec!["node", "-e", "process.exit(0)", "-r", "dotenv/config"],
            vec!["node", "--eval=process.exit(0)", "-r", "dotenv/config"],
            vec![
                "node",
                "--run=lint",
                "--eval=require('node:child_process').execFileSync('ruff')",
            ],
            vec![
                "node",
                "--run",
                "lint",
                "--eval=require('node:child_process').execFileSync('ruff')",
            ],
            vec![
                "node",
                "--experimental-sea-config=sea-config.json",
                "--eval=require('node:child_process').execFileSync('ruff')",
            ],
        ] {
            assert_eq!(check(&argv), LockNeeds::BOTH, "{argv:?}");
        }
        for argv in [
            vec!["node", "-e", "require('playwright')"],
            vec!["node", "-e", "require('./local')"],
            vec!["node", "-e", "require('test')"],
            vec!["node", "-e", "import { test } from 'vitest'"],
            vec!["node", "--title=k30", "-e", "require('playwright')"],
        ] {
            assert_eq!(
                check(&argv),
                LockNeeds {
                    uv: false,
                    npm: true,
                },
                "{argv:?}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn node_option_prefixes_preserve_source_and_argument_boundaries() {
        let python = "require('node:child_process').execFileSync('python')";
        let builtin = "require('node:path')";
        let cases: &[(&[&str], LockNeeds)] = &[
            (
                &["--trace-exit", "--require", "node:path", "-e", python],
                LockNeeds::BOTH,
            ),
            (
                &[
                    "--no-trace_exit",
                    "--jitless",
                    "--title",
                    "k30",
                    "--unhandled-rejections",
                    "strict",
                    "--max-old-space-size=128",
                    "--eval",
                    python,
                ],
                LockNeeds::BOTH,
            ),
            (
                &["--trace-require-module", "all", "-e", builtin],
                LockNeeds::default(),
            ),
            (
                &["--print=ignored", builtin, "arg", "-e", python],
                LockNeeds::default(),
            ),
            (
                &["--trace-exit", "gate.cjs", "--run", "lint"],
                LockNeeds::BOTH,
            ),
            (
                &["--trace-exit", "--", "gate.cjs", "-e", python],
                LockNeeds::BOTH,
            ),
            (
                &["--preserve-symlinks", "--title", "k30", "-e", python],
                LockNeeds::BOTH,
            ),
            (&["--preserve-symlinks-main", "gate.cjs"], LockNeeds::BOTH),
            (
                &["--no-preserve_symlinks_main", "--test", "gate.cjs"],
                LockNeeds::BOTH,
            ),
            (&["--test"], LockNeeds::BOTH),
            (&["--preserve-symlinks", "--test"], LockNeeds::BOTH),
            (
                &["--test", "--no-test", "-e", builtin],
                LockNeeds::default(),
            ),
            (&["--test", "--version"], LockNeeds::default()),
            (
                &["--preserve-symlinks-main=true", "--version"],
                LockNeeds::default(),
            ),
            (
                &["--no-global-search-paths", "-e", builtin],
                LockNeeds::default(),
            ),
            (
                &[
                    "--no-global-search-paths",
                    "-r",
                    "dotenv/config",
                    "-e",
                    builtin,
                ],
                LockNeeds::BOTH,
            ),
            (
                &["--no-experimental-require-module", "-e", python],
                LockNeeds::BOTH,
            ),
            (&["--trace-promises", "gate.cjs"], LockNeeds::BOTH),
            (&["--input-type=commonjs", "gate.cjs"], LockNeeds::BOTH),
            (&["-e", builtin, "--", "-e", python], LockNeeds::default()),
            (
                &["--title", "k30", "-e", builtin, "arg", "-e", python],
                LockNeeds::default(),
            ),
            (&["--title", "", "-e", python], LockNeeds::BOTH),
            (&["--title=", "-e", python], LockNeeds::NPM),
            (&["-c", "gate.cjs"], LockNeeds::NPM),
            (
                &["--check", "--require", "node:child_process", "gate.cjs"],
                LockNeeds::BOTH,
            ),
            (&["--watch-path", "src", "gate.cjs"], LockNeeds::BOTH),
            (&["--build-snapshot", "--", "gate.cjs"], LockNeeds::BOTH),
            (&["--test", "-e", python], LockNeeds::NPM),
            (
                &["--experimental-default-config-file", "-e", python],
                LockNeeds::BOTH,
            ),
            (
                &["--experimental-sea-config=sea-config.json", "-e", builtin],
                LockNeeds::BOTH,
            ),
            (&["--trace-sigint", "-e", builtin], LockNeeds::default()),
            (&["--trace-sigint", "--version"], LockNeeds::default()),
            (
                &[
                    "--experimental-vm-modules",
                    "--no-strip-types",
                    "--check",
                    "-",
                ],
                LockNeeds::NPM,
            ),
            (
                &["--trace-sigint", "--title=--version", "-e", python],
                LockNeeds::BOTH,
            ),
            (
                &["--trace-sigint", "-e", builtin, "--", "--check"],
                LockNeeds::default(),
            ),
            (
                &[
                    "--trace-sigint",
                    "-e",
                    builtin,
                    "arg",
                    "--version",
                    "--require=./preload",
                ],
                LockNeeds::default(),
            ),
            (
                &["--trace-sigint", "--", "gate.cjs", "--version"],
                LockNeeds::BOTH,
            ),
            (
                &["--import=data:text/javascript,export%20{}", "-e", builtin],
                LockNeeds::BOTH,
            ),
            (
                &["--loader", "./loader.mjs", "--check", "gate.cjs"],
                LockNeeds::BOTH,
            ),
            (
                &["--import", "./preload.mjs", "--version"],
                LockNeeds::default(),
            ),
            (&["--experimental-vm-modules", "gate.cjs"], LockNeeds::BOTH),
            (&["--no-strip-types", "--", "gate.cjs"], LockNeeds::BOTH),
            (&["--unknown-mode=config", "-e", builtin], LockNeeds::BOTH),
            (
                &["--unknown-mode", "config", "-e", builtin],
                LockNeeds::BOTH,
            ),
            (&["--unknown-mode", "--version"], LockNeeds::BOTH),
            (&["--version", "--unknown-mode"], LockNeeds::default()),
            (&["--title", "--", "gate.cjs"], LockNeeds::NPM),
            (
                &["--max-old-space-size", "128", "-e", python],
                LockNeeds::NPM,
            ),
            (&["--", "-", "-e", python], LockNeeds::NPM),
        ];
        for &(args, expected) in cases {
            let argv: Vec<_> = std::iter::once("node")
                .chain(args.iter().copied())
                .map(str::to_owned)
                .collect();
            assert_eq!(LockNeeds::for_node_argv(&argv), expected, "{argv:?}");
        }
    }

    #[test]
    fn shell_node_option_prefix_keeps_observe_lock_projection() {
        for command in [
            "node --trace-exit --title k30 -e 'require(\"node:child_process\").execFileSync(\"python\")'",
            "node --preserve-symlinks --test",
        ] {
            let gate = test_gate("observe", &["sh", "-ec", command], GateMode::Observe);
            assert_eq!(
                LockNeeds::for_gate_in_checkout(&gate, Path::new("."), ".", &BTreeSet::new()),
                LockNeeds::BOTH,
                "{command}"
            );
        }
    }

    #[test]
    fn recursive_shebang_wrappers_classify_jvm_npm_cycles_and_opaque_binaries() {
        let dir = std::env::temp_dir().join(format!("af-wrap-inspect-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        write_exec(
            &dir.join("obs.sh"),
            b"#!/bin/sh\nexec ./scripts/run-gradle.sh e2eTest\n",
        );
        write_exec(
            &dir.join("scripts/run-gradle.sh"),
            b"#!/usr/bin/env bash\n./gradlew \"$@\"\n",
        );
        write_exec(&dir.join("gradlew"), b"#!/bin/sh\nexit 0\n");

        let obs_gate = test_gate("obs", &["./obs.sh"], GateMode::Observe);
        let sh_obs_gate = test_gate("sh-obs", &["sh", "-ec", "./obs.sh"], GateMode::Observe);
        assert!(gate_uses_jvm(&obs_gate, &dir, "."));
        assert!(gate_uses_jvm(&sh_obs_gate, &dir, "."));

        write_exec(&dir.join("a.sh"), b"#!/bin/sh\n./b.sh\n");
        write_exec(&dir.join("b.sh"), b"#!/bin/sh\n./a.sh\n");
        let cyc_gate = test_gate("cyc", &["./a.sh"], GateMode::Observe);
        assert!(!gate_uses_jvm(&cyc_gate, &dir, "."));

        write_exec(&dir.join("d0.sh"), b"#!/bin/sh\n./d1.sh\n");
        write_exec(&dir.join("d1.sh"), b"#!/bin/sh\n./d2.sh\n");
        write_exec(&dir.join("d2.sh"), b"#!/bin/sh\n./d3.sh\n");
        write_exec(&dir.join("d3.sh"), b"#!/bin/sh\n./d4.sh\n");
        write_exec(&dir.join("d4.sh"), b"#!/bin/sh\n./d5.sh\n");
        write_exec(&dir.join("d5.sh"), b"#!/bin/sh\nexit 0\n");
        let deep_gate = test_gate("deep", &["./d0.sh"], GateMode::Observe);
        assert_eq!(
            LockNeeds::for_gate_in_checkout(&deep_gate, &dir, ".", &BTreeSet::new()),
            LockNeeds::BOTH
        );

        write_exec(&dir.join("real.sh"), b"#!/bin/sh\nexit 0\n");
        std::os::unix::fs::symlink(dir.join("real.sh"), dir.join("link.sh")).unwrap();
        let sym_gate = test_gate("sym", &["./link.sh"], GateMode::Observe);
        assert!(gate_may_use_jvm(&sym_gate, &dir, "."));
        assert!(!gate_uses_jvm(&sym_gate, &dir, "."));

        fs::write(
            dir.join("package-lock.json"),
            r#"{"lockfileVersion":3,"packages":{"node_modules/my-cli":{"bin":{"my-cli":"bin/cli.js"}}}}"#,
        )
        .unwrap();
        let bins = locked_npm_bins(&dir, ".");
        write_exec(&dir.join("run.sh"), b"#!/bin/sh\n./scripts/check.sh\n");
        write_exec(
            &dir.join("scripts/check.sh"),
            b"#!/bin/sh\nmy-cli --check\n",
        );
        let run_gate = test_gate("run", &["./run.sh"], GateMode::Observe);
        assert_eq!(
            LockNeeds::for_gate_in_checkout(&run_gate, &dir, ".", &bins),
            LockNeeds {
                uv: false,
                npm: true,
            }
        );

        write_exec(&dir.join("opaque-bin"), b"\x7fELF\x02\x01\x01\x00");
        let opaque_gate = test_gate("bin", &["./opaque-bin"], GateMode::Observe);
        assert_eq!(
            LockNeeds::for_gate_in_checkout(&opaque_gate, &dir, ".", &bins),
            LockNeeds::BOTH
        );
        assert!(gate_may_use_jvm(&opaque_gate, &dir, "."));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_junit_file_preserves_enforce_compatibility_and_bounds_observe() {
        let dir = std::env::temp_dir().join(format!("af-junit-safe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        assert_eq!(
            read_junit_file(&dir.join("missing.xml"), GateMode::Enforce),
            JunitFile::Missing
        );

        let regular = dir.join("ok.xml");
        fs::write(&regular, b"<testsuite tests=\"1\"/>").unwrap();
        assert_eq!(
            read_junit_file(&regular, GateMode::Enforce),
            JunitFile::Bytes(b"<testsuite tests=\"1\"/>".to_vec())
        );

        let link = dir.join("link.xml");
        std::os::unix::fs::symlink(&regular, &link).unwrap();
        assert_eq!(
            read_junit_file(&link, GateMode::Enforce),
            JunitFile::Bytes(b"<testsuite tests=\"1\"/>".to_vec())
        );
        assert_eq!(
            read_junit_file(&link, GateMode::Observe),
            JunitFile::Rejected
        );

        let subdir = dir.join("subdir");
        fs::create_dir(&subdir).unwrap();
        assert_eq!(
            read_junit_file(&subdir, GateMode::Enforce),
            JunitFile::Rejected
        );

        let fifo = dir.join("pipe.xml");
        let mkfifo = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .output()
            .unwrap();
        assert!(mkfifo.status.success(), "{mkfifo:?}");
        assert_eq!(
            read_junit_file(&fifo, GateMode::Observe),
            JunitFile::Rejected
        );
        assert_eq!(
            read_junit_file(Path::new("/dev/null"), GateMode::Enforce),
            JunitFile::Bytes(Vec::new())
        );
        assert_eq!(
            read_junit_file(Path::new("/dev/null"), GateMode::Observe),
            JunitFile::Rejected
        );

        let mut large = vec![b' '; JUNIT_MAX_BYTES as usize];
        large.extend_from_slice(b"<testsuite tests=\"1\"/>");
        fs::write(&regular, &large).unwrap();
        assert_eq!(
            read_junit_file(&regular, GateMode::Observe),
            JunitFile::Oversized
        );
        assert!(
            matches!(read_junit_file(&regular, GateMode::Enforce), JunitFile::Bytes(bytes) if bytes == large)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn is_gradlew_gate_matches_only_gradlew_commands() {
        assert!(is_gradlew_gate(&test_gate(
            "e2e",
            &["./gradlew", "e2eTest"],
            GateMode::Observe
        )));
        assert!(is_gradlew_gate(&test_gate(
            "e2e",
            &["backend/gradlew", "check"],
            GateMode::Observe
        )));
        assert!(!is_gradlew_gate(&test_gate(
            "obs",
            &["./obs.sh"],
            GateMode::Observe
        )));
        assert!(!is_gradlew_gate(&test_gate(
            "py",
            &["pytest"],
            GateMode::Observe
        )));
    }

    #[test]
    fn playwright_browsers_cache_validates_external_dir_and_refuses_unsafe_inputs() {
        let root = std::env::temp_dir().join(format!("af-pw-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        let leader = root.join("repo");
        let common = leader.join(".git");
        let state = root.join("state");
        let valid_cache = home.join(".cache").join("ms-playwright");
        let git_cache = root.join("with-git");
        let cred_cache = root.join("with-cred");
        let parent_of_leader = root.join("wrap");
        let nested_leader = parent_of_leader.join("inner-repo");
        for dir in [
            &home,
            &common,
            &state,
            &valid_cache,
            &cred_cache,
            &nested_leader,
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::create_dir_all(git_cache.join(".git")).unwrap();
        fs::write(cred_cache.join("settings.xml"), "<settings/>").unwrap();

        let canonical = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let ro_refuse = RoRefuse {
            inside: vec![canonical(&leader), canonical(&common), canonical(&state)],
            above: vec![
                canonical(&leader),
                canonical(&common),
                canonical(&state),
                canonical(&nested_leader),
                canonical(&home),
            ],
            home: Some(home.clone()),
        };

        let run = |inherited: &[(&str, &str)], npm_provisioned: bool| {
            let inh: Vec<(String, String)> = inherited
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            let mut env = Vec::new();
            let mut read_dirs = Vec::new();
            attach_playwright_browsers_cache_with(
                &inh,
                &ro_refuse,
                npm_provisioned,
                &mut env,
                &mut read_dirs,
            );
            (env, read_dirs)
        };

        let valid_real = canonical(&valid_cache);
        let valid_str = valid_cache.to_string_lossy().into_owned();
        let (env, read_dirs) = run(&[("PLAYWRIGHT_BROWSERS_PATH", &valid_str)], true);
        assert_eq!(read_dirs, vec![valid_real.clone()]);
        assert_eq!(
            env,
            vec![("PLAYWRIGHT_BROWSERS_PATH".to_owned(), path_str(&valid_real))]
        );

        let (env_tilde, dirs_tilde) = run(
            &[("PLAYWRIGHT_BROWSERS_PATH", "~/.cache/ms-playwright")],
            true,
        );
        assert_eq!(dirs_tilde, vec![valid_real.clone()]);
        assert_eq!(
            env_tilde,
            vec![("PLAYWRIGHT_BROWSERS_PATH".to_owned(), path_str(&valid_real))]
        );

        let (env_non_npm, dirs_non_npm) = run(&[("PLAYWRIGHT_BROWSERS_PATH", &valid_str)], false);
        assert!(env_non_npm.is_empty());
        assert!(dirs_non_npm.is_empty());

        let secret = format!("ghp_{}", "a1b2c3d4e5".repeat(4));
        let cases = [
            String::new(),
            "0".to_owned(),
            "relative/path".to_owned(),
            root.join("missing").to_string_lossy().into_owned(),
            secret,
            home.to_string_lossy().into_owned(),
            leader.to_string_lossy().into_owned(),
            common.to_string_lossy().into_owned(),
            state.to_string_lossy().into_owned(),
            parent_of_leader.to_string_lossy().into_owned(),
            git_cache.to_string_lossy().into_owned(),
            cred_cache.to_string_lossy().into_owned(),
        ];
        for bad in cases {
            let (e, d) = run(&[("PLAYWRIGHT_BROWSERS_PATH", &bad)], true);
            assert!(e.is_empty(), "{bad:?} leaked env {e:?}");
            assert!(d.is_empty(), "{bad:?} leaked read_dirs {d:?}");
        }
        let (e_unset, d_unset) = run(&[], true);
        assert!(e_unset.is_empty());
        assert!(d_unset.is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod integrity_path_tests {
    use super::*;

    #[test]
    fn non_utf8_and_percent_paths_are_encoded_ordered_and_distinct() {
        let oid_a = "a".repeat(40);
        let oid_b = "b".repeat(40);
        let zero = "0".repeat(40);
        let mut raw = Vec::new();
        for (meta, path) in [
            (
                format!(":100644 100644 {oid_a} {oid_b} M"),
                b".agent-flow/profiles/bad\xff.yaml".as_slice(),
            ),
            (
                format!(":100644 100644 {oid_a} {oid_b} M"),
                b".agent-flow/profiles/bad\xfe.yaml".as_slice(),
            ),
            (
                format!(":100644 100644 {oid_a} {oid_b} M"),
                b".agent-flow/profiles/a.yaml".as_slice(),
            ),
            (
                format!(":000000 100644 {zero} {oid_b} A"),
                b".agent-flow/profiles/100%.yaml".as_slice(),
            ),
            (
                format!(":100644 000000 {oid_a} {zero} D"),
                b"tests/bad\xff.py".as_slice(),
            ),
            (
                format!(":100644 000000 {oid_a} {zero} D"),
                b"tests/bad\xfe.py".as_slice(),
            ),
            (
                format!(":160000 160000 {oid_a} {oid_b} M"),
                b"submod".as_slice(),
            ),
        ] {
            raw.extend_from_slice(meta.as_bytes());
            raw.push(0);
            raw.extend_from_slice(path);
            raw.push(0);
        }
        let tests = vec!["tests/**".to_owned()];
        let parsed = parse_raw_diff_z(&raw).expect("valid raw diff");
        assert_eq!(parsed.len(), 7);
        assert_eq!(
            parsed[6].entry.head_mode,
            Some(af_evidence::judge::MODE_GITLINK)
        );
        let (changed, deleted) = changed_and_deleted_from_raw(&parsed, &tests);
        assert_eq!(
            changed,
            vec![
                ".agent-flow/profiles/100%25.yaml",
                ".agent-flow/profiles/a.yaml",
                ".agent-flow/profiles/bad%FE.yaml",
                ".agent-flow/profiles/bad%FF.yaml",
                "submod",
                "tests/bad%FE.py",
                "tests/bad%FF.py",
            ]
        );
        assert_eq!(deleted, vec!["tests/bad%FE.py", "tests/bad%FF.py"]);
        assert_eq!(
            af_evidence::judge::target_changed(&changed),
            vec![
                ".agent-flow/profiles/100%25.yaml",
                ".agent-flow/profiles/a.yaml",
                ".agent-flow/profiles/bad%FE.yaml",
                ".agent-flow/profiles/bad%FF.yaml",
            ]
        );
    }

    #[test]
    fn runner_tampered_checks_rs1_and_head_tree_links_independently() {
        let entry = af_evidence::judge::DiffEntry {
            path: "shared/link".into(),
            status: af_evidence::judge::EntryStatus::Added,
            base_mode: None,
            head_mode: Some(af_evidence::judge::MODE_SYMLINK),
        };
        assert_eq!(
            af_evidence::judge::runner_tampered(&[(&entry, None, None)], &[], &[], &["svc"]),
            vec!["shared/link"]
        );
        assert_eq!(
            af_evidence::judge::runner_tampered(&[], &["svc/untracked_link"], &[], &["svc"]),
            vec!["svc/untracked_link"]
        );
    }
}

#[cfg(test)]
mod probe_closure_guard_tests {
    use super::*;
    use std::process::Command;

    fn profile_copy_and_pin(
        stack_id: &str,
        profile_id: &str,
        test_paths: &[&str],
        test_config_paths: &[&str],
    ) -> (Value, Value) {
        let tp = serde_json::to_string(test_paths).unwrap();
        let tcp = serde_json::to_string(test_config_paths).unwrap();
        let yaml = format!(
            "id: {profile_id}\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ntest_paths: {tp}\ntest_config_paths: {tcp}\ngates:\n  - id: test\n    command: [\"python3\", \"gate.py\"]\n    required: true\n    phase: pre-commit\n"
        );
        let copy = json!({
            "base": {"label": format!("project:.agent-flow/profiles/{profile_id}.yaml"), "text": yaml},
            "local": Value::Null,
            "stack_local": Value::Null,
        });
        let resolved = decl::resolve_copy(profile_id, &copy).unwrap();
        let pin = json!({
            "id": stack_id,
            "profile": profile_id,
            "digest": resolved.digest,
            "root": ".",
            "provision_root": ".",
            "depends_on": [],
            "gates_always": false,
            "selected_by": "explicit",
            "overrides_team": false,
            "ignored_overrides": [],
            "signals": [],
        });
        (copy, pin)
    }

    fn make_record(seq: u64, kind: &str, payload: Value) -> Record {
        Record {
            seq,
            ts: "2026-11-24T00:00:00Z".to_owned(),
            kind: kind.to_owned(),
            task: None,
            attempt: None,
            actor: serde_json::from_value(json!({"kind": "controller"})).unwrap(),
            payload: af_core::record::parse_payload(kind, payload).unwrap(),
            hash: String::new(),
        }
    }

    fn bundle_pinned_record(seq: u64, stacks: Vec<Value>) -> Record {
        make_record(
            seq,
            "bundle.pinned",
            json!({
                "graph": {
                    "id": "refactor",
                    "version": 1,
                    "digest_source": "d",
                    "digest_expanded": "d",
                    "treatment_digest": "d",
                    "subgraphs": {},
                    "node_types": {},
                    "prompts": {},
                    "loader_format": "1",
                    "source": null,
                    "eval_status": "candidate",
                    "selected_by": "explicit",
                },
                "team": null,
                "skills": {},
                "skills_placements": {},
                "profile": {
                    "stacks": stacks,
                    "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                    "detect_rules_digest": "d",
                    "stacks_declaration_digest": "d",
                    "effective_digest": "d",
                },
            }),
        )
    }

    #[test]
    fn test_closure_fails_closed_when_any_pinned_profile_is_tampered_or_missing() {
        let base =
            std::env::temp_dir().join(format!("af-test-closure-guard-{}-1", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let common = base.join(".git");
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        let run = "0192f3a4-5b6c-7000-8000-000000000149";
        let dir = RunDir::create(&common, run).unwrap();
        let (copy_a, pin_a) = profile_copy_and_pin("a", "pa", &["a_tests/**"], &["a.ini"]);
        let (copy_b, pin_b) = profile_copy_and_pin("b", "pb", &["b_tests/**"], &["b.ini"]);
        let lock = dir.lock_timeout(Duration::from_secs(1)).unwrap();
        dir.write_in(
            &lock,
            "bundle",
            &profile_copy_name("a"),
            &af_core::ledger::canonical(&copy_a),
        )
        .unwrap();
        dir.write_in(
            &lock,
            "bundle",
            &profile_copy_name("b"),
            &af_core::ledger::canonical(&copy_b),
        )
        .unwrap();
        drop(lock);

        let records = vec![bundle_pinned_record(1, vec![pin_a, pin_b])];
        let full = test_closure(&dir, &records).expect("valid closure");
        assert_eq!(full, vec!["a.ini", "a_tests/**", "b.ini", "b_tests/**"]);

        let lock = dir.lock_timeout(Duration::from_secs(1)).unwrap();
        dir.write_in(
            &lock,
            "bundle",
            &profile_copy_name("b"),
            b"{\"tampered\":true}",
        )
        .unwrap();
        drop(lock);
        assert_eq!(test_closure(&dir, &records), None);

        let bundle_dir = common.join("agent-flow/runs").join(run).join("bundle");
        fs::remove_file(bundle_dir.join(profile_copy_name("a"))).unwrap();
        fs::remove_file(bundle_dir.join(profile_copy_name("b"))).unwrap();
        assert_eq!(test_closure(&dir, &records), None);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn verify_probe_rechecks_pinned_profile_and_bundle_state_even_when_all_stacks_settled() {
        let base =
            std::env::temp_dir().join(format!("af-probe-settled-guard-{}-1", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let leader = base.join("repo");
        fs::create_dir_all(&leader).unwrap();
        let git_bin = Command::new("which")
            .arg("git")
            .output()
            .expect("which git");
        assert!(git_bin.status.success());
        let git_path = PathBuf::from(String::from_utf8_lossy(&git_bin.stdout).trim());
        let git_run = |args: &[&str]| -> String {
            let out = Command::new(&git_path)
                .args(args)
                .current_dir(&leader)
                .output()
                .expect("git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        git_run(&["init", "-q"]);
        fs::write(leader.join("a.txt"), "ok\n").unwrap();
        git_run(&["add", "a.txt"]);
        git_run(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@e",
            "commit",
            "-q",
            "-m",
            "init",
        ]);
        let sha = git_run(&["rev-parse", "HEAD"]);
        let tree = git_run(&["rev-parse", &format!("{sha}^{{tree}}")]);
        let common = leader.join(".git");
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        let run = "0192f3a4-5b6c-7000-8000-000000000150";
        let dir = RunDir::create(&common, run).unwrap();
        let (copy, pin) = profile_copy_and_pin("default", "p", &["tests/**"], &["pytest.ini"]);
        let copy_bytes = af_core::ledger::canonical(&copy);
        let lock = dir.lock_timeout(Duration::from_secs(1)).unwrap();
        dir.write_in(&lock, "bundle", &profile_copy_name("default"), &copy_bytes)
            .unwrap();
        let mut genesis = rec(
            "run.created",
            json!({
                "kit_version": crate::VERSION,
                "render_format": "1",
                "pricing_digest": "0".repeat(64),
                "prompt_protocol_digest": "0".repeat(64),
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": sha,
                "cost": {"coverage": "c"},
                "security_digest": "S",
            }),
        );
        genesis.insert("run".into(), json!(run));
        let ledger = af_core::ledger::seal_genesis(run, genesis).unwrap();
        fs::write(
            common
                .join("agent-flow/runs")
                .join(run)
                .join("ledger.jsonl"),
            &ledger,
        )
        .unwrap();
        let tail_records = vec![
            rec(
                "policy.pinned",
                json!({
                    "max_attempts": 3,
                    "max_plan_revs": 2,
                    "review_rounds_max": 2,
                    "max_plan_submissions": 5,
                    "max_revisions": 3,
                    "max_revision_acks": 2,
                    "max_node_invocations": null,
                    "provider_retry": {"max": 3, "backoff_s": [1]},
                    "verify": {"rerun_on_fail": 0},
                    "changed_paths_max": 10,
                }),
            ),
            rec(
                "bundle.pinned",
                json!({
                    "graph": {
                        "id": "refactor",
                        "version": 1,
                        "digest_source": "d",
                        "digest_expanded": af_core::graph::expand(&af_core::graph::refactor_stage1()).digest(),
                        "treatment_digest": "d",
                        "subgraphs": {},
                        "node_types": {},
                        "prompts": {},
                        "loader_format": "1",
                        "source": null,
                        "eval_status": "candidate",
                        "selected_by": "explicit",
                    },
                    "team": null,
                    "skills": {},
                    "skills_placements": {},
                    "profile": {
                        "stacks": [pin],
                        "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                        "detect_rules_digest": "d",
                        "stacks_declaration_digest": "d",
                        "effective_digest": "d",
                    },
                }),
            ),
            rec(
                "evidence.verify",
                json!({
                    "sha": sha,
                    "tree_hash": tree,
                    "stack_id": "default",
                    "result": "green",
                    "flaky": false,
                }),
            ),
        ];
        append_held(&dir, &lock, run, tail_records, &[None, None, None]).unwrap();
        drop(lock);

        fs::write(common.join("agent-flow/gitconfig"), "").unwrap();
        let record = af_install::kitjson::KitRecord {
            value: json!({
                "toolchain": {
                    "git": {"path": git_path.to_string_lossy()}
                }
            })
            .as_object()
            .unwrap()
            .clone(),
        };
        let ctl = Ctl::from_record(&record, &common).unwrap();
        let delegate = std::cell::Cell::new(false);
        let cx = Context {
            dir: &dir,
            run,
            leader: &leader,
            common: &common,
            ctl: &ctl,
            record: &record,
            delegate: &delegate,
            protect: Vec::new(),
            wait_budget: None,
        };
        let stacks = vec!["default".to_owned()];

        let ok = probe(&cx, &sha, &stacks).unwrap();
        assert!(ok.bundle_ok);
        assert!(ok.appended.is_empty());

        let lock = dir.lock_timeout(Duration::from_secs(1)).unwrap();
        dir.write_in(
            &lock,
            "bundle",
            &profile_copy_name("default"),
            b"{\"tampered\":true}",
        )
        .unwrap();
        drop(lock);
        let tampered = probe(&cx, &sha, &stacks).unwrap();
        assert!(!tampered.bundle_ok);
        assert!(tampered.appended.is_empty());

        let lock = dir.lock_timeout(Duration::from_secs(1)).unwrap();
        dir.write_in(&lock, "bundle", &profile_copy_name("default"), &copy_bytes)
            .unwrap();
        append_held(
            &dir,
            &lock,
            run,
            vec![rec(
                "bundle.observed",
                json!({"state": "mismatch", "digest": null}),
            )],
            &[None],
        )
        .unwrap();
        drop(lock);
        let blocked = probe(&cx, &sha, &stacks).unwrap();
        assert!(!blocked.bundle_ok);
        assert!(blocked.appended.is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn own_writes_atomic_owner_json_with_zero_partial_reads_under_concurrent_readers() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        };

        let base = std::env::temp_dir().join(format!(
            "af-verify-own-atomic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let job_dir = base.join("job");
        fs::create_dir_all(&job_dir).unwrap();
        own(&job_dir).unwrap();

        let expected_pid = std::process::id();
        let expected_start = af_sandbox::supervise::start_time_of(expected_pid).unwrap_or(0);
        assert_eq!(owner_of(&job_dir), Some((expected_pid, expected_start)));

        let stop = Arc::new(AtomicBool::new(false));
        let read_count = Arc::new(AtomicUsize::new(0));
        let bad_reads = Arc::new(AtomicUsize::new(0));
        let mut readers = Vec::new();
        for _ in 0..4 {
            let dir = job_dir.clone();
            let stop_flag = Arc::clone(&stop);
            let reads = Arc::clone(&read_count);
            let bad = Arc::clone(&bad_reads);
            readers.push(std::thread::spawn(move || {
                while !stop_flag.load(Ordering::Relaxed) {
                    reads.fetch_add(1, Ordering::Relaxed);
                    if owner_of(&dir) != Some((expected_pid, expected_start)) {
                        bad.fetch_add(1, Ordering::Relaxed);
                    }
                    let json_path = dir.join("ctl").join("owner.json");
                    match fs::read_to_string(&json_path) {
                        Ok(raw) => {
                            let parsed = serde_json::from_str::<Value>(&raw).ok();
                            let ok = parsed.as_ref().is_some_and(|v| {
                                v.get("schema").and_then(Value::as_u64) == Some(1)
                                    && v.get("pid").and_then(Value::as_u64)
                                        == Some(u64::from(expected_pid))
                                    && v.get("start_time").and_then(Value::as_u64)
                                        == Some(expected_start)
                            });
                            if !ok {
                                bad.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        Err(_) => {
                            bad.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }));
        }

        for _ in 0..200 {
            own(&job_dir).unwrap();
        }
        stop.store(true, Ordering::Relaxed);
        for handle in readers {
            handle.join().unwrap();
        }

        assert!(read_count.load(Ordering::Relaxed) > 0);
        assert_eq!(bad_reads.load(Ordering::Relaxed), 0);

        let leftovers: Vec<String> = fs::read_dir(job_dir.join("ctl"))
            .unwrap()
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.contains(".tmp.").then_some(n)
            })
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");

        fs::write(job_dir.join("ctl/owner.json"), "{truncated").unwrap();
        assert_eq!(owner_of(&job_dir), Some((expected_pid, expected_start)));

        fs::remove_file(job_dir.join("ctl/owner")).unwrap();
        assert_eq!(owner_of(&job_dir), None);

        #[cfg(unix)]
        {
            let target_dir = base.join("outside");
            fs::create_dir_all(&target_dir).unwrap();
            let sym_job = base.join("sym-job");
            fs::create_dir_all(&sym_job).unwrap();
            std::os::unix::fs::symlink(&target_dir, sym_job.join("ctl")).unwrap();
            assert!(own(&sym_job).is_err());
        }

        let _ = fs::remove_dir_all(&base);
    }
}
