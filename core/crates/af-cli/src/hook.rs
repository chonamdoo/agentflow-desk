//! `af hook <name> [--host h]` — the five 1a hooks (design §6 `hook`,
//! §7.1–§7.3, §8.2; packaging r1 §4.5; multi r1 §2–§3).
//!
//! Every hook is `normalize` (af-host) → judge → `decision_out` (af-host):
//! the judgement reads only the normalized `HostEvent`, never host-specific
//! payload keys, so no code path depends on the host kind (AGENTS.md).
//!
//! - `guard-host-worktree` (PreToolUse): the two pre-block rules.
//! - `guard-protected-branch` (PreToolUse): no commit/push on main/master/
//!   develop of the checkout the command really runs in (#169).
//! - `bind-host-worktree` (PostToolUse/Failure): binds the session from the
//!   lifecycle output; a failed bind is exit 2 + stderr (#203). After any
//!   other call it hands the live owner session a render it has not been
//!   handed yet (§33.7, 2026-11-12).
//! - `worktree-tripwire` (PostToolUse/Failure): the leader against the
//!   binding's snapshot; a change is the exit-2 stop notice (K-M6).
//! - `spool-command-run` (PostToolUse/Failure): one redacted spool line.
//! - `session-render` (SessionStart `compact|resume`, 1b §33.10) and
//!   `session-compacting` (PreCompact, 1b §33.11).
//! - `comment-checker` (1b, §32.x `feat/1b-hooks-3`): new low-value
//!   comments of an edit, as feedback — a pure function of the payload.
//! - `stop-gate` (Stop, 1b): holds the owner session once while `af
//!   continue` would advance the run; read only.
//!
//! Only an internal judge error allows (exit 0 + one stderr line, #203);
//! unreadable or damaged inputs are judged — another run's damage is that
//! run's damage (INV-8), an unreadable binding leaves the session unbound,
//! an undecidable target is refused (§32.9). Hooks never write the ledger.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use af_boundary::binding::{self, Binding, OwnerLiveness, ReadRunReport};
use af_boundary::judge::{self, ActiveWs, Ctx, Mode, Protected};
use af_boundary::shell::{self, Item};

use crate::diag::{
    self, ConsumedBy, EventDraft, LedgerReadError, LedgerReadErrorCode, LedgerReadState,
    LedgerSnapshot, MetricsMeta, ReadSource, ReasonCode, VerdictCategory,
};
use crate::diag_store;
use crate::store::RunDir;
use af_boundary::snapshot::{self, Git, Sweep};
use af_boundary::{LIFECYCLE_EXEMPT, OWN_ABORT, PROTECTED_BRANCHES, repo, spool};
use af_core::ledger::Record;
use af_core::record::Payload;
use af_host::Host;
use af_host::decision::{Verdict, decision_out};
use af_host::event::{EventKind, HostEvent, ToolClass};
use af_install::kitjson::{Installed, KitRecord, Layout};
use serde_json::{Map, Value, json};

/// §32.9 M3: the per-run ledger size a hook will read (a larger ledger is
/// that run's damage, not a failure of this hook).
const MAX_LEDGER_BYTES: u64 = 16 * 1024 * 1024;
/// §32.9 L1: how long bind waits for the run lock before refusing.
const BIND_LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);
const OWNER_REFRESH_LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

struct RunInfo {
    run: String,
    claim: bool,
    active: bool,
    /// The valid records; `None` when the ledger is absent or damaged.
    records: Option<Vec<Record>>,
    ws: Vec<(String, PathBuf)>,
    ledger_read_state: LedgerReadState,
    ledger_read_error: Option<LedgerReadError>,
    tail_snapshot: Option<(u64, String)>,
}

pub(crate) struct World {
    record: KitRecord,
    leader: PathBuf,
    common: PathBuf,
    runs: Vec<RunInfo>,
    checkouts: Vec<PathBuf>,
    bindings: Vec<Binding>,
    binding_reports: Vec<(String, ReadRunReport)>,
}

#[derive(Default)]
pub(crate) struct DiagSpec {
    pub(crate) verdict_category: Option<VerdictCategory>,
    pub(crate) reason_code: Option<ReasonCode>,
    pub(crate) run_alias: Option<String>,
    pub(crate) task: Option<String>,
    pub(crate) attempt: Option<u64>,
    pub(crate) invocation: Option<String>,
    pub(crate) host_session_id: Option<String>,
    pub(crate) session_generation: Option<u64>,
    pub(crate) ledger_read_state: Option<LedgerReadState>,
    pub(crate) ledger_read_error: Option<LedgerReadError>,
    pub(crate) ledger_snapshot: Option<LedgerSnapshot>,
    pub(crate) terminal: bool,
}

struct HookDiag {
    correlation_key: String,
    hook_invocation_id: String,
    start_ns: u64,
    kit: Option<KitRecord>,
    common: Option<PathBuf>,
    host_kind: String,
    host_version: Option<String>,
    hook_name: String,
    event_kind: String,
    binding_corrupt_lines: u64,
    bound_fresh_in_bind: bool,
    emitted: Vec<EventDraft>,
}

impl HookDiag {
    fn new(name: &str) -> Self {
        let id = diag::uuidv4();
        Self {
            correlation_key: id.clone(),
            hook_invocation_id: id,
            start_ns: diag::monotonic_ns(),
            kit: None,
            common: None,
            host_kind: "unknown".to_owned(),
            host_version: None,
            hook_name: name.to_owned(),
            event_kind: "none".to_owned(),
            binding_corrupt_lines: 0,
            bound_fresh_in_bind: false,
            emitted: Vec::new(),
        }
    }

    fn set_kit(&mut self, kit: KitRecord) {
        if self.common.is_none()
            && let Some(c) = kit.str_at("root", "common_dir")
        {
            self.common = Some(canonical(Path::new(c)));
        }
        self.kit = Some(kit);
    }

    fn set_common(&mut self, common: PathBuf) {
        self.common = Some(common);
    }

    fn set_host(&mut self, host_kind: &str, host_version: Option<&str>) {
        self.host_kind = host_kind.to_owned();
        self.host_version = diag::sanitize_host_version(host_version);
    }

    fn set_event(&mut self, event: &HostEvent) {
        self.event_kind = diag::host_event_kind_name(event.event).to_owned();
        if let Some(v) = event.host_version.as_deref() {
            self.host_version = diag::sanitize_host_version(Some(v));
        }
    }

    fn push(&mut self, spec: DiagSpec) {
        let cat = spec.verdict_category.unwrap_or(VerdictCategory::Observed);
        let reason = spec.reason_code.unwrap_or(ReasonCode::HookJudged);
        let valid_run = spec.run_alias.filter(|r| is_uuidv7(r));
        let stream = diag_store::stream_name_for_run(valid_run.as_deref());
        let elapsed = diag::monotonic_ns().saturating_sub(self.start_ns);
        let is_err = cat == VerdictCategory::HookError;
        let read_state = spec
            .ledger_read_state
            .unwrap_or(LedgerReadState::NotAttempted);
        let snapshot = if read_state == LedgerReadState::Loaded {
            spec.ledger_snapshot
        } else {
            None
        };
        let rt = diag::runtime_meta(
            self.kit.as_ref(),
            &self.host_kind,
            self.host_version.as_deref(),
            None,
            None,
        );
        self.emitted.push(EventDraft {
            stream,
            parent_seq: None,
            parent_stream: None,
            correlation_key: self.correlation_key.clone(),
            hook_invocation_id: Some(self.hook_invocation_id.clone()),
            ts: diag::now_rfc3339_ns(),
            monotonic_ns: Some(elapsed),
            run_alias: valid_run,
            task: spec.task,
            attempt: spec.attempt,
            invocation: spec.invocation,
            host_session_id: diag::sanitize_session_id(spec.host_session_id.as_deref()),
            session_generation: spec.session_generation,
            hook_name: self.hook_name.clone(),
            event_kind: self.event_kind.clone(),
            fact_kind: None,
            spool_line: None,
            verdict_category: cat,
            reason_code: reason,
            runtime: rt,
            ledger_read_state: read_state,
            ledger_read_error: spec.ledger_read_error,
            ledger_snapshot: snapshot,
            state_diagnosis: None,
            metrics: MetricsMeta {
                normal_denominator: u64::from(spec.terminal && !is_err),
                lost_count: 0,
                lost_count_unknown: false,
                dropped_count: 0,
                dropped_count_unknown: false,
                error_count: u64::from(is_err),
                gap_range: None,
            },
        });
    }

    fn finish(mut self, verdict: &Verdict, exit_code: u8) {
        if self.emitted.is_empty() {
            return;
        }
        let outcome = diag::verdict_name(verdict).to_owned();
        let any_err = self
            .emitted
            .iter()
            .any(|e| e.verdict_category == VerdictCategory::HookError);
        for ev in &mut self.emitted {
            ev.runtime.outcome = Some(outcome.clone());
            ev.runtime.exit_code = Some(exit_code);
            if any_err {
                ev.metrics.normal_denominator = 0;
            }
        }
        if !any_err
            && let Some(last) = self.emitted.last_mut()
            && last.metrics.normal_denominator == 0
        {
            last.metrics.normal_denominator = 1;
        }
        if let Some(last) = self.emitted.last_mut() {
            last.metrics.error_count = last
                .metrics
                .error_count
                .saturating_add(self.binding_corrupt_lines);
        }
        let common = self.common.or_else(diag::resolve_common_dir_best_effort);
        diag::handoff_hook_events(common.as_deref(), self.emitted);
    }
}

/// Directory entry names (an unreadable directory lists nothing).
fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect()
}

/// One run's state, read on its own: its damage stays its own (INV-8).
fn run_info(leader: &Path, common: &Path, run: &str) -> Option<RunInfo> {
    let claim = std::fs::symlink_metadata(
        leader
            .join(".agent-flow")
            .join("runs")
            .join(run)
            .join("active"),
    )
    .is_ok();
    let dir = common.join("agent-flow").join("runs").join(run);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return claim.then(|| RunInfo {
            run: run.to_owned(),
            claim,
            active: true,
            records: None,
            ws: Vec::new(),
            ledger_read_state: LedgerReadState::IoFailed,
            ledger_read_error: Some(LedgerReadError {
                code: LedgerReadErrorCode::IoError,
                line: None,
                schema_found: None,
            }),
            tail_snapshot: None,
        });
    }
    let marker = std::fs::symlink_metadata(dir.join("aborted.json")).is_ok();
    // §32.9 M3: read only within a size cap so one run's huge ledger cannot
    // slow or OOM the hook and change another run's judgement. Over the cap
    // the run is its own damage (records None), not a failure of the hook.
    let oversized = std::fs::symlink_metadata(dir.join("ledger.jsonl"))
        .is_ok_and(|m| m.len() > MAX_LEDGER_BYTES);
    let (bytes, ledger_io_err) = if oversized {
        (Vec::new(), false)
    } else {
        match RunDir::open(common, run).and_then(|d| d.read_ledger()) {
            Ok(b) => (b, false),
            Err(_) => (Vec::new(), true),
        }
    };
    let read = af_core::read(&bytes, run);
    let damaged = oversized || ledger_io_err || read.error.is_some();
    let (ledger_read_state, ledger_read_error) = if oversized {
        (
            LedgerReadState::ParseFailed,
            Some(LedgerReadError {
                code: LedgerReadErrorCode::OversizedLedger,
                line: None,
                schema_found: None,
            }),
        )
    } else if ledger_io_err {
        (
            LedgerReadState::IoFailed,
            Some(LedgerReadError {
                code: LedgerReadErrorCode::IoError,
                line: None,
                schema_found: None,
            }),
        )
    } else if let Some(err) = diag::map_ledger_read_error(&bytes, &read) {
        (LedgerReadState::ParseFailed, Some(err))
    } else {
        (LedgerReadState::Loaded, None)
    };
    let prefix = read.ledger.records;
    let tail_snapshot = (!damaged)
        .then(|| prefix.last().map(|r| (r.seq, r.hash.clone())))
        .flatten();
    let active = if damaged {
        !marker
    } else {
        !binding::ended(&prefix)
    };
    let ws = binding::live_ws(&prefix)
        .into_iter()
        .map(|(name, path)| (name, canonical(Path::new(&path))))
        .collect();
    Some(RunInfo {
        run: run.to_owned(),
        claim,
        active,
        records: (!damaged).then_some(prefix),
        ws,
        ledger_read_state,
        ledger_read_error,
        tail_snapshot,
    })
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl World {
    pub(crate) fn load(record: KitRecord) -> Result<World, String> {
        let leader = PathBuf::from(record.str_at("root", "leader").unwrap_or(""));
        let common = PathBuf::from(record.str_at("root", "common_dir").unwrap_or(""));
        let leader = canonical(&leader);
        let common = canonical(&common);
        let mut ids = names(&leader.join(".agent-flow").join("runs"));
        ids.extend(names(&common.join("agent-flow").join("runs")));
        af_core::sort::ord(&mut ids);
        ids.dedup();
        let runs = ids
            .iter()
            .filter_map(|run| run_info(&leader, &common, run))
            .collect();
        let mut binding_reports = Vec::with_capacity(ids.len());
        let mut bindings = Vec::new();
        for id in &ids {
            let rep = binding::read_run_report(&common, id);
            bindings.extend(rep.bindings.iter().cloned());
            binding_reports.push((id.clone(), rep));
        }
        af_core::sort::by(&mut bindings, &mut |a, b| {
            (&a.run, a.seq).cmp(&(&b.run, b.seq))
        });
        let checkouts = repo::checkouts(&leader, &common);
        Ok(World {
            record,
            leader,
            common,
            runs,
            checkouts,
            bindings,
            binding_reports,
        })
    }

    fn run(&self, id: &str) -> Option<&RunInfo> {
        self.runs.iter().find(|r| r.run == id)
    }

    #[cfg(test)]
    pub(crate) fn binding_corrupt_count_for_test(&self) -> u64 {
        self.binding_corrupt_count()
    }

    fn binding_corrupt_count(&self) -> u64 {
        self.binding_reports
            .iter()
            .map(|(_, r)| r.corrupt_lines as u64)
            .sum()
    }

    fn snapshot_for_run(
        &self,
        run: &str,
        source: ReadSource,
        consumed_by: Option<ConsumedBy>,
    ) -> (
        LedgerReadState,
        Option<LedgerReadError>,
        Option<LedgerSnapshot>,
    ) {
        let Some(info) = self.run(run) else {
            return (LedgerReadState::NotAttempted, None, None);
        };
        let snap = if info.ledger_read_state == LedgerReadState::Loaded {
            info.tail_snapshot
                .as_ref()
                .map(|(seq, hash)| LedgerSnapshot {
                    seq: *seq,
                    hash: hash.clone(),
                    read_source: source,
                    consumed_by: if source == ReadSource::WorldLoaded {
                        consumed_by
                    } else {
                        None
                    },
                })
        } else {
            None
        };
        (info.ledger_read_state, info.ledger_read_error.clone(), snap)
    }

    pub(crate) fn diagnose_unbound(&self, host: Host, event: &HostEvent) -> DiagSpec {
        let sid = event.session_id.clone();
        let Some(session_str) = sid.as_deref() else {
            return DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::CleanUnboundSession),
                terminal: true,
                ..DiagSpec::default()
            };
        };
        let mut matching: Vec<&Binding> = self
            .bindings
            .iter()
            .filter(|b| b.host == host.name() && b.session_id == session_str)
            .collect();
        if self.binding_reports.iter().any(|(_, r)| r.io_error)
            || (matching.is_empty()
                && self
                    .binding_reports
                    .iter()
                    .any(|(_, r)| r.total_lines > 0 && r.bindings.is_empty()))
        {
            return DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::BindLogReadFailed),
                host_session_id: sid,
                terminal: true,
                ..DiagSpec::default()
            };
        }
        if let Some((b, info)) = matching.iter().find_map(|b| {
            self.run(&b.run)
                .filter(|i| i.ledger_read_state == LedgerReadState::ParseFailed)
                .map(|i| (*b, i))
        }) {
            return DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::TargetRunLedgerCorrupted),
                run_alias: Some(b.run.clone()),
                attempt: Some(b.attempt),
                host_session_id: sid,
                ledger_read_state: Some(info.ledger_read_state),
                ledger_read_error: info.ledger_read_error.clone(),
                terminal: true,
                ..DiagSpec::default()
            };
        }
        if let Some((b, info)) = matching.iter().find_map(|b| {
            self.run(&b.run)
                .filter(|i| i.ledger_read_state == LedgerReadState::IoFailed)
                .map(|i| (*b, i))
        }) {
            return DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::TargetRunLedgerIoFailed),
                run_alias: Some(b.run.clone()),
                attempt: Some(b.attempt),
                host_session_id: sid,
                ledger_read_state: Some(info.ledger_read_state),
                ledger_read_error: info.ledger_read_error.clone(),
                terminal: true,
                ..DiagSpec::default()
            };
        }
        if matching.is_empty() {
            return DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::CleanUnboundSession),
                host_session_id: sid,
                terminal: true,
                ..DiagSpec::default()
            };
        }
        af_core::sort::by(&mut matching, &mut |a, b| {
            (
                std::cmp::Reverse(a.attempt),
                std::cmp::Reverse(a.seq),
                &a.run,
            )
                .cmp(&(
                    std::cmp::Reverse(b.attempt),
                    std::cmp::Reverse(b.seq),
                    &b.run,
                ))
        });
        let b0 = matching[0];
        let Some(info) = self.run(&b0.run) else {
            return DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::UnboundRunMissing),
                run_alias: Some(b0.run.clone()),
                attempt: Some(b0.attempt),
                host_session_id: sid,
                terminal: true,
                ..DiagSpec::default()
            };
        };
        if !info.claim {
            return DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::UnboundClaimLost),
                run_alias: Some(b0.run.clone()),
                attempt: Some(b0.attempt),
                host_session_id: sid,
                terminal: true,
                ..DiagSpec::default()
            };
        }
        let (st, err, snap) = self.snapshot_for_run(
            &b0.run,
            ReadSource::WorldLoaded,
            Some(ConsumedBy::PendingRender),
        );
        let Some(records) = info.records.as_deref() else {
            return DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::UnboundRunMissing),
                run_alias: Some(b0.run.clone()),
                attempt: Some(b0.attempt),
                host_session_id: sid,
                ledger_read_state: Some(st),
                ledger_read_error: err,
                ledger_snapshot: snap,
                terminal: true,
                ..DiagSpec::default()
            };
        };
        let task = binding::task_of(records, &b0.nonce_digest);
        let latest = binding::latest_for(records, b0);
        let reason = if binding::ended(records) {
            ReasonCode::UnboundRunEnded
        } else if latest.attempt != b0.attempt || latest.nonce_digest != b0.nonce_digest {
            ReasonCode::UnboundStaleAttempt
        } else if !binding::owner(&self.bindings, &b0.run, &b0.ws, latest.attempt)
            .is_some_and(|o| o.session_id == b0.session_id && o.seq == b0.seq)
        {
            ReasonCode::UnboundOwnershipLost
        } else if binding::allocated_ws(records, &b0.ws).is_none() {
            ReasonCode::UnboundWorkspaceDeallocated
        } else {
            ReasonCode::UnboundRegistrationChanged
        };
        DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(reason),
            run_alias: Some(b0.run.clone()),
            task,
            attempt: Some(b0.attempt),
            host_session_id: sid,
            ledger_read_state: Some(st),
            ledger_read_error: err,
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        }
    }

    fn active_ws(&self) -> Vec<ActiveWs> {
        self.runs
            .iter()
            .filter(|r| r.active)
            .flat_map(|r| {
                r.ws.iter().map(|(name, path)| ActiveWs {
                    run: r.run.clone(),
                    name: name.clone(),
                    path: path.clone(),
                })
            })
            .collect()
    }

    fn not_live(&self, b: &Binding) -> Option<String> {
        match self.run(&b.run) {
            None => Some(format!("run {} does not exist", b.run)),
            Some(info) => binding::not_live(
                b,
                info.records.as_deref(),
                info.claim,
                &self.common,
                &self.bindings,
            ),
        }
    }

    fn live_bindings(&self) -> Vec<Binding> {
        self.bindings
            .iter()
            .filter(|b| self.not_live(b).is_none())
            .cloned()
            .collect()
    }

    fn git(&self) -> Option<Git> {
        let path = self
            .record
            .value
            .get("toolchain")?
            .get("git")?
            .get("path")?
            .as_str()?;
        Some(Git {
            path: PathBuf::from(path),
            gitconfig: self.common.join("agent-flow").join("gitconfig"),
            spawn_fn: Some(af_sandbox::spawn_with_pdeathsig),
        })
    }

    fn kit_surface(&self) -> Vec<PathBuf> {
        kit_surface_paths(&self.leader, &self.common, &self.record)
    }

    fn snapshot(&self) -> snapshot::Snapshot {
        snapshot::capture_retrying(
            &self.leader,
            &self.common,
            self.git().as_ref(),
            Sweep::Default,
            &self.kit_surface(),
        )
    }

    fn describe(&self, root: &Path) -> String {
        if root == self.leader {
            return "the leader checkout".to_owned();
        }
        for info in &self.runs {
            for (name, path) in &info.ws {
                if path == root {
                    return format!("{name} of run {}", info.run);
                }
            }
        }
        format!("registered checkout {}", root.display())
    }

    fn launcher(&self) -> impl Fn(&str, Option<&Path>) -> bool + '_ {
        move |word: &str, cwd: Option<&Path>| {
            af_install::launcher::launcher_as_bare(word, cwd, Some(&self.record))
        }
    }
}

fn kit_surface_paths(leader: &Path, common: &Path, record: &KitRecord) -> Vec<PathBuf> {
    let mut paths = vec![
        record.binary_path(),
        common.join("agent-flow").join("kit").join("kit.json"),
    ];
    if let Some(regs) = record.value["host_registrations"].as_object() {
        for reg in regs.values() {
            let Some(file) = reg.get("file").and_then(Value::as_str) else {
                continue;
            };
            if file.is_empty() || snapshot::SURFACE.contains(&file) {
                continue;
            }
            let rel = Path::new(file);
            if !rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                continue;
            }
            let full = leader.join(rel);
            if !paths.contains(&full) {
                paths.push(full);
            }
        }
    }
    paths
}

enum Session {
    Bound(Box<Binding>),
    Unbound,
}

/// The session's state. An unreadable or untrusted binding is *unbound*
/// (the protective state), never "no judgement" (§32.9).
fn session(world: &World, host: Host, event: &HostEvent) -> Session {
    let Some(id) = event.session_id.as_deref() else {
        return Session::Unbound;
    };
    // Ownership is derived from the ledger-backed binding log; a forged or
    // corrupt line never makes a session the owner (§32.9 binding integrity).
    world
        .live_bindings()
        .into_iter()
        .find(|b| b.host == host.name() && b.session_id == id)
        .map_or(Session::Unbound, |b| Session::Bound(Box::new(b)))
}

fn refresh_owner_process(world: &World, host: Host, event: &HostEvent) -> bool {
    let Session::Bound(b) = session(world, host, event) else {
        return false;
    };
    if crate::owner_process::liveness(b.process.as_ref()) != OwnerLiveness::Gone {
        return false;
    }
    let Ok(dir) = RunDir::open(&world.common, &b.run) else {
        return false;
    };
    let Ok(_lock) = dir.lock_timeout(OWNER_REFRESH_LOCK_TIMEOUT) else {
        return false;
    };
    let all = binding::read_run(&world.common, &b.run);
    if binding::owner(&all, &b.run, &b.ws, b.attempt).map(|o| o.seq) != Some(b.seq) {
        return false;
    }
    let refreshed = Binding {
        seq: binding::next_seq(&all, &b.run),
        bound_at: crate::now_rfc3339(),
        transcript_path: event
            .transcript_path
            .clone()
            .or_else(|| b.transcript_path.clone()),
        process: crate::owner_process::observe(&world.record, host.name()),
        succeeds: Some(b.seq),
        ..(*b).clone()
    };
    binding::append(&world.common, &refreshed).is_ok()
}

/// The payload cwd, else — on every host — the hook process cwd (#169).
fn event_cwd(event: &HostEvent) -> Option<PathBuf> {
    match event.cwd.as_deref() {
        Some(c) => Some(canonical(Path::new(c))),
        None => std::env::current_dir().ok().map(|c| canonical(&c)),
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Whether `CDPATH` is set in the hook environment (H2a).
fn cdpath() -> bool {
    std::env::var_os("CDPATH").is_some_and(|v| !v.is_empty())
}

fn checkout_of(world: &World, path: &Path) -> Option<PathBuf> {
    world
        .checkouts
        .iter()
        .filter(|c| path.starts_with(c))
        .max_by_key(|c| c.components().count())
        .cloned()
}

fn unbound_lines(world: &World) -> String {
    let holders = world.live_bindings();
    let mut out = String::new();
    let active: Vec<ActiveWs> = world.active_ws();
    for ws in &active {
        match holders.iter().find(|b| b.run == ws.run && b.ws == ws.name) {
            Some(b) => out.push_str(&format!(
                "\nunbound — {}은 세션 {}(bind {})에 결속.",
                ws.name, b.session_id, b.bound_at
            )),
            None => out.push_str(&format!("\nunbound — {}에 결속된 세션이 없음.", ws.name)),
        }
    }
    let first = active.first().map_or("int-<run>", |w| w.name.as_str());
    out.push_str(&format!(
        "\n(1) 이어받기: af continue --worktree {first} --take-over (2) 새 run: af start --composition <id> \
         (3) 무관한 작업: 별도 checkout(git worktree add <path>)에서 — leader 직접 편집은 run 중 차단\
         \n이 세션에서 지금 가능한 것: 읽기·질문·`af status`·`af render --task`·쓰기 없는 명령(테스트 실행 포함)\
         \n결속은 감싸지 않은 단일 `af start|continue|status` 직접 호출만 만든다 — 파이프·리다이렉트·`cd … &&`로 감싸 실행했다면 그대로 다시 실행"
    ));
    out
}

fn guard(world: &World, host: Host, event: &HostEvent, diag: &mut HookDiag) -> Verdict {
    if event.event != EventKind::PreTool {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::GuardHostWorktreeAllowed),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let state = session(world, host, event);
    let active = world.active_ws();
    let any_active = world.runs.iter().any(|r| r.active);
    let cwd = event_cwd(event);
    let launcher = world.launcher();
    let all_protected = |except: Option<&Path>| -> Vec<Protected> {
        let mut out: Vec<Protected> = world
            .checkouts
            .iter()
            .filter(|c| Some(c.as_path()) != except)
            .map(|c| Protected {
                root: c.clone(),
                what: world.describe(c),
            })
            .collect();
        out.push(Protected {
            root: world.common.clone(),
            what: "the git common dir".to_owned(),
        });
        out
    };
    let (bound_spec, ctx) = match &state {
        Session::Bound(b) => {
            let (st, err, snap) = world.snapshot_for_run(
                &b.run,
                ReadSource::WorldLoaded,
                Some(ConsumedBy::GuardHostWorktree),
            );
            let task = world
                .run(&b.run)
                .and_then(|i| i.records.as_deref())
                .and_then(|r| binding::task_of(r, &b.nonce_digest));
            let ws = canonical(Path::new(&b.checkout));
            let spec = (Some(b.run.clone()), task, Some(b.attempt), st, err, snap);
            let c = Ctx {
                mode: Mode::Bound {
                    run: b.run.clone(),
                    ws_name: b.ws.clone(),
                    ws: ws.clone(),
                },
                own: Some(ws.clone()),
                own_runtime: Some(
                    world
                        .common
                        .join("agent-flow")
                        .join("runs")
                        .join(&b.run)
                        .join("render"),
                ),
                controller: vec![world.common.join("agent-flow").join("runs")],
                protected: all_protected(Some(&ws)),
                active,
                cwd,
                home: home(),
                cdpath: cdpath(),
                launcher: &launcher,
            };
            (spec, c)
        }
        Session::Unbound => {
            if !any_active {
                diag.push(DiagSpec {
                    verdict_category: Some(VerdictCategory::Observed),
                    reason_code: Some(ReasonCode::GuardHostWorktreeAllowed),
                    host_session_id: event.session_id.clone(),
                    terminal: true,
                    ..DiagSpec::default()
                });
                return Verdict::Allow;
            }
            let own = cwd
                .as_deref()
                .and_then(|c| checkout_of(world, c))
                .filter(|c| *c != world.leader && !active.iter().any(|a| a.path == *c));
            let spec = (None, None, None, LedgerReadState::NotAttempted, None, None);
            let c = Ctx {
                mode: Mode::Unbound,
                protected: all_protected(own.as_deref()),
                own,
                own_runtime: None,
                controller: vec![world.common.join("agent-flow").join("runs")],
                active,
                cwd,
                home: home(),
                cdpath: cdpath(),
                launcher: &launcher,
            };
            (spec, c)
        }
    };
    let block = match event.tool.class {
        ToolClass::Command => event
            .command
            .as_deref()
            .and_then(|c| judge::judge_command(&ctx, c)),
        ToolClass::Write | ToolClass::Edit => judge::judge_paths(&ctx, &event.paths),
        _ => None,
    };
    let (run_alias, task, attempt, st, err, snap) = bound_spec;
    match block {
        None => {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::GuardHostWorktreeAllowed),
                run_alias,
                task,
                attempt,
                host_session_id: event.session_id.clone(),
                ledger_read_state: Some(st),
                ledger_read_error: err,
                ledger_snapshot: snap,
                terminal: true,
                ..DiagSpec::default()
            });
            Verdict::Allow
        }
        Some(block) => {
            let tail = match &state {
                Session::Bound(b) => format!(
                    "\nresume from the bound worktree {}: `af continue --worktree {}`",
                    b.checkout, b.ws
                ),
                Session::Unbound => unbound_lines(world),
            };
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::GuardHostWorktreeBlocked),
                run_alias,
                task,
                attempt,
                host_session_id: event.session_id.clone(),
                ledger_read_state: Some(st),
                ledger_read_error: err,
                ledger_snapshot: snap,
                terminal: true,
                ..DiagSpec::default()
            });
            Verdict::Block(format!("af guard [{}]: {}{tail}", block.rule, block.detail))
        }
    }
}

/// `git commit|push` on a protected branch of the checkout it really runs in
/// (the same wrapper/`cd` reading as the boundary judge, #169).
fn protected_branch(event: &HostEvent, diag: &mut HookDiag) -> Verdict {
    if event.event != EventKind::PreTool || event.tool.class != ToolClass::Command {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::ProtectedBranchAllowed),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Some(command) = event.command.as_deref() else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::ProtectedBranchAllowed),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let never = |_: &str, _: Option<&Path>| false;
    let ctx = Ctx {
        mode: Mode::Unbound,
        own: None,
        own_runtime: None,
        controller: Vec::new(),
        protected: Vec::new(),
        active: Vec::new(),
        cwd: event_cwd(event),
        home: home(),
        cdpath: cdpath(),
        launcher: &never,
    };
    match judge::protected_branch(&ctx, command, &branch_of) {
        Some(branch) => {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::ProtectedBranchBlocked),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            Verdict::Block(format!(
                "BLOCKED: 보호 브랜치 '{branch}'에서 직접 커밋/푸시하지 마세요. 작업 worktree(af continue --worktree <int>)에서 하세요."
            ))
        }
        None => {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::ProtectedBranchAllowed),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            Verdict::Allow
        }
    }
}

fn branch_of(dir: &Path, git_dir: Option<&Path>) -> Option<String> {
    let gd = match git_dir {
        Some(g) => g.to_path_buf(),
        None => {
            let top = dir.ancestors().find(|d| d.join(".git").exists())?;
            repo::git_dir(top)?
        }
    };
    let common = repo::common_of(&gd);
    let head = repo::head(&gd, &common)?;
    let name = head.branch?.strip_prefix("refs/heads/")?.to_owned();
    if PROTECTED_BRANCHES.contains(&name.as_str()) {
        Some(name)
    } else {
        None
    }
}

/// A single simple lifecycle command and its options.
struct Lifecycle {
    verb: String,
    worktree: Option<String>,
    take_over: bool,
    command: bool,
}

fn single_lifecycle(world: &World, command: &str, cwd: Option<&Path>) -> Option<Lifecycle> {
    let script = shell::parse(command).ok()?;
    let mut cmds = script.items.iter().filter_map(|i| match i {
        Item::Cmd(c) => Some(c),
        _ => None,
    });
    let cmd = cmds.next()?;
    if cmds.next().is_some()
        || script.items.len() != 1
        || !cmd.redirects.is_empty()
        || !cmd.assignments.is_empty()
        || cmd.keyword
        || cmd.words.iter().any(|w| !w.complete || !w.subs.is_empty())
    {
        return None;
    }
    let words: Vec<&str> = cmd.words.iter().map(|w| w.value.as_str()).collect();
    if !(world.launcher())(words.first()?, cwd) || !LIFECYCLE_EXEMPT.contains(words.get(1)?) {
        return None;
    }
    let mut out = Lifecycle {
        verb: (*words.get(1)?).to_owned(),
        worktree: None,
        take_over: false,
        command: false,
    };
    let mut k = 2;
    while k < words.len() {
        match words[k] {
            "--worktree" => {
                out.worktree = words.get(k + 1).map(|s| (*s).to_owned());
                k += 1;
            }
            "--take-over" => out.take_over = true,
            "--command" if words.get(k + 1).is_some() => {
                out.command = true;
                k += 1;
            }
            w if w.starts_with("--worktree=") => {
                out.worktree = Some(w["--worktree=".len()..].to_owned())
            }
            _ => {}
        }
        k += 1;
    }
    Some(out)
}

/// A lifecycle call wrapped in a pipe, redirect or command list never binds
/// (#291: only a single direct call's own output is read), but it is never
/// silent either (§33.7, 2026-10-28): an unbound session is told that no
/// binding was recorded and given the direct command to rerun. The live
/// owner session needs no binding: its wrapped call gets what its direct
/// call gets — the current render and token ([`owner_render`], §33.7
/// 2026-11-12) — read from the binding log, never from the wrapped output.
fn wrapped_lifecycle(
    world: &World,
    host: Host,
    event: &HostEvent,
    command: &str,
    cwd: Option<&Path>,
    next: Option<&str>,
    diag: &mut HookDiag,
) -> Verdict {
    let Ok(script) = shell::parse(command) else {
        return Verdict::Allow;
    };
    let launcher = world.launcher();
    let verb = script.items.iter().find_map(|item| match item {
        Item::Cmd(cmd) => {
            let first = cmd.words.first()?;
            let second = cmd.words.get(1)?;
            (launcher(&first.value, cwd) && LIFECYCLE_EXEMPT.contains(&second.value.as_str()))
                .then(|| second.value.clone())
        }
        _ => None,
    });
    let Some(verb) = verb else {
        return Verdict::Allow;
    };
    if let Session::Bound(b) = session(world, host, event) {
        if event.agent_id.is_some() {
            let (st, err, snap) = world.snapshot_for_run(
                &b.run,
                ReadSource::WorldLoaded,
                Some(ConsumedBy::WrappedBind),
            );
            let recs = world.run(&b.run).and_then(|i| i.records.as_deref());
            let task = recs.and_then(|r| binding::task_of(r, &b.nonce_digest));
            let inv = recs.and_then(|r| active_invocation(r, b.attempt, task.as_deref()));
            let sess_gen = recs.map(|r| session_gen_count(r, &b.session_id));
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::SubagentCall),
                run_alias: Some(b.run.clone()),
                task,
                attempt: Some(b.attempt),
                invocation: inv,
                host_session_id: event.session_id.clone(),
                session_generation: sess_gen,
                ledger_read_state: Some(st),
                ledger_read_error: err,
                ledger_snapshot: snap,
                terminal: false,
            });
            return Verdict::Allow;
        }
        return owner_render(world, host, &b, diag);
    }
    let rerun = next
        .filter(|n| worktree_of(n).is_some())
        .unwrap_or("af continue");
    diag.push(DiagSpec {
        verdict_category: Some(VerdictCategory::HookError),
        reason_code: Some(ReasonCode::WrappedLifecycleRefused),
        host_session_id: event.session_id.clone(),
        terminal: true,
        ..DiagSpec::default()
    });
    Verdict::BindFailed(format!(
        "af hook bind-host-worktree: `af {verb}` ran wrapped in a pipe, redirect or command list \
         (`|`, `>`, `2>&1`, `cd … &&`), so no binding was recorded and this session is not bound. \
         Rerun it as a single direct command from the checkout, with nothing around it: {rerun}"
    ))
}

fn active_invocation(records: &[Record], attempt: u64, task: Option<&str>) -> Option<String> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e)
            if e.attempt == Some(attempt) && r.task.as_deref().is_none_or(|t| Some(t) == task) =>
        {
            Some(e.invocation.clone())
        }
        _ => None,
    })
}

fn session_gen_count(records: &[Record], session_id: &str) -> u64 {
    records
        .iter()
        .filter(
            |r| matches!(&r.payload, Payload::SessionGeneration(g) if g.session_id == session_id),
        )
        .count() as u64
}

/// The `continue_receipt:` line of an rc-0 lifecycle call names this verb
/// and run (#327; printed by the CLI, never stored).
fn receipt_matches(line: Option<&str>, verb: &str, run: &str) -> bool {
    let Some(value) = line.and_then(|l| serde_json::from_str::<Value>(l).ok()) else {
        return false;
    };
    value["schema"] == json!(1)
        && value["verb"] == json!(verb)
        && value["run"] == json!(run)
        && value["exit"] == json!(0)
}

fn worktree_of(next_command: &str) -> Option<String> {
    let words = shell::argv_words(next_command)?;
    let k = words.iter().position(|w| w == "--worktree")?;
    words.get(k + 1).cloned()
}

fn is_uuidv7(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
        && b[14] == b'7'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}

fn fresh_snapshot(records: &[Record]) -> Option<LedgerSnapshot> {
    records.last().map(|r| LedgerSnapshot {
        seq: r.seq,
        hash: r.hash.clone(),
        read_source: ReadSource::DirFreshLocked,
        consumed_by: None,
    })
}

fn bind_fail(
    diag: &mut HookDiag,
    reason: ReasonCode,
    run: &str,
    sid: Option<&str>,
    attempt: Option<u64>,
    read: (
        LedgerReadState,
        Option<LedgerReadError>,
        Option<LedgerSnapshot>,
    ),
    why: String,
) -> Verdict {
    diag.push(DiagSpec {
        verdict_category: Some(VerdictCategory::HookError),
        reason_code: Some(reason),
        run_alias: Some(run.to_owned()),
        attempt,
        host_session_id: sid.map(str::to_owned),
        ledger_read_state: Some(read.0),
        ledger_read_error: read.1,
        ledger_snapshot: read.2,
        terminal: true,
        ..DiagSpec::default()
    });
    Verdict::BindFailed(format!("af hook bind-host-worktree: {why}"))
}

fn bind(world: &World, host: Host, event: &HostEvent, diag: &mut HookDiag) -> Verdict {
    if !matches!(
        event.event,
        EventKind::PostTool | EventKind::PostToolFailure
    ) || event.tool.class != ToolClass::Command
    {
        return Verdict::Allow;
    }
    if event.event == EventKind::PostToolFailure
        || event.exit_code.is_some_and(|c| c != 0)
        || event.host_reported_success == Some(false)
    {
        return Verdict::Allow;
    }
    let Some(command) = event.command.as_deref() else {
        return Verdict::Allow;
    };
    let cwd = event_cwd(event);
    let line = |prefix: &str| {
        event
            .output_lines
            .iter()
            .rev()
            .find(|l| l.prefix == prefix)
            .map(|l| l.text.clone())
    };
    let status: Option<Value> = line("status_json").and_then(|t| serde_json::from_str(&t).ok());
    let next = status
        .as_ref()
        .and_then(|s| s.get("next_command"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| line("next_command"));
    let Some(lifecycle) = single_lifecycle(world, command, cwd.as_deref()) else {
        return wrapped_lifecycle(
            world,
            host,
            event,
            command,
            cwd.as_deref(),
            next.as_deref(),
            diag,
        );
    };
    let Some(ws_name) = next.as_deref().and_then(worktree_of) else {
        return Verdict::Allow;
    };
    let takeover_line = line("binding_takeover");
    let run = match status
        .as_ref()
        .and_then(|s| s.get("run"))
        .and_then(Value::as_str)
    {
        Some(run) => run.to_owned(),
        None => ws_name.strip_prefix("int-").unwrap_or("").to_owned(),
    };
    let Some(session_id) = event.session_id.clone() else {
        return bind_fail(
            diag,
            ReasonCode::BindFailedNoSessionId,
            &run,
            None,
            None,
            (LedgerReadState::NotAttempted, None, None),
            "the payload has no host session id — nothing can be bound".into(),
        );
    };
    // #327: a host whose post event fires on failures too and reports no
    // result (Codex) binds only on the lifecycle's own rc-0 receipt line.
    let unreported =
        af_host::caps::capabilities(host).is_some_and(|c| c.post_tool_result == Some("unreported"));
    if unreported && !receipt_matches(line("continue_receipt").as_deref(), &lifecycle.verb, &run) {
        return bind_fail(
            diag,
            ReasonCode::BindFailedReceiptMismatch,
            &run,
            Some(&session_id),
            None,
            (LedgerReadState::NotAttempted, None, None),
            format!(
                "`af {}` did not report a successful end (no matching continue_receipt line) — no binding was \
                 recorded; rerun it as a single direct command",
                lifecycle.verb
            ),
        );
    }
    let layout = Layout::new(&world.leader, &world.common);
    let problems = af_install::status::hook_integrity(&layout, &world.record);
    if !problems.is_empty() {
        return bind_fail(
            diag,
            ReasonCode::BindFailedHookIntegrity,
            &run,
            Some(&session_id),
            None,
            (LedgerReadState::NotAttempted, None, None),
            format!(
                "hook integrity: {} — no binding was recorded (see `af status`)",
                problems.join("; ")
            ),
        );
    }
    let info = world.run(&run).filter(|r| r.active && is_uuidv7(&run));
    let Some((info, records)) = info.and_then(|i| i.records.as_deref().map(|r| (i, r))) else {
        let snap_state =
            world.snapshot_for_run(&run, ReadSource::WorldLoaded, Some(ConsumedBy::BindDirect));
        return bind_fail(
            diag,
            ReasonCode::BindFailedRunNotActive,
            &run,
            Some(&session_id),
            None,
            snap_state,
            format!("run {run:?} is not a verified active run of this repository"),
        );
    };
    let (w_st, w_err, w_snap) =
        world.snapshot_for_run(&run, ReadSource::WorldLoaded, Some(ConsumedBy::BindDirect));
    if !info.claim || binding::ended(records) {
        return bind_fail(
            diag,
            ReasonCode::BindFailedRunEnded,
            &run,
            Some(&session_id),
            None,
            (w_st, w_err, w_snap),
            format!("run {run} is not a verified active run of this repository"),
        );
    }
    let Some(ws_path) = binding::allocated_ws(records, &ws_name) else {
        return bind_fail(
            diag,
            ReasonCode::BindFailedUnallocatedWs,
            &run,
            Some(&session_id),
            None,
            (w_st, w_err, w_snap),
            format!("{ws_name} is not an int ws of run {run}"),
        );
    };
    let ws_path = canonical(Path::new(&ws_path));
    let Some(registration) = repo::registration(&world.common, &ws_path) else {
        return bind_fail(
            diag,
            ReasonCode::BindFailedUnregisteredWs,
            &run,
            Some(&session_id),
            None,
            (w_st, w_err, w_snap),
            format!(
                "{} is not a registered worktree of this repository",
                ws_path.display()
            ),
        );
    };
    if let Some(other) = world.live_bindings().into_iter().find(|b| {
        b.host == host.name() && b.session_id == session_id && !(b.run == run && b.ws == ws_name)
    }) {
        return bind_fail(
            diag,
            ReasonCode::BindFailedSessionCollision,
            &run,
            Some(&session_id),
            None,
            (w_st, w_err, w_snap),
            format!(
                "already bound — this session is bound to run {} ({}); run {run} belongs to a new session \
                 (one session does not move between checkouts)",
                other.run, other.ws
            ),
        );
    }
    // Re-check the holder and publish under the run's ledger lock (§32.9):
    // the binding log is controller state, derived from the ledger here.
    if let Some(leader) = af_install::target::leader_of(&world.common) {
        crate::control::sweep_tombstoned_requests(
            &leader,
            &world.common,
            BIND_LOCK_TIMEOUT.min(std::time::Duration::from_secs(2)),
            None,
        );
    }
    let dir = match RunDir::open(&world.common, &run) {
        Ok(dir) => dir,
        Err(e) => {
            return bind_fail(
                diag,
                ReasonCode::BindFailedRunDirOpen,
                &run,
                Some(&session_id),
                None,
                (
                    LedgerReadState::IoFailed,
                    Some(LedgerReadError {
                        code: LedgerReadErrorCode::IoError,
                        line: None,
                        schema_found: None,
                    }),
                    None,
                ),
                format!("cannot open run {run}: {e}"),
            );
        }
    };
    let _lock = match dir.lock_timeout(BIND_LOCK_TIMEOUT) {
        Ok(lock) => lock,
        Err(e) => {
            return bind_fail(
                diag,
                ReasonCode::BindFailedLockTimeout,
                &run,
                Some(&session_id),
                None,
                (LedgerReadState::NotAttempted, None, None),
                format!("could not take the run lock of {run}: {e}"),
            );
        }
    };
    let fresh_bytes = match dir.read_ledger() {
        Ok(bytes) => bytes,
        Err(_) => {
            return bind_fail(
                diag,
                ReasonCode::BindFailedLedgerIo,
                &run,
                Some(&session_id),
                None,
                (
                    LedgerReadState::IoFailed,
                    Some(LedgerReadError {
                        code: LedgerReadErrorCode::IoError,
                        line: None,
                        schema_found: None,
                    }),
                    None,
                ),
                format!("run {run} is not a verified active run of this repository"),
            );
        }
    };
    let read = af_core::read(&fresh_bytes, &run);
    if read.error.is_some() {
        return bind_fail(
            diag,
            ReasonCode::BindFailedLedgerCorrupted,
            &run,
            Some(&session_id),
            None,
            (
                LedgerReadState::ParseFailed,
                diag::map_ledger_read_error(&fresh_bytes, &read),
                None,
            ),
            format!("run {run} is not a verified active run of this repository"),
        );
    }
    if binding::ended(&read.ledger.records) {
        let f_snap = fresh_snapshot(&read.ledger.records);
        return bind_fail(
            diag,
            ReasonCode::BindFailedFreshRunEnded,
            &run,
            Some(&session_id),
            None,
            (LedgerReadState::Loaded, None, f_snap),
            format!("run {run} is not a verified active run of this repository"),
        );
    }
    let fresh = read.ledger.records;
    let f_snap = fresh_snapshot(&fresh);
    // The int ws is bound at the run's session attempt: its own task's latest,
    // never a slice reserved after it (unit brief O9; in a graph without a
    // fan_out every attempt is that task's).
    let latest = binding::session_latest(&fresh);
    let fresh_task = binding::task_of(&fresh, &latest.nonce_digest);
    let fresh_inv = active_invocation(&fresh, latest.attempt, fresh_task.as_deref());
    let fresh_gen = session_gen_count(&fresh, &session_id);
    let all = binding::read_run(&world.common, &run);
    let owner = binding::owner(&all, &run, &ws_name, latest.attempt).cloned();
    let owner_live = owner.as_ref().is_some_and(|o| {
        binding::not_live(o, Some(&fresh), info.claim, &world.common, &all).is_none()
    });
    let ended_owner = owner
        .as_ref()
        .filter(|_| owner_live)
        .or_else(|| {
            owner
                .is_none()
                .then(|| binding::carried_owner(&all, &fresh, &run, &ws_name))
                .flatten()
        })
        .filter(|o| o.session_id != session_id && o.registration == registration)
        .filter(|o| crate::owner_process::liveness(o.process.as_ref()) == OwnerLiveness::Gone)
        .cloned();
    if owner.as_ref().is_some_and(|o| o.session_id == session_id) && owner_live {
        // A subagent's call (`agent_id`) neither receives the owner's render
        // nor uses it up (§33.7, 2026-11-12); the owner gets it after its
        // own next call.
        if event.agent_id.is_some() {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::SubagentCall),
                run_alias: Some(run),
                task: fresh_task,
                attempt: Some(latest.attempt),
                invocation: fresh_inv,
                host_session_id: Some(session_id),
                session_generation: Some(fresh_gen),
                ledger_read_state: Some(LedgerReadState::Loaded),
                ledger_snapshot: f_snap,
                terminal: false,
                ..DiagSpec::default()
            });
            return Verdict::Allow;
        }
        // The owner's own call is idempotent; it gets the current render —
        // or one reference line when it already holds it (R14).
        let held = holds_render(world, host, &run, &fresh, &ws_path, &session_id);
        let cap = diag.emitted.len();
        let ctx_verdict = with_session(
            owner_context(
                OwnerCtxInput {
                    dir: &dir,
                    common: &world.common,
                    run: &run,
                    records: &fresh,
                    ws: &ws_path,
                    live: "",
                    held,
                    read_source: ReadSource::DirFreshLocked,
                    consumed_by: None,
                    session_id: Some(&session_id),
                    snapshot: f_snap,
                },
                diag,
            ),
            &session_id,
        );
        if ctx_verdict == Verdict::Allow {
            diag.emitted.truncate(cap);
        } else if SUBMISSION.with(|s| s.borrow().is_some()) {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::RenderHanded),
                run_alias: Some(run),
                task: fresh_task,
                attempt: Some(latest.attempt),
                invocation: fresh_inv,
                host_session_id: Some(session_id),
                session_generation: Some(fresh_gen),
                ledger_read_state: Some(LedgerReadState::Loaded),
                ledger_snapshot: fresh_snapshot(&fresh),
                terminal: false,
                ..DiagSpec::default()
            });
        }
        return ctx_verdict;
    }
    if let Some(token) = &takeover_line {
        let receipted = lifecycle.verb == "continue"
            && lifecycle.command
            && line("continue_receipt").is_some_and(|marker| {
                crate::lifecycle::command_binding_receipt(&fresh, &run, &marker)
            })
            && dir.confirm_durable(&_lock).is_ok();
        if !(lifecycle.take_over || receipted)
            || lifecycle.worktree.as_deref() != Some(ws_name.as_str())
        {
            return bind_fail(
                diag,
                ReasonCode::BindFailedTakeoverWithoutWs,
                &run,
                Some(&session_id),
                Some(latest.attempt),
                (LedgerReadState::Loaded, None, f_snap),
                format!(
                    "a take-over binds only `af continue --worktree {ws_name} --take-over` (explicit --worktree)"
                ),
            );
        }
        if !latest.takeover || *token != format!("{}:{}", latest.attempt, latest.nonce_digest) {
            return bind_fail(
                diag,
                ReasonCode::BindFailedTakeoverTokenMismatch,
                &run,
                Some(&session_id),
                Some(latest.attempt),
                (LedgerReadState::Loaded, None, f_snap),
                format!(
                    "the binding_takeover line does not name the latest take-over attempt of run {run}"
                ),
            );
        }
        // The take-over attempt is owned by the first binder of that attempt.
        if owner.as_ref().is_some_and(|o| o.session_id != session_id) {
            return bind_fail(
                diag,
                ReasonCode::BindFailedTakeoverAlreadyOwned,
                &run,
                Some(&session_id),
                Some(latest.attempt),
                (LedgerReadState::Loaded, None, f_snap),
                format!(
                    "attempt {} of run {run} was already taken over by another session — a take-over reply binds once",
                    latest.attempt
                ),
            );
        }
    } else if latest.takeover && ended_owner.is_none() {
        return bind_fail(
            diag,
            ReasonCode::BindFailedTakeoverRequired,
            &run,
            Some(&session_id),
            Some(latest.attempt),
            (LedgerReadState::Loaded, None, f_snap),
            format!(
                "attempt {} of run {run} was reserved by a take-over; bind it with the `binding_takeover:` line of that \
                 `continue --take-over`",
                latest.attempt
            ),
        );
    } else if owner.is_none()
        && let Some(carried) = binding::carried_owner(&all, &fresh, &run, &ws_name)
        && carried.session_id != session_id
        && ended_owner.is_none()
    {
        return bind_fail(
            diag,
            ReasonCode::BindFailedCarriedOwnerCollision,
            &run,
            Some(&session_id),
            Some(latest.attempt),
            (LedgerReadState::Loaded, None, f_snap),
            format!(
                "attempt {} of run {run} carries the owner of attempt {} — this session stays unbound; only \
                 `af continue --worktree {ws_name} --take-over` transfers ownership",
                latest.attempt, carried.attempt
            ),
        );
    } else if owner_live && ended_owner.is_none() {
        let lines = unbound_lines(world);
        return bind_fail(
            diag,
            ReasonCode::BindFailedExistingOwnerLive,
            &run,
            Some(&session_id),
            Some(latest.attempt),
            (LedgerReadState::Loaded, None, f_snap),
            format!("{ws_name} is bound to another session — this session stays unbound.{lines}"),
        );
    }
    let now = crate::now_rfc3339();
    // Integrity was checked above; the leader snapshot is taken now (#100).
    let snapshot = world.snapshot();
    let seq = binding::next_seq(&all, &run);
    let new = Binding {
        schema: binding::SCHEMA,
        host: host.name().to_owned(),
        session_id: session_id.clone(),
        run: run.clone(),
        ws: ws_name,
        checkout: ws_path.to_string_lossy().into_owned(),
        registration,
        attempt: latest.attempt,
        nonce_digest: latest.nonce_digest,
        seq,
        bound_at: now,
        leader_snapshot: snapshot,
        transcript_path: event.transcript_path.clone(),
        process: crate::owner_process::observe(&world.record, host.name()),
        succeeds: ended_owner
            .filter(|o| o.attempt == latest.attempt)
            .map(|o| o.seq),
    };
    match binding::append(&world.common, &new) {
        // The binding stands; a subagent's call gets no render (§33.7).
        Ok(()) if event.agent_id.is_some() => {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::SubagentCall),
                run_alias: Some(run),
                task: fresh_task,
                attempt: Some(latest.attempt),
                invocation: fresh_inv,
                host_session_id: Some(session_id),
                session_generation: Some(fresh_gen),
                ledger_read_state: Some(LedgerReadState::Loaded),
                ledger_snapshot: f_snap,
                terminal: false,
                ..DiagSpec::default()
            });
            Verdict::Allow
        }
        Ok(()) => {
            diag.bound_fresh_in_bind = true;
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::BindAllowedProceedsToRender),
                run_alias: Some(run.clone()),
                task: fresh_task.clone(),
                attempt: Some(latest.attempt),
                invocation: fresh_inv.clone(),
                host_session_id: Some(new.session_id.clone()),
                session_generation: Some(fresh_gen),
                ledger_read_state: Some(LedgerReadState::Loaded),
                ledger_snapshot: f_snap.clone(),
                terminal: false,
                ..DiagSpec::default()
            });
            let ctx_verdict = with_session(
                owner_context(
                    OwnerCtxInput {
                        dir: &dir,
                        common: &world.common,
                        run: &run,
                        records: &fresh,
                        ws: &ws_path,
                        live: "",
                        held: None,
                        read_source: ReadSource::DirFreshLocked,
                        consumed_by: None,
                        session_id: Some(&new.session_id),
                        snapshot: f_snap,
                    },
                    diag,
                ),
                &new.session_id,
            );
            if SUBMISSION.with(|s| s.borrow().is_some()) {
                diag.push(DiagSpec {
                    verdict_category: Some(VerdictCategory::Observed),
                    reason_code: Some(ReasonCode::RenderHanded),
                    run_alias: Some(run),
                    task: fresh_task,
                    attempt: Some(latest.attempt),
                    invocation: fresh_inv,
                    host_session_id: Some(new.session_id),
                    session_generation: Some(fresh_gen),
                    ledger_read_state: Some(LedgerReadState::Loaded),
                    ledger_snapshot: fresh_snapshot(&fresh),
                    terminal: false,
                    ..DiagSpec::default()
                });
            }
            ctx_verdict
        }
        Err(e) => bind_fail(
            diag,
            ReasonCode::BindFailedAppendFailed,
            &run,
            Some(&new.session_id),
            Some(latest.attempt),
            (LedgerReadState::Loaded, None, f_snap),
            e,
        ),
    }
}

/// A render the bind hook is about to hand to the owner session; recorded
/// in the ws spool only after the stdout write succeeded (§33.1·§33.2 (5)).
struct Submission {
    ws: PathBuf,
    event: &'static str,
    channel: &'static str,
    cause: Option<String>,
    session_id: Option<String>,
    render: Option<(String, u64, String, u64, String)>,
    scope: &'static str,
    run: String,
    task: String,
    attempt: u64,
    generation: Option<u64>,
    snapshot: Option<LedgerSnapshot>,
}

impl Submission {
    fn line(&self) -> Vec<u8> {
        let (invocation, attempt, sha256, bytes, digest) = match &self.render {
            Some((i, a, s, b, d)) => (json!(i), json!(a), json!(s), json!(b), json!(d)),
            None => (
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
            ),
        };
        let mut out = serde_json::to_vec(&json!({
            "schema": 1, "event": self.event, "channel": self.channel, "cause": self.cause,
            "session_id": self.session_id, "invocation": invocation, "attempt": attempt,
            "bytes": bytes, "sha256": sha256, "scope": self.scope, "render_digest": digest,
        }))
        .expect("serialises");
        out.push(b'\n');
        out
    }

    fn record_checked(&self) -> bool {
        if let Err(e) = spool::append_named(&self.ws, spool::RENDERS, &self.line()) {
            let _ = writeln!(
                io::stderr().lock(),
                "af hook: render submission not recorded: {e}"
            );
            return false;
        }
        true
    }
}

thread_local! {
    static SUBMISSION: std::cell::RefCell<Option<Submission>> = const { std::cell::RefCell::new(None) };
}

/// Write the hook's stdout, then — only when that write and its flush
/// succeeded — the pending render submission (`renders.jsonl`).
fn emit_submitted(stdout: &str, diag: &mut HookDiag) -> bool {
    let Some(mut sub) = SUBMISSION.with(|s| s.borrow_mut().take()) else {
        return false;
    };
    let inv = sub.render.as_ref().map(|r| r.0.clone());
    let mut out = io::stdout().lock();
    if out
        .write_all(stdout.as_bytes())
        .and_then(|()| out.flush())
        .is_err()
    {
        if sub.event == "session_start" {
            sub.render = None;
            let _ = sub.record_checked();
        }
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::HookError),
            reason_code: Some(ReasonCode::RenderHandedStdoutFailed),
            run_alias: Some(sub.run),
            task: Some(sub.task),
            attempt: Some(sub.attempt),
            invocation: inv,
            host_session_id: sub.session_id,
            session_generation: sub.generation,
            ledger_read_state: Some(LedgerReadState::Loaded),
            ledger_snapshot: sub.snapshot,
            terminal: true,
            ..DiagSpec::default()
        });
        return true;
    }
    let ok = sub.record_checked();
    let (cat, reason) = if ok {
        (
            VerdictCategory::SubmittedUncollected,
            ReasonCode::PendingLedgerCollection,
        )
    } else {
        (
            VerdictCategory::HookError,
            ReasonCode::StdoutFlushedSpoolAppendFailed,
        )
    };
    diag.push(DiagSpec {
        verdict_category: Some(cat),
        reason_code: Some(reason),
        run_alias: Some(sub.run),
        task: Some(sub.task),
        attempt: Some(sub.attempt),
        invocation: inv,
        host_session_id: sub.session_id,
        session_generation: sub.generation,
        ledger_read_state: Some(LedgerReadState::Loaded),
        ledger_snapshot: sub.snapshot,
        terminal: true,
        ..DiagSpec::default()
    });
    true
}

/// Name the session a pending bind submission belongs to (its context
/// generation is counted per session, §33.10).
fn with_session(verdict: Verdict, session_id: &str) -> Verdict {
    SUBMISSION.with(|s| {
        if let Some(sub) = s.borrow_mut().as_mut() {
            sub.session_id = Some(session_id.to_owned());
        }
    });
    verdict
}

/// What the live owner session `b` of the latest attempt gets after its own
/// lifecycle call, whatever its shape (§33.7, 2026-11-12): the same as after
/// a direct call — the current render and token, or the reference line when
/// it holds that render (R14). Nothing for any other state.
fn owner_render(world: &World, host: Host, b: &Binding, diag: &mut HookDiag) -> Verdict {
    let Some(records) = world
        .run(&b.run)
        .filter(|r| r.active)
        .and_then(|r| r.records.as_deref())
    else {
        return Verdict::Allow;
    };
    if binding::ended(records) || binding::latest_for(records, b).attempt != b.attempt {
        return Verdict::Allow;
    }
    let Ok(dir) = RunDir::open(&world.common, &b.run) else {
        return Verdict::Allow;
    };
    let ws = canonical(Path::new(&b.checkout));
    let held = holds_render(world, host, &b.run, records, &ws, &b.session_id);
    let (st, _, snap) = world.snapshot_for_run(
        &b.run,
        ReadSource::WorldLoaded,
        Some(ConsumedBy::WrappedBind),
    );
    let captured_before = diag.emitted.len();
    let verdict = with_session(
        owner_context(
            OwnerCtxInput {
                dir: &dir,
                common: &world.common,
                run: &b.run,
                records,
                ws: &ws,
                live: "",
                held,
                read_source: ReadSource::WorldLoaded,
                consumed_by: Some(ConsumedBy::WrappedBind),
                session_id: Some(&b.session_id),
                snapshot: if st == LedgerReadState::Loaded {
                    snap.clone()
                } else {
                    None
                },
            },
            diag,
        ),
        &b.session_id,
    );
    if verdict == Verdict::Allow {
        diag.emitted.truncate(captured_before);
        return Verdict::Allow;
    }
    if SUBMISSION.with(|s| s.borrow().is_some()) {
        let task = binding::task_of(records, &b.nonce_digest);
        let inv = active_invocation(records, b.attempt, task.as_deref());
        let sess_gen = session_gen_count(records, &b.session_id);
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::RenderHanded),
            run_alias: Some(b.run.clone()),
            task,
            attempt: Some(b.attempt),
            invocation: inv,
            host_session_id: Some(b.session_id.clone()),
            session_generation: Some(sess_gen),
            ledger_read_state: Some(st),
            ledger_snapshot: snap,
            terminal: false,
            ..DiagSpec::default()
        });
    }
    verdict
}

/// The largest render spool [`handed`] reads (lines of a few hundred bytes).
const MAX_RENDER_SPOOL_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HandedCheck {
    No,
    Yes,
    SpoolReadFailed,
    SpoolOversized,
}

/// Whether the ws render spool records that `emitted` was handed to
/// `session` — in any scope (a body, an elided or pointer form, a reference
/// line) and on any channel. A spool that is there but cannot be read counts
/// as handed: it must not turn every later call into a render.
fn handed_checked(
    ws: &Path,
    session: &str,
    emitted: &af_core::record::RenderEmitted,
) -> HandedCheck {
    let path = ws.join(spool::SCRATCH).join(spool::RENDERS);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return HandedCheck::No,
        Ok(m) if !m.is_file() => return HandedCheck::SpoolReadFailed,
        Ok(m) if m.len() > MAX_RENDER_SPOOL_BYTES => return HandedCheck::SpoolOversized,
        Ok(_) => {}
        Err(_) => return HandedCheck::SpoolReadFailed,
    }
    let Ok(Some(bytes)) = af_install::fsutil::read_regular(&path) else {
        return HandedCheck::SpoolReadFailed;
    };
    let found = bytes
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .any(|v| {
            let digest = match &v["render_digest"] {
                Value::Null => &v["sha256"],
                d => d,
            };
            v["session_id"] == json!(session)
                && v["invocation"] == json!(emitted.invocation)
                && v["attempt"] == json!(emitted.attempt)
                && *digest == json!(emitted.render_digest)
        });
    if found {
        HandedCheck::Yes
    } else {
        HandedCheck::No
    }
}

enum UnhandedStatus {
    Unhanded,
    RunEnded,
    StaleAttempt,
    DecisionNotRender,
    NoEmittedRender,
    AlreadyHanded,
    SpoolReadFailed,
    SpoolOversized,
}

/// The render of the latest attempt that its live owner session `b` has
/// not been handed yet (§33.7, 2026-11-12): the run renders, that attempt
/// has a recorded render, and no spool line hands it to `b`'s session.
fn unhanded_render_checked(b: &Binding, records: &[Record]) -> UnhandedStatus {
    if binding::ended(records) {
        return UnhandedStatus::RunEnded;
    }
    if binding::latest_for(records, b).attempt != b.attempt {
        return UnhandedStatus::StaleAttempt;
    }
    if af_core::next::fold(records).decide() != af_core::Decision::Render {
        return UnhandedStatus::DecisionNotRender;
    }
    let task = binding::task_of(records, &b.nonce_digest);
    let Some(emitted) = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e)
            if e.attempt == Some(b.attempt)
                && r.task.as_deref().is_none_or(|t| Some(t) == task.as_deref()) =>
        {
            Some(e)
        }
        _ => None,
    }) else {
        return UnhandedStatus::NoEmittedRender;
    };
    match handed_checked(&canonical(Path::new(&b.checkout)), &b.session_id, emitted) {
        HandedCheck::No => UnhandedStatus::Unhanded,
        HandedCheck::Yes => UnhandedStatus::AlreadyHanded,
        HandedCheck::SpoolReadFailed => UnhandedStatus::SpoolReadFailed,
        HandedCheck::SpoolOversized => UnhandedStatus::SpoolOversized,
    }
}

#[cfg(test)]
pub(crate) fn pending_render_events_for_test(
    world: &World,
    host: Host,
    event: &HostEvent,
    name: &str,
) -> (Verdict, Vec<crate::diag::EventDraft>) {
    let mut diag = HookDiag::new(name);
    diag.set_host(host.name(), None);
    diag.set_event(event);
    diag.set_common(world.common.clone());
    diag.binding_corrupt_lines = world.binding_corrupt_count();
    let verdict = pending_render(world, host, event, &mut diag);
    (verdict, diag.emitted)
}

fn check_bound_ledger_health(info: &RunInfo, b: &Binding, diag: &mut HookDiag) -> bool {
    let reason = match info.ledger_read_state {
        LedgerReadState::ParseFailed => ReasonCode::TargetRunLedgerCorrupted,
        LedgerReadState::IoFailed => ReasonCode::TargetRunLedgerIoFailed,
        _ => return true,
    };
    diag.push(DiagSpec {
        verdict_category: Some(VerdictCategory::HookError),
        reason_code: Some(reason),
        run_alias: Some(b.run.clone()),
        attempt: Some(b.attempt),
        host_session_id: Some(b.session_id.clone()),
        ledger_read_state: Some(info.ledger_read_state),
        ledger_read_error: info.ledger_read_error.clone(),
        terminal: true,
        ..DiagSpec::default()
    });
    false
}

/// A render the live owner session of the latest attempt has not been
/// handed yet goes out after its next tool call, whatever that call was
/// (§33.7, 2026-11-12): a wrapped `af continue` or `af status`, a call the
/// host moved to the background and the call after it, another `af` verb,
/// any command or tool. The receiver is the binding-log projection (INV-7),
/// exactly as for `session-render`: neither the call's shape nor its output
/// is read, so no other session — unbound, another one, a taken-over owner
/// — ever gets the render or the token. Once per render (its spool line);
/// a subagent's call (`agent_id`) neither receives it nor uses it up.
fn pending_render(world: &World, host: Host, event: &HostEvent, diag: &mut HookDiag) -> Verdict {
    if event.event != EventKind::PostTool || event.agent_id.is_some() {
        let reason = if event.agent_id.is_some() {
            ReasonCode::SubagentCall
        } else {
            ReasonCode::NonPostTool
        };
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(reason),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Session::Bound(b) = session(world, host, event) else {
        if !diag.bound_fresh_in_bind {
            diag.push(world.diagnose_unbound(host, event));
        }
        return Verdict::Allow;
    };
    let Some(info) = world.run(&b.run) else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::RunInactiveOrMissing),
            run_alias: Some(b.run.clone()),
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id.clone()),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    if !check_bound_ledger_health(info, &b, diag) {
        return Verdict::Allow;
    }
    let (st, err, snap) = world.snapshot_for_run(
        &b.run,
        ReadSource::WorldLoaded,
        Some(ConsumedBy::PendingRender),
    );
    let Some(records) = info.records.as_deref().filter(|_| info.active) else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::RunInactiveOrMissing),
            run_alias: Some(b.run.clone()),
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id.clone()),
            ledger_read_state: Some(st),
            ledger_read_error: err,
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let task = binding::task_of(records, &b.nonce_digest);
    let inv = active_invocation(records, b.attempt, task.as_deref());
    let sess_gen = session_gen_count(records, &b.session_id);
    let early = match unhanded_render_checked(&b, records) {
        UnhandedStatus::Unhanded => None,
        UnhandedStatus::RunEnded => Some((VerdictCategory::NormalExcluded, ReasonCode::RunEnded)),
        UnhandedStatus::StaleAttempt => {
            Some((VerdictCategory::NormalExcluded, ReasonCode::StaleAttempt))
        }
        UnhandedStatus::DecisionNotRender => Some((
            VerdictCategory::NormalExcluded,
            ReasonCode::DecisionNotRender,
        )),
        UnhandedStatus::NoEmittedRender => {
            Some((VerdictCategory::NormalExcluded, ReasonCode::NoEmittedRender))
        }
        UnhandedStatus::AlreadyHanded => {
            Some((VerdictCategory::NormalExcluded, ReasonCode::AlreadyHanded))
        }
        UnhandedStatus::SpoolReadFailed => {
            Some((VerdictCategory::HookError, ReasonCode::SpoolReadFailed))
        }
        UnhandedStatus::SpoolOversized => {
            Some((VerdictCategory::HookError, ReasonCode::SpoolOversized))
        }
    };
    if let Some((cat, reason)) = early {
        diag.push(DiagSpec {
            verdict_category: Some(cat),
            reason_code: Some(reason),
            run_alias: Some(b.run),
            task,
            attempt: Some(b.attempt),
            invocation: inv,
            host_session_id: Some(b.session_id),
            session_generation: Some(sess_gen),
            ledger_read_state: Some(st),
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Ok(dir) = RunDir::open(&world.common, &b.run) else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::HookError),
            reason_code: Some(ReasonCode::RunDirOpenFailed),
            run_alias: Some(b.run),
            task,
            attempt: Some(b.attempt),
            invocation: inv,
            host_session_id: Some(b.session_id),
            session_generation: Some(sess_gen),
            ledger_read_state: Some(LedgerReadState::IoFailed),
            ledger_read_error: Some(LedgerReadError {
                code: LedgerReadErrorCode::IoError,
                line: None,
                schema_found: None,
            }),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let ws = canonical(Path::new(&b.checkout));
    let verdict = owner_context(
        OwnerCtxInput {
            dir: &dir,
            common: &world.common,
            run: &b.run,
            records,
            ws: &ws,
            live: "",
            held: None,
            read_source: ReadSource::WorldLoaded,
            consumed_by: Some(ConsumedBy::PendingRender),
            session_id: Some(&b.session_id),
            snapshot: snap.clone(),
        },
        diag,
    );
    if SUBMISSION.with(|s| s.borrow().is_none()) {
        return Verdict::Allow;
    }
    diag.push(DiagSpec {
        verdict_category: Some(VerdictCategory::Observed),
        reason_code: Some(ReasonCode::RenderHanded),
        run_alias: Some(b.run),
        task,
        attempt: Some(b.attempt),
        invocation: inv,
        host_session_id: Some(b.session_id.clone()),
        session_generation: Some(sess_gen),
        ledger_read_state: Some(st),
        ledger_snapshot: snap,
        terminal: false,
        ..DiagSpec::default()
    });
    with_session(verdict, &b.session_id)
}

/// 1b `session-render` (§33.2 (3)·§33.10): SessionStart `compact|resume` of
/// the live owner session of the latest attempt re-injects the render of
/// the current state; every other source or session gets nothing. The
/// generation event is recorded whether or not a render was handed over.
fn session_render(world: &World, host: Host, event: &HostEvent, diag: &mut HookDiag) -> Verdict {
    if event.event != EventKind::SessionStart {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::SessionRenderNoWrite),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Some(cause) = event
        .session_source
        .as_deref()
        .filter(|s| matches!(*s, "compact" | "resume"))
    else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::SessionRenderNoWrite),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let Session::Bound(b) = session(world, host, event) else {
        let known = event.session_id.as_deref().and_then(|id| {
            world
                .bindings
                .iter()
                .rev()
                .find(|b| b.host == host.name() && b.session_id == id)
        });
        if let Some(b) = known {
            let spool_ok = Submission {
                ws: canonical(Path::new(&b.checkout)),
                event: "session_start",
                channel: "session_render",
                cause: Some(cause.to_owned()),
                session_id: Some(b.session_id.clone()),
                render: None,
                scope: "full",
                run: b.run.clone(),
                task: String::new(),
                attempt: b.attempt,
                generation: None,
                snapshot: None,
            }
            .record_checked();
            diag.push(DiagSpec {
                verdict_category: Some(if spool_ok {
                    VerdictCategory::NormalExcluded
                } else {
                    VerdictCategory::HookError
                }),
                reason_code: Some(if spool_ok {
                    ReasonCode::SessionRenderEarlyGenerationOnly
                } else {
                    ReasonCode::SessionRenderSpoolFailed
                }),
                run_alias: Some(b.run.clone()),
                attempt: Some(b.attempt),
                host_session_id: Some(b.session_id.clone()),
                terminal: true,
                ..DiagSpec::default()
            });
        } else {
            let unb = world.diagnose_unbound(host, event);
            if unb.verdict_category == Some(VerdictCategory::HookError) {
                diag.push(unb);
            } else {
                diag.push(DiagSpec {
                    verdict_category: Some(VerdictCategory::NormalExcluded),
                    reason_code: Some(ReasonCode::SessionRenderUnboundNoWrite),
                    host_session_id: event.session_id.clone(),
                    terminal: true,
                    ..DiagSpec::default()
                });
            }
        }
        return Verdict::Allow;
    };
    let ws = canonical(Path::new(&b.checkout));
    let event_only = || {
        Submission {
            ws: ws.clone(),
            event: "session_start",
            channel: "session_render",
            cause: Some(cause.to_owned()),
            session_id: Some(b.session_id.clone()),
            render: None,
            scope: "full",
            run: b.run.clone(),
            task: String::new(),
            attempt: b.attempt,
            generation: None,
            snapshot: None,
        }
        .record_checked()
    };
    let Ok(dir) = RunDir::open(&world.common, &b.run) else {
        let _ = event_only();
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::HookError),
            reason_code: Some(ReasonCode::SessionRenderLedgerError),
            run_alias: Some(b.run.clone()),
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id.clone()),
            ledger_read_state: Some(LedgerReadState::IoFailed),
            ledger_read_error: Some(LedgerReadError {
                code: LedgerReadErrorCode::IoError,
                line: None,
                schema_found: None,
            }),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let Ok(raw_ledger) = dir.read_ledger() else {
        let _ = event_only();
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::HookError),
            reason_code: Some(ReasonCode::SessionRenderLedgerError),
            run_alias: Some(b.run.clone()),
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id.clone()),
            ledger_read_state: Some(LedgerReadState::IoFailed),
            ledger_read_error: Some(LedgerReadError {
                code: LedgerReadErrorCode::IoError,
                line: None,
                schema_found: None,
            }),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let read = af_core::read(&raw_ledger, &b.run);
    if read.error.is_some() {
        let _ = event_only();
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::HookError),
            reason_code: Some(ReasonCode::SessionRenderLedgerError),
            run_alias: Some(b.run.clone()),
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id.clone()),
            ledger_read_state: Some(LedgerReadState::ParseFailed),
            ledger_read_error: diag::map_ledger_read_error(&raw_ledger, &read),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let records = read.ledger.records;
    let re_snap = records.last().map(|r| LedgerSnapshot {
        seq: r.seq,
        hash: r.hash.clone(),
        read_source: ReadSource::DirReRead,
        consumed_by: None,
    });
    let task = binding::task_of(&records, &b.nonce_digest);
    let inv = active_invocation(&records, b.attempt, task.as_deref());
    let sess_gen = session_gen_count(&records, &b.session_id);
    if binding::ended(&records) || binding::latest_for(&records, &b).attempt != b.attempt {
        let spool_ok = event_only();
        diag.push(DiagSpec {
            verdict_category: Some(if spool_ok {
                VerdictCategory::NormalExcluded
            } else {
                VerdictCategory::HookError
            }),
            reason_code: Some(if spool_ok {
                ReasonCode::SessionRenderEarlyGenerationOnly
            } else {
                ReasonCode::SessionRenderSpoolFailed
            }),
            run_alias: Some(b.run.clone()),
            task,
            attempt: Some(b.attempt),
            invocation: inv,
            host_session_id: Some(b.session_id.clone()),
            session_generation: Some(sess_gen),
            ledger_read_state: Some(LedgerReadState::Loaded),
            ledger_snapshot: re_snap,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let live = crate::live::block(&dir, &b.run, &b.ws, &records);
    let verdict = owner_context(
        OwnerCtxInput {
            dir: &dir,
            common: &world.common,
            run: &b.run,
            records: &records,
            ws: &ws,
            live: &live,
            held: None,
            read_source: ReadSource::DirReRead,
            consumed_by: None,
            session_id: Some(&b.session_id),
            snapshot: re_snap.clone(),
        },
        diag,
    );
    let pending = SUBMISSION.with(|s| match s.borrow_mut().as_mut() {
        Some(sub) => {
            sub.event = "session_start";
            sub.channel = "session_render";
            sub.cause = Some(cause.to_owned());
            sub.session_id = Some(b.session_id.clone());
            true
        }
        None => false,
    });
    if !pending {
        let spool_ok = event_only();
        if !spool_ok {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::SessionRenderSpoolFailed),
                run_alias: Some(b.run.clone()),
                task,
                attempt: Some(b.attempt),
                invocation: inv,
                host_session_id: Some(b.session_id.clone()),
                session_generation: Some(sess_gen),
                ledger_read_state: Some(LedgerReadState::Loaded),
                ledger_snapshot: re_snap,
                terminal: true,
                ..DiagSpec::default()
            });
        } else {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::SessionRenderGenerationOnlyLive),
                run_alias: Some(b.run.clone()),
                task,
                attempt: Some(b.attempt),
                invocation: inv,
                host_session_id: Some(b.session_id.clone()),
                session_generation: Some(sess_gen),
                ledger_read_state: Some(LedgerReadState::Loaded),
                ledger_snapshot: re_snap,
                terminal: true,
                ..DiagSpec::default()
            });
        }
        return match verdict {
            Verdict::Context(said) => Verdict::Context(format!("{said}{live}")),
            _ => Verdict::Context(live),
        };
    }
    diag.push(DiagSpec {
        verdict_category: Some(VerdictCategory::Observed),
        reason_code: Some(ReasonCode::SessionRenderReinject),
        run_alias: Some(b.run),
        task,
        attempt: Some(b.attempt),
        invocation: inv,
        host_session_id: Some(b.session_id),
        session_generation: Some(sess_gen),
        ledger_read_state: Some(LedgerReadState::Loaded),
        ledger_snapshot: re_snap,
        terminal: false,
        ..DiagSpec::default()
    });
    verdict
}

/// 1b `session-compacting` (§8.3·§33.11): the owner session's PreCompact is
/// recorded in the ws spool; no output, no injection (PreCompact has no
/// `additionalContext`).
fn session_compacting(
    world: &World,
    host: Host,
    event: &HostEvent,
    diag: &mut HookDiag,
) -> Verdict {
    if event.event != EventKind::PreCompact {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::SessionRenderNoWrite),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Some(trigger) = event.compact_trigger.as_deref() else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::SessionRenderNoWrite),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let Session::Bound(b) = session(world, host, event) else {
        if !diag.bound_fresh_in_bind {
            diag.push(world.diagnose_unbound(host, event));
        }
        return Verdict::Allow;
    };
    let (st, err, snap) = world.snapshot_for_run(
        &b.run,
        ReadSource::WorldLoaded,
        Some(ConsumedBy::SessionCompacting),
    );
    let recs = world.run(&b.run).and_then(|i| i.records.as_deref());
    let task = recs.and_then(|r| binding::task_of(r, &b.nonce_digest));
    let sess_gen = recs.map(|r| session_gen_count(r, &b.session_id));
    let ws = canonical(Path::new(&b.checkout));
    let mut line = serde_json::to_vec(&json!({
        "schema": 1, "event": "pre_compact", "trigger": trigger, "session_id": b.session_id,
    }))
    .expect("serialises");
    line.push(b'\n');
    if let Err(e) = spool::append_named(&ws, spool::RENDERS, &line) {
        let _ = writeln!(
            io::stderr().lock(),
            "af hook session-compacting: not recorded: {e}"
        );
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::HookError),
            reason_code: Some(ReasonCode::SessionCompactingSpoolFailed),
            run_alias: Some(b.run),
            task,
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id),
            session_generation: sess_gen,
            ledger_read_state: Some(st),
            ledger_read_error: err,
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        });
    } else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::SessionCompactingSpooled),
            run_alias: Some(b.run),
            task,
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id),
            session_generation: sess_gen,
            ledger_read_state: Some(st),
            ledger_read_error: err,
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        });
    }
    Verdict::Allow
}

/// The marker pair around the attempt-token line after the render bytes
/// (§33.3, 2026-10-28): a `---` rule could also be a skill body's Markdown.
const TOKEN_OPEN: &str = "<<<af attempt-token>>>";
const TOKEN_CLOSE: &str = "<<<end af attempt-token>>>";
/// The head of the pointer line of a bounded render (§33.13).
const RENDER_POINTER: &str = "<<<af render-pointer";

/// The context the owner session of the latest attempt receives after its
/// `continue` (design §8.3 R11 (1), v2.10.14) — and, for a render it has not
/// been handed yet, after any call (§33.7, 2026-11-12): when the run renders,
/// the recorded render bytes of that attempt and its attempt token (for
/// `af render --task` and `af continue`). Nothing for any other state.
struct OwnerCtxInput<'a> {
    dir: &'a RunDir,
    common: &'a Path,
    run: &'a str,
    records: &'a [Record],
    ws: &'a Path,
    live: &'a str,
    held: Option<String>,
    read_source: ReadSource,
    consumed_by: Option<ConsumedBy>,
    session_id: Option<&'a str>,
    snapshot: Option<LedgerSnapshot>,
}

fn owner_context(input: OwnerCtxInput<'_>, diag: &mut HookDiag) -> Verdict {
    let snap_loaded = input.snapshot.clone().or_else(|| {
        input.records.last().map(|r| LedgerSnapshot {
            seq: r.seq,
            hash: r.hash.clone(),
            read_source: input.read_source,
            consumed_by: if input.read_source == ReadSource::WorldLoaded {
                input.consumed_by
            } else {
                None
            },
        })
    });
    let sid_owned = input.session_id.map(str::to_owned);
    let sess_gen = input
        .session_id
        .map(|s| session_gen_count(input.records, s));
    if af_core::next::fold(input.records).decide() != af_core::Decision::Render {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::DecisionNotRender),
            run_alias: Some(input.run.to_owned()),
            host_session_id: sid_owned,
            session_generation: sess_gen,
            ledger_read_state: Some(LedgerReadState::Loaded),
            ledger_snapshot: snap_loaded,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Some(reserved) = af_core::next::session_reserved(input.records).cloned() else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::NoReservedAttempt),
            run_alias: Some(input.run.to_owned()),
            host_session_id: sid_owned,
            session_generation: sess_gen,
            ledger_read_state: Some(LedgerReadState::Loaded),
            ledger_snapshot: snap_loaded,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let mine = |r: &Record| r.task.as_deref().is_none_or(|t| t == reserved.task);
    let emitted = input.records.iter().any(|r| {
        matches!(&r.payload, Payload::RenderEmitted(e) if e.attempt == Some(reserved.attempt))
            && mine(r)
    });
    if !emitted {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::NoEmittedRender),
            run_alias: Some(input.run.to_owned()),
            task: Some(reserved.task),
            attempt: Some(reserved.attempt),
            host_session_id: sid_owned,
            session_generation: sess_gen,
            ledger_read_state: Some(LedgerReadState::Loaded),
            ledger_snapshot: snap_loaded,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let secret = match crate::lifecycle::secret(input.dir) {
        Some(s) => s,
        None => {
            let (category, reason) = match input.dir.has_checked("secret") {
                Ok(false) => (
                    VerdictCategory::NormalExcluded,
                    ReasonCode::AttemptTokenAbsent,
                ),
                Ok(true) | Err(_) => (VerdictCategory::HookError, ReasonCode::SecretReadFailed),
            };
            diag.push(DiagSpec {
                verdict_category: Some(category),
                reason_code: Some(reason),
                run_alias: Some(input.run.to_owned()),
                task: Some(reserved.task),
                attempt: Some(reserved.attempt),
                host_session_id: sid_owned,
                session_generation: sess_gen,
                ledger_read_state: Some(LedgerReadState::Loaded),
                ledger_snapshot: snap_loaded,
                terminal: true,
                ..DiagSpec::default()
            });
            return Verdict::Allow;
        }
    };
    let root = input.common.join("agent-flow").join("runs").join(input.run);
    let bytes = match crate::render_cmd::reconstruct(
        input.dir,
        input.run,
        input.records,
        &reserved.task,
        &root,
    ) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::NoReconstructedBytes),
                run_alias: Some(input.run.to_owned()),
                task: Some(reserved.task),
                attempt: Some(reserved.attempt),
                host_session_id: sid_owned,
                session_generation: sess_gen,
                ledger_read_state: Some(LedgerReadState::Loaded),
                ledger_snapshot: snap_loaded,
                terminal: true,
                ..DiagSpec::default()
            });
            return Verdict::Allow;
        }
        Err(crate::render_cmd::Unreproducible) => {
            let line = crate::render_cmd::UNREPRODUCIBLE;
            let _ = writeln!(io::stderr().lock(), "{line}");
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::ReconstructionUnreproducible),
                run_alias: Some(input.run.to_owned()),
                task: Some(reserved.task),
                attempt: Some(reserved.attempt),
                host_session_id: sid_owned,
                session_generation: sess_gen,
                ledger_read_state: Some(LedgerReadState::Loaded),
                ledger_snapshot: snap_loaded,
                terminal: true,
                ..DiagSpec::default()
            });
            return Verdict::Context(format!("{line}\n"));
        }
    };
    let token =
        af_core::token::attempt_token(&secret, &reserved.task, reserved.attempt, &reserved.nonce);
    let Some(emitted) = input.records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) if e.attempt == Some(reserved.attempt) && mine(r) => {
            Some(e.clone())
        }
        _ => None,
    }) else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::NoEmittedRender),
            run_alias: Some(input.run.to_owned()),
            task: Some(reserved.task),
            attempt: Some(reserved.attempt),
            host_session_id: sid_owned,
            session_generation: sess_gen,
            ledger_read_state: Some(LedgerReadState::Loaded),
            ledger_snapshot: snap_loaded,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let marker = format!(
        "\n{TOKEN_OPEN}\nAF_ATTEMPT_TOKEN={token}\n(this attempt's token: set it in the environment of `af continue` and `af render --task {}` to receive this render again; it ends with the attempt)\n{TOKEN_CLOSE}\n",
        reserved.task
    );
    let (mut body, mut scope) = bounded_render(
        &bytes,
        &emitted,
        input.common,
        marker.len() + input.live.len(),
    );
    if matches!(scope, "suffix" | "pointer" | "spec_elided")
        && !copy_is_recorded(input.dir, input.run, &emitted)
    {
        let line = crate::render_cmd::COPY_NOT_RECORDED;
        let _ = writeln!(io::stderr().lock(), "{line}");
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::RenderCopyUnrecorded),
            run_alias: Some(input.run.to_owned()),
            task: Some(reserved.task),
            attempt: Some(reserved.attempt),
            invocation: Some(emitted.invocation),
            host_session_id: sid_owned,
            session_generation: sess_gen,
            ledger_read_state: Some(LedgerReadState::Loaded),
            ledger_snapshot: snap_loaded,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Context(format!("{line}\n"));
    }
    let mut is_ref = false;
    if scope == "full"
        && input.held.as_deref() == Some(af_core::ledger::sha256_hex(body.as_bytes()).as_str())
    {
        body = format!(
            "{RENDER_REF} {} {} {} {}>>>\n(this session already holds this render in its current context generation; \
             `af render --task {}` reprints it)\n",
            emitted.invocation,
            reserved.attempt,
            af_core::ledger::sha256_hex(body.as_bytes()),
            body.len(),
            reserved.task
        );
        scope = "reference";
        is_ref = true;
    }
    diag.push(DiagSpec {
        verdict_category: Some(if is_ref {
            VerdictCategory::NormalExcluded
        } else {
            VerdictCategory::Observed
        }),
        reason_code: Some(if is_ref {
            ReasonCode::HeldReferenceLine
        } else {
            ReasonCode::RenderPrepared
        }),
        run_alias: Some(input.run.to_owned()),
        task: Some(reserved.task.clone()),
        attempt: Some(reserved.attempt),
        invocation: Some(emitted.invocation.clone()),
        host_session_id: sid_owned.clone(),
        session_generation: sess_gen,
        ledger_read_state: Some(LedgerReadState::Loaded),
        ledger_snapshot: snap_loaded.clone(),
        terminal: false,
        ..DiagSpec::default()
    });
    SUBMISSION.with(|s| {
        *s.borrow_mut() = Some(Submission {
            ws: input.ws.to_path_buf(),
            event: "bind",
            channel: "continue_context",
            cause: None,
            session_id: sid_owned,
            render: Some((
                emitted.invocation.clone(),
                reserved.attempt,
                af_core::ledger::sha256_hex(body.as_bytes()),
                body.len() as u64,
                emitted.render_digest.clone(),
            )),
            scope,
            run: input.run.to_owned(),
            task: reserved.task,
            attempt: reserved.attempt,
            generation: sess_gen,
            snapshot: snap_loaded,
        });
    });
    Verdict::Context(format!("{body}{}{marker}", input.live))
}

/// Whether the run-directory copy of a recorded render holds its recorded
/// bytes (`render_digest`).
fn copy_is_recorded(dir: &RunDir, run: &str, emitted: &af_core::record::RenderEmitted) -> bool {
    emitted
        .render_ref
        .path
        .strip_prefix(&format!("runs/{run}/render/"))
        .filter(|name| !name.is_empty() && !name.contains('/'))
        .and_then(|name| dir.read_in("render", name).ok().flatten())
        .is_some_and(|bytes| af_core::ledger::sha256_hex(&bytes) == emitted.render_digest)
}

/// The head of the reference line of a render the session holds (R14).
const RENDER_REF: &str = "<<<af render-ref";

/// The sha256 of the full render this owner session already received in
/// its current context generation (§33.2 (1)(5), §32.x `feat/1b-hooks-3`):
/// only where `session-render` is registered in the host file now (Claude —
/// the only host whose compaction re-injection is measured), the hooks are
/// not silent, no compaction began after the latest generation, and the
/// latest attempt has a `scope: full` submission in that generation.
fn holds_render(
    world: &World,
    host: Host,
    run: &str,
    records: &[Record],
    ws: &Path,
    session: &str,
) -> Option<String> {
    use af_core::record::{Payload, SubmitScope};
    if host != Host::Claude
        || !crate::lifecycle::hook_registered_now(&world.leader, "SessionStart", "session-render")
        || crate::lifecycle::hook_silent(&world.common, &world.leader, run, records, Some(ws))
    {
        return None;
    }
    let last_generation = records.iter().rposition(
        |r| matches!(&r.payload, Payload::SessionGeneration(g) if g.session_id == session),
    );
    let last_compacting = records.iter().rposition(
        |r| matches!(&r.payload, Payload::SessionCompacting(c) if c.session_id == session),
    );
    if last_compacting.is_some() && last_compacting > last_generation {
        return None;
    }
    let generation = records
        .iter()
        .filter(|r| matches!(&r.payload, Payload::SessionGeneration(g) if g.session_id == session))
        .count() as u64;
    let attempt = binding::session_latest(records).attempt;
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderSubmitted(s)
            if s.attempt == Some(attempt)
                && s.generation == Some(generation)
                && s.scope == SubmitScope::Full =>
        {
            Some(s.sha256.clone())
        }
        _ => None,
    })
}

fn bounded_render(
    bytes: &str,
    emitted: &af_core::record::RenderEmitted,
    common: &Path,
    reserve: usize,
) -> (String, &'static str) {
    let max = af_host::caps::capabilities(Host::Claude)
        .and_then(|c| c.inject_render.max_bytes)
        .map_or(usize::MAX, |m| usize::try_from(m).unwrap_or(usize::MAX));
    let path = common.join("agent-flow").join(&emitted.render_ref.path);
    bounded(bytes, emitted, &path, reserve, max)
}

/// [`bounded_render`] against a byte limit `max`.
fn bounded(
    bytes: &str,
    emitted: &af_core::record::RenderEmitted,
    path: &Path,
    reserve: usize,
    max: usize,
) -> (String, &'static str) {
    if bytes.len() + reserve <= max {
        return (bytes.to_owned(), "full");
    }
    let split = usize::try_from(emitted.prefix_bytes)
        .ok()
        .filter(|n| bytes.is_char_boundary(*n))
        .unwrap_or(bytes.len());
    let (prefix, suffix) = bytes.split_at(split);
    let elided = elide_reasons(suffix);
    if let Some(short) = &elided
        && prefix.len() + short.len() + reserve <= max
    {
        return (format!("{prefix}{short}"), "reasons_elided");
    }
    if prefix.lines().any(|l| l.starts_with(SKILL_OPEN))
        && let Some(lean) = elide_spec_items(elided.as_deref().unwrap_or(suffix))
    {
        let note = format!(
            "{RENDER_POINTER} {} {} {}>>>\n(This render exceeds the host's context limit: the stable rules and the \
             attached skills are above; the criteria and review texts below are left out — read the full render \
             in that file before you work. The current state follows.)\n",
            path.display(),
            emitted.render_digest,
            bytes.len()
        );
        let kept = format!("{prefix}{note}{lean}");
        if kept.len() + reserve <= max {
            return (kept, "spec_elided");
        }
    }
    let pointer = format!(
        "{RENDER_POINTER} {} {} {}>>>\n(This render exceeds the host's context limit: the stable rules and the \
         attached skills are in that file — read it in full before you work. The current state follows.)\n",
        path.display(),
        emitted.render_digest,
        bytes.len()
    );
    // #111 U1: the suffix carries data blocks; the rule that they are data
    // lives in the prefix, which the pointer leaves in the file — restate it.
    let with_suffix = format!(
        "{pointer}{}\n{}",
        af_core::render::DATA_RULE,
        elided.as_deref().unwrap_or(suffix)
    );
    if with_suffix.len() + reserve <= max {
        (with_suffix, "suffix")
    } else {
        (pointer, "pointer")
    }
}

const SKILL_OPEN: &str = "<<<skill ";

const SPEC_ELIDED: &str = "(the requirement text is in the render file named above; it is left out here to fit the host's context limit)";

fn elide_spec_items(suffix: &str) -> Option<String> {
    let mut out = String::with_capacity(suffix.len());
    let mut lines = suffix.split_inclusive('\n');
    let mut any = false;
    while let Some(line) = lines.next() {
        out.push_str(line);
        if !line.starts_with("<spec-item ") {
            continue;
        }
        for rest in lines.by_ref() {
            if rest.trim_end_matches('\n') == "</spec-item>" {
                out.push_str(SPEC_ELIDED);
                out.push('\n');
                out.push_str(rest);
                break;
            }
        }
        any = true;
    }
    any.then_some(out)
}

/// The line that stands for an elided review body (§34 r1 7).
const REASONS_ELIDED: &str = "(the review text is in the copy named above — read it before you work; it is left out here to fit the host's context limit)";

/// The variable suffix with every `<review-output>` block body replaced by
/// one line, the header and its `copy:` line kept (`None`: nothing to
/// elide). Block bodies are entity-escaped, so a line that starts with the
/// tag or is the closing tag is the controller's own.
/// The line that stands for an elided decision or answer body (§35 8).
pub const DECISION_ELIDED: &str =
    "(the decision text is in `af status`; it is left out here to fit the host's context limit)";

fn elide_reasons(suffix: &str) -> Option<String> {
    let mut out = String::with_capacity(suffix.len());
    let mut lines = suffix.split_inclusive('\n');
    let mut any = false;
    while let Some(line) = lines.next() {
        out.push_str(line);
        // §35 8 (review L3): the decision and answer blocks go the same way.
        let close = if line.starts_with("<decision ") {
            Some("</decision>")
        } else if line.starts_with("<user-answer ") {
            Some("</user-answer>")
        } else {
            None
        };
        if let Some(close) = close {
            for rest in lines.by_ref() {
                if rest.trim_end_matches('\n') == close {
                    out.push_str(DECISION_ELIDED);
                    out.push('\n');
                    out.push_str(rest);
                    break;
                }
            }
            any = true;
            continue;
        }
        if !line.starts_with("<review-output ") {
            continue;
        }
        if let Some(copy) = lines.next() {
            out.push_str(copy);
        }
        for rest in lines.by_ref() {
            if rest.trim_end_matches('\n') == "</review-output>" {
                out.push_str(REASONS_ELIDED);
                out.push('\n');
                out.push_str(rest);
                break;
            }
        }
        any = true;
    }
    any.then_some(out)
}

/// The recovery commands (`status`·`continue`·`run`·`start`·`abort`) never
/// trip the wire (#87·#89·#371).
fn is_recovery(world: &World, command: &str, cwd: Option<&Path>) -> bool {
    let Ok(script) = shell::parse(command) else {
        return false;
    };
    let launcher = world.launcher();
    let mut any = false;
    for item in &script.items {
        let Item::Cmd(cmd) = item else { return false };
        if !cmd.redirects.is_empty()
            || !cmd.assignments.is_empty()
            || cmd.keyword
            || cmd.words.iter().any(|w| !w.complete || !w.subs.is_empty())
        {
            return false;
        }
        let words: Vec<&str> = cmd.words.iter().map(|w| w.value.as_str()).collect();
        let Some(first) = words.first() else {
            return false;
        };
        let verb = words.get(1).copied().unwrap_or("");
        if !(launcher(first, cwd) && (LIFECYCLE_EXEMPT.contains(&verb) || verb == OWN_ABORT)) {
            return false;
        }
        any = true;
    }
    any
}

fn tripwire(world: &World, host: Host, event: &HostEvent, diag: &mut HookDiag) -> Verdict {
    if !matches!(
        event.event,
        EventKind::PostTool | EventKind::PostToolFailure
    ) || event.tool.class != ToolClass::Command
    {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::WorktreeTripwireAllowed),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let cwd = event_cwd(event);
    if event
        .command
        .as_deref()
        .is_some_and(|c| is_recovery(world, c, cwd.as_deref()))
    {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::WorktreeTripwireAllowed),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Session::Bound(b) = session(world, host, event) else {
        let mut spec = world.diagnose_unbound(host, event);
        if spec.verdict_category != Some(VerdictCategory::HookError) {
            spec.verdict_category = Some(VerdictCategory::Observed);
            spec.reason_code = Some(ReasonCode::WorktreeTripwireAllowed);
        }
        diag.push(spec);
        return Verdict::Allow;
    };
    let (st, err, snap) = world.snapshot_for_run(
        &b.run,
        ReadSource::WorldLoaded,
        Some(ConsumedBy::WorktreeTripwire),
    );
    let recs = world.run(&b.run).and_then(|i| i.records.as_deref());
    let task = recs.and_then(|r| binding::task_of(r, &b.nonce_digest));
    let sess_gen = recs.map(|r| session_gen_count(r, &b.session_id));
    let now = world.snapshot();
    // The status report the latest `approval.leader_drift_ack` approved is
    // the status baseline; once an ack exists the binding's original
    // snapshot no longer passes (§7.2 v2.10.10, #169).
    let mut baseline = b.leader_snapshot.clone();
    let mut unapproved = None;
    if let Some(acked) = recs.and_then(latest_ack)
        && let Some(digest) = snapshot::status_report_digest(&now)
    {
        baseline.status = now.status.clone();
        if digest != acked {
            unapproved = Some(
                "status: the leader status is not the report the run approved \
                 (approval.leader_drift_ack)"
                    .to_owned(),
            );
        }
    }
    let mut findings = snapshot::compare(
        &baseline,
        &now,
        &world.leader,
        &world.common,
        world.git().as_ref(),
    );
    findings.extend(unapproved);
    if findings.is_empty() {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::WorktreeTripwireAllowed),
            run_alias: Some(b.run),
            task,
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id),
            session_generation: sess_gen,
            ledger_read_state: Some(st),
            ledger_read_error: err,
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    diag.push(DiagSpec {
        verdict_category: Some(VerdictCategory::Observed),
        reason_code: Some(ReasonCode::WorktreeTripwireLeaderChanged),
        run_alias: Some(b.run),
        task,
        attempt: Some(b.attempt),
        host_session_id: Some(b.session_id),
        session_generation: sess_gen,
        ledger_read_state: Some(st),
        ledger_read_error: err,
        ledger_snapshot: snap,
        terminal: true,
        ..DiagSpec::default()
    });
    Verdict::LeaderChanged(format!(
        "worktree-tripwire: the leader changed outside the bound worktree — {}. Stop and resume from the bound \
         worktree {}: run `af continue --worktree {}` to report it (a status-axis change can be approved there)",
        findings.join("; "),
        b.checkout,
        b.ws
    ))
}

/// The report digest the latest valid status-axis approval of the run
/// approved (the ack names a recorded observation with that report).
fn latest_ack(records: &[Record]) -> Option<String> {
    use af_core::record::Payload;
    let mut reports = std::collections::BTreeMap::new();
    let mut acked: Option<String> = None;
    for record in records {
        match &record.payload {
            Payload::LeaderObserved(o) => {
                reports.insert(o.observation_seq, o.report_digest.clone());
            }
            Payload::ApprovalLeaderDriftAck(a)
                if reports.get(&a.observation_seq) == Some(&a.report_digest) =>
            {
                acked = Some(a.report_digest.clone());
            }
            _ => {}
        }
    }
    acked
}

struct SpoolOutcome {
    wrote: bool,
    spec: DiagSpec,
}

fn spool_hook_checked(
    world: &World,
    host: Host,
    event: &HostEvent,
) -> Result<SpoolOutcome, Box<(String, DiagSpec)>> {
    if !matches!(
        event.event,
        EventKind::PostTool | EventKind::PostToolFailure
    ) || event.tool.class != ToolClass::Command
    {
        return Ok(SpoolOutcome {
            wrote: false,
            spec: DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::SpoolCommandRunSkippedNoWrite),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            },
        });
    }
    let Some(command) = event.command.as_deref() else {
        return Ok(SpoolOutcome {
            wrote: false,
            spec: DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::SpoolCommandRunSkippedNoWrite),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            },
        });
    };
    let Session::Bound(b) = session(world, host, event) else {
        let mut spec = world.diagnose_unbound(host, event);
        if spec.verdict_category != Some(VerdictCategory::HookError) {
            spec.verdict_category = Some(VerdictCategory::NormalExcluded);
            spec.reason_code = Some(ReasonCode::SpoolCommandRunSkippedNoWrite);
        }
        return Ok(SpoolOutcome { wrote: false, spec });
    };
    let (st, err, snap) = world.snapshot_for_run(
        &b.run,
        ReadSource::WorldLoaded,
        Some(ConsumedBy::SpoolCommandRun),
    );
    let recs = world.run(&b.run).and_then(|i| i.records.as_deref());
    let task = recs.and_then(|r| binding::task_of(r, &b.nonce_digest));
    let sess_gen = recs.map(|r| session_gen_count(r, &b.session_id));
    let bound = Some(b);
    let ws = canonical(Path::new(&bound.as_ref().expect("bound").checkout));
    let argv = shell::argv_words(command).unwrap_or_else(|| vec![command.to_owned()]);
    let mut fields = Map::new();
    fields.insert("schema".into(), json!(1));
    fields.insert("cwd".into(), json!(event.cwd));
    fields.insert("exit_code".into(), json!(event.exit_code));
    fields.insert(
        "exit_source".into(),
        serde_json::to_value(event.exit_source).unwrap_or(Value::Null),
    );
    fields.insert(
        "host_reported_success".into(),
        json!(event.host_reported_success),
    );
    fields.insert("started".into(), Value::Null);
    fields.insert("ended".into(), json!(crate::now_rfc3339()));
    fields.insert("host".into(), json!(event.host));
    fields.insert("session_id".into(), json!(event.session_id));
    fields.insert("agent_id".into(), json!(event.agent_id));
    fields.insert("tool_use_id".into(), json!(event.tool_use_id));
    fields.insert(
        "attempt_hint".into(),
        json!(bound.as_ref().map(|b| b.attempt)),
    );
    let line = spool::record_line(&argv, fields);
    let b_ref = bound.as_ref().expect("bound");
    match spool::append(&ws, &line) {
        Ok(()) => Ok(SpoolOutcome {
            wrote: true,
            spec: DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::SpoolCommandRunSucceeded),
                run_alias: Some(b_ref.run.clone()),
                task,
                attempt: Some(b_ref.attempt),
                host_session_id: Some(b_ref.session_id.clone()),
                session_generation: sess_gen,
                ledger_read_state: Some(st),
                ledger_read_error: err,
                ledger_snapshot: snap,
                terminal: true,
                ..DiagSpec::default()
            },
        }),
        Err(e) => Err(Box::new((
            format!("cannot append to the spool of {}: {e}", ws.display()),
            DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::SpoolCommandRunFailed),
                run_alias: Some(b_ref.run.clone()),
                task,
                attempt: Some(b_ref.attempt),
                host_session_id: Some(b_ref.session_id.clone()),
                session_generation: sess_gen,
                ledger_read_state: Some(st),
                ledger_read_error: err,
                ledger_snapshot: snap,
                terminal: true,
                ..DiagSpec::default()
            },
        ))),
    }
}

/// §32.x `feat/1b-skill-index`: a successful host `Read` of a pinned skill
/// file of the bound run goes into the ws spool `reads.jsonl` as
/// `{schema, session_id, attempt_hint, file: <skill>/<path>, offset, limit}`;
/// `continue` turns it into `skill.read`. Any other read writes nothing.
fn spool_read_checked(
    world: &World,
    host: Host,
    event: &HostEvent,
    raw: &[u8],
) -> Result<SpoolOutcome, Box<(String, DiagSpec)>> {
    if event.event != EventKind::PostTool || event.tool.class != ToolClass::Read {
        return Ok(SpoolOutcome {
            wrote: false,
            spec: DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::SpoolReadSkippedNoWrite),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            },
        });
    }
    let Session::Bound(b) = session(world, host, event) else {
        let mut spec = world.diagnose_unbound(host, event);
        if spec.verdict_category != Some(VerdictCategory::HookError) {
            spec.verdict_category = Some(VerdictCategory::NormalExcluded);
            spec.reason_code = Some(ReasonCode::SpoolReadSkippedNoWrite);
        }
        return Ok(SpoolOutcome { wrote: false, spec });
    };
    let (st, err, snap) =
        world.snapshot_for_run(&b.run, ReadSource::WorldLoaded, Some(ConsumedBy::SpoolRead));
    let recs = world.run(&b.run).and_then(|i| i.records.as_deref());
    let task = recs.and_then(|r| binding::task_of(r, &b.nonce_digest));
    let sess_gen = recs.map(|r| session_gen_count(r, &b.session_id));
    let skills = canonical(
        &world
            .common
            .join("agent-flow")
            .join("runs")
            .join(&b.run)
            .join("bundle")
            .join("skills"),
    );
    let Some(file) = event.paths.first().and_then(|p| {
        canonical(Path::new(p))
            .strip_prefix(&skills)
            .ok()
            .map(|rel| rel.to_string_lossy().into_owned())
    }) else {
        return Ok(SpoolOutcome {
            wrote: false,
            spec: DiagSpec {
                verdict_category: Some(VerdictCategory::NormalExcluded),
                reason_code: Some(ReasonCode::SpoolReadSkippedNoWrite),
                run_alias: Some(b.run),
                task,
                attempt: Some(b.attempt),
                host_session_id: Some(b.session_id),
                session_generation: sess_gen,
                ledger_read_state: Some(st),
                ledger_read_error: err,
                ledger_snapshot: snap,
                terminal: true,
                ..DiagSpec::default()
            },
        });
    };
    let input = serde_json::from_slice::<Value>(raw).ok();
    let number = |key: &str| input.as_ref().and_then(|v| v["tool_input"][key].as_u64());
    let returned = input.as_ref().map(|v| &v["tool_response"]["file"]);
    let shown = |key: &str| returned.and_then(|f| f[key].as_u64());
    let content_sha = returned
        .and_then(|f| f["content"].as_str())
        .map(|c| af_core::ledger::sha256_hex(c.as_bytes()));
    let line = json!({
        "schema": 1, "session_id": event.session_id, "attempt_hint": b.attempt,
        "file": file, "offset": number("offset"), "limit": number("limit"),
        "start_line": shown("startLine"), "num_lines": shown("numLines"),
        "total_lines": shown("totalLines"), "content_sha256": content_sha,
    });
    let mut bytes = match serde_json::to_vec(&line) {
        Ok(b) => b,
        Err(e) => {
            return Err(Box::new((
                e.to_string(),
                DiagSpec {
                    verdict_category: Some(VerdictCategory::HookError),
                    reason_code: Some(ReasonCode::SpoolReadFailed),
                    run_alias: Some(b.run),
                    task,
                    attempt: Some(b.attempt),
                    host_session_id: Some(b.session_id),
                    session_generation: sess_gen,
                    ledger_read_state: Some(st),
                    ledger_read_error: err,
                    ledger_snapshot: snap,
                    terminal: true,
                    ..DiagSpec::default()
                },
            )));
        }
    };
    bytes.push(b'\n');
    let ws = canonical(Path::new(&b.checkout));
    match spool::append_named(&ws, spool::READS, &bytes) {
        Ok(()) => Ok(SpoolOutcome {
            wrote: true,
            spec: DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::SpoolReadSucceeded),
                run_alias: Some(b.run),
                task,
                attempt: Some(b.attempt),
                host_session_id: Some(b.session_id),
                session_generation: sess_gen,
                ledger_read_state: Some(st),
                ledger_read_error: err,
                ledger_snapshot: snap,
                terminal: true,
                ..DiagSpec::default()
            },
        }),
        Err(e) => Err(Box::new((
            format!("cannot append to the read spool of {}: {e}", ws.display()),
            DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::SpoolReadFailed),
                run_alias: Some(b.run),
                task,
                attempt: Some(b.attempt),
                host_session_id: Some(b.session_id),
                session_generation: sess_gen,
                ledger_read_state: Some(st),
                ledger_read_error: err,
                ledger_snapshot: snap,
                terminal: true,
                ..DiagSpec::default()
            },
        ))),
    }
}

/// The changes of one edit tool call, from the payload's tool input (host
/// vocabulary input keys): a whole write, an edit (`old`/`new`, also each
/// of `edits[]`), or an `apply_patch` patch — Codex's heredoc command, a
/// patch string. Key names are the union v1 read (#39); judging is host
/// neutral (af-boundary `comment`).
fn edit_changes(
    host: Host,
    event: &HostEvent,
    payload: &Value,
) -> Vec<af_boundary::comment::Change> {
    use af_boundary::comment::Change;
    let Some(vocab) = af_host::event::vocabulary(host) else {
        return Vec::new();
    };
    let Some(map) = payload.as_object() else {
        return Vec::new();
    };
    let input = vocab.input_keys.iter().find_map(|k| map.get(*k));
    let patch_of = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .filter(|s| s.contains("*** Begin Patch"))
            .map(|s| Change::Patch(s.to_owned()))
    };
    if let Some(patch) = patch_of(input) {
        return vec![patch];
    }
    let Some(input) = input.and_then(Value::as_object) else {
        return Vec::new();
    };
    if let Some(patch) = patch_of(input.get("command")).or_else(|| patch_of(input.get("patch"))) {
        return vec![patch];
    }
    if !matches!(event.tool.class, ToolClass::Write | ToolClass::Edit) {
        return Vec::new();
    }
    let text = |m: &Map<String, Value>, keys: &[&str]| {
        keys.iter()
            .find_map(|k| m.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()))
            .unwrap_or("")
            .to_owned()
    };
    let one = |m: &Map<String, Value>| Change::Text {
        path: text(m, &["file_path", "path"]),
        old: text(m, &["old_string", "oldStr", "oldText"]),
        new: text(m, &["content", "new_string", "newStr", "newText"]),
    };
    match input.get("edits").and_then(Value::as_array) {
        Some(edits) => edits
            .iter()
            .filter_map(Value::as_object)
            .map(|e| {
                let mut merged = input.clone();
                merged.extend(e.clone());
                one(&merged)
            })
            .collect(),
        None => vec![one(input)],
    }
}

/// 1b `comment-checker` (§32.x `feat/1b-hooks-3`, #39): judged on the event
/// a host's checker is registered for — Claude/OMP/Pi after the edit,
/// Codex before `apply_patch` (it has no PostToolUse for patches).
fn comment_checker(host: Host, event: &HostEvent, raw: &[u8], diag: &mut HookDiag) -> Verdict {
    let wanted = match host {
        Host::Claude | Host::Omp | Host::Pi => EventKind::PostTool,
        Host::Codex => EventKind::PreTool,
        Host::Agy | Host::Generic => {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::CommentCheckerAllowed),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            return Verdict::Allow;
        }
    };
    if event.event != wanted {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::CommentCheckerAllowed),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Ok(payload) = serde_json::from_slice::<Value>(raw) else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::CommentCheckerAllowed),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let findings = af_boundary::comment::check(&edit_changes(host, event, &payload));
    match af_boundary::comment::report(&findings, |s| af_core::secret::secret_shaped(s).is_some()) {
        Some(text) => {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::CommentCheckerViolation),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            Verdict::Notice(text)
        }
        None => {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::CommentCheckerAllowed),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            Verdict::Allow
        }
    }
}

/// 1b `stop-gate` (§32.x `feat/1b-hooks-3`): the live owner session of the
/// latest attempt of an active run only; everything else is silent.
fn stop_gate(
    world: &World,
    host: Host,
    event: &HostEvent,
    active: Option<bool>,
    diag: &mut HookDiag,
) -> Verdict {
    if event.event != EventKind::Stop {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::StopGateAllowed),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Session::Bound(b) = session(world, host, event) else {
        let mut spec = world.diagnose_unbound(host, event);
        if spec.verdict_category != Some(VerdictCategory::HookError) {
            spec.verdict_category = Some(VerdictCategory::Observed);
            spec.reason_code = Some(ReasonCode::StopGateAllowed);
        }
        diag.push(spec);
        return Verdict::Allow;
    };
    let Some(info) = world.run(&b.run) else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::StopGateAllowed),
            run_alias: Some(b.run),
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    if !check_bound_ledger_health(info, &b, diag) {
        return Verdict::Allow;
    }
    let (st, err, snap) =
        world.snapshot_for_run(&b.run, ReadSource::WorldLoaded, Some(ConsumedBy::StopGate));
    let Some(records) = info.records.as_deref().filter(|_| info.active) else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::StopGateAllowed),
            run_alias: Some(b.run),
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id),
            ledger_read_state: Some(st),
            ledger_read_error: err,
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let task = binding::task_of(records, &b.nonce_digest);
    let inv = active_invocation(records, b.attempt, task.as_deref());
    let sess_gen = session_gen_count(records, &b.session_id);
    if binding::ended(records) || binding::latest_for(records, &b).attempt != b.attempt {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::Observed),
            reason_code: Some(ReasonCode::StopGateAllowed),
            run_alias: Some(b.run),
            task,
            attempt: Some(b.attempt),
            invocation: inv,
            host_session_id: Some(b.session_id),
            session_generation: Some(sess_gen),
            ledger_read_state: Some(st),
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let status = unhanded_render_checked(&b, records);
    let unhanded = matches!(status, UnhandedStatus::Unhanded);
    let spool_err = match status {
        UnhandedStatus::SpoolReadFailed => Some(ReasonCode::SpoolReadFailed),
        UnhandedStatus::SpoolOversized => Some(ReasonCode::SpoolOversized),
        _ => None,
    };
    let (verdict, judge_reason) = crate::stopgate::judge_with_reason(
        &b.run,
        &b.ws,
        &canonical(Path::new(&b.checkout)),
        records,
        active,
        unhanded,
    );
    let (cat, reason) = match spool_err {
        Some(err_code) => (VerdictCategory::HookError, err_code),
        None => (VerdictCategory::Observed, judge_reason),
    };
    diag.push(DiagSpec {
        verdict_category: Some(cat),
        reason_code: Some(reason),
        run_alias: Some(b.run),
        task,
        attempt: Some(b.attempt),
        invocation: inv,
        host_session_id: Some(b.session_id),
        session_generation: Some(sess_gen),
        ledger_read_state: Some(st),
        ledger_snapshot: snap,
        terminal: true,
        ..DiagSpec::default()
    });
    verdict
}

/// 1b `prompt-context` (design §8.3 R11 (5), §32.x `feat/1b-prompt-context`):
/// the unadopted C-mid 1b treatment. Claude `UserPromptSubmit` of the live
/// owner session of the latest attempt of an active run (`guidance_eligible`:
/// only a `continue` binds), and only when the installation recorded the
/// `--prompt-context` opt-in. It reads the ledger and writes nothing: no
/// spool line, no submission, no fact; the prompt itself is never read.
fn prompt_context(world: &World, host: Host, event: &HostEvent, diag: &mut HookDiag) -> Verdict {
    if event.event != EventKind::PromptSubmit || host != Host::Claude {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::PromptContextDisabled),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    if world.record.value["hooks"]["prompt_context"].as_bool() != Some(true) {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::PromptContextDisabled),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    let Session::Bound(b) = session(world, host, event) else {
        if !diag.bound_fresh_in_bind {
            diag.push(world.diagnose_unbound(host, event));
        }
        return Verdict::Allow;
    };
    let Some(info) = world.run(&b.run) else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::RunInactiveOrMissing),
            run_alias: Some(b.run),
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id),
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    if !check_bound_ledger_health(info, &b, diag) {
        return Verdict::Allow;
    }
    let (st, err, snap) = world.snapshot_for_run(
        &b.run,
        ReadSource::WorldLoaded,
        Some(ConsumedBy::PromptContext),
    );
    let Some(records) = info.records.as_deref().filter(|_| info.active) else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(ReasonCode::RunInactiveOrMissing),
            run_alias: Some(b.run),
            attempt: Some(b.attempt),
            host_session_id: Some(b.session_id),
            ledger_read_state: Some(st),
            ledger_read_error: err,
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    };
    let task = binding::task_of(records, &b.nonce_digest);
    let inv = active_invocation(records, b.attempt, task.as_deref());
    let sess_gen = session_gen_count(records, &b.session_id);
    if binding::ended(records) || binding::latest_for(records, &b).attempt != b.attempt {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::NormalExcluded),
            reason_code: Some(if binding::ended(records) {
                ReasonCode::RunEnded
            } else {
                ReasonCode::StaleAttempt
            }),
            run_alias: Some(b.run),
            task,
            attempt: Some(b.attempt),
            invocation: inv,
            host_session_id: Some(b.session_id),
            session_generation: Some(sess_gen),
            ledger_read_state: Some(st),
            ledger_snapshot: snap,
            terminal: true,
            ..DiagSpec::default()
        });
        return Verdict::Allow;
    }
    diag.push(DiagSpec {
        verdict_category: Some(VerdictCategory::Observed),
        reason_code: Some(ReasonCode::PromptContextHanded),
        run_alias: Some(b.run.clone()),
        task,
        attempt: Some(b.attempt),
        invocation: inv,
        host_session_id: Some(b.session_id),
        session_generation: Some(sess_gen),
        ledger_read_state: Some(st),
        ledger_snapshot: snap,
        terminal: true,
        ..DiagSpec::default()
    });
    Verdict::Context(crate::live::prompt_block(&b.run, &b.ws, records))
}

/// The hosts the installation registered hooks for (`kit.json.hooks.hosts`).
fn registered_hosts(record: &KitRecord) -> Vec<Host> {
    record.value["hooks"]["hosts"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter_map(Host::parse)
                .collect()
        })
        .unwrap_or_default()
}

/// The host of a call without `--host`: Claude, whose guard commands are the
/// only managed commands without the flag (design §32.x
/// `feat/1b-codex-omp-adapters`), when it is registered; else generic.
fn unflagged_host(record: &KitRecord) -> Host {
    if registered_hosts(record).contains(&Host::Claude) {
        Host::Claude
    } else {
        Host::Generic
    }
}

fn note(name: &str, why: &str) {
    let _ = writeln!(
        io::stderr().lock(),
        "af hook {name}: no judgement made — {why}"
    );
}

/// Run one hook; returns (stdout, exit code). Never fails. An agy hook
/// always answers with JSON (`decision` is a required field there), so every
/// path that judged nothing says `allow` on a PreToolUse hook and `{}` on any
/// other.
pub fn run(name: &str, host_flag: Option<&str>) -> (String, u8) {
    let (stdout, code) = run_judged(name, host_flag);
    if stdout.is_empty()
        && code == 0
        && let Some(fallback) = host_flag
            .and_then(Host::parse)
            .and_then(|h| af_host::decision::fallback_output(h, name))
    {
        return (fallback, 0);
    }
    (stdout, code)
}

fn run_judged(name: &str, host_flag: Option<&str>) -> (String, u8) {
    let mut diag = HookDiag::new(name);
    if let Some(h) = host_flag {
        diag.set_host(Host::parse(h).unwrap_or(Host::Generic).name(), None);
    }
    let raw =
        match af_host::input::read_bounded(io::stdin().lock(), af_host::input::MAX_PAYLOAD_BYTES) {
            Ok(raw) => raw,
            Err(e) => {
                note(name, &format!("cannot read the payload: {e}"));
                diag.push(DiagSpec {
                    verdict_category: Some(VerdictCategory::HookError),
                    reason_code: Some(ReasonCode::PayloadReadFailed),
                    terminal: true,
                    ..DiagSpec::default()
                });
                diag.finish(&Verdict::Allow, 0);
                return (String::new(), 0);
            }
        };
    let record = match af_install::self_installation() {
        Some(Installed::Present(record)) => record,
        _ => {
            note(name, "this binary is not a verified installation");
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::UnverifiedInstallation),
                terminal: true,
                ..DiagSpec::default()
            });
            diag.finish(&Verdict::Allow, 0);
            return (String::new(), 0);
        }
    };
    diag.set_kit(record.clone());
    let host = match host_flag {
        Some(h) => Host::parse(h).unwrap_or(Host::Generic),
        None => unflagged_host(&record),
    };
    diag.set_host(host.name(), None);
    if !host.has_adapter() {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::HookError),
            reason_code: Some(ReasonCode::UnsupportedHostAdapter),
            terminal: true,
            ..DiagSpec::default()
        });
        diag.finish(&Verdict::Allow, 0);
        return (String::new(), 0);
    }
    let event = match &raw {
        Ok(bytes) => af_host::event::normalize(host, bytes),
        Err(digest) => af_host::event::oversized(host, digest.clone()),
    };
    let Some(mut event) = event else {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::HookError),
            reason_code: Some(ReasonCode::PayloadNormalizationFailed),
            terminal: true,
            ..DiagSpec::default()
        });
        diag.finish(&Verdict::Allow, 0);
        return (String::new(), 0);
    };
    diag.set_event(&event);
    diag.set_host(&event.host, event.host_version.as_deref());
    // Rule 4 (#328): a declared host the installation did not register is
    // attributed `unknown`. The two guards still judge (protection is host
    // neutral; a mismatched call must not switch it off); the recorders and
    // the session hooks record nothing for an unregistered host.
    if host_flag.is_some() {
        let registered = registered_hosts(&record);
        let matched = registered.contains(&host).then_some(host);
        af_host::event::attribute(&mut event, host, matched.or(registered.first().copied()));
        diag.set_host(&event.host, event.host_version.as_deref());
        if matched.is_none() && !matches!(name, "guard-host-worktree" | "guard-protected-branch") {
            let _ = writeln!(
                io::stderr().lock(),
                "af hook {name}: --host {} is not registered by this installation (attributed unknown); nothing recorded",
                host.name()
            );
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::UnregisteredHost),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            diag.finish(&Verdict::Allow, 0);
            return (String::new(), 0);
        }
    }
    if let Some(unrecognized) = &event.unrecognized_payload {
        if matches!(
            unrecognized.reason,
            af_host::event::UnrecognizedReason::InvalidJson
                | af_host::event::UnrecognizedReason::NotAnObject
        ) {
            let _ = writeln!(
                io::stderr().lock(),
                "af hook {name}: hook payload is not a JSON object"
            );
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::InvalidPayloadJson),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            diag.finish(&Verdict::Allow, 0);
            return (String::new(), 0);
        }
        if matches!(
            unrecognized.reason,
            af_host::event::UnrecognizedReason::TooLarge
        ) {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::PayloadOversized),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            diag.finish(&Verdict::Allow, 0);
            return (String::new(), 0);
        }
    }
    if name == "guard-protected-branch" {
        let verdict = protected_branch(&event, &mut diag);
        let out = decision_out(host, event.event, &verdict);
        let _ = io::stderr().lock().write_all(out.stderr.as_bytes());
        diag.finish(&verdict, out.exit_code);
        return (out.stdout, out.exit_code);
    }
    if name == "comment-checker" {
        let verdict = match &raw {
            Ok(bytes) => comment_checker(host, &event, bytes, &mut diag),
            Err(_) => {
                diag.push(DiagSpec {
                    verdict_category: Some(VerdictCategory::Observed),
                    reason_code: Some(ReasonCode::CommentCheckerAllowed),
                    host_session_id: event.session_id.clone(),
                    terminal: true,
                    ..DiagSpec::default()
                });
                Verdict::Allow
            }
        };
        let out = decision_out(host, event.event, &verdict);
        let _ = io::stderr().lock().write_all(out.stderr.as_bytes());
        diag.finish(&verdict, out.exit_code);
        return (out.stdout, out.exit_code);
    }
    // Stop: `stop_hook_active` (absent = the cap is treated as reached).
    let stop_active = match &raw {
        Ok(bytes) => serde_json::from_slice::<Value>(bytes)
            .ok()
            .and_then(|v| v.get("stop_hook_active").and_then(Value::as_bool)),
        Err(_) => None,
    };
    if matches!(event.event, EventKind::Unknown) {
        diag.push(DiagSpec {
            verdict_category: Some(VerdictCategory::HookError),
            reason_code: Some(ReasonCode::UnknownEventKind),
            host_session_id: event.session_id.clone(),
            terminal: true,
            ..DiagSpec::default()
        });
        diag.finish(&Verdict::Allow, 0);
        return (String::new(), 0);
    }
    let world = match World::load(record).and_then(|world| {
        if refresh_owner_process(&world, host, &event) {
            World::load(world.record)
        } else {
            Ok(world)
        }
    }) {
        Ok(world) => world,
        Err(why) => {
            note(name, &why);
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::HookError),
                reason_code: Some(ReasonCode::WorldLoadFailed),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            diag.finish(&Verdict::Allow, 0);
            return (String::new(), 0);
        }
    };
    diag.set_common(world.common.clone());
    diag.binding_corrupt_lines = world.binding_corrupt_count();
    let verdict = match name {
        "guard-host-worktree" => guard(&world, host, &event, &mut diag),
        "bind-host-worktree" => match bind(&world, host, &event, &mut diag) {
            Verdict::Allow => pending_render(&world, host, &event, &mut diag),
            verdict => verdict,
        },
        "worktree-tripwire" => tripwire(&world, host, &event, &mut diag),
        "session-render" => session_render(&world, host, &event, &mut diag),
        "session-compacting" => session_compacting(&world, host, &event, &mut diag),
        "stop-gate" => stop_gate(&world, host, &event, stop_active, &mut diag),
        "prompt-context" => prompt_context(&world, host, &event, &mut diag),
        "spool-command-run" => {
            let cmd_res = spool_hook_checked(&world, host, &event);
            let read_res = match &raw {
                Ok(bytes) => Some(spool_read_checked(&world, host, &event, bytes)),
                Err(_) => None,
            };
            if let Err(err) = &cmd_res {
                let _ = writeln!(io::stderr().lock(), "af hook spool-command-run: {}", err.0);
            }
            if let Some(Err(err)) = &read_res {
                let _ = writeln!(io::stderr().lock(), "af hook spool-command-run: {}", err.0);
            }
            match (cmd_res, read_res) {
                (Err(err), _) => diag.push(err.1),
                (_, Some(Err(err))) => diag.push(err.1),
                (Ok(c), _) if c.wrote => diag.push(c.spec),
                (_, Some(Ok(r))) if r.wrote => diag.push(r.spec),
                (_, Some(Ok(r)))
                    if event.event == EventKind::PostTool
                        && event.tool.class == ToolClass::Read =>
                {
                    diag.push(r.spec);
                }
                (Ok(c), _) => diag.push(c.spec),
            }
            Verdict::Allow
        }
        _ => {
            diag.push(DiagSpec {
                verdict_category: Some(VerdictCategory::Observed),
                reason_code: Some(ReasonCode::HookJudged),
                host_session_id: event.session_id.clone(),
                terminal: true,
                ..DiagSpec::default()
            });
            Verdict::Allow
        }
    };
    if verdict == Verdict::JudgeError {
        note(name, "the boundary inputs could not be read");
    }
    let out = if event.event == EventKind::Stop {
        af_host::decision::stop_output(host, raw.as_deref().ok(), &verdict)
    } else {
        decision_out(host, event.event, &verdict)
    };
    let _ = io::stderr().lock().write_all(out.stderr.as_bytes());
    if out.exit_code == 0 && !out.stdout.is_empty() && emit_submitted(&out.stdout, &mut diag) {
        diag.finish(&verdict, out.exit_code);
        return (String::new(), out.exit_code);
    }
    SUBMISSION.with(|s| s.borrow_mut().take());
    diag.finish(&verdict, out.exit_code);
    (out.stdout, out.exit_code)
}

#[cfg(test)]
mod rework_tests {
    use super::*;

    fn emitted(prefix_bytes: usize) -> af_core::record::RenderEmitted {
        serde_json::from_value(json!({
            "invocation": "i6", "attempt": 2, "role": "worker", "render_digest": "d", "prefix_digest": "d",
            "suffix_digest": "d", "prefix_bytes": prefix_bytes, "suffix_bytes": 0, "est_tokens": 0,
            "placement": "stdout_path", "delivery": "offered", "channel": "stdout_path",
            "render_ref": {"path": "runs/r/render/i6-2.md", "sha256": "d"},
            "prompt_ref": {"ref": "prompts/work.md", "sha256": "d"}, "skills": [],
            "budget": {"per_node_max": 1, "used": 0, "over": false}, "truncated": [], "kit_version": "x",
        }))
        .expect("a render.emitted")
    }

    fn suffix() -> String {
        format!(
            "\n---\n\n## Rework reasons\nhead\n<review-output reviewer=\"a\" seq=\"1\">\ncopy: /p sha256 s bytes 9\nbody one {}\nbody two &lt;review-output x&gt;\n</review-output>\n- verify seq 2: all fail\n\n## Next\nnext\n",
            "x".repeat(400)
        )
    }

    #[test]
    fn the_reasons_stage_keeps_the_header_and_copy_lines_and_drops_the_body() {
        let elided = elide_reasons(&suffix()).expect("a block");
        assert!(
            elided
                .contains("<review-output reviewer=\"a\" seq=\"1\">\ncopy: /p sha256 s bytes 9\n")
        );
        assert!(!elided.contains("body one") && !elided.contains("body two"));
        assert!(elided.contains(&format!(
            "{REASONS_ELIDED}\n</review-output>\n- verify seq 2"
        )));
        assert!(elided.ends_with("## Next\nnext\n"));
        assert_eq!(elide_reasons("\n## Next\nnext\n"), None);
    }

    #[test]
    fn bounded_steps_from_full_to_reasons_elided_to_suffix_to_pointer() {
        let prefix = "P".repeat(2000) + "\n";
        let text = format!("{prefix}{}", suffix());
        let e = emitted(prefix.len());
        let path = Path::new("/c/agent-flow/runs/r/render/i6-2.md");
        assert_eq!(bounded(&text, &e, path, 0, text.len()).1, "full");
        let (short, scope) = bounded(&text, &e, path, 0, text.len() - 1);
        assert_eq!(scope, "reasons_elided");
        assert!(short.starts_with(&prefix) && !short.contains("body one"));
        let rule = af_core::render::DATA_RULE.len() + 1;
        let (tail, scope) = bounded(&text, &e, path, 0, 700 + rule);
        assert_eq!(scope, "suffix");
        assert!(
            tail.starts_with(RENDER_POINTER)
                && !tail.contains(&prefix)
                && tail.contains("copy: /p")
        );
        assert_eq!(bounded(&text, &e, path, 0, 50).1, "pointer");
        // #111 U1 (#12 O-03): the data rule lives in the prefix; a bounded
        // scope that drops the prefix but keeps the suffix's data blocks
        // restates it, so the blocks are never inline without it.
        assert!(tail.contains("<review-output") && tail.contains(af_core::render::DATA_RULE));
        // A render without reasons goes straight from full to suffix.
        let plain = format!("{prefix}\n---\n\n## Next\nnext\n");
        assert_eq!(
            bounded(&plain, &emitted(prefix.len()), path, 0, plain.len() - 1).1,
            "suffix"
        );
    }

    fn criteria(width: usize) -> String {
        format!(
            "\n---\n\n## This invocation\ncriteria:\n<spec-item id=\"S1\" source=\"agent\" rev=\"1\" verifier=\"test\">\ncriterion one {}\n</spec-item>\n<spec-item id=\"S2\" source=\"agent\" rev=\"1\" verifier=\"test\">\ncriterion two &lt;spec-item x&gt;\n</spec-item>\n\n## Next\nnext\n",
            "x".repeat(width)
        )
    }

    fn skilled_prefix(rules: usize) -> String {
        format!(
            "{}\n## Skills\n<<<skill s abc 20>>>\nSKILL-BODY\n<<<end skill s abc>>>\n",
            "P".repeat(rules)
        )
    }

    #[test]
    fn the_spec_stage_keeps_the_tag_lines_and_drops_the_bodies() {
        let lean = elide_spec_items(&criteria(3000)).expect("a block");
        assert!(
            lean.contains("<spec-item id=\"S1\" source=\"agent\" rev=\"1\" verifier=\"test\">\n")
        );
        assert!(!lean.contains("criterion one") && !lean.contains("criterion two"));
        assert!(lean.contains(&format!("{SPEC_ELIDED}\n</spec-item>\n")));
        assert_eq!(lean.matches(SPEC_ELIDED).count(), 2);
        assert!(lean.ends_with("## Next\nnext\n"));
        assert_eq!(elide_spec_items("\n## Next\nnext\n"), None);
    }

    #[test]
    fn bounded_keeps_the_skill_bodies_before_the_criteria() {
        let prefix = skilled_prefix(2000);
        let text = format!("{prefix}{}", criteria(3000));
        let e = emitted(prefix.len());
        let path = Path::new("/c/agent-flow/runs/r/render/i6-2.md");
        assert_eq!(bounded(&text, &e, path, 0, text.len()).1, "full");
        let (kept, scope) = bounded(&text, &e, path, 0, text.len() - 1);
        assert_eq!(scope, "spec_elided");
        assert!(kept.starts_with(&prefix) && kept.contains("SKILL-BODY"));
        assert!(
            kept.contains(RENDER_POINTER) && kept.contains("/c/agent-flow/runs/r/render/i6-2.md")
        );
        assert!(!kept.contains("criterion one") && kept.contains("<spec-item id=\"S2\""));
        assert!(kept.len() < text.len());
        let (_, scope) = bounded(&text, &e, path, 0, kept.len());
        assert_eq!(scope, "spec_elided");
    }

    #[test]
    fn bounded_falls_back_to_the_pointer_when_the_skill_bodies_do_not_fit() {
        let prefix = skilled_prefix(6000);
        let text = format!("{prefix}{}", criteria(1500));
        let e = emitted(prefix.len());
        let path = Path::new("/c/agent-flow/runs/r/render/i6-2.md");
        let (kept, scope) = bounded(&text, &e, path, 0, text.len() - 1);
        assert_eq!(scope, "spec_elided");
        assert!(kept.contains("SKILL-BODY"));
        let rule = af_core::render::DATA_RULE.len() + 1;
        let (tail, scope) = bounded(&text, &e, path, 0, 2300 + rule);
        assert_eq!(scope, "suffix");
        assert!(!tail.contains("SKILL-BODY") && tail.contains("criterion one"));
        assert_eq!(bounded(&text, &e, path, 0, 50).1, "pointer");
    }

    #[test]
    fn bounded_skips_the_spec_stage_without_an_inline_skill() {
        let prefix = "P".repeat(2000) + "\n";
        let text = format!("{prefix}{}", criteria(3000));
        let path = Path::new("/c/agent-flow/runs/r/render/i6-2.md");
        let (tail, scope) = bounded(&text, &emitted(prefix.len()), path, 0, text.len() - 1);
        assert_eq!(scope, "suffix");
        assert!(tail.contains("criterion one") && !tail.contains(&prefix));
        let indexed = format!("{prefix}<<<skill-index s abc 20>>>\n");
        let text = format!("{indexed}{}", criteria(3000));
        assert_eq!(
            bounded(&text, &emitted(indexed.len()), path, 0, text.len() - 1).1,
            "suffix"
        );
    }

    #[test]
    fn bounded_spec_stage_also_elides_the_review_bodies() {
        let prefix = skilled_prefix(2000);
        let both = format!(
            "{}{}",
            criteria(3000).trim_end_matches("## Next\nnext\n"),
            &suffix()[4..]
        );
        let text = format!("{prefix}{both}");
        let path = Path::new("/c/agent-flow/runs/r/render/i6-2.md");
        let (kept, scope) = bounded(&text, &emitted(prefix.len()), path, 0, 4500);
        assert_eq!(scope, "spec_elided");
        assert!(
            kept.contains("SKILL-BODY")
                && !kept.contains("body one")
                && !kept.contains("criterion one")
        );
        assert!(
            kept.contains("<review-output reviewer=\"a\" seq=\"1\">\ncopy: /p sha256 s bytes 9\n")
        );
    }

    #[test]
    fn kit_surface_paths_includes_valid_registered_hosts_and_skips_unsafe_or_duplicate_entries() {
        let leader = Path::new("/tmp/leader");
        let common = Path::new("/tmp/leader/.git");
        let make_record = |regs: Value| KitRecord {
            value: json!({
                "binary": {"path": "/tmp/leader/.git/agent-flow/kit/bin/af"},
                "host_registrations": regs,
            })
            .as_object()
            .expect("json object")
            .clone(),
        };

        let table: &[(Value, &[&str])] = &[
            (
                json!({
                    "claude": {"file": ".claude/settings.local.json"},
                    "codex": {"file": ".codex/hooks.json"},
                    "agy": {"file": ".agents/hooks.json"},
                    "omp": {"file": ".omp/extensions/agent-flow-hooks.ts"},
                    "pi": {"file": ".pi/extensions/agent-flow-hooks.ts"},
                    "future": {"file": ".future/hooks.json"},
                }),
                &[
                    ".agents/hooks.json",
                    ".codex/hooks.json",
                    ".future/hooks.json",
                    ".omp/extensions/agent-flow-hooks.ts",
                    ".pi/extensions/agent-flow-hooks.ts",
                ],
            ),
            (
                json!({
                    "claude": {"file": ".claude/settings.json"},
                    "dup": {"file": ".claude/settings.json"},
                    "empty": {"file": ""},
                    "parent": {"file": "../escape.json"},
                    "nested_parent": {"file": ".codex/../escape.json"},
                    "abs": {"file": "/etc/passwd"},
                    "dot": {"file": "./.codex/hooks.json"},
                    "missing_file": {},
                    "non_string": {"file": 123},
                }),
                &[".claude/settings.json"],
            ),
            (Value::Null, &[]),
            (json!([]), &[]),
            (json!("not-an-object"), &[]),
        ];

        for (regs, expected_rels) in table {
            let record = make_record(regs.clone());
            let got = kit_surface_paths(leader, common, &record);
            assert_eq!(
                got[0],
                PathBuf::from("/tmp/leader/.git/agent-flow/kit/bin/af")
            );
            assert_eq!(got[1], common.join("agent-flow/kit/kit.json"));
            let mut got_hosts: Vec<PathBuf> = got[2..].to_vec();
            got_hosts.sort();
            let mut expected_hosts: Vec<PathBuf> =
                expected_rels.iter().map(|rel| leader.join(rel)).collect();
            expected_hosts.sort();
            assert_eq!(got_hosts, expected_hosts, "regs={regs}");
        }
    }
}
