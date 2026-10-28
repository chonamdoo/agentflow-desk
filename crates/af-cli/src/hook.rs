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
//!   lifecycle output; a failed bind is exit 2 + stderr (#203).
//! - `worktree-tripwire` (PostToolUse/Failure): the leader against the
//!   binding's snapshot; a change is the exit-2 stop notice (K-M6).
//! - `spool-command-run` (PostToolUse/Failure): one redacted spool line.
//!
//! A PreToolUse judge that cannot read its inputs allows (exit 0 + one
//! stderr line, #203); hooks never write the ledger.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use af_boundary::binding::{self, Binding, Lookup, Superseded};
use af_boundary::judge::{self, ActiveWs, Ctx, Mode, Protected};
use af_boundary::shell::{self, Item};
use af_boundary::snapshot::{self, Git, Sweep};
use af_boundary::{LIFECYCLE_EXEMPT, PROTECTED_BRANCHES, repo, spool};
use af_core::ledger::Record;
use af_host::Host;
use af_host::decision::{Verdict, decision_out};
use af_host::event::{EventKind, HostEvent, ToolClass};
use af_install::kitjson::{Installed, KitRecord, Layout};
use serde_json::{Map, Value, json};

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
        let layout = Layout::new(&leader, &common);
        let states = af_install::active::runs(&leader, &layout.runtime())
            .map_err(|e| format!("cannot read the runs: {e}"))?;
        let mut runs = Vec::new();
        for state in states {
            let ledger = layout
                .runtime()
                .join("runs")
                .join(&state.run)
                .join("ledger.jsonl");
            let read = match af_install::fsutil::read_regular(&ledger) {
                Ok(Some(bytes)) => Some(af_core::read(&bytes, &state.run)),
                Ok(None) => None,
                Err(e) => return Err(format!("cannot read {}: {e}", ledger.display())),
            };
            let (records, prefix) = match read {
                Some(read) => {
                    let clean = read.error.is_none();
                    let records = read.ledger.records;
                    (clean.then(|| records.clone()), records)
                }
                None => (None, Vec::new()),
            };
            let ws = binding::live_ws(&prefix)
                .into_iter()
                .map(|(name, path)| (name, canonical(Path::new(&path))))
                .collect();
            runs.push(RunInfo {
                active: state.active(),
                claim: state.claim,
                run: state.run,
                records,
                ws,
            });
        }
        let checkouts = repo::checkouts(&leader, &common);
        Ok(World {
            record,
            leader,
            common,
            runs,
            checkouts,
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
            Some(info) => binding::not_live(b, info.records.as_deref(), info.claim, &self.common),
        }
    }

    fn live_bindings(&self) -> Vec<Binding> {
        binding::read_all(&self.leader)
            .unwrap_or_default()
            .into_iter()
            .filter(|b| self.not_live(b).is_none())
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
        })
    }

    fn kit_surface(&self) -> Vec<PathBuf> {
        vec![
            self.record.binary_path(),
            self.common.join("agent-flow").join("kit").join("kit.json"),
        ]
    }

    fn snapshot(&self) -> snapshot::Snapshot {
        snapshot::capture(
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

fn session(world: &World, host: Host, event: &HostEvent) -> Result<Session, String> {
    let Some(id) = event.session_id.as_deref() else {
        return Ok(Session::Unbound);
    };
    match binding::read(&world.leader, host.name(), id) {
        Err(e) => Err(format!("cannot read the session binding: {e}")),
        Ok(Lookup::Present(b)) if world.not_live(&b).is_none() => Ok(Session::Bound(b)),
        Ok(_) => Ok(Session::Unbound),
    }
}

fn event_cwd(event: &HostEvent) -> Option<PathBuf> {
    event.cwd.as_deref().map(|c| canonical(Path::new(c)))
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
         \n이 세션에서 지금 가능한 것: 읽기·질문·`af status`·`af render --task`·쓰기 없는 명령(테스트 실행 포함)"
    ));
    out
}

fn guard(world: &World, host: Host, event: &HostEvent) -> Verdict {
    if event.event != EventKind::PreTool {
        return Verdict::Allow;
    }
    let state = match session(world, host, event) {
        Ok(s) => s,
        Err(_) => return Verdict::JudgeError,
    };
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
                own_runtime: Some(world.common.join("agent-flow").join("runs").join(&b.run)),
                protected: all_protected(Some(&ws)),
                active,
                cwd,
                home: std::env::var_os("HOME").map(PathBuf::from),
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
                active,
                cwd,
                home: std::env::var_os("HOME").map(PathBuf::from),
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

/// `git commit|push` on a protected branch of the checkout it really runs in.
fn protected_branch(world: Option<&World>, event: &HostEvent) -> Verdict {
    if event.event != EventKind::PreTool || event.tool.class != ToolClass::Command {
        return Verdict::Allow;
    }
    let Some(command) = event.command.as_deref() else {
        return Verdict::Allow;
    };
    let Ok(script) = shell::parse(command) else {
        return Verdict::Allow;
    };
    let _ = world;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match branch_walk(&script, event_cwd(event), home.as_deref(), 0) {
        Some(branch) => Verdict::Block(format!(
            "BLOCKED: 보호 브랜치 '{branch}'에서 직접 커밋/푸시하지 마세요. 작업 worktree(af continue --worktree <int>)에서 하세요."
        )),
        None => Verdict::Allow,
    }
}

fn branch_of(dir: &Path, git_dir: Option<PathBuf>) -> Option<String> {
    let gd = match git_dir {
        Some(g) => g,
        None => {
            let top = dir.ancestors().find(|d| d.join(".git").exists())?;
            repo::git_dir(top)?
        }
    };
    let common = repo::common_of(&gd);
    let head = repo::head(&gd, &common)?;
    let name = head.branch?.strip_prefix("refs/heads/")?.to_owned();
    PROTECTED_BRANCHES.contains(&name.as_str()).then_some(name)
}

fn branch_walk(
    script: &shell::Script,
    cwd: Option<PathBuf>,
    home: Option<&Path>,
    depth: usize,
) -> Option<String> {
    if depth > shell::MAX_DEPTH {
        return None;
    }
    let mut stack = vec![cwd];
    for item in &script.items {
        match item {
            Item::Push => {
                let top = stack.last().cloned().flatten();
                stack.push(top);
            }
            Item::Pop => {
                if stack.len() > 1 {
                    stack.pop();
                }
            }
            Item::Cmd(cmd) => {
                let cwd = stack.last().cloned().flatten();
                for w in cmd.words.iter().chain(cmd.assignments.iter()) {
                    for sub in &w.subs {
                        if let Some(b) = branch_walk(sub, cwd.clone(), home, depth + 1) {
                            return Some(b);
                        }
                    }
                }
                let words: Vec<&str> = cmd
                    .words
                    .iter()
                    .map(|w| w.text().unwrap_or("\u{0}"))
                    .collect();
                let mut i = 0;
                while i < words.len() {
                    match words[i] {
                        "env" => {
                            i += 1;
                            while i < words.len()
                                && (words[i].contains('=') || words[i].starts_with('-'))
                            {
                                i += 1;
                            }
                        }
                        "command" | "nohup" | "time" | "exec" | "sudo" => i += 1,
                        _ => break,
                    }
                }
                match words.get(i).copied() {
                    Some("cd" | "pushd") if i == 0 => {
                        let next = match cmd.words.get(1) {
                            None => home.map(Path::to_path_buf),
                            Some(w) if w.complete => judge::lexical(cwd.as_deref(), &w.value)
                                .map(|p| canonical(&p))
                                .filter(|p| p.is_dir()),
                            _ => None,
                        };
                        if let Some(next) = next {
                            *stack.last_mut().expect("non-empty") = Some(next);
                        }
                    }
                    Some("git") => {
                        let mut dir = cwd.clone();
                        let mut git_dir: Option<PathBuf> = None;
                        let mut k = i + 1;
                        while k < words.len() {
                            let t = words[k];
                            let (opt, inline) = match t.split_once('=') {
                                Some((o, v)) if o.starts_with("--") => (o, Some(v.to_owned())),
                                _ => (t, None),
                            };
                            match opt {
                                "-C" | "--git-dir" | "--work-tree" => {
                                    let value = inline.or_else(|| {
                                        k += 1;
                                        words.get(k).map(|s| (*s).to_owned())
                                    });
                                    let resolved = value
                                        .and_then(|v| judge::lexical(dir.as_deref(), &v))
                                        .map(|p| canonical(&p));
                                    match opt {
                                        "-C" | "--work-tree" => {
                                            if resolved.is_some() {
                                                dir = resolved;
                                            }
                                        }
                                        _ => git_dir = resolved,
                                    }
                                }
                                "-c" | "--namespace" | "--exec-path" => k += 1,
                                _ if t.starts_with('-') => {}
                                _ => break,
                            }
                            k += 1;
                        }
                        if matches!(words.get(k).copied(), Some("commit" | "push"))
                            && let Some(dir) = dir
                            && let Some(branch) = branch_of(&dir, git_dir)
                        {
                            return Some(branch);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    None
}

/// A single simple lifecycle command and its options.
struct Lifecycle {
    worktree: Option<String>,
    take_over: bool,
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
        worktree: None,
        take_over: false,
    };
    let mut k = 2;
    while k < words.len() {
        match words[k] {
            "--worktree" => {
                out.worktree = words.get(k + 1).map(|s| (*s).to_owned());
                k += 1;
            }
            "--take-over" => out.take_over = true,
            w if w.starts_with("--worktree=") => {
                out.worktree = Some(w["--worktree=".len()..].to_owned())
            }
            _ => {}
        }
        k += 1;
    }
    Some(out)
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
    if event.event == EventKind::PostToolFailure || event.exit_code.is_some_and(|c| c != 0) {
        return Verdict::Allow;
    }
    let Some(command) = event.command.as_deref() else {
        return Verdict::Allow;
    };
    let cwd = event_cwd(event);
    let Some(lifecycle) = single_lifecycle(world, command, cwd.as_deref()) else {
        return Verdict::Allow;
    };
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
    let latest = binding::latest_attempt(records);
    let own = match binding::read(&world.leader, host.name(), &session_id) {
        Ok(lookup) => lookup,
        Err(e) => return fail(format!("cannot read the binding: {e}")),
    };
    if let Lookup::Present(b) = &own
        && world.not_live(b).is_none()
    {
        if b.run == run && b.ws == ws_name {
            return Verdict::Allow; // idempotent
        }
        return fail(format!(
            "already bound — this session is bound to run {} ({}); run {run} belongs to a new session \
             (one session does not move between checkouts)",
            b.run, b.ws
        ));
    }
    let holders: Vec<Binding> = world
        .live_bindings()
        .into_iter()
        .filter(|b| b.run == run && b.ws == ws_name && b.session_id != session_id)
        .collect();
    if let Some(token) = &takeover_line {
        if !lifecycle.take_over || lifecycle.worktree.as_deref() != Some(ws_name.as_str()) {
            return fail(format!(
                "a take-over binds only `af continue --worktree {ws_name} --take-over` (explicit --worktree)"
            ));
        }
        if !latest.takeover || *token != format!("{}:{}", latest.attempt, latest.nonce_digest) {
            return fail(format!(
                "the binding_takeover line does not name the latest take-over attempt of run {run}"
            ));
        }
    } else if !holders.is_empty() || latest.takeover {
        let lines = unbound_lines(world);
        return fail(format!(
            "{ws_name} is bound to another session — this session stays unbound.{lines}"
        ));
    }
    let now = crate::now_rfc3339();
    // Integrity first, then the leader snapshot (#100).
    let snapshot = world.snapshot();
    let all = binding::read_all(&world.leader).unwrap_or_default();
    for mut old in all.into_iter().filter(|b| {
        b.run == run && b.ws == ws_name && b.session_id != session_id && b.superseded.is_none()
    }) {
        if takeover_line.is_some() && old.attempt < latest.attempt {
            old.superseded = Some(Superseded {
                by_attempt: latest.attempt,
                at: now.clone(),
            });
            if let Err(e) = binding::write(&world.leader, &old) {
                return fail(e);
            }
        }
    }
    let new = Binding {
        schema: binding::SCHEMA,
        host: host.name().to_owned(),
        session_id,
        run,
        ws: ws_name,
        checkout: ws_path.to_string_lossy().into_owned(),
        registration,
        attempt: latest.attempt,
        nonce_digest: latest.nonce_digest,
        bound_at: now,
        leader_snapshot: snapshot,
        superseded: None,
    };
    match binding::write(&world.leader, &new) {
        Ok(()) => Verdict::Allow,
        Err(e) => fail(e),
    }
}

/// The recovery commands (`status`·`continue`·`run`·`start`·`abort`) never
/// trip the wire (#87·#89·#371).
fn is_recovery(world: &World, command: &str, cwd: Option<&Path>) -> bool {
    let Ok(script) = shell::parse(command) else {
        return false;
    };
    let launcher = world.launcher();
    let mut any = false;
    for cmd in script.commands() {
        let words: Vec<&str> = cmd.words.iter().map(|w| w.value.as_str()).collect();
        let Some(first) = words.first() else {
            return false;
        };
        let verb = words.get(1).copied().unwrap_or("");
        if !(launcher(first, cwd)
            && (LIFECYCLE_EXEMPT.contains(&verb) || verb == af_boundary::OWN_ABORT))
        {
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
    let b = match session(world, host, event) {
        Ok(Session::Bound(b)) => b,
        Ok(Session::Unbound) => return Verdict::Allow,
        Err(_) => return Verdict::JudgeError,
    };
    let now = world.snapshot();
    let findings = snapshot::compare(
        &b.leader_snapshot,
        &now,
        &world.leader,
        &world.common,
        world.git().as_ref(),
    );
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
    let bound = match session(world, host, event)? {
        Session::Bound(b) => Some(b),
        Session::Unbound => None,
    };
    let ws = match &bound {
        Some(b) => Some(canonical(Path::new(&b.checkout))),
        None => event_cwd(event).and_then(|cwd| {
            world
                .active_ws()
                .into_iter()
                .find(|a| cwd.starts_with(&a.path))
                .map(|a| a.path)
        }),
    };
    let Some(ws) = ws else { return Ok(()) };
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

fn registered_host(record: &KitRecord, name: &str) -> Host {
    let hosts: Vec<Host> = record
        .value
        .get("managed_hooks")
        .and_then(|m| m.get(name))
        .and_then(|h| h.get("hosts"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter_map(Host::parse)
                .collect()
        })
        .unwrap_or_default();
    match hosts.as_slice() {
        [one] => *one,
        _ => Host::Generic,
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
        None => registered_host(&record, name),
    };
    if !host.has_1a_adapter() {
        return (String::new(), 0);
    }
    let event = match &raw {
        Ok(bytes) => af_host::event::normalize(host, bytes),
        Err(digest) => af_host::event::oversized(host, digest.clone()),
    };
    let Some(event) = event else {
        return (String::new(), 0);
    };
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
        let out = decision_out(host, event.event, &protected_branch(None, &event));
        let _ = io::stderr().lock().write_all(out.stderr.as_bytes());
        return (out.stdout, out.exit_code);
    }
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
        "bind-host-worktree" => bind(&world, host, &event),
        "worktree-tripwire" => tripwire(&world, host, &event),
        "spool-command-run" => {
            if let Err(why) = spool_hook(&world, host, &event) {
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
    (out.stdout, out.exit_code)
}
