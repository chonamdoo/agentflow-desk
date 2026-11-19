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

use af_boundary::binding::{self, Binding};
use af_boundary::judge::{self, ActiveWs, Ctx, Mode, Protected};
use af_boundary::shell::{self, Item};

use crate::store::RunDir;
use af_boundary::snapshot::{self, Git, Sweep};
use af_boundary::{LIFECYCLE_EXEMPT, OWN_ABORT, PROTECTED_BRANCHES, repo, spool};
use af_core::ledger::Record;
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

struct RunInfo {
    run: String,
    claim: bool,
    active: bool,
    /// The valid records; `None` when the ledger is absent or damaged.
    records: Option<Vec<Record>>,
    ws: Vec<(String, PathBuf)>,
}

struct World {
    record: KitRecord,
    leader: PathBuf,
    common: PathBuf,
    runs: Vec<RunInfo>,
    checkouts: Vec<PathBuf>,
    bindings: Vec<Binding>,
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
        });
    }
    let marker = std::fs::symlink_metadata(dir.join("aborted.json")).is_ok();
    // §32.9 M3: read only within a size cap so one run's huge ledger cannot
    // slow or OOM the hook and change another run's judgement. Over the cap
    // the run is its own damage (records None), not a failure of the hook.
    let oversized = std::fs::symlink_metadata(dir.join("ledger.jsonl"))
        .is_ok_and(|m| m.len() > MAX_LEDGER_BYTES);
    let bytes = if oversized {
        Vec::new()
    } else {
        RunDir::open(common, run)
            .and_then(|d| d.read_ledger())
            .unwrap_or_default()
    };
    let read = af_core::read(&bytes, run);
    let damaged = oversized || read.error.is_some();
    let prefix = read.ledger.records;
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
    })
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl World {
    fn load(record: KitRecord) -> Result<World, String> {
        let leader = PathBuf::from(record.str_at("root", "leader").unwrap_or(""));
        let common = PathBuf::from(record.str_at("root", "common_dir").unwrap_or(""));
        let leader = canonical(&leader);
        let common = canonical(&common);
        let mut ids = names(&leader.join(".agent-flow").join("runs"));
        ids.extend(names(&common.join("agent-flow").join("runs")));
        ids.sort();
        ids.dedup();
        let runs = ids
            .iter()
            .filter_map(|run| run_info(&leader, &common, run))
            .collect();
        let bindings = binding::read_all(&common, &ids);
        let checkouts = repo::checkouts(&leader, &common);
        Ok(World {
            record,
            leader,
            common,
            runs,
            checkouts,
            bindings,
        })
    }

    fn run(&self, id: &str) -> Option<&RunInfo> {
        self.runs.iter().find(|r| r.run == id)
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
        vec![
            self.record.binary_path(),
            self.common.join("agent-flow").join("kit").join("kit.json"),
        ]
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

fn guard(world: &World, host: Host, event: &HostEvent) -> Verdict {
    if event.event != EventKind::PreTool {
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
    let ctx = match &state {
        Session::Bound(b) => {
            let ws = canonical(Path::new(&b.checkout));
            Ctx {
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
            }
        }
        Session::Unbound => {
            if !any_active {
                return Verdict::Allow;
            }
            let own = cwd
                .as_deref()
                .and_then(|c| checkout_of(world, c))
                .filter(|c| *c != world.leader && !active.iter().any(|a| a.path == *c));
            Ctx {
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
            }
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
    match block {
        None => Verdict::Allow,
        Some(block) => {
            let tail = match &state {
                Session::Bound(b) => format!(
                    "\nresume from the bound worktree {}: `af continue --worktree {}`",
                    b.checkout, b.ws
                ),
                Session::Unbound => unbound_lines(world),
            };
            Verdict::Block(format!("af guard [{}]: {}{tail}", block.rule, block.detail))
        }
    }
}

/// `git commit|push` on a protected branch of the checkout it really runs in
/// (the same wrapper/`cd` reading as the boundary judge, #169).
fn protected_branch(event: &HostEvent) -> Verdict {
    if event.event != EventKind::PreTool || event.tool.class != ToolClass::Command {
        return Verdict::Allow;
    }
    let Some(command) = event.command.as_deref() else {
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
        Some(branch) => Verdict::Block(format!(
            "BLOCKED: 보호 브랜치 '{branch}'에서 직접 커밋/푸시하지 마세요. 작업 worktree(af continue --worktree <int>)에서 하세요."
        )),
        None => Verdict::Allow,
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
        // A subagent's payload carries the owner's session id: its call
        // neither receives the owner's render nor uses it up, and it is not
        // unbound, so nothing is said (§33.7, 2026-11-12).
        if event.agent_id.is_some() {
            return Verdict::Allow;
        }
        return owner_render(world, host, &b);
    }
    let rerun = next
        .filter(|n| worktree_of(n).is_some())
        .unwrap_or("af continue");
    Verdict::BindFailed(format!(
        "af hook bind-host-worktree: `af {verb}` ran wrapped in a pipe, redirect or command list \
         (`|`, `>`, `2>&1`, `cd … &&`), so no binding was recorded and this session is not bound. \
         Rerun it as a single direct command from the checkout, with nothing around it: {rerun}"
    ))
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

fn bind(world: &World, host: Host, event: &HostEvent) -> Verdict {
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
        return wrapped_lifecycle(world, host, event, command, cwd.as_deref(), next.as_deref());
    };
    let Some(ws_name) = next.as_deref().and_then(worktree_of) else {
        return Verdict::Allow;
    };
    let takeover_line = line("binding_takeover");
    let fail = |why: String| Verdict::BindFailed(format!("af hook bind-host-worktree: {why}"));
    let run = match status
        .as_ref()
        .and_then(|s| s.get("run"))
        .and_then(Value::as_str)
    {
        Some(run) => run.to_owned(),
        None => ws_name.strip_prefix("int-").unwrap_or("").to_owned(),
    };
    let Some(session_id) = event.session_id.clone() else {
        return fail("the payload has no host session id — nothing can be bound".into());
    };
    // #327: a host whose post event fires on failures too and reports no
    // result (Codex) binds only on the lifecycle's own rc-0 receipt line.
    let unreported =
        af_host::caps::capabilities(host).is_some_and(|c| c.post_tool_result == Some("unreported"));
    if unreported && !receipt_matches(line("continue_receipt").as_deref(), &lifecycle.verb, &run) {
        return fail(format!(
            "`af {}` did not report a successful end (no matching continue_receipt line) — no binding was \
             recorded; rerun it as a single direct command",
            lifecycle.verb
        ));
    }
    let layout = Layout::new(&world.leader, &world.common);
    let problems = af_install::status::hook_integrity(&layout, &world.record);
    if !problems.is_empty() {
        return fail(format!(
            "hook integrity: {} — no binding was recorded (see `af status`)",
            problems.join("; ")
        ));
    }
    let info = world.run(&run).filter(|r| r.active && is_uuidv7(&run));
    let Some((info, records)) = info.and_then(|i| i.records.as_deref().map(|r| (i, r))) else {
        return fail(format!(
            "run {run:?} is not a verified active run of this repository"
        ));
    };
    if !info.claim || binding::ended(records) {
        return fail(format!(
            "run {run} is not a verified active run of this repository"
        ));
    }
    let Some(ws_path) = binding::allocated_ws(records, &ws_name) else {
        return fail(format!("{ws_name} is not an int ws of run {run}"));
    };
    let ws_path = canonical(Path::new(&ws_path));
    let Some(registration) = repo::registration(&world.common, &ws_path) else {
        return fail(format!(
            "{} is not a registered worktree of this repository",
            ws_path.display()
        ));
    };
    if let Some(other) = world.live_bindings().into_iter().find(|b| {
        b.host == host.name() && b.session_id == session_id && !(b.run == run && b.ws == ws_name)
    }) {
        return fail(format!(
            "already bound — this session is bound to run {} ({}); run {run} belongs to a new session \
             (one session does not move between checkouts)",
            other.run, other.ws
        ));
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
        Err(e) => return fail(format!("cannot open run {run}: {e}")),
    };
    let _lock = match dir.lock_timeout(BIND_LOCK_TIMEOUT) {
        Ok(lock) => lock,
        Err(e) => return fail(format!("could not take the run lock of {run}: {e}")),
    };
    let fresh = match dir.read_ledger().map(|b| af_core::read(&b, &run)) {
        Ok(read) if read.error.is_none() && !binding::ended(&read.ledger.records) => {
            read.ledger.records
        }
        _ => {
            return fail(format!(
                "run {run} is not a verified active run of this repository"
            ));
        }
    };
    // The int ws is bound at the run's session attempt: its own task's latest,
    // never a slice reserved after it (unit brief O9; in a graph without a
    // fan_out every attempt is that task's).
    let latest = binding::session_latest(&fresh);
    let all = binding::read_run(&world.common, &run);
    let owner = binding::owner(&all, &run, &ws_name, latest.attempt).cloned();
    let owner_live = owner.as_ref().is_some_and(|o| {
        binding::not_live(o, Some(&fresh), info.claim, &world.common, &all).is_none()
    });
    if owner.as_ref().is_some_and(|o| o.session_id == session_id) && owner_live {
        // A subagent's call (`agent_id`) neither receives the owner's render
        // nor uses it up (§33.7, 2026-11-12); the owner gets it after its
        // own next call.
        if event.agent_id.is_some() {
            return Verdict::Allow;
        }
        // The owner's own call is idempotent; it gets the current render —
        // or one reference line when it already holds it (R14).
        let held = holds_render(world, host, &run, &fresh, &ws_path, &session_id);
        return with_session(
            owner_context(&dir, &world.common, &run, &fresh, &ws_path, "", held),
            &session_id,
        );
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
            return fail(format!(
                "a take-over binds only `af continue --worktree {ws_name} --take-over` (explicit --worktree)"
            ));
        }
        if !latest.takeover || *token != format!("{}:{}", latest.attempt, latest.nonce_digest) {
            return fail(format!(
                "the binding_takeover line does not name the latest take-over attempt of run {run}"
            ));
        }
        // The take-over attempt is owned by the first binder of that attempt.
        if owner.as_ref().is_some_and(|o| o.session_id != session_id) {
            return fail(format!(
                "attempt {} of run {run} was already taken over by another session — a take-over reply binds once",
                latest.attempt
            ));
        }
    } else if latest.takeover {
        return fail(format!(
            "attempt {} of run {run} was reserved by a take-over; bind it with the `binding_takeover:` line of that \
             `continue --take-over`",
            latest.attempt
        ));
    } else if owner.is_none()
        && let Some(carried) = binding::carried_owner(&all, &fresh, &run, &ws_name)
        && carried.session_id != session_id
    {
        return fail(format!(
            "attempt {} of run {run} carries the owner of attempt {} — this session stays unbound; only \
             `af continue --worktree {ws_name} --take-over` transfers ownership",
            latest.attempt, carried.attempt
        ));
    } else if owner_live {
        let lines = unbound_lines(world);
        return fail(format!(
            "{ws_name} is bound to another session — this session stays unbound.{lines}"
        ));
    }
    let now = crate::now_rfc3339();
    // Integrity was checked above; the leader snapshot is taken now (#100).
    let snapshot = world.snapshot();
    let seq = binding::next_seq(&all, &run);
    let new = Binding {
        schema: binding::SCHEMA,
        host: host.name().to_owned(),
        session_id,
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
    };
    match binding::append(&world.common, &new) {
        // The binding stands; a subagent's call gets no render (§33.7).
        Ok(()) if event.agent_id.is_some() => Verdict::Allow,
        Ok(()) => with_session(
            owner_context(&dir, &world.common, &run, &fresh, &ws_path, "", None),
            &new.session_id,
        ),
        Err(e) => fail(e),
    }
}

/// A render the bind hook is about to hand to the owner session; recorded
/// in the ws spool only after the stdout write succeeded (§33.1·§33.2 (5)).
struct Submission {
    ws: PathBuf,
    /// `bind` (a `continue` PostToolUse) or `session_start` (§33.10).
    event: &'static str,
    channel: &'static str,
    cause: Option<String>,
    session_id: Option<String>,
    /// `(invocation, attempt, sha256, bytes, render_digest)` of the handed
    /// render — `render_digest` is the recorded `render.emitted` digest it
    /// stands for, whatever the scope (§33.7, 2026-11-12); `None` for a
    /// SessionStart that rendered nothing (the generation still counts).
    render: Option<(String, u64, String, u64, String)>,
    /// `full` | `reasons_elided` | `suffix` | `pointer` (§33.13·§34 r1 7).
    scope: &'static str,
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

    fn record(&self) {
        if let Err(e) = spool::append_named(&self.ws, spool::RENDERS, &self.line()) {
            let _ = writeln!(
                io::stderr().lock(),
                "af hook: render submission not recorded: {e}"
            );
        }
    }
}

thread_local! {
    static SUBMISSION: std::cell::RefCell<Option<Submission>> = const { std::cell::RefCell::new(None) };
}

/// Write the hook's stdout, then — only when that write and its flush
/// succeeded — the pending render submission (`renders.jsonl`).
fn emit_submitted(stdout: &str) -> bool {
    let Some(mut sub) = SUBMISSION.with(|s| s.borrow_mut().take()) else {
        return false;
    };
    let mut out = io::stdout().lock();
    if out
        .write_all(stdout.as_bytes())
        .and_then(|()| out.flush())
        .is_err()
    {
        // Bytes we cannot vouch for were never submitted; a SessionStart
        // was still observed, so its generation event stays (§33.11 B(4)).
        if sub.event == "session_start" {
            sub.render = None;
            sub.record();
        }
        return true;
    }
    sub.record();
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
fn owner_render(world: &World, host: Host, b: &Binding) -> Verdict {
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
    with_session(
        owner_context(&dir, &world.common, &b.run, records, &ws, "", held),
        &b.session_id,
    )
}

/// The largest render spool [`handed`] reads (lines of a few hundred bytes).
const MAX_RENDER_SPOOL_BYTES: u64 = 4 * 1024 * 1024;

/// Whether the ws render spool records that `emitted` was handed to
/// `session` — in any scope (a body, an elided or pointer form, a reference
/// line) and on any channel. A spool that is there but cannot be read counts
/// as handed: it must not turn every later call into a render.
fn handed(ws: &Path, session: &str, emitted: &af_core::record::RenderEmitted) -> bool {
    let path = ws.join(spool::SCRATCH).join(spool::RENDERS);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
        Ok(m) if m.is_file() && m.len() <= MAX_RENDER_SPOOL_BYTES => {}
        _ => return true,
    }
    let Ok(Some(bytes)) = af_install::fsutil::read_regular(&path) else {
        return true;
    };
    bytes
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .any(|v| {
            // A line of an earlier kit names no digest: its body is the full
            // render exactly when its sha256 is the recorded digest.
            let digest = match &v["render_digest"] {
                Value::Null => &v["sha256"],
                d => d,
            };
            v["session_id"] == json!(session)
                && v["invocation"] == json!(emitted.invocation)
                && v["attempt"] == json!(emitted.attempt)
                && *digest == json!(emitted.render_digest)
        })
}

/// The render of the latest attempt that its live owner session `b` has
/// not been handed yet (§33.7, 2026-11-12): the run renders, that attempt
/// has a recorded render, and no spool line hands it to `b`'s session.
fn unhanded_render<'a>(
    b: &Binding,
    records: &'a [Record],
) -> Option<&'a af_core::record::RenderEmitted> {
    use af_core::record::Payload;
    if binding::ended(records)
        || binding::latest_for(records, b).attempt != b.attempt
        || af_core::next::fold(records).decide() != af_core::Decision::Render
    {
        return None;
    }
    // The render of the binding's own attempt: its task too, never a slice's
    // render of the same attempt number (unit brief O9).
    let task = binding::task_of(records, &b.nonce_digest);
    let emitted = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e)
            if e.attempt == Some(b.attempt)
                && r.task.as_deref().is_none_or(|t| Some(t) == task.as_deref()) =>
        {
            Some(e)
        }
        _ => None,
    })?;
    (!handed(&canonical(Path::new(&b.checkout)), &b.session_id, emitted)).then_some(emitted)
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
fn pending_render(world: &World, host: Host, event: &HostEvent) -> Verdict {
    if event.event != EventKind::PostTool || event.agent_id.is_some() {
        return Verdict::Allow;
    }
    let Session::Bound(b) = session(world, host, event) else {
        return Verdict::Allow;
    };
    let Some(records) = world
        .run(&b.run)
        .filter(|r| r.active)
        .and_then(|r| r.records.as_deref())
    else {
        return Verdict::Allow;
    };
    if unhanded_render(&b, records).is_none() {
        return Verdict::Allow;
    }
    let Ok(dir) = RunDir::open(&world.common, &b.run) else {
        return Verdict::Allow;
    };
    let ws = canonical(Path::new(&b.checkout));
    let verdict = owner_context(&dir, &world.common, &b.run, records, &ws, "", None);
    // Only render bytes go out on this path: a render that cannot be
    // reproduced is said where it is asked for, not after every call.
    if SUBMISSION.with(|s| s.borrow().is_none()) {
        return Verdict::Allow;
    }
    with_session(verdict, &b.session_id)
}

/// 1b `session-render` (§33.2 (3)·§33.10): SessionStart `compact|resume` of
/// the live owner session of the latest attempt re-injects the render of
/// the current state; every other source or session gets nothing. The
/// generation event is recorded whether or not a render was handed over.
fn session_render(world: &World, host: Host, event: &HostEvent) -> Verdict {
    if event.event != EventKind::SessionStart {
        return Verdict::Allow;
    }
    let Some(cause) = event
        .session_source
        .as_deref()
        .filter(|s| matches!(*s, "compact" | "resume"))
    else {
        return Verdict::Allow;
    };
    let Session::Bound(b) = session(world, host, event) else {
        // Unverifiable liveness (e.g. a torn ledger tail mid-append) must not
        // lose the event (§33.11 C-1): a session that ever bound a checkout
        // records it there. A generation only ever lowers `retention`.
        let known = event.session_id.as_deref().and_then(|id| {
            world
                .bindings
                .iter()
                .rev()
                .find(|b| b.host == host.name() && b.session_id == id)
        });
        if let Some(b) = known {
            Submission {
                ws: canonical(Path::new(&b.checkout)),
                event: "session_start",
                channel: "session_render",
                cause: Some(cause.to_owned()),
                session_id: Some(b.session_id.clone()),
                render: None,
                scope: "full",
            }
            .record();
        }
        return Verdict::Allow;
    };
    let ws = canonical(Path::new(&b.checkout));
    // The event itself was observed: it is never lost to an early return
    // below (§33.11 C-1) — only the render part may be absent.
    let event_only = || {
        Submission {
            ws: ws.clone(),
            event: "session_start",
            channel: "session_render",
            cause: Some(cause.to_owned()),
            session_id: Some(b.session_id.clone()),
            render: None,
            scope: "full",
        }
        .record();
        Verdict::Allow
    };
    let Ok(dir) = RunDir::open(&world.common, &b.run) else {
        return event_only();
    };
    let Ok(read) = dir.read_ledger().map(|bytes| af_core::read(&bytes, &b.run)) else {
        return event_only();
    };
    if read.error.is_some() || binding::ended(&read.ledger.records) {
        return event_only();
    }
    let records = read.ledger.records;
    if binding::latest_for(&records, &b).attempt != b.attempt {
        return event_only();
    }
    // §32.x feat/1b-hooks-3: the run's state now, behind the render (or
    // alone when the run does not render — a wait, a blocked run).
    let live = crate::live::block(&dir, &b.run, &b.ws, &records);
    let verdict = owner_context(&dir, &world.common, &b.run, &records, &ws, &live, None);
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
        // Nothing to hand over (not a render state): the generation still
        // rose. A render that cannot be reproduced is still said (§34 r1 5);
        // the live state goes out either way.
        event_only();
        return match verdict {
            Verdict::Context(said) => Verdict::Context(format!("{said}{live}")),
            _ => Verdict::Context(live),
        };
    }
    verdict
}

/// 1b `session-compacting` (§8.3·§33.11): the owner session's PreCompact is
/// recorded in the ws spool; no output, no injection (PreCompact has no
/// `additionalContext`).
fn session_compacting(world: &World, host: Host, event: &HostEvent) -> Verdict {
    if event.event != EventKind::PreCompact {
        return Verdict::Allow;
    }
    let Some(trigger) = event.compact_trigger.as_deref() else {
        return Verdict::Allow;
    };
    let Session::Bound(b) = session(world, host, event) else {
        return Verdict::Allow;
    };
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
fn owner_context(
    dir: &RunDir,
    common: &Path,
    run: &str,
    records: &[Record],
    ws: &Path,
    live: &str,
    held: Option<String>,
) -> Verdict {
    use af_core::record::Payload;
    if af_core::next::fold(records).decide() != af_core::Decision::Render {
        return Verdict::Allow;
    }
    // The session's attempt (its task's latest): in a graph with a fan_out a
    // slice's reservation is never the owner's render or token (unit brief O9).
    let Some(reserved) = af_core::next::session_reserved(records).cloned() else {
        return Verdict::Allow;
    };
    let mine = |r: &Record| r.task.as_deref().is_none_or(|t| t == reserved.task);
    let emitted = records.iter().any(|r| {
        matches!(&r.payload, Payload::RenderEmitted(e) if e.attempt == Some(reserved.attempt))
            && mine(r)
    });
    let Some(secret) = crate::lifecycle::secret(dir).filter(|_| emitted) else {
        return Verdict::Allow;
    };
    let root = common.join("agent-flow").join("runs").join(run);
    let bytes = match crate::render_cmd::reconstruct(dir, run, records, &reserved.task, &root) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Verdict::Allow,
        // Never a silent Allow (§34 r1 5): the session is told, nothing blocks.
        Err(crate::render_cmd::Unreproducible) => {
            let line = crate::render_cmd::UNREPRODUCIBLE;
            let _ = writeln!(io::stderr().lock(), "{line}");
            return Verdict::Context(format!("{line}\n"));
        }
    };
    let token =
        af_core::token::attempt_token(&secret, &reserved.task, reserved.attempt, &reserved.nonce);
    let Some(emitted) = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) if e.attempt == Some(reserved.attempt) && mine(r) => {
            Some(e.clone())
        }
        _ => None,
    }) else {
        return Verdict::Allow;
    };
    let marker = format!(
        "\n{TOKEN_OPEN}\nAF_ATTEMPT_TOKEN={token}\n(this attempt's token: set it in the environment of `af continue` and `af render --task {}` to receive this render again; it ends with the attempt)\n{TOKEN_CLOSE}\n",
        reserved.task
    );
    let (mut body, mut scope) = bounded_render(&bytes, &emitted, common, marker.len() + live.len());
    // A pointer names the run-directory copy: never handed over while that
    // copy is not the recorded bytes (the hook holds no run lock to rewrite
    // it; `af continue` does). The session is told, nothing blocks.
    if matches!(scope, "suffix" | "pointer") && !copy_is_recorded(dir, run, &emitted) {
        let line = crate::render_cmd::COPY_NOT_RECORDED;
        let _ = writeln!(io::stderr().lock(), "{line}");
        return Verdict::Context(format!("{line}\n"));
    }
    // R14 (§8.3 두 채널, §32.x feat/1b-hooks-3): the same full bytes the
    // session already holds in this generation go out as one reference line.
    if scope == "full"
        && held.as_deref() == Some(af_core::ledger::sha256_hex(body.as_bytes()).as_str())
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
    }
    SUBMISSION.with(|s| {
        *s.borrow_mut() = Some(Submission {
            ws: ws.to_path_buf(),
            event: "bind",
            channel: "continue_context",
            cause: None,
            session_id: None,
            render: Some((
                emitted.invocation.clone(),
                reserved.attempt,
                af_core::ledger::sha256_hex(body.as_bytes()),
                body.len() as u64,
                emitted.render_digest.clone(),
            )),
            scope,
        });
    });
    Verdict::Context(format!("{body}{live}{marker}"))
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

/// The render as it fits the host's context limit (§33.13: Claude Code
/// 2.1.312 replaces an `additionalContext` over 10,000 bytes by a file
/// preview): the whole render when it fits; otherwise the whole render with
/// the rework reasons' review bodies elided (their header and copy lines
/// kept, §34 r1 7); otherwise a pointer to the render file followed by the
/// (elided) variable suffix; otherwise the pointer alone. The scope names
/// which one was handed over.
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

fn tripwire(world: &World, host: Host, event: &HostEvent) -> Verdict {
    if !matches!(
        event.event,
        EventKind::PostTool | EventKind::PostToolFailure
    ) || event.tool.class != ToolClass::Command
    {
        return Verdict::Allow;
    }
    let cwd = event_cwd(event);
    if event
        .command
        .as_deref()
        .is_some_and(|c| is_recovery(world, c, cwd.as_deref()))
    {
        return Verdict::Allow;
    }
    let Session::Bound(b) = session(world, host, event) else {
        return Verdict::Allow;
    };
    let now = world.snapshot();
    // The status report the latest `approval.leader_drift_ack` approved is
    // the status baseline; once an ack exists the binding's original
    // snapshot no longer passes (§7.2 v2.10.10, #169).
    let mut baseline = b.leader_snapshot.clone();
    let mut unapproved = None;
    if let Some(acked) = world
        .run(&b.run)
        .and_then(|r| r.records.as_deref())
        .and_then(latest_ack)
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
        return Verdict::Allow;
    }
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

fn spool_hook(world: &World, host: Host, event: &HostEvent) -> Result<(), String> {
    if !matches!(
        event.event,
        EventKind::PostTool | EventKind::PostToolFailure
    ) || event.tool.class != ToolClass::Command
    {
        return Ok(());
    }
    let Some(command) = event.command.as_deref() else {
        return Ok(());
    };
    // Attribution is the binding projection (INV-7(iii)): an unbound session's
    // command is never written into a ws spool, whatever its cwd says.
    let Session::Bound(b) = session(world, host, event) else {
        return Ok(());
    };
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
    spool::append(&ws, &line)
        .map_err(|e| format!("cannot append to the spool of {}: {e}", ws.display()))
}

/// §32.x `feat/1b-skill-index`: a successful host `Read` of a pinned skill
/// file of the bound run goes into the ws spool `reads.jsonl` as
/// `{schema, session_id, attempt_hint, file: <skill>/<path>, offset, limit}`;
/// `continue` turns it into `skill.read`. Any other read writes nothing.
fn spool_read(world: &World, host: Host, event: &HostEvent, raw: &[u8]) -> Result<(), String> {
    if event.event != EventKind::PostTool || event.tool.class != ToolClass::Read {
        return Ok(());
    }
    let Session::Bound(b) = session(world, host, event) else {
        return Ok(());
    };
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
        return Ok(());
    };
    let input = serde_json::from_slice::<Value>(raw).ok();
    let number = |key: &str| input.as_ref().and_then(|v| v["tool_input"][key].as_u64());
    // Claude reports what it returned (`tool_response.file{content,
    // startLine, numLines, totalLines}`, measured 2.1.318): the range, and
    // the content's digest — never the text itself.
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
    let mut bytes = serde_json::to_vec(&line).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    let ws = canonical(Path::new(&b.checkout));
    spool::append_named(&ws, spool::READS, &bytes)
        .map_err(|e| format!("cannot append to the read spool of {}: {e}", ws.display()))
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
fn comment_checker(host: Host, event: &HostEvent, raw: &[u8]) -> Verdict {
    let wanted = match host {
        Host::Claude | Host::Omp | Host::Pi => EventKind::PostTool,
        Host::Codex => EventKind::PreTool,
        Host::Generic => return Verdict::Allow,
    };
    if event.event != wanted {
        return Verdict::Allow;
    }
    let Ok(payload) = serde_json::from_slice::<Value>(raw) else {
        return Verdict::Allow;
    };
    let findings = af_boundary::comment::check(&edit_changes(host, event, &payload));
    match af_boundary::comment::report(&findings, |s| af_core::secret::secret_shaped(s).is_some()) {
        Some(text) => Verdict::Notice(text),
        None => Verdict::Allow,
    }
}

/// 1b `stop-gate` (§32.x `feat/1b-hooks-3`): the live owner session of the
/// latest attempt of an active run only; everything else is silent.
fn stop_gate(world: &World, host: Host, event: &HostEvent, active: Option<bool>) -> Verdict {
    if event.event != EventKind::Stop {
        return Verdict::Allow;
    }
    let Session::Bound(b) = session(world, host, event) else {
        return Verdict::Allow;
    };
    let Some(records) = world
        .run(&b.run)
        .filter(|r| r.active)
        .and_then(|r| r.records.as_deref())
    else {
        return Verdict::Allow;
    };
    if binding::ended(records) || binding::latest_for(records, &b).attempt != b.attempt {
        return Verdict::Allow;
    }
    crate::stopgate::judge(
        &b.run,
        &b.ws,
        &canonical(Path::new(&b.checkout)),
        records,
        active,
        unhanded_render(&b, records).is_some(),
    )
}

/// 1b `prompt-context` (design §8.3 R11 (5), §32.x `feat/1b-prompt-context`):
/// the unadopted C-mid 1b treatment. Claude `UserPromptSubmit` of the live
/// owner session of the latest attempt of an active run (`guidance_eligible`:
/// only a `continue` binds), and only when the installation recorded the
/// `--prompt-context` opt-in. It reads the ledger and writes nothing: no
/// spool line, no submission, no fact; the prompt itself is never read.
fn prompt_context(world: &World, host: Host, event: &HostEvent) -> Verdict {
    if event.event != EventKind::PromptSubmit || host != Host::Claude {
        return Verdict::Allow;
    }
    if world.record.value["hooks"]["prompt_context"].as_bool() != Some(true) {
        return Verdict::Allow;
    }
    let Session::Bound(b) = session(world, host, event) else {
        return Verdict::Allow;
    };
    let Some(records) = world
        .run(&b.run)
        .filter(|r| r.active)
        .and_then(|r| r.records.as_deref())
    else {
        return Verdict::Allow;
    };
    if binding::ended(records) || binding::latest_for(records, &b).attempt != b.attempt {
        return Verdict::Allow;
    }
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

/// Run one hook; returns (stdout, exit code). Never fails.
pub fn run(name: &str, host_flag: Option<&str>) -> (String, u8) {
    let raw =
        match af_host::input::read_bounded(io::stdin().lock(), af_host::input::MAX_PAYLOAD_BYTES) {
            Ok(raw) => raw,
            Err(e) => {
                note(name, &format!("cannot read the payload: {e}"));
                return (String::new(), 0);
            }
        };
    let record = match af_install::self_installation() {
        Some(Installed::Present(record)) => record,
        _ => {
            note(name, "this binary is not a verified installation");
            return (String::new(), 0);
        }
    };
    let host = match host_flag {
        Some(h) => Host::parse(h).unwrap_or(Host::Generic),
        None => unflagged_host(&record),
    };
    if !host.has_adapter() {
        return (String::new(), 0);
    }
    let event = match &raw {
        Ok(bytes) => af_host::event::normalize(host, bytes),
        Err(digest) => af_host::event::oversized(host, digest.clone()),
    };
    let Some(mut event) = event else {
        return (String::new(), 0);
    };
    // Rule 4 (#328): a declared host the installation did not register is
    // attributed `unknown`. The two guards still judge (protection is host
    // neutral; a mismatched call must not switch it off); the recorders and
    // the session hooks record nothing for an unregistered host.
    if host_flag.is_some() {
        let registered = registered_hosts(&record);
        let matched = registered.contains(&host).then_some(host);
        af_host::event::attribute(&mut event, host, matched.or(registered.first().copied()));
        if matched.is_none() && !matches!(name, "guard-host-worktree" | "guard-protected-branch") {
            let _ = writeln!(
                io::stderr().lock(),
                "af hook {name}: --host {} is not registered by this installation (attributed unknown); nothing recorded",
                host.name()
            );
            return (String::new(), 0);
        }
    }
    if let Some(unrecognized) = &event.unrecognized_payload
        && matches!(
            unrecognized.reason,
            af_host::event::UnrecognizedReason::InvalidJson
                | af_host::event::UnrecognizedReason::NotAnObject
        )
    {
        let _ = writeln!(
            io::stderr().lock(),
            "af hook {name}: hook payload is not a JSON object"
        );
        return (String::new(), 0);
    }
    if name == "guard-protected-branch" {
        let out = decision_out(host, event.event, &protected_branch(&event));
        let _ = io::stderr().lock().write_all(out.stderr.as_bytes());
        return (out.stdout, out.exit_code);
    }
    if name == "comment-checker" {
        let verdict = match &raw {
            Ok(bytes) => comment_checker(host, &event, bytes),
            Err(_) => Verdict::Allow,
        };
        let out = decision_out(host, event.event, &verdict);
        let _ = io::stderr().lock().write_all(out.stderr.as_bytes());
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
        return (String::new(), 0);
    }
    let world = match World::load(record) {
        Ok(world) => world,
        Err(why) => {
            note(name, &why);
            return (String::new(), 0);
        }
    };
    let verdict = match name {
        "guard-host-worktree" => guard(&world, host, &event),
        "bind-host-worktree" => match bind(&world, host, &event) {
            Verdict::Allow => pending_render(&world, host, &event),
            verdict => verdict,
        },
        "worktree-tripwire" => tripwire(&world, host, &event),
        "session-render" => session_render(&world, host, &event),
        "session-compacting" => session_compacting(&world, host, &event),
        "stop-gate" => stop_gate(&world, host, &event, stop_active),
        "prompt-context" => prompt_context(&world, host, &event),
        "spool-command-run" => {
            if let Err(why) = spool_hook(&world, host, &event) {
                let _ = writeln!(io::stderr().lock(), "af hook spool-command-run: {why}");
            }
            if let Ok(bytes) = &raw
                && let Err(why) = spool_read(&world, host, &event, bytes)
            {
                let _ = writeln!(io::stderr().lock(), "af hook spool-command-run: {why}");
            }
            Verdict::Allow
        }
        _ => Verdict::Allow,
    };
    if verdict == Verdict::JudgeError {
        note(name, "the boundary inputs could not be read");
    }
    let out = decision_out(host, event.event, &verdict);
    let _ = io::stderr().lock().write_all(out.stderr.as_bytes());
    if out.exit_code == 0 && !out.stdout.is_empty() && emit_submitted(&out.stdout) {
        return (String::new(), out.exit_code);
    }
    SUBMISSION.with(|s| s.borrow_mut().take());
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
}
