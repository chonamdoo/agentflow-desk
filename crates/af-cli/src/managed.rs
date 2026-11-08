//! Bounded managed worker CLI (§7.1a): one task, one generation, one child.
//! The original supervisor is the only writer of a stop receipt. An absent
//! receipt never becomes collection permission because a PID disappeared.
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_core::ledger::{Record, sha256_hex};
use af_core::record::{ManagedAllocated, Payload};
use af_git::task::journal::{
    self, Intent, Journal, LaunchClaim, LaunchOwner, Preparation, Process, Request,
};
use af_git::task::{Allocation, Git, ImportGuard, Limits, PublicationError};
use af_install::kitjson::{Installed, KitRecord};
use af_sandbox::supervise;
use serde_json::{Value, json};

use crate::gitctl::Ctl;
use crate::lifecycle;
use crate::store::{RunDir, RunLock};
use crate::{VERSION, interp, line, runsel, start, verify};

type Fail = (String, u8);
type Outcome = Result<(String, u8), Fail>;
const BOUNDS: Limits = Limits {
    bytes: 64 * 1024 * 1024,
    files: 32_768,
};

#[derive(Debug)]
pub enum Options {
    Launch { run: String, provider: String },
    Collect { run: String },
    Cancel { run: String, task: Option<String> },
}
fn pairs<'a>(args: &'a [&'a str], keys: &[&str]) -> Option<Vec<(&'a str, &'a str)>> {
    if !args.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::new();
    for chunk in args.chunks_exact(2) {
        if !keys.contains(&chunk[0]) || out.iter().any(|(k, _)| *k == chunk[0]) {
            return None;
        }
        out.push((chunk[0], chunk[1]));
    }
    Some(out)
}
pub fn parse_run(args: &[&str]) -> Option<Options> {
    if let ["--collect", "--run", run] | ["--run", run, "--collect"] = args {
        return runsel::is_uuidv7(run).then(|| Options::Collect { run: (*run).into() });
    }
    let p = pairs(args, &["--run", "--provider"])?;
    let get = |key| p.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    let run = get("--run")?;
    let provider = get("--provider")?;
    (runsel::is_uuidv7(run) && matches!(provider, "claude" | "codex")).then(|| Options::Launch {
        run: run.into(),
        provider: provider.into(),
    })
}
pub fn parse_cancel(args: &[&str]) -> Option<Options> {
    if let ["--run", run, "--all"] | ["--all", "--run", run] = args {
        return runsel::is_uuidv7(run).then(|| Options::Cancel {
            run: (*run).into(),
            task: None,
        });
    }
    let p = pairs(args, &["--run", "--task"])?;
    let run = p.iter().find(|(k, _)| *k == "--run")?.1;
    let task = p.iter().find(|(k, _)| *k == "--task")?.1;
    runsel::is_uuidv7(run).then(|| Options::Cancel {
        run: run.into(),
        task: Some(task.into()),
    })
}
fn fail(message: impl Into<String>) -> Fail {
    (message.into(), 2)
}
fn io_fail(error: impl std::fmt::Display) -> Fail {
    fail(format!("managed worker: {error}"))
}
fn unknown() -> Fail {
    fail(
        "managed worker unknown_unresolved: stop/result authority is unproven; generation preserved; status or abort (abort is not stop/cleanup proof)",
    )
}
pub fn enabled(records: &[Record]) -> bool {
    records
        .iter()
        .any(|r| matches!(&r.payload, Payload::RunCreated(c) if c.managed_worker == Some(true)))
}
fn allocated(records: &[Record]) -> Option<(&str, &ManagedAllocated)> {
    records.iter().find_map(|r| match &r.payload {
        Payload::ManagedAllocated(a) => r.task.as_deref().map(|t| (t, a)),
        _ => None,
    })
}
fn applied(records: &[Record]) -> bool {
    records
        .iter()
        .any(|r| matches!(r.payload, Payload::ManagedApplied(_)))
}
fn cancelled(records: &[Record], task: &str, attempt: u64) -> bool {
    records.iter().any(|r| matches!(&r.payload, Payload::AttemptCancelled(c) if c.task == task && c.attempt == attempt))
}
fn rec(kind: &str, payload: Value, task: &str, attempt: u64) -> serde_json::Map<String, Value> {
    start::record(
        kind,
        payload,
        start::controller_actor(),
        Some(task),
        Some(attempt),
    )
}
struct Context {
    w: lifecycle::Where,
    run: String,
    dir: RunDir,
    root: PathBuf,
    ctl: Ctl,
    kit: KitRecord,
}
impl Context {
    fn open(run: &str) -> Result<Self, Fail> {
        let w = lifecycle::here()?;
        let views = runsel::all(&w.leader, &w.common);
        lifecycle::refuse_foreign(&w, &views, run)?;
        let dir = lifecycle::open_run(&w.common, run)?;
        let Installed::Present(kit) = af_install::self_installation()
            .ok_or_else(|| fail("managed worker requires the installed kit"))?
        else {
            return Err(fail("managed worker requires a verified installation"));
        };
        let ctl = Ctl::from_record(&kit, &w.common).ok_or_else(|| fail("pinned Git required"))?;
        let root = w.common.join("agent-flow/runs").join(run);
        Ok(Self {
            w,
            run: run.into(),
            dir,
            root,
            ctl,
            kit,
        })
    }
    fn read(&self) -> Result<Vec<Record>, Fail> {
        let records = verify::read_locked(&self.dir, &self.run)?;
        if !enabled(&records) {
            return Err(fail(
                "run was not started with --managed; existing runs cannot be converted",
            ));
        }
        if lifecycle::pinned_kit(&records).as_deref() != Some(VERSION) {
            return Err(fail("managed run kit mismatch"));
        }
        Ok(records)
    }
    fn append(
        &self,
        lock: &RunLock,
        kind: &str,
        value: Value,
        task: &str,
        attempt: u64,
    ) -> Result<(), Fail> {
        verify::append_held(
            &self.dir,
            lock,
            &self.run,
            vec![rec(kind, value, task, attempt)],
            &[],
        )?;
        Ok(())
    }
    fn git(&self) -> Result<Git, Fail> {
        Git::new(self.ctl.path.clone(), Duration::from_secs(60)).map_err(io_fail)
    }
}

/// Reuses the existing handoff/decision collector under this run lock.
struct CollectionLedger<'a> {
    cx: &'a Context,
    lock: &'a RunLock,
    records: Vec<Record>,
}
impl interp::Ledger for CollectionLedger<'_> {
    fn records(&self) -> &[Record] {
        &self.records
    }
    fn push(&mut self, record: serde_json::Map<String, Value>) -> Result<u64, Fail> {
        let seq = verify::append_held(&self.cx.dir, self.lock, &self.cx.run, vec![record], &[])?[0];
        self.records = self.cx.read()?;
        Ok(seq)
    }
    fn write(&self, subdir: &str, name: &str, bytes: &[u8]) -> Result<(), Fail> {
        self.cx
            .dir
            .write_in(self.lock, subdir, name, bytes)
            .map_err(io_fail)
    }
}

/// Confirm that PID numbers in /proc have the caller's namespace meaning.
#[cfg(target_os = "linux")]
fn namespace() -> Result<(u64, u64), Fail> {
    let stat = fs::read_to_string("/proc/self/stat").map_err(io_fail)?;
    if stat
        .split_whitespace()
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        != Some(std::process::id())
    {
        return Err(fail(
            "managed worker requires /proc in the current PID namespace",
        ));
    }
    let meta = fs::metadata("/proc/self/ns/pid").map_err(io_fail)?;
    Ok((meta.dev(), meta.ino()))
}
#[cfg(not(target_os = "linux"))]
fn namespace() -> Result<(u64, u64), Fail> {
    Err(fail(
        "managed CLI currently requires Linux Landlock ABI >=6",
    ))
}

/// Read all components without following links; all task side inputs are bounded.
fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>, Fail> {
    bounded_as(path, limit, false)
}
fn bounded_as(path: &Path, limit: u64, root_tool: bool) -> Result<Vec<u8>, Fail> {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = rustix::fs::open("/", flags, Mode::empty()).map_err(io_fail)?;
    let parts: Vec<_> = path.components().collect();
    for (i, part) in parts.iter().enumerate().skip(1) {
        let std::path::Component::Normal(name) = part else {
            return Err(fail("noncanonical managed input"));
        };
        if i + 1 == parts.len() {
            let file = fs::File::from(
                rustix::fs::openat(
                    &fd,
                    *name,
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map_err(io_fail)?,
            );
            let meta = file.metadata().map_err(io_fail)?;
            if !meta.is_file()
                || meta.nlink() != 1
                || (meta.uid() != rustix::process::getuid().as_raw()
                    && !(root_tool && meta.uid() == 0))
                || meta.len() > limit
            {
                return Err(fail("unsafe or oversized managed input"));
            }
            let mut out = Vec::new();
            file.take(limit + 1)
                .read_to_end(&mut out)
                .map_err(io_fail)?;
            if out.len() as u64 > limit {
                return Err(fail("oversized managed input"));
            }
            return Ok(out);
        }
        fd = rustix::fs::openat(&fd, *name, flags, Mode::empty()).map_err(io_fail)?;
    }
    Err(fail("managed input is not a file"))
}
fn snapshot(parent: &Path) -> Result<(Intent, Allocation, String), Fail> {
    let base = parent.join(journal::MANAGED_JOURNAL);
    let intent: Intent = serde_json::from_slice(&bounded(&base.join("intent.json"), 256 * 1024)?)
        .map_err(io_fail)?;
    let bytes = bounded(&base.join("manifest.json"), 256 * 1024)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(io_fail)?;
    let allocation: Allocation =
        serde_json::from_value(value["allocation"].clone()).map_err(io_fail)?;
    Ok((intent, allocation, sha256_hex(&bytes)))
}
fn matching_snapshot(a: &ManagedAllocated) -> Result<(Intent, Allocation), Fail> {
    let parent = Path::new(&a.path).parent().ok_or_else(unknown)?;
    let (intent, allocation, digest) = snapshot(parent)?;
    if digest != a.manifest_digest
        || allocation.path != Path::new(&a.path)
        || allocation.base != a.base_oid
        || allocation.branch != a.task_ref
    {
        return Err(unknown());
    }
    Ok((intent, allocation))
}
fn binding(records: &[Record], invocation: &str, attempt: u64, sha: &str) -> Value {
    let spec = af_core::next::spec_latest(records).map(|(rev, _)| rev);
    let plan = records.iter().rev().find_map(|r| match &r.payload {
        Payload::PlanValidated(p) => Some(p.rev),
        _ => None,
    });
    json!({"invocation": invocation, "attempt": attempt, "spec_rev": spec, "plan_rev": plan, "sha": sha})
}
fn check_current(records: &[Record], task: &str, a: &ManagedAllocated) -> Result<(), Fail> {
    if runsel::ended(records)
        || cancelled(records, task, a.attempt)
        || records
            .iter()
            .any(|r| r.attempt == Some(a.attempt) && matches!(r.payload, Payload::TaskFailed(_)))
    {
        return Err(unknown());
    }
    let state = af_core::next::fold(records);
    if state.active().is_none_or(|i| i.id != a.invocation) {
        return Err(unknown());
    }
    let latest = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::AttemptReserved(v) => Some(v),
            _ => None,
        })
        .ok_or_else(unknown)?;
    if latest.task != task || latest.attempt != a.attempt {
        return Err(unknown());
    }
    // No revision is adopted across a worker's launch binding.
    let launch = records
        .iter()
        .find(|r| matches!(r.payload, Payload::ManagedAllocated(_)))
        .ok_or_else(unknown)?;
    if records.iter().any(|r| {
        r.seq > launch.seq
            && matches!(
                r.payload,
                Payload::PlanValidated(_) | Payload::SpecDeltaConfirmed(_)
            )
    }) {
        return Err(unknown());
    }
    Ok(())
}

fn launch(cx: &Context, provider: &str) -> Outcome {
    let backend = af_sandbox::probe();
    if !matches!(backend, af_sandbox::Backend::Landlock { abi } if abi >= 6) {
        return Err(fail(
            "managed worker unavailable: real Linux Landlock ABI >=6 required; no unconfined fallback",
        ));
    }
    let ns = namespace()?;
    let lock = cx.dir.lock().map_err(io_fail)?;
    let records = cx.read()?;
    if allocated(&records).is_some() || runsel::ended(&records) {
        return Err(fail(
            "managed generation already allocated; never re-spawn it; use --collect or status",
        ));
    }
    let state = af_core::next::fold(&records);
    if state.decide() != af_core::Decision::Spawn {
        return Err(fail(
            "managed worker waits for trusted SPEC, a single-task plan and the work invocation; use continue",
        ));
    }
    let inv = state.active().ok_or_else(unknown)?.id.clone();
    let plan = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::PlanValidated(p) => Some(p),
            _ => None,
        })
        .ok_or_else(unknown)?;
    let attempt = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::AttemptReserved(a) => Some(a),
            _ => None,
        })
        .ok_or_else(unknown)?;
    if plan.tasks.len() != 1 || plan.tasks[0].task_id != attempt.task {
        return Err(fail(
            "managed first unit requires exactly one task matching the reserved attempt",
        ));
    }
    let task = attempt.task.clone();
    let n = attempt.attempt;
    let model = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::RunCreated(c) => c
                .providers
                .iter()
                .find(|p| p.role == "worker")
                .map(|p| p.model.clone()),
            _ => None,
        })
        .ok_or_else(|| fail("managed worker requires start --model worker=<model>"))?;
    let model = if let Some((pinned_provider, full)) = model.split_once(':') {
        if pinned_provider != provider {
            return Err(fail("managed provider does not match start model pin"));
        }
        full.to_owned()
    } else {
        if provider != "claude" || !model.starts_with("claude-") {
            return Err(fail("managed provider does not match start model pin"));
        }
        model
    };
    let pin = cx
        .kit
        .value
        .get("providers")
        .and_then(|v| v.get(provider))
        .filter(|v| v.is_object())
        .ok_or_else(|| fail("worker provider is not pinned at install"))?;
    let field = |name: &str| {
        pin.get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| fail("incomplete provider pin"))
    };
    let provider_path = field("path")?;
    let provider_version = field("version")?;
    let provider_digest = field("sha256")?;
    for value in [&provider_path, &provider_version, &model] {
        if af_core::secret::secret_shaped(value).is_some() {
            return Err(fail(
                "secret_shaped provider provenance rejected before allocation",
            ));
        }
    }
    if sha256_hex(&bounded_as(
        Path::new(&provider_path),
        128 * 1024 * 1024,
        true,
    )?) != provider_digest
    {
        return Err(fail(
            "provider digest changed; reinstall when no run is active",
        ));
    }
    let (_, integration, _, _) = runsel::integration_ws(&records).ok_or_else(unknown)?;
    let expected = String::from_utf8(
        cx.ctl
            .observe(&integration, &["rev-parse", "HEAD"])
            .map_err(io_fail)?,
    )
    .map_err(io_fail)?
    .trim()
    .to_owned();
    let budget = state
        .policy()
        .and_then(|p| p.limits.controller_budget.clone());
    af_core::budget::admission(&records, budget.as_ref(), 1)
        .map_err(|_| fail("managed worker budget admission refused"))?;
    let reserved = budget.as_ref().and_then(af_core::budget::reservation_usd);
    let parent = integration
        .parent()
        .ok_or_else(unknown)?
        .join(format!("task-{}-{}-g1", cx.run, task));
    match fs::create_dir(&parent) {
        Ok(()) => {
            fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).map_err(io_fail)?
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io_fail(e)),
    }
    let journal_path = parent.join(journal::MANAGED_JOURNAL);
    match fs::create_dir(&journal_path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io_fail(e)),
    }
    let journal = Journal::open(&journal_path).map_err(io_fail)?;
    let request = Request {
        common: cx.w.common.clone(),
        parent: parent.clone(),
        name: "checkout".into(),
        generation: 1,
        base: expected.clone(),
        branch: format!("refs/heads/af/{}/{task}/head", cx.run),
        limits: BOUNDS,
    };
    let intent = journal.begin(request).map_err(io_fail)?;
    let Preparation::Ready(allocation) = journal.prepare(&cx.git()?, &intent).map_err(io_fail)?
    else {
        return Err(unknown());
    };
    journal.publish(&intent, &allocation).map_err(io_fail)?;
    if journal
        .launch_owner(&intent, &allocation)
        .map_err(io_fail)?
        .is_some()
    {
        return Err(unknown());
    }
    let (_, _, digest) = snapshot(&parent)?;
    let a = ManagedAllocated {
        generation: 1,
        invocation: inv.clone(),
        attempt: n,
        path: allocation.path.display().to_string(),
        base_oid: expected.clone(),
        task_ref: allocation.branch.clone(),
        expected_integration: expected.clone(),
        manifest_digest: digest,
    };
    cx.append(
        &lock,
        "managed.allocated",
        serde_json::to_value(&a).map_err(io_fail)?,
        &task,
        n,
    )?;
    for name in ["home", "scratch"] {
        fs::create_dir(parent.join(name)).map_err(io_fail)?;
    }
    let render = interp::render_now(&cx.dir, &cx.run, &state, &cx.root)
        .ok_or_else(|| fail("managed render unavailable"))?;
    let mut suffix = render.suffix.clone();
    suffix.push_str(&format!("\nManaged task checkout: {}. Commit exact work history in its private Git. Leave a schema-1 final handoff at .agent-flow-scratch/handoff.json with binding {} (replace sha with the exact final commit), objective and open_decisions: []. This first unit does not support open decisions. The handoff is a candidate, never completion evidence. No external server or host broker is supported.\n", allocation.path.display(), binding(&records, &inv, n, &expected)));
    let prefix_name = "managed-prefix.md";
    let suffix_name = "managed-suffix.md";
    cx.dir
        .write_in(&lock, "render", prefix_name, render.prefix.as_bytes())
        .map_err(io_fail)?;
    cx.dir
        .write_in(&lock, "render", suffix_name, suffix.as_bytes())
        .map_err(io_fail)?;
    let prefix = cx.root.join("render").join(prefix_name);
    let suffix_path = cx.root.join("render").join(suffix_name);
    let reviewer = af_review::launch::Reviewer {
        provider: provider.into(),
        model: Some(model.clone()),
        effort: None,
    };
    // Reuse the pinned provider adapters and their isolation/fallback policy.
    let mut args = af_review::launch::argv(
        &reviewer,
        &a.path,
        &prefix.display().to_string(),
        &suffix_path.display().to_string(),
    );
    if provider == "claude"
        && let Some(at) = args.iter().position(|s| s == "--permission-mode")
    {
        args[at + 1] = "acceptEdits".into();
    }
    // Worker first message is carried directly; the prefix follows the
    // existing provider's declared placement, never a model-chosen path.
    if let Some(last) = args.last_mut() {
        *last = if provider == "codex" {
            format!(
                "Read and follow the stable instructions in {} before working.\n{}",
                prefix.display(),
                suffix
            )
        } else {
            suffix.clone()
        };
    }
    if provider == "claude"
        && let Some(cap) = reserved
    {
        args.splice(0..0, ["--max-budget-usd".into(), format!("{cap:.6}")]);
    }
    let combined = format!("{}{}", render.prefix, suffix);
    cx.dir
        .write_in(&lock, "render", "managed.md", combined.as_bytes())
        .map_err(io_fail)?;
    let bundle = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::BundlePinned(b) => Some(b),
            _ => None,
        })
        .ok_or_else(unknown)?;
    let inv_path = state.active().ok_or_else(unknown)?.path.clone();
    let prompt_ref = state
        .graph()
        .and_then(|g| {
            g.node(&inv_path)
                .and_then(|n| n.param_str("prompt_ref"))
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let skills: Vec<Value> = bundle.skills_placements.get(&inv_path).into_iter().flatten().map(|(name, sha, _, _)| {
        let pin = bundle.skills.get(name);
        let mut skill = json!({"name": name, "sha256": sha, "bytes": pin.map_or(0, |p| p.bytes + p.inject.iter().map(|f| f.bytes).sum::<u64>()), "cause": pin.and_then(|p| p.attached_to.iter().find(|a| a.path == inv_path).map(|a| a.cause.clone())).unwrap_or_else(|| "graph".into())});
        if bundle.skills_form.get(&inv_path).is_some_and(|f| f == "index") { skill["form"] = json!("index"); }
        skill
    }).collect();
    let used: u64 = skills.iter().filter_map(|v| v["bytes"].as_u64()).sum();
    let estimated = af_core::render::est_tokens(combined.len());
    if state.policy().is_some_and(|p| {
        p.limits
            .render
            .as_ref()
            .is_some_and(|r| estimated > r.max_tokens)
    }) {
        return Err(fail("managed render_overflow; no worker launched"));
    }
    let (placement, channel, delivery, _) = af_review::launch::delivery(provider);
    cx.append(&lock, "render.emitted", json!({"invocation": inv, "attempt": n, "role": "worker", "render_digest": sha256_hex(combined.as_bytes()), "prefix_digest": sha256_hex(render.prefix.as_bytes()), "suffix_digest": sha256_hex(suffix.as_bytes()), "prefix_bytes": render.prefix.len(), "suffix_bytes": suffix.len(), "est_tokens": estimated, "placement": placement, "delivery": delivery, "channel": channel, "suffix_delivery": "guaranteed", "render_ref": {"path": format!("runs/{}/render/managed.md", cx.run), "sha256": sha256_hex(combined.as_bytes())}, "prompt_ref": {"ref": prompt_ref, "sha256": bundle.graph.prompts.get(&prompt_ref)}, "skills": skills, "budget": {"per_node_max": 131072, "used": used, "over": used > 131072}, "truncated": [], "kit_version": VERSION}), &task, n)?;
    if af_core::secret::argv_secret(&args).is_some() {
        return Err(fail("secret_shaped managed argv rejected before launch"));
    }
    let argv_digest = sha256_hex(&serde_json::to_vec(&args).map_err(io_fail)?);
    let mut call = json!({"call_id": start::nonce().map_err(io_fail)?, "kind": "worker", "model_requested": model, "model_observed": null, "kit_version": VERSION, "status": "incomplete", "attempt": n, "node_invocation": inv, "started": crate::now_rfc3339(), "ended": null, "usd": null});
    if let Some(v) = reserved {
        call["reserved_usd"] = json!(v);
    }
    let paths = af_sandbox::ManagedWorkerPaths {
        checkout: allocation.path.clone(),
        provider_home: parent.join("home"),
        scratch: parent.join("scratch"),
        toolchain_dirs: vec![],
        input_files: vec![
            PathBuf::from(&provider_path),
            prefix.clone(),
            suffix_path.clone(),
        ],
        protection: af_sandbox::ManagedProtection {
            controller_common: cx.w.common.clone(),
            controller_runtime: cx.w.common.join("agent-flow"),
            controller_kit: cx.w.common.join("agent-flow/kit"),
            leader: cx.w.leader.clone(),
            integration: integration.clone(),
            allocation_journal: journal_path,
            peer_provider_homes: vec![],
        },
    };
    let mut profile =
        af_sandbox::managed_worker_profile(&paths, &af_sandbox::system_view()).map_err(io_fail)?;
    profile.env.push((
        "AF_MANAGED_BINDING".into(),
        binding(&records, &inv, n, &expected).to_string(),
    ));
    for key in af_review::launch::auth_env(provider) {
        if let Ok(value) = std::env::var(key) {
            profile.env.push(((*key).into(), value));
        }
    }
    let mut argv: Vec<OsString> = vec![provider_path.clone().into()];
    argv.extend(args.iter().map(OsString::from));
    drop(lock);
    supervise::interrupt_handlers(true);
    let outcome = af_sandbox::execute_admitted(
        backend,
        &profile,
        &[],
        &argv,
        supervise::Limits {
            timeout: Duration::from_secs(3600),
            grace: Duration::from_secs(1),
            output_limit: 1024 * 1024,
        },
        &mut |id| {
            let lock = cx.dir.lock().map_err(|e| io::Error::other(e.to_string()))?;
            let records = cx.read().map_err(|e| io::Error::other(e.0))?;
            check_current(&records, &task, &a).map_err(|e| io::Error::other(e.0))?;
            let me = std::process::id();
            let start = supervise::start_time_of(me)
                .ok_or_else(|| io::Error::other("supervisor start time unavailable"))?;
            let owner = LaunchOwner {
                boot_epoch: id.boot_epoch.to_string(),
                attempt: n,
                invocation: inv.clone(),
                supervisor: Process {
                    pid: me,
                    start_time: start,
                    pgid: rustix::process::getpgrp()
                        .as_raw_nonzero()
                        .get()
                        .try_into()
                        .map_err(io::Error::other)?,
                },
                child: Process {
                    pid: id.pid,
                    start_time: id.start_time,
                    pgid: id.pgid,
                },
            };
            if journal
                .claim_launch(&intent, &allocation, owner)
                .map_err(io::Error::other)?
                != LaunchClaim::Granted
            {
                return Err(io::Error::other("generation already launched"));
            }
            let started = json!({"generation": 1, "invocation": inv, "attempt": n, "provider": provider, "model_requested": model, "provider_path": provider_path, "provider_version": provider_version, "provider_digest": provider_digest, "argv_digest": argv_digest, "boot_epoch": id.boot_epoch.to_string(), "namespace_dev": ns.0, "namespace_ino": ns.1, "supervisor_pid": me, "supervisor_start": start});
            let facts = vec![
                rec("managed.started", started, &task, n),
                rec(
                    "worker.started",
                    json!({"kind": "spawned", "pid": id.pid, "start_time": id.start_time, "pgid": id.pgid}),
                    &task,
                    n,
                ),
                rec("cost.call", call.clone(), &task, n),
            ];
            verify::append_held(&cx.dir, &lock, &cx.run, facts, &[])
                .map_err(|e| io::Error::other(e.0))?;
            cx.dir.confirm_durable(&lock)?;
            Ok(())
        },
    );
    supervise::interrupt_handlers(false);
    drop(journal);
    let outcome = outcome.map_err(|_| unknown())?;
    let lock = cx.dir.lock().map_err(io_fail)?;
    let records = cx.read()?;
    if runsel::ended(&records) {
        return Err(unknown());
    }
    let quiescent = outcome.quiescent && !outcome.unreaped && namespace()? == ns;
    cx.append(&lock, "managed.stopped", json!({"generation": 1, "invocation": inv, "attempt": n, "quiescent": quiescent, "exit_code": outcome.exit_code, "signal": outcome.signal, "interrupted": outcome.interrupted, "timed_out": outcome.timed_out, "escaped": outcome.escaped, "output_truncated": outcome.output_truncated, "spawn_errno": outcome.spawn_errno}), &task, n)?;
    let usage = (provider == "claude")
        .then(|| af_review::usage::claude_json(&outcome.stdout))
        .flatten();
    call["status"] = json!("unobserved");
    call["ended"] = json!(crate::now_rfc3339());
    if let Some(u) = usage {
        call["status"] = json!("observed");
        call["model_observed"] = json!(u.model);
        call["usd"] = json!(u.usd);
        call["input_tokens"] = json!(u.input_tokens);
        call["cache_creation_input_tokens"] = json!(u.cache_creation_input_tokens);
        call["cache_read_input_tokens"] = json!(u.cache_read_input_tokens);
        call["output_tokens"] = json!(u.output_tokens);
    } else if provider == "codex"
        && let Some(total) = af_review::usage::codex_total_tokens(&outcome.stderr)
    {
        call["status"] = json!("observed");
        call["total_tokens"] = json!(total);
    }
    let end = match (outcome.exit_code, outcome.signal) {
        (Some(code), _) => af_host::collect::ProcessEnd::Exited(i64::from(code)),
        (_, Some(sig)) => af_host::collect::ProcessEnd::Signaled(sig),
        _ => af_host::collect::ProcessEnd::Unobserved,
    };
    let host = if provider == "claude" {
        af_host::Host::Claude
    } else {
        af_host::Host::Codex
    };
    let observed = af_host::collect::collect(host, &outcome.stdout, end);
    for error in &observed.provider_errors {
        let mut error = serde_json::to_value(error).map_err(io_fail)?;
        error["call_id"] = call["call_id"].clone();
        error["kind"] = json!("worker");
        error["observed_at"] = json!(crate::now_rfc3339());
        cx.append(&lock, "provider.error", error, &task, n)?;
    }
    cx.append(&lock, "cost.call", call, &task, n)?;
    cx.append(&lock, "worker.exited", json!({"exit_code": outcome.exit_code, "cause": if outcome.interrupted { "cancelled" } else if outcome.exit_code == Some(0) { "completed" } else { "unknown" }, "compactions": 0, "spool": {"records": 0, "torn": 0, "dup": 0, "late": 0}}), &task, n)?;
    pause("stopped");
    drop(lock);
    lifecycle::observe_for_managed(&cx.run)?;
    collect(cx)
}

/// Only after a good stop: an explicitly absent or invalid artifact is a
/// known output failure, never a claim that the worker did not execute.
fn invalid_output(cx: &Context, lock: &RunLock, task: &str, attempt: u64, message: &str) -> Fail {
    cx.append(
        lock,
        "task.failed",
        json!({"cause": "invalid_output"}),
        task,
        attempt,
    )
    .err()
    .unwrap_or_else(|| fail(message))
}

fn collect(cx: &Context) -> Outcome {
    let lock = cx.dir.lock().map_err(io_fail)?;
    let records = cx.read()?;
    let (task, a) = allocated(&records).ok_or_else(unknown)?;
    if applied(&records) {
        return Ok((
            line(&json!({"run": cx.run, "result": "already_applied"})),
            0,
        ));
    }
    check_current(&records, task, a)?;
    // Fresh canonical observations run outside this lock in `run`; only the
    // pending generation's Unknown may remain before any result effect.
    if af_core::next::fold(&records).decide()
        != af_core::Decision::Blocked(af_core::Blocked::UnknownUnresolved)
    {
        return Err(fail(
            "managed result withheld by current run observations; use status/continue",
        ));
    }
    let stopped = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::ManagedStopped(s)
                if s.generation == a.generation
                    && s.invocation == a.invocation
                    && s.attempt == a.attempt =>
            {
                Some(s)
            }
            _ => None,
        })
        .ok_or_else(unknown)?;
    if !stopped.quiescent
        || stopped.exit_code != Some(0)
        || stopped.signal.is_some()
        || stopped.interrupted
        || stopped.timed_out
        || stopped.escaped
        || stopped.output_truncated
        || stopped.spawn_errno.is_some()
    {
        return Err(unknown());
    }
    let started = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::ManagedStarted(s) => Some(s),
            _ => None,
        })
        .ok_or_else(unknown)?;
    if af_sandbox::epoch::current().map_err(io_fail)?.to_string() != started.boot_epoch
        || namespace()? != (started.namespace_dev, started.namespace_ino)
    {
        return Err(unknown());
    }
    if records.iter().any(|r| matches!(&r.payload, Payload::ProviderError(p) if p.kind == af_core::taxonomy::ProviderKind::Worker) && r.attempt == Some(a.attempt)) { return Err(unknown()); }
    let (intent, allocation) = matching_snapshot(a)?;
    let parent = allocation.path.parent().ok_or_else(unknown)?;
    let journal = Journal::open(&parent.join(journal::MANAGED_JOURNAL)).map_err(io_fail)?;
    let owner = journal
        .launch_owner(&intent, &allocation)
        .map_err(io_fail)?
        .ok_or_else(unknown)?;
    if owner.invocation != a.invocation
        || owner.attempt != a.attempt
        || owner.boot_epoch != started.boot_epoch
        || owner.supervisor.pid != started.supervisor_pid
        || owner.supervisor.start_time != started.supervisor_start
    {
        return Err(unknown());
    }
    let path = allocation.path.join(".agent-flow-scratch/handoff.json");
    if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return Err(invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            "managed handoff missing after proven stop; generation preserved",
        ));
    }
    let bytes = bounded(&path, 16 * 1024)?;
    if interp::handoff_shape(&bytes).is_some() {
        return Err(invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            "managed handoff invalid; private generation preserved",
        ));
    }
    let handoff: Value = serde_json::from_slice(&bytes).map_err(io_fail)?;
    let candidate = handoff["binding"]["sha"].as_str().ok_or_else(unknown)?;
    if handoff["final"] != true {
        return Err(invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            "managed handoff is not final; generation preserved",
        ));
    }
    interp::handoff_invalid(
        &records,
        &bytes,
        &binding(&records, &a.invocation, a.attempt, candidate),
    )
    .map_err(|reason| {
        invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            &format!("managed handoff {reason}; generation preserved"),
        )
    })?;
    // This bounded unit cannot atomically publish a handoff checkpoint and
    // several decision facts. Do not publish either ref for that unsupported
    // output; stage1's handoff/decision protocol remains unchanged.
    if handoff["open_decisions"]
        .as_array()
        .is_none_or(|d| !d.is_empty())
    {
        return Err(invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            "managed first unit unsupported open_decisions; generation preserved",
        ));
    }
    let digest = sha256_hex(&bytes);
    let previous = records.iter().find_map(|r| match &r.payload {
        Payload::ManagedCollected(c) => Some(c),
        _ => None,
    });
    if previous.is_some_and(|c| {
        c.candidate != candidate
            || c.handoff_digest != digest
            || c.invocation != a.invocation
            || c.attempt != a.attempt
    }) {
        return Err(unknown());
    }
    let git = cx.git()?;
    // An interrupted quarantine is never adopted by its name; each recovery
    // validates fresh bounded object bytes into a new private quarantine.
    cx.dir
        .ensure_dir(&lock, "managed-quarantine")
        .map_err(io_fail)?;
    let name = format!("q-{}", start::nonce().map_err(io_fail)?);
    let quarantine = git
        .collect_after_stop(
            &allocation,
            &cx.root.join("managed-quarantine"),
            &name,
            candidate,
            candidate,
            BOUNDS,
        )
        .map_err(io_fail)?;
    if previous.is_none() {
        cx.dir
            .write_in(&lock, "handoff", &format!("{digest}.json"), &bytes)
            .map_err(io_fail)?;
        cx.append(&lock, "managed.collected", json!({"generation": 1, "invocation": a.invocation, "attempt": a.attempt, "candidate": candidate, "handoff_digest": digest}), task, a.attempt)?;
    }
    let int_ref = format!("refs/heads/int-{}", cx.run);
    let refs = git.publication_refs(&quarantine).map_err(io_fail)?;
    // A task-ref ACK lost after dispatch is recognised only at the exact
    // candidate and original int base. A foreign value is never overwritten.
    match refs.task.as_deref() {
        None => {
            match git.publish_task(
                &quarantine,
                ImportGuard {
                    integration_ref: &int_ref,
                    expected_integration: &a.expected_integration,
                    task_ref: &a.task_ref,
                    expected_task: None,
                },
                BOUNDS,
            ) {
                Ok(()) => {}
                Err(PublicationError::Unknown(_)) => {
                    let refs = git.publication_refs(&quarantine).map_err(io_fail)?;
                    if refs.task.as_deref() != Some(candidate)
                        || refs.integration.as_deref() != Some(&a.expected_integration)
                    {
                        return Err(unknown());
                    }
                }
                Err(e) => return Err(io_fail(e)),
            }
        }
        Some(found) if found == candidate => {}
        _ => return Err(unknown()),
    }
    pause("task_ref");
    let (_, integration, _, _) = runsel::integration_ws(&records).ok_or_else(unknown)?;
    let head_branch = cx
        .ctl
        .observe(&integration, &["symbolic-ref", "-q", "HEAD"])
        .map_err(io_fail)?;
    if head_branch.strip_suffix(b"\n").unwrap_or(&head_branch) != int_ref.as_bytes() {
        return Err(unknown());
    }
    // All content-sensitive Git uses the fresh quarantine configuration and
    // an empty global configuration, never the controller's filter namespace.
    let identity = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::WsAllocated(w) if w.kind == af_core::record::WsKind::Integration => {
                w.identity.as_ref()
            }
            _ => None,
        })
        .ok_or_else(unknown)?;
    let entry = cx.w.common.join("worktrees").join(&identity.entry);
    let meta = fs::symlink_metadata(&entry).map_err(io_fail)?;
    if !meta.is_dir() || meta.dev() != identity.dev || meta.ino() != identity.ino {
        return Err(unknown());
    }
    let index = entry.join("index");
    let sterile = Ctl {
        path: cx.ctl.path.clone(),
        gitconfig: PathBuf::from("/dev/null"),
    };
    let tree = IntegrationTree {
        ctl: &sterile,
        quarantine: quarantine.path(),
        integration: &integration,
        index: &index,
        objects: None,
    };
    let refs = git.publication_refs(&quarantine).map_err(io_fail)?;
    let materialized = match refs.integration.as_deref() {
        Some(found) if found == a.expected_integration => {
            if !tree.clean(&a.expected_integration)?
                || !tree.additions_absent(&a.expected_integration, candidate)?
            {
                return Err(fail(
                    "managed integration has user changes; nothing overwritten",
                ));
            }
            git.advance_integration(&quarantine, &a.expected_integration)
                .map_err(|_| unknown())?;
            false
        }
        Some(found) if found == candidate => {
            if tree.clean(candidate)? {
                true
            } else if tree.clean(&a.expected_integration)?
                && tree.additions_absent(&a.expected_integration, candidate)?
            {
                false
            } else {
                return Err(fail(
                    "managed integration changed after dispatch; preserved without checkout",
                ));
            }
        }
        _ => return Err(unknown()),
    };
    pause("int_ref");
    // A durable ref ACK can precede the index/tree update. Repeat only from
    // the exact original tree, or skip a checkout already fully materialized.
    if !materialized
        && tree
            .run(
                crate::gitctl::Mode::Mutate,
                &["read-tree", "-m", "-u", &a.expected_integration, candidate],
            )?
            .0
            != 0
    {
        return Err(unknown());
    }
    pause("checkout");
    let observed = cx
        .ctl
        .observe(&integration, &["rev-parse", "HEAD"])
        .map_err(io_fail)?;
    if observed.strip_suffix(b"\n").unwrap_or(&observed) != candidate.as_bytes()
        || !tree.clean(candidate)?
    {
        return Err(fail(
            "managed integration is not clean; result receipt withheld",
        ));
    }
    let evidence = tree.evidence(&records, candidate)?;
    if verify::tree_is_new(&cx.read()?, &evidence) {
        verify::append_held(
            &cx.dir,
            &lock,
            &cx.run,
            vec![start::record(
                "evidence.tree",
                evidence,
                start::controller_actor(),
                None,
                None,
            )],
            &[],
        )?;
    }
    let mut ledger = CollectionLedger {
        cx,
        lock: &lock,
        records: cx.read()?,
    };
    if interp::collect_handoff_bytes(&mut ledger, bytes)?.is_some_and(|p| p["valid"] != true) {
        return Err(unknown());
    }
    cx.append(&lock, "managed.applied", json!({"generation": 1, "invocation": a.invocation, "attempt": a.attempt, "candidate": candidate}), task, a.attempt)?;
    Ok((
        line(
            &json!({"run": cx.run, "result": "applied", "candidate": candidate, "path": a.path, "enforcement": "landlock_process_tree", "external_writers": "unsupported"}),
        ),
        0,
    ))
}

/// A quarantine object database plus the controller-owned integration index.
/// No worker config or trusted-machine filter names can affect these calls.
struct IntegrationTree<'a> {
    ctl: &'a Ctl,
    quarantine: &'a Path,
    integration: &'a Path,
    index: &'a Path,
    objects: Option<&'a Path>,
}
impl IntegrationTree<'_> {
    fn run(
        &self,
        mode: crate::gitctl::Mode,
        args: &[&str],
    ) -> Result<(i32, Vec<u8>, Vec<u8>), Fail> {
        let gitdir = format!("--git-dir={}", self.quarantine.display());
        let worktree = format!("--work-tree={}", self.integration.display());
        let mut argv = vec![gitdir.as_str(), worktree.as_str()];
        argv.extend_from_slice(args);
        let mut env = vec![("GIT_INDEX_FILE", self.index)];
        if let Some(objects) = self.objects {
            env.push(("GIT_OBJECT_DIRECTORY", objects));
        }
        self.ctl
            .run_with(self.quarantine, mode, &argv, &env)
            .map_err(io_fail)
    }
    fn clean(&self, oid: &str) -> Result<bool, Fail> {
        // Porcelain diff rechecks stale stat data but can refresh its index
        // despite GIT_OPTIONAL_LOCKS=0. Give observations a bounded private
        // copy; only the explicit read-tree checkout uses the actual index.
        let index = self.quarantine.join(format!(
            "observe-index-{}",
            start::nonce().map_err(io_fail)?
        ));
        let bytes = bounded(self.index, BOUNDS.bytes)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&index)
            .map_err(io_fail)?;
        file.write_all(&bytes).map_err(io_fail)?;
        let observation = IntegrationTree {
            ctl: self.ctl,
            quarantine: self.quarantine,
            integration: self.integration,
            index: &index,
            objects: self.objects,
        };
        for args in [
            vec!["diff", "--cached", "--quiet", "--no-ext-diff", oid, "--"],
            vec!["diff", "--quiet", "--no-ext-diff", "--"],
        ] {
            if observation.run(crate::gitctl::Mode::Observe, &args)?.0 != 0 {
                return Ok(false);
            }
        }
        let (rc, out, _) = observation.run(
            crate::gitctl::Mode::Observe,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )?;
        Ok(rc == 0 && out.is_empty())
    }
    fn additions_absent(&self, base: &str, candidate: &str) -> Result<bool, Fail> {
        let (rc, out, _) = self.run(
            crate::gitctl::Mode::Observe,
            &[
                "diff",
                "--no-renames",
                "--name-only",
                "--diff-filter=A",
                "-z",
                base,
                candidate,
                "--",
            ],
        )?;
        if rc != 0 {
            return Err(unknown());
        }
        for path in out.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            use std::os::unix::ffi::OsStrExt;
            match fs::symlink_metadata(self.integration.join(std::ffi::OsStr::from_bytes(path))) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }
    fn evidence(&self, records: &[Record], head: &str) -> Result<Value, Fail> {
        let base = verify::base_oid(records).ok_or_else(unknown)?;
        let clean = self.clean(head)?;
        let treeish = format!("{head}^{{tree}}");
        let (rc, tree_hash, _) = self.run(
            crate::gitctl::Mode::Observe,
            &["rev-parse", "--verify", &treeish],
        )?;
        if rc != 0 {
            return Err(unknown());
        }
        let tree_hash = String::from_utf8(tree_hash)
            .map_err(io_fail)?
            .trim()
            .to_owned();
        let (rc, diff, _) = self.run(
            crate::gitctl::Mode::Observe,
            &[
                "diff-tree",
                "-r",
                "--name-only",
                "-z",
                "--no-renames",
                &base,
                head,
            ],
        )?;
        if rc != 0 {
            return Err(unknown());
        }
        let max = records
            .iter()
            .find_map(|r| match &r.payload {
                Payload::PolicyPinned(p) => Some(p.changed_paths_max as usize),
                _ => None,
            })
            .unwrap_or(10_000);
        let changed = af_evidence::changed::changed_paths(&diff, max);
        Ok(
            json!({"sha": head, "clean": clean, "diff": {"base_oid": base, "target_oid": head}, "changed_paths": changed.paths, "changed_paths_digest": changed.digest, "changed_paths_truncated": changed.truncated, "tree_hash": tree_hash}),
        )
    }
}

/// Managed int content observations must not combine candidate attributes
/// with trusted global or common-local filter commands. This fresh private
/// metadata view reads only explicit controller objects, index and worktree.
pub(crate) fn observe_tree(
    ctl: &Ctl,
    dir: &RunDir,
    lock: &RunLock,
    root: &Path,
    ws: &Path,
    records: &[Record],
) -> Result<Option<Value>, String> {
    let observe = || -> Result<Option<Value>, Fail> {
        let Some(head) = ctl.commit_of(ws, "HEAD").map_err(io_fail)? else {
            return Ok(None);
        };
        let common = root.ancestors().nth(3).ok_or_else(unknown)?;
        let identity = records
            .iter()
            .find_map(|r| match &r.payload {
                Payload::WsAllocated(w) if w.kind == af_core::record::WsKind::Integration => {
                    w.identity.as_ref()
                }
                _ => None,
            })
            .ok_or_else(unknown)?;
        let entry = common.join("worktrees").join(&identity.entry);
        let meta = fs::symlink_metadata(&entry).map_err(io_fail)?;
        if !meta.is_dir() || meta.dev() != identity.dev || meta.ino() != identity.ino {
            return Err(unknown());
        }
        let index = entry.join("index");
        dir.ensure_dir(lock, "managed-observe").map_err(io_fail)?;
        let name = format!("v-{}", start::nonce().map_err(io_fail)?);
        let view = root.join("managed-observe").join(&name);
        let sterile = Ctl {
            path: ctl.path.clone(),
            gitconfig: PathBuf::from("/dev/null"),
        };
        let (rc, _, _) = sterile
            .run(
                root,
                crate::gitctl::Mode::Mutate,
                &[
                    "init",
                    "--bare",
                    "--template=",
                    "--object-format=sha1",
                    view.to_str().ok_or_else(unknown)?,
                ],
            )
            .map_err(io_fail)?;
        if rc != 0 {
            return Err(unknown());
        }
        // Exclusion patterns are data; preserve the integration's ignore
        // semantics without importing any config or attributes commands.
        let exclude = common.join("info/exclude");
        match fs::symlink_metadata(&exclude) {
            Ok(_) => dir
                .write_in(
                    lock,
                    &format!("managed-observe/{name}/info"),
                    "exclude",
                    &bounded(&exclude, 1024 * 1024)?,
                )
                .map_err(io_fail)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_fail(e)),
        }
        let objects = common.join("objects");
        let tree = IntegrationTree {
            ctl: &sterile,
            quarantine: &view,
            integration: ws,
            index: &index,
            objects: Some(&objects),
        };
        tree.evidence(records, &head).map(Some)
    };
    observe().map_err(|e| e.0)
}

/// Fail-only deterministic crash cut; it cannot grant execution or results.
fn pause(stage: &str) {
    if std::env::var("AF_TEST_MANAGED_PAUSE").ok().as_deref() == Some(stage) {
        let _ =
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::STOP);
    }
}

#[cfg(target_os = "linux")]
fn signal_supervisor(records: &[Record], a: &ManagedAllocated) -> Result<(), Fail> {
    let started = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::ManagedStarted(s) => Some(s),
            _ => None,
        })
        .ok_or_else(unknown)?;
    let (intent, allocation) = matching_snapshot(a)?;
    let journal = allocation
        .path
        .parent()
        .ok_or_else(unknown)?
        .join(journal::MANAGED_JOURNAL);
    let owner = journal::observe_launch_owner(&journal, &intent, &allocation)
        .map_err(io_fail)?
        .ok_or_else(unknown)?;
    if owner.supervisor.pid != started.supervisor_pid
        || owner.supervisor.start_time != started.supervisor_start
        || owner.boot_epoch != started.boot_epoch
        || owner.invocation != a.invocation
        || owner.attempt != a.attempt
    {
        return Err(unknown());
    }
    if namespace()? != (started.namespace_dev, started.namespace_ino)
        || af_sandbox::epoch::current().map_err(io_fail)?.to_string() != started.boot_epoch
    {
        return Err(unknown());
    }
    let pid =
        rustix::process::Pid::from_raw(i32::try_from(started.supervisor_pid).map_err(io_fail)?)
            .ok_or_else(unknown)?;
    // Open first, then verify identity: a PID recycled after this open cannot
    // redirect the eventual signal to the new process.
    let pidfd =
        rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()).map_err(io_fail)?;
    let ns = fs::metadata(format!("/proc/{}/ns/pid", started.supervisor_pid)).map_err(io_fail)?;
    if (ns.dev(), ns.ino()) != (started.namespace_dev, started.namespace_ino)
        || supervise::start_time_of(started.supervisor_pid) != Some(started.supervisor_start)
    {
        return Err(unknown());
    }
    rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::TERM).map_err(io_fail)
}
#[cfg(not(target_os = "linux"))]
fn signal_supervisor(_: &[Record], _: &ManagedAllocated) -> Result<(), Fail> {
    Err(unknown())
}

fn cancel(cx: &Context, requested: Option<&str>) -> Outcome {
    let lock = cx.dir.lock().map_err(io_fail)?;
    let records = cx.read()?;
    let (task, a) = allocated(&records).ok_or_else(unknown)?;
    if requested.is_some_and(|wanted| wanted != task) {
        return Err(fail(
            "cancel target is not this run's managed task; nothing recorded",
        ));
    }
    if applied(&records) || runsel::ended(&records) {
        return Err(fail(
            "managed run or generation has ended; nothing signalled",
        ));
    }
    if !cancelled(&records, task, a.attempt) {
        cx.append(&lock, "attempt.cancelled", json!({"task": task, "attempt": a.attempt, "authorized_by": crate::principal::of_run(&records).authorized_by()}), task, a.attempt)?;
        cx.dir.confirm_durable(&lock).map_err(io_fail)?;
    }
    let signalled = signal_supervisor(&records, a).is_ok();
    Ok((
        line(
            &json!({"run": cx.run, "result": "cancel_requested", "signal_requested": signalled, "stopped": false, "generation_preserved": true}),
        ),
        0,
    ))
}

/// Own-abort keeps its existing authorization; this is only a best-effort
/// stop request, never permission to delete a private generation or relaunch.
pub(crate) fn abort_stop(run: &str) {
    if let Ok(cx) = Context::open(run) {
        let _ = cancel(&cx, None);
    }
}

pub(crate) fn has_collectible(records: &[Record]) -> bool {
    allocated(records).is_some() && !applied(records) && records.iter().any(|r| matches!(&r.payload, Payload::ManagedStopped(s) if s.quiescent && s.exit_code == Some(0) && !s.interrupted && !s.timed_out && !s.escaped && !s.output_truncated && s.spawn_errno.is_none()))
}

pub(crate) fn collect_for_continue(run: &str) -> Result<(), Fail> {
    let cx = Context::open(run)?;
    collect(&cx).map(|_| ())
}

pub fn run(opts: &Options) -> Outcome {
    let run = match opts {
        Options::Launch { run, .. } | Options::Collect { run } | Options::Cancel { run, .. } => run,
    };
    let cx = Context::open(run)?;
    match opts {
        Options::Cancel { task, .. } => cancel(&cx, task.as_deref()),
        Options::Launch { provider, .. } => {
            lifecycle::observe_for_managed(run)?;
            launch(&cx, provider)
        }
        Options::Collect { .. } => {
            lifecycle::observe_for_managed(run)?;
            collect(&cx)
        }
    }
}
