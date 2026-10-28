//! The controller verify (design §9 `evidence.verify`·`evidence.tree`·
//! `evidence.spec`, §7.1 verify checkout, §7.2 controller git env, §13
//! executable grades; §20.2 PR 10).
//!
//! `continue` calls two things here:
//!
//! - [`observe_tree`]: the int ws HEAD, cleanliness and the controller-
//!   computed `changed_paths` (fixed git options) → `evidence.tree` when the
//!   `(sha, clean)` pair changed. HEAD at the integration base is no tree.
//! - [`run`]: for a `verify` Decision (or a blocked verify outcome being
//!   re-evaluated) and each unsettled stack: pre-record
//!   `evidence.verify(incomplete)`, check out the sha detached under the
//!   runtime root (`<common>/agent-flow/verify/<run>/<seq>/`, no kit assets),
//!   provision it from the target sha (`uv.lock` → `uv sync --frozen`, or
//!   the profile's declared packages with the self-import check), run every
//!   pinned gate of the stack (all phases) under the Landlock verify profile
//!   with a scratch HOME and the env allowlist, bracket the run with the
//!   checkout's HEAD/tracked status and the security digest, re-run a `fail`
//!   `rerun_on_fail` times (flaky = a differing result, key stays `fail`),
//!   keep the receipt `verify/<seq>.json` and append the result. Then
//!   `evidence.spec` for the `test`/`symbol` criteria of the latest spec
//!   revision and `toolchain.observed` for the tools it ran.
//!
//! Gates come from the profile copy `start` put in the bundle — never from
//! the leader or the checkout (#57·#96). Nothing an agent wrote is an
//! input (#193·#378). Long work runs outside the run lock; every append is
//! taken under it against the tail it read.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_core::ledger::{Record, sha256_hex};
use af_core::record::{Payload, StackPin};
use af_evidence::gate::{self, Observed, Outcome};
use af_evidence::{changed, env as venv, junit, relativize, spec};
use af_install::kitjson::KitRecord;
use af_sandbox::{Backend, Limits, SystemView, VerifyPaths};
use serde_json::{Map, Value, json};

use crate::gitctl::Ctl;
use crate::store::{AppendError, RunDir};
use crate::{decl, start};

/// A gate's timeout when the profile declares none (`[추정]`).
pub const DEFAULT_TIMEOUT_S: u64 = 600;
const PROVISION_TIMEOUT_S: u64 = 600;
const OUTPUT_LIMIT: usize = 1 << 20;
/// Bytes of each stream kept in the receipt.
const RECEIPT_OUTPUT: usize = 64 * 1024;

pub fn profile_copy_name(stack: &str) -> String {
    format!("profile.{stack}.json")
}

type Fail = (String, u8);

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

/// Whether `git status --porcelain -z` output shows a change other than the
/// runtime record paths v2 itself writes (`.agent-flow-scratch/` spool).
fn dirty(status: &[u8]) -> bool {
    let mut items = status.split(|b| *b == 0).filter(|i| !i.is_empty());
    while let Some(item) = items.next() {
        if item.len() < 4 {
            return true;
        }
        let path = String::from_utf8_lossy(&item[3..]).into_owned();
        if matches!(item[0], b'R' | b'C') {
            items.next();
        }
        let runtime = af_boundary::snapshot::RUNTIME_RECORD_PREFIXES
            .iter()
            .any(|p| path.starts_with(p));
        if !runtime {
            return true;
        }
    }
    false
}

/// The `evidence.tree` payload of the int ws now, `None` when HEAD is the
/// integration base (nothing to evidence yet) or unborn.
pub fn observe_tree(ctl: &Ctl, ws: &Path, records: &[Record]) -> Result<Option<Value>, String> {
    let Some(base) = base_oid(records) else {
        return Ok(None);
    };
    let Some(head) = ctl.commit_of(ws, "HEAD").map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    if head == base {
        return Ok(None);
    }
    let status = ctl
        .observe(
            ws,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        )
        .map_err(|e| e.to_string())?;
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
        "changed_paths_truncated": c.truncated,
    })))
}

/// Whether `payload` differs from the latest recorded tree in `(sha, clean)`.
pub fn tree_is_new(records: &[Record], payload: &Value) -> bool {
    let latest = records.iter().rev().find_map(|r| match &r.payload {
        Payload::EvidenceTree(t) => Some((t.sha.clone(), t.clean)),
        _ => None,
    });
    latest
        != Some((
            payload["sha"].as_str().unwrap_or("").to_owned(),
            payload["clean"].as_bool().unwrap_or(false),
        ))
}

// --- appends -------------------------------------------------------------------------------

fn rec(kind: &str, payload: Value) -> Map<String, Value> {
    start::record(kind, payload, start::controller_actor(), None, None)
}

/// Append `records` under the run lock; the receipt (if any) is written as
/// `verify/<seq>.json` of the record at index `receipt.0` before it.
fn append(
    dir: &RunDir,
    run: &str,
    records: Vec<Map<String, Value>>,
    receipt: Option<(usize, Vec<u8>)>,
) -> Result<Vec<u64>, Fail> {
    let lock = dir.lock().map_err(|e| (format!("run lock: {e}"), 1))?;
    let mut seqs = Vec::new();
    for (i, mut record) in records.into_iter().enumerate() {
        record.insert("run".into(), json!(run));
        let bytes = dir
            .read_ledger()
            .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
        let read = af_core::read(&bytes, run);
        if read.error.is_some() {
            return Err(("the ledger became unreadable under the run lock".into(), 1));
        }
        let next = read.ledger.records.len() as u64 + 1;
        if let Some((at, body)) = &receipt
            && *at == i
        {
            dir.write_in(&lock, "verify", &format!("{next}.json"), body)
                .map_err(|e| (format!("cannot keep the verify receipt: {e}"), 1))?;
        }
        match dir.append_locked(&lock, record, read.ledger.tail_hash()) {
            Ok(seq) => seqs.push(seq),
            Err(AppendError::Conflict) => {
                return Err((
                    "the ledger changed under the run lock; nothing more appended".into(),
                    1,
                ));
            }
            Err(AppendError::Io(e)) => return Err((format!("cannot append: {e}"), 1)),
        }
    }
    Ok(seqs)
}

// --- the pinned profile --------------------------------------------------------------------

struct Gate {
    id: String,
    argv: Vec<String>,
    required: bool,
    phase: String,
    execution: String,
    timeout_s: u64,
}

struct StackProfile {
    pin: StackPin,
    gates: Vec<Gate>,
    packages: Vec<String>,
}

fn pinned_stacks(records: &[Record]) -> Vec<StackPin> {
    records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::BundlePinned(b) => Some(b.profile.stacks.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The stack's profile from the bundle copy, re-resolved and checked
/// against the pin's digests (`None`: missing or not the pinned profile).
fn stack_profile(dir: &RunDir, pin: &StackPin) -> Option<StackProfile> {
    let bytes = dir.read_in("bundle", &profile_copy_name(&pin.id)).ok()??;
    let copy: Value = serde_json::from_slice(&bytes).ok()?;
    let resolved = decl::resolve_copy(&pin.profile, &copy).ok()?;
    if resolved.digest != pin.digest || resolved.local_override_digest != pin.local_override_digest
    {
        return None;
    }
    let p = &resolved.profile;
    let gates = p["gates"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|g| Gate {
                    id: g["id"].as_str().unwrap_or("").to_owned(),
                    argv: g["command"]
                        .as_array()
                        .map(|c| {
                            c.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_owned)
                                .collect()
                        })
                        .unwrap_or_default(),
                    required: g["required"].as_bool().unwrap_or(true),
                    phase: g["phase"].as_str().unwrap_or("pre-commit").to_owned(),
                    execution: g["execution"].as_str().unwrap_or("local").to_owned(),
                    timeout_s: g["timeout_s"].as_u64().unwrap_or(DEFAULT_TIMEOUT_S),
                })
                .collect()
        })
        .unwrap_or_default();
    let packages = p["provision"]["packages"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some(StackProfile {
        pin: pin.clone(),
        gates,
        packages,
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
            out.push(format!(
                "{}: {} `{}`{}",
                pin.id,
                gate.id,
                gate.argv.join(" "),
                if gate.required { "" } else { " (optional)" }
            ));
        }
    }
    out
}

// --- the sandboxed execution ---------------------------------------------------------------

/// Host toolchain pins (§13 (ii)): name → canonical path.
struct Toolchain {
    pins: Vec<(&'static str, PathBuf)>,
}

impl Toolchain {
    fn of(record: &KitRecord) -> Toolchain {
        let mut pins = Vec::new();
        for name in ["git", "uv", "python", "node"] {
            if let Some(path) = record.toolchain_path(name) {
                pins.push((name, fs::canonicalize(&path).unwrap_or(path)));
            }
        }
        Toolchain { pins }
    }

    fn get(&self, name: &str) -> Option<&Path> {
        self.pins
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, p)| p.as_path())
    }

    /// The pin a bare command word names (`python3` and `python` are the
    /// python pin).
    fn for_word(&self, word: &str) -> Option<&Path> {
        match word {
            "python" | "python3" => self.get("python"),
            "git" | "uv" | "node" => self.get(word),
            _ => None,
        }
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

struct Layout {
    checkout: PathBuf,
    scratch: PathBuf,
    home: PathBuf,
    tmp: PathBuf,
    cache: PathBuf,
    junit: PathBuf,
}

struct Sandbox<'a> {
    backend: Backend,
    view: SystemView,
    layout: &'a Layout,
    protect: Vec<PathBuf>,
    inherited: Vec<(String, String)>,
}

enum Exec {
    Ran(af_sandbox::Outcome),
    Unavailable(String),
}

impl Sandbox<'_> {
    fn run(
        &self,
        argv: &[OsString],
        cwd: &Path,
        env: Vec<(String, String)>,
        read_dirs: Vec<PathBuf>,
        timeout_s: u64,
    ) -> Exec {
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
        for (k, v) in env {
            profile.env.retain(|(key, _)| *key != k);
            profile.env.push((k, v));
        }
        let limits = Limits {
            timeout: Duration::from_secs(timeout_s.max(1)),
            grace: af_sandbox::KILL_GRACE,
            output_limit: OUTPUT_LIMIT,
        };
        match af_sandbox::execute(self.backend, &profile, &self.protect, argv, limits) {
            Ok(outcome) => Exec::Ran(outcome),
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

fn observed_of(outcome: &af_sandbox::Outcome, tests: Option<usize>) -> Observed {
    Observed {
        spawn_error: outcome.spawn_errno.map(af_sandbox::errno_name),
        exit_code: outcome.exit_code,
        signal: outcome.signal,
        timed_out: outcome.timed_out,
        unreaped: outcome.unreaped,
        tests,
    }
}

fn path_str(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn kept(bytes: &[u8], root: &str) -> String {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(RECEIPT_OUTPUT)]);
    relativize::relativize(&text, root)
}

fn rel_of(root: &str) -> String {
    if root == "." || root.is_empty() {
        ".".into()
    } else {
        root.trim_end_matches('/').to_owned()
    }
}

/// Where a gate's first word resolves (§13 grades): a path inside the
/// checkout, the provisioned venv, a toolchain pin, or — for a declared
/// (no-lock) or optional gate — the caller's PATH. `Err(reason)` is
/// `unavailable` without running anything.
fn resolve_word(
    word: &str,
    cwd: &Path,
    checkout: &Path,
    venv_bin: Option<&Path>,
    tools: &Toolchain,
    path_fallback: bool,
    inherited_path: &str,
) -> Result<(PathBuf, Option<PathBuf>), String> {
    if word.contains('/') {
        let p = if Path::new(word).is_absolute() {
            PathBuf::from(word)
        } else {
            cwd.join(word)
        };
        if Path::new(word).is_absolute() && !p.starts_with(checkout) {
            return Err("unclassified_executable".into());
        }
        return Ok((p, None));
    }
    if let Some(bin) = venv_bin {
        let candidate = bin.join(word);
        if candidate.exists() {
            return Ok((candidate, None));
        }
    }
    if let Some(pin) = tools.for_word(word) {
        return Ok((pin.to_path_buf(), None));
    }
    if path_fallback {
        for dir in inherited_path.split(':').filter(|d| d.starts_with('/')) {
            let candidate = Path::new(dir).join(word);
            if candidate.is_file() && !candidate.starts_with(checkout) {
                let real = fs::canonicalize(&candidate).unwrap_or(candidate);
                let parent = real.parent().map(Path::to_path_buf);
                return Ok((real, parent));
            }
        }
        return Err("not_found".into());
    }
    Err("undeclared_project_tool".into())
}

// --- one verify ----------------------------------------------------------------------------

struct Bracket {
    head: String,
    tracked: String,
    security: String,
}

fn bracket(ctl: &Ctl, checkout: &Path, common: &Path) -> Option<Bracket> {
    let head = ctl.commit_of(checkout, "HEAD").ok()??;
    let status = ctl
        .observe(
            checkout,
            &["status", "--porcelain=v1", "-z", "--untracked-files=no"],
        )
        .ok()?;
    Some(Bracket {
        head,
        tracked: sha256_hex(&status),
        security: af_boundary::snapshot::security_digest(common),
    })
}

struct Provisioned {
    receipt: Value,
    ok: bool,
    venv_bin: Option<PathBuf>,
    path_fallback: bool,
    tools_used: Vec<&'static str>,
}

fn provision(
    sb: &Sandbox<'_>,
    stack: &StackProfile,
    tools: &Toolchain,
    base_env: &[(String, String)],
) -> Provisioned {
    let checkout = &sb.layout.checkout;
    let root = checkout.join(&stack.pin.provision_root);
    let lock = root.join("uv.lock");
    if fs::symlink_metadata(&lock).is_ok_and(|m| m.is_file()) {
        let (Some(uv), Some(python)) = (tools.get("uv"), tools.get("python")) else {
            return Provisioned {
                receipt: json!({"kind": "uv_lock", "result": "failed", "detail": "uv_or_python_unpinned"}),
                ok: false,
                venv_bin: None,
                path_fallback: false,
                tools_used: vec![],
            };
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
        let detail = match sb.run(&argv, &root, env, tools.dirs(), PROVISION_TIMEOUT_S) {
            Exec::Ran(o) if o.exit_code == Some(0) && !o.timed_out => None,
            Exec::Ran(o) => Some(format!(
                "uv sync exited {:?}{}: {}",
                o.exit_code,
                if o.timed_out { " (timed out)" } else { "" },
                kept(&o.stderr, &path_str(checkout)).trim()
            )),
            Exec::Unavailable(r) => Some(r),
        };
        let ok = detail.is_none();
        return Provisioned {
            receipt: json!({"kind": "uv_lock", "result": if ok { "ok" } else { "failed" },
                            "detail": detail}),
            ok,
            venv_bin: ok.then(|| root.join(".venv").join("bin")),
            path_fallback: false,
            tools_used: vec!["uv", "python"],
        };
    }
    if !stack.packages.is_empty() {
        let Some(python) = tools.get("python") else {
            return Provisioned {
                receipt: json!({"kind": "declared", "result": "failed", "detail": "python_unpinned"}),
                ok: false,
                venv_bin: None,
                path_fallback: true,
                tools_used: vec![],
            };
        };
        let cwd = checkout.join(&stack.pin.root);
        let prefix = format!("{}/", path_str(checkout));
        let mut outside = Vec::new();
        for package in &stack.packages {
            let argv: Vec<OsString> = vec![
                python.into(),
                "-c".into(),
                "import importlib, sys; m = importlib.import_module(sys.argv[1]); print(getattr(m, '__file__', None) or '')".into(),
                package.into(),
            ];
            let here = match sb.run(&argv, &cwd, base_env.to_vec(), tools.dirs(), 60) {
                Exec::Ran(o) if o.exit_code == Some(0) => {
                    let file = String::from_utf8_lossy(&o.stdout).trim().to_owned();
                    file.starts_with(&prefix)
                }
                _ => false,
            };
            if !here {
                outside.push(package.clone());
            }
        }
        let ok = outside.is_empty();
        return Provisioned {
            receipt: json!({"kind": "declared", "result": if ok { "ok" } else { "failed" },
                            "detail": if ok { Value::Null } else { json!({"not_in_checkout": outside}) }}),
            ok,
            venv_bin: None,
            path_fallback: true,
            tools_used: vec!["python"],
        };
    }
    Provisioned {
        receipt: json!({"kind": "none", "result": "ok", "detail": null}),
        ok: true,
        venv_bin: None,
        path_fallback: false,
        tools_used: vec![],
    }
}

struct GateRun {
    receipt: Value,
    required: bool,
    outcome: Outcome,
    cases: Vec<junit::Case>,
}

#[allow(clippy::too_many_arguments)]
fn run_gate(
    sb: &Sandbox<'_>,
    stack: &StackProfile,
    g: &Gate,
    prov: &Provisioned,
    tools: &Toolchain,
    base_env: &[(String, String)],
    inherited_path: &str,
    index: usize,
) -> GateRun {
    let checkout = &sb.layout.checkout;
    let root_text = path_str(checkout);
    let cwd = checkout.join(&stack.pin.root);
    let mut receipt = json!({
        "id": g.id, "argv": g.argv, "required": g.required, "phase": g.phase,
        "execution": g.execution, "cwd": rel_of(&stack.pin.root),
        "exit_code": null, "signal": null, "timed_out": false, "tests": null, "cases": [],
        "stdout": "", "stderr": "",
    });
    let unavailable = |receipt: &mut Value, reason: &str| {
        receipt["outcome"] = json!("unavailable");
        receipt["reason"] = json!(reason);
    };
    if !prov.ok {
        unavailable(&mut receipt, "provisioning_failed");
        return GateRun {
            receipt,
            required: g.required,
            outcome: Outcome::Unavailable,
            cases: vec![],
        };
    }
    let Some(word) = g.argv.first() else {
        unavailable(&mut receipt, "empty_command");
        return GateRun {
            receipt,
            required: g.required,
            outcome: Outcome::Unavailable,
            cases: vec![],
        };
    };
    let fallback = prov.path_fallback || !g.required;
    let (program, extra) = match resolve_word(
        word,
        &cwd,
        checkout,
        prov.venv_bin.as_deref(),
        tools,
        fallback,
        inherited_path,
    ) {
        Ok(found) => found,
        Err(reason) => {
            unavailable(&mut receipt, &reason);
            return GateRun {
                receipt,
                required: g.required,
                outcome: Outcome::Unavailable,
                cases: vec![],
            };
        }
    };
    let junit_path = sb.layout.junit.join(format!("{index}.xml"));
    let _ = fs::remove_file(&junit_path);
    let mut env = base_env.to_vec();
    if let Some(bin) = &prov.venv_bin {
        let path = venv_path(bin, tools);
        venv::put(&mut env, "PATH", path);
        if let Some(venv) = bin.parent() {
            venv::put(&mut env, "VIRTUAL_ENV", path_str(venv));
        }
    }
    venv::put(&mut env, "AF_VERIFY_JUNIT", path_str(&junit_path));
    venv::put(
        &mut env,
        "PYTEST_ADDOPTS",
        format!("--junitxml={}", path_str(&junit_path)),
    );
    let mut dirs = tools.dirs();
    if let Some(dir) = extra {
        dirs.push(dir);
    }
    let mut argv: Vec<OsString> = vec![program.into_os_string()];
    argv.extend(g.argv[1..].iter().map(OsString::from));
    receipt["env_keys"] = json!(env.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>());
    match sb.run(&argv, &cwd, env, dirs, g.timeout_s) {
        Exec::Unavailable(reason) => {
            unavailable(&mut receipt, &reason);
            GateRun {
                receipt,
                required: g.required,
                outcome: Outcome::Unavailable,
                cases: vec![],
            }
        }
        Exec::Ran(o) => {
            let cases = fs::read(&junit_path)
                .ok()
                .and_then(|b| junit::parse(&String::from_utf8_lossy(&b)));
            let (outcome, reason) = gate::classify(&observed_of(&o, cases.as_ref().map(Vec::len)));
            let cases = cases.unwrap_or_default();
            receipt["outcome"] = json!(outcome.name());
            receipt["reason"] = json!(reason);
            receipt["exit_code"] = json!(o.exit_code);
            receipt["signal"] = json!(o.signal);
            receipt["timed_out"] = json!(o.timed_out);
            receipt["tests"] = json!(fs::metadata(&junit_path).is_ok().then_some(cases.len()));
            receipt["cases"] = json!(
                cases
                    .iter()
                    .map(|c| json!({"name": c.name, "classname": c.classname, "outcome": c.outcome.name()}))
                    .collect::<Vec<_>>()
            );
            receipt["stdout"] = json!(kept(&o.stdout, &root_text));
            receipt["stderr"] = json!(kept(&o.stderr, &root_text));
            GateRun {
                receipt,
                required: g.required,
                outcome,
                cases,
            }
        }
    }
}

fn venv_path(bin: &Path, tools: &Toolchain) -> String {
    let mut parts = vec![path_str(bin)];
    parts.extend(tools.dirs().iter().map(|d| path_str(d)));
    parts.join(":")
}

struct StackRun {
    result: Outcome,
    reason: Option<String>,
    receipt: Value,
    cases: Vec<junit::Case>,
}

fn verify_once(
    sb: &Sandbox<'_>,
    ctl: &Ctl,
    common: &Path,
    sha: &str,
    stack: &StackProfile,
    tools: &Toolchain,
    inherited_path: &str,
) -> (StackRun, Vec<&'static str>) {
    let layout = sb.layout;
    for dir in [&layout.home, &layout.tmp, &layout.junit] {
        let _ = fs::create_dir_all(dir);
    }
    let base_path = tools
        .dirs()
        .iter()
        .map(|d| path_str(d))
        .collect::<Vec<_>>()
        .join(":");
    let scratch = venv::Scratch {
        home: path_str(&layout.home),
        tmp: path_str(&layout.tmp),
    };
    let base_env = venv::base(&sb.inherited, &scratch, &base_path);
    let before = bracket(ctl, &layout.checkout, common);
    let prov = provision(sb, stack, tools, &base_env);
    let gates: Vec<GateRun> = stack
        .gates
        .iter()
        .enumerate()
        .map(|(i, g)| run_gate(sb, stack, g, &prov, tools, &base_env, inherited_path, i))
        .collect();
    let after = bracket(ctl, &layout.checkout, common);
    let pairs: Vec<(bool, Outcome)> = gates.iter().map(|g| (g.required, g.outcome)).collect();
    let (mut result, reason) = gate::aggregate(&pairs);
    let mut reason = reason.map(str::to_owned);
    match (&before, &after) {
        (Some(b), Some(a)) => {
            if b.security != a.security {
                result = Outcome::Error;
                reason = Some("metadata_changed".into());
            } else if b.head != sha || a.head != sha || b.tracked != a.tracked {
                result = Outcome::Error;
                reason = Some("checkout_changed".into());
            }
        }
        _ => {
            result = Outcome::Error;
            reason = Some("checkout_unobservable".into());
        }
    }
    let invalid = matches!(
        reason.as_deref(),
        Some("metadata_changed" | "checkout_changed")
    );
    let cases: Vec<junit::Case> = gates.iter().flat_map(|g| g.cases.clone()).collect();
    let env_keys = gates
        .iter()
        .find_map(|g| g.receipt.get("env_keys").cloned())
        .unwrap_or_else(|| json!(base_env.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()));
    let receipt = json!({
        "sha": sha, "stack_id": stack.pin.id, "root": rel_of(&stack.pin.root),
        "provisioning": prov.receipt, "env_keys": env_keys,
        "result": if invalid { "invalid" } else { result.name() }, "reason": reason,
        "gates": gates.iter().map(|g| {
            let mut r = g.receipt.clone();
            if let Some(o) = r.as_object_mut() { o.remove("env_keys"); }
            r
        }).collect::<Vec<_>>(),
    });
    let tools_used = prov.tools_used.clone();
    (
        StackRun {
            result,
            reason,
            receipt,
            cases,
        },
        tools_used,
    )
}

fn result_name(run: &StackRun) -> &'static str {
    match run.reason.as_deref() {
        Some("metadata_changed" | "checkout_changed") => "invalid",
        _ => run.result.name(),
    }
}

fn verify_payload(
    sha: &str,
    stack: &str,
    result: &str,
    reason: Option<&str>,
    flaky: bool,
    rerun: Option<u64>,
) -> Value {
    json!({"sha": sha, "tree_hash": sha, "result": result, "reason": reason,
           "stack_id": stack, "flaky": flaky, "rerun_seq": rerun})
}

/// What `continue` needs back.
pub struct Context<'a> {
    pub dir: &'a RunDir,
    pub run: &'a str,
    pub leader: &'a Path,
    pub common: &'a Path,
    pub ctl: &'a Ctl,
    pub record: &'a KitRecord,
    /// Parents whose host configuration names must not resolve into the
    /// writable set (HOME, leader, int ws).
    pub protect: Vec<PathBuf>,
}

/// `Ok(false)`: the pinned profile copy is missing or not the pinned one
/// (`bundle_invalid`); nothing was recorded.
pub fn run(
    cx: &Context<'_>,
    records: &[Record],
    sha: &str,
    stacks: &[String],
) -> Result<bool, Fail> {
    let pins = pinned_stacks(records);
    let mut profiles = Vec::new();
    for id in stacks {
        let Some(pin) = pins.iter().find(|p| &p.id == id) else {
            return Ok(false);
        };
        let Some(profile) = stack_profile(cx.dir, pin) else {
            return Ok(false);
        };
        profiles.push(profile);
    }
    let rerun_on_fail = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::PolicyPinned(l) => Some(l.verify.rerun_on_fail),
            _ => None,
        })
        .unwrap_or(0);
    let tools = Toolchain::of(cx.record);
    let inherited: Vec<(String, String)> = std::env::vars().collect();
    let inherited_path = std::env::var("PATH").unwrap_or_default();
    let backend = af_sandbox::probe();
    let view = af_sandbox::system_view();
    let state_root =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process())
            .map_err(|e| (format!("state root: {e}"), 1))?;
    for stack in &profiles {
        let pre = append(
            cx.dir,
            cx.run,
            vec![rec(
                "evidence.verify",
                verify_payload(sha, &stack.pin.id, "incomplete", None, false, None),
            )],
            None,
        )?;
        let seq = pre[0];
        // The checkout lives under the user state root, not under
        // `<common>/agent-flow/`: below the leader every ancestor-walking
        // tool (uv workspace discovery, pytest rootdir) would reach the
        // leader's own project files (#320; reported as a §7.1 deviation).
        let base = state_root.join("verify").join(cx.run).join(seq.to_string());
        let layout = Layout {
            checkout: base.join(format!("v{seq}")),
            scratch: base.join("scratch"),
            home: base.join("scratch"),
            tmp: base.join("scratch").join("tmp"),
            cache: cx.common.join("agent-flow").join("cache").join(cx.run),
            junit: base.join("scratch").join("junit"),
        };
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&layout.scratch)
            .and_then(|()| fs::create_dir_all(&layout.cache))
            .map_err(|e| (format!("cannot prepare the verify directory: {e}"), 1))?;
        let checkout_text = path_str(&layout.checkout);
        let added = cx.ctl.mutate(
            cx.leader,
            &["worktree", "add", "--detach", &checkout_text, sha],
        );
        let canonical = fs::canonicalize(&layout.checkout).unwrap_or(layout.checkout.clone());
        let layout = Layout {
            checkout: canonical,
            ..layout
        };
        let sb = Sandbox {
            backend,
            view: view.clone(),
            layout: &layout,
            protect: cx.protect.clone(),
            inherited: inherited.clone(),
        };
        let outcome = match added {
            Err(e) => {
                let receipt = json!({"sha": sha, "stack_id": stack.pin.id, "root": rel_of(&stack.pin.root),
                                     "provisioning": null, "env_keys": [], "result": "error",
                                     "reason": "checkout_failed", "detail": e.to_string(), "gates": []});
                let body = af_core::ledger::canonical(&receipt);
                append(
                    cx.dir,
                    cx.run,
                    vec![rec(
                        "evidence.verify",
                        verify_payload(
                            sha,
                            &stack.pin.id,
                            "error",
                            Some("checkout_failed"),
                            false,
                            None,
                        ),
                    )],
                    Some((0, body)),
                )?;
                let _ = fs::remove_dir_all(&base);
                continue;
            }
            Ok(_) => {
                let (first, mut used) =
                    verify_once(&sb, cx.ctl, cx.common, sha, stack, &tools, &inherited_path);
                let mut out = vec![first];
                if out[0].result == Outcome::Fail && result_name(&out[0]) == "fail" {
                    for _ in 0..rerun_on_fail {
                        let (again, more) = verify_once(
                            &sb,
                            cx.ctl,
                            cx.common,
                            sha,
                            stack,
                            &tools,
                            &inherited_path,
                        );
                        used.extend(more);
                        out.push(again);
                    }
                }
                (out, used)
            }
        };
        let (runs, used) = outcome;
        let _ = cx.ctl.mutate(
            cx.leader,
            &["worktree", "remove", "--force", &path_str(&layout.checkout)],
        );
        let _ = fs::remove_dir_all(&base);
        let first = &runs[0];
        let first_name = result_name(first);
        let mut cases = first.cases.clone();
        if runs.len() == 1 {
            append(
                cx.dir,
                cx.run,
                vec![rec(
                    "evidence.verify",
                    verify_payload(
                        sha,
                        &stack.pin.id,
                        first_name,
                        first.reason.as_deref(),
                        false,
                        None,
                    ),
                )],
                Some((0, af_core::ledger::canonical(&first.receipt))),
            )?;
        } else {
            // A `fail` re-run: the first result, then the final record; a
            // differing re-run makes it flaky and the key stays `fail`.
            let seqs = append(
                cx.dir,
                cx.run,
                vec![rec(
                    "evidence.verify",
                    verify_payload(
                        sha,
                        &stack.pin.id,
                        "fail",
                        first.reason.as_deref(),
                        false,
                        None,
                    ),
                )],
                Some((0, af_core::ledger::canonical(&first.receipt))),
            )?;
            let flaky = runs[1..].iter().any(|r| result_name(r) != "fail");
            let last = runs.last().expect("re-run");
            let mut receipt = last.receipt.clone();
            receipt["result"] = json!("fail");
            receipt["flaky"] = json!(flaky);
            receipt["reruns"] = json!(runs[1..].iter().map(result_name).collect::<Vec<_>>());
            if !flaky {
                cases = last.cases.clone();
            }
            append(
                cx.dir,
                cx.run,
                vec![rec(
                    "evidence.verify",
                    verify_payload(
                        sha,
                        &stack.pin.id,
                        "fail",
                        first.reason.as_deref(),
                        flaky,
                        Some(seqs[0]),
                    ),
                )],
                Some((0, af_core::ledger::canonical(&receipt))),
            )?;
        }
        let settled = matches!(first_name, "green" | "fail");
        let mut facts = toolchain_facts(records, &tools, &used);
        if settled {
            facts.extend(spec_facts(cx, records, sha, &cases));
        }
        if !facts.is_empty() {
            append(cx.dir, cx.run, facts, None)?;
        }
    }
    Ok(true)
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
        let Some(path) = tools.get(name) else {
            continue;
        };
        let digest = fs::read(path).map_or_else(|_| String::new(), |b| sha256_hex(&b));
        let path = path_str(path);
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
