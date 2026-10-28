//! `af` — the single agentFlow binary (packaging r1 K1).
//!
//! Stage 1a so far: `--version`, `kit assets --list`, `boundary
//! --dump-constants | --launcher-as-bare <word>`, `replay --run <id>`, the
//! ledger half of `continue --run <id>` (it records `run.blocked`;
//! observation, render and approval arrive with later stage-1 PRs),
//! `install` (also `run install` and the `af <dir>` shorthand), `status`,
//! `plan schema`, `handoff schema`, `stack detect`, the read-only declaration views
//! `af decl check|profile|stacks` (design §6 G-P15), the five registered `hook <name>`
//! entry points (design §6 `hook`, §7.2: guard 2·bind·tripwire·spool) and the
//! read-only host adapter views `af host …` (design §8.2) and `sandbox
//! probe|exec` (PR 8, relayed like every non-self-handled command). Arguments match
//! exactly; there is no prefix abbreviation. Anything else is a usage
//! error (exit 2) that writes nothing to stdout.
//!
//! Origin relay (packaging r1 §4.2): outside the installed binary, every
//! command except `install`·`--version`·`boundary` is handed to the
//! verified installed binary of the working directory's repository (exec of
//! the verified fd, argv and stdin unchanged). A damaged or unverified
//! installation runs only `status` and `abort` here.
#![forbid(unsafe_code)]

mod decl;
mod hook;
mod host;
mod sandbox_cmd;
mod stack;
mod store;

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use af_core::{Decision, Verdict, column, decide_read, needs_blocked_record};
use af_install::install::{self as inst, Parsed};
use serde_json::{Map, Value, json};

use store::{AppendError, RunDir};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "usage: af --version | af kit assets --list | af boundary --dump-constants \
                     | af boundary --launcher-as-bare <word> | af replay --run <uuidv7> \
                     | af continue --run <uuidv7> | af install [options] | af status \
                     | af plan schema | af handoff schema | af hook <name> [--host <host>] \
                     | af host normalize|capabilities --host <claude|generic> \
                     | af host collect --host <h> [--exit-code N|--signal N] \
                     | af host transcript --host <h> --transcript <path> --since <t> --until <t> \
                     | af decl check <kind> <path> | af decl profile <id> [--stack <id>] \
                     | af decl stacks | af stack detect [--json] [--max-depth N] \
                     | af sandbox probe | af sandbox exec ...";

/// Every verb of design §6 (and the v1 compatibility verbs): a directory
/// with one of these names never shadows the command (#200).
const KNOWN: [&str; 36] = [
    "abort",
    "boundary",
    "cancel",
    "composition",
    "continue",
    "cost",
    "decl",
    "doctor",
    "export",
    "fsck",
    "gc",
    "handoff",
    "hook",
    "host",
    "install",
    "kit",
    "metrics",
    "next",
    "plan",
    "policy",
    "render",
    "replay",
    "run",
    "run-tasks",
    "sandbox",
    "skill",
    "spec",
    "stack",
    "start",
    "status",
    "supervise",
    "uninstall",
    "verify-done",
    "worktree",
    "help",
    "--version",
];

/// Commands the origin runs itself (packaging r1 §4.2). `host` is the
/// read-only adapter view (design §8.2): a pure function of its input, like
/// `boundary`.
const SELF_HANDLED: [&str; 7] = [
    "--version",
    "install",
    "uninstall",
    "doctor",
    "help",
    "boundary",
    "host",
];

/// Commands that still run here when the installation does not verify.
const RECOVERY: [&str; 2] = ["status", "abort"];

/// The hook names registered by `install` (packaging r1 §4.5, 1a).
const HOOK_NAMES: [&str; 5] = [
    "bind-host-worktree",
    "guard-host-worktree",
    "guard-protected-branch",
    "spool-command-run",
    "worktree-tripwire",
];

enum Command {
    Version,
    KitAssetsList,
    BoundaryDumpConstants,
    LauncherAsBare(String),
    Replay(String),
    Continue(String),
    Decl(decl::DeclCommand),
    Abort(String),
    Install(Vec<String>),
    Status,
    Schema(&'static str),
    Hook(String, Option<String>),
    StackDetect(Vec<String>),
    Host(host::HostCommand),
}

/// A full, lowercase, hyphenated UUIDv7 (design §6 `--run <id>`).
fn is_uuidv7(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(b),
        })
        && bytes[14] == b'7'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

/// `af <dir> [install options]`: a first word that is no known command and
/// names a directory is the install shorthand (#200).
fn is_dir_shorthand(args: &[String]) -> bool {
    let Some(first) = args.first() else {
        return false;
    };
    !KNOWN.contains(&first.as_str())
        && !first.starts_with('-')
        && (first == "." || first == ".." || first.contains('/') || Path::new(first).is_dir())
}

/// `hook <name> [--host <host>]`; `--host` only on the two recorders
/// (packaging r1 §4.2: bind-host-worktree, spool-command-run).
fn is_hook(words: &[&str]) -> bool {
    match words {
        ["hook", name] => HOOK_NAMES.contains(name),
        ["hook", name, "--host", host] => {
            af_install::claude::HOOKS
                .iter()
                .any(|h| h.name == *name && h.host_flag)
                && ["claude", "codex", "omp"].contains(host)
        }
        _ => false,
    }
}

fn parse(args: &[String]) -> Option<Command> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if is_dir_shorthand(args) {
        let mut rest = vec!["--root".to_owned(), args[0].clone()];
        rest.extend_from_slice(&args[1..]);
        return Some(Command::Install(rest));
    }
    match words.as_slice() {
        ["--version"] => Some(Command::Version),
        ["kit", "assets", "--list"] => Some(Command::KitAssetsList),
        ["boundary", "--dump-constants"] => Some(Command::BoundaryDumpConstants),
        ["boundary", "--launcher-as-bare", word] => {
            Some(Command::LauncherAsBare((*word).to_owned()))
        }
        ["replay", "--run", id] if is_uuidv7(id) => Some(Command::Replay((*id).to_owned())),
        ["continue", "--run", id] if is_uuidv7(id) => Some(Command::Continue((*id).to_owned())),
        ["decl", rest @ ..] => decl::parse(rest).map(Command::Decl),
        ["abort", "--run", id] if is_uuidv7(id) => Some(Command::Abort((*id).to_owned())),
        ["install", ..] => Some(Command::Install(args[1..].to_vec())),
        ["run", "install", ..] => Some(Command::Install(args[2..].to_vec())),
        ["status"] => Some(Command::Status),
        ["plan", "schema"] => Some(Command::Schema("plan-submit")),
        ["handoff", "schema"] => Some(Command::Schema("handoff")),
        ["stack", "detect", ..] => Some(Command::StackDetect(args[2..].to_vec())),
        w if is_hook(w) => Some(Command::Hook(
            (*w.get(1)?).to_owned(),
            w.get(3).map(|h| (*h).to_owned()),
        )),
        ["host", rest @ ..] => host::parse(rest).map(Command::Host),
        _ => None,
    }
}

/// Whether the origin hands `args` to the installed binary.
fn relayable(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        None => false,
        Some(first) if SELF_HANDLED.contains(&first) => false,
        Some("run") if args.get(1).is_some_and(|a| a == "install") => false,
        Some(_) => !is_dir_shorthand(args),
    }
}

/// Replace this process with `file` (a verified fd): argv and stdin are
/// passed unchanged (#137). Returns only on failure.
fn exec_fd(file: &std::fs::File, argv0: &OsString, args: &[OsString]) -> io::Error {
    let path = format!("/proc/self/fd/{}", file.as_raw_fd());
    std::process::Command::new(path)
        .arg0(argv0)
        .args(args)
        .exec()
}

/// A command's outcome: stdout text and exit code, or an error for stderr.
type Outcome = Result<(String, u8), (String, u8)>;

fn stub(command: &Command) -> String {
    match command {
        Command::Version => format!("af {VERSION}\n"),
        Command::KitAssetsList => {
            let mut out = String::new();
            for path in af_install::asset_paths() {
                out.push_str(&path);
                out.push('\n');
            }
            out
        }
        Command::BoundaryDumpConstants => format!("{}\n", af_boundary::dump_constants_json()),
        _ => unreachable!("not a stub command"),
    }
}

fn cwd() -> Result<std::path::PathBuf, (String, u8)> {
    std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))
}

fn launcher_as_bare(word: &str) -> Outcome {
    let cwd = cwd()?;
    let record = af_git::common_dir(&cwd).ok().and_then(|common| {
        let leader = af_install::target::leader_of(&common)?;
        match af_install::kitjson::read(&af_install::kitjson::Layout::new(&leader, &common)) {
            af_install::kitjson::Installed::Present(record) => Some(record),
            _ => None,
        }
    });
    let bare = af_install::launcher::launcher_as_bare(word, Some(&cwd), record.as_ref());
    Ok((line(&json!({"word": word, "bare": bare})), 0))
}

fn status() -> Outcome {
    let cwd = cwd()?;
    let env = af_install::state_root::Env::from_process();
    match af_install::status::report(&cwd, &env) {
        Ok(body) => Ok((line(&body), 0)),
        Err(e) => Err((e, 2)),
    }
}

fn schema(name: &str) -> Outcome {
    let path = format!("schemas/{name}.schema.json");
    let bytes =
        af_install::asset_bytes(&path).ok_or_else(|| (format!("{path} is not embedded"), 1))?;
    let schema: Value = serde_json::from_slice(bytes).map_err(|e| (format!("{path}: {e}"), 1))?;
    Ok((
        line(&json!({
            "name": name,
            "path": path,
            "sha256": af_core::ledger::sha256_hex(bytes),
            "schema": schema,
        })),
        0,
    ))
}

/// `install` run by the installed binary is handed to the recorded kit
/// origin (#368): an installation never reinstalls itself.
fn delegate_install(record: &af_install::kitjson::KitRecord, args: &[String]) -> Outcome {
    let kind = record.str_at("kit_origin", "kind").unwrap_or("");
    let path = record.str_at("kit_origin", "path").unwrap_or("");
    let unavailable = |why: &str| {
        Err((
            format!(
                "the recorded kit origin {path:?} {why}; run `agent-flow-kit install` from the \
                 origin (install.sh or npm) again — nothing was written"
            ),
            2,
        ))
    };
    if kind == "ephemeral" {
        return unavailable("is an ephemeral (npx) copy");
    }
    let mut file = match af_install::fsutil::open_nofollow(Path::new(path)) {
        Ok(file) => file,
        Err(_) => return unavailable("is not available"),
    };
    // The origin is kit-owned: its bytes must still be the recorded ones and
    // its version must not be below the installed kit (§4.2, §32.6).
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err()
        || Some(af_core::ledger::sha256_hex(&bytes).as_str())
            != record.str_at("kit_origin", "sha256")
    {
        return unavailable("no longer holds the recorded bytes");
    }
    let origin_version = record
        .str_at("kit_origin", "version")
        .and_then(inst::version_key);
    let installed_version = inst::version_key(record.version());
    if origin_version.is_none() || origin_version < installed_version {
        return unavailable("is older than the installed kit (or has no recorded version)");
    }
    let same = std::fs::metadata("/proc/self/exe")
        .ok()
        .zip(file.metadata().ok())
        .is_some_and(|(a, b)| {
            use std::os::unix::fs::MetadataExt;
            a.dev() == b.dev() && a.ino() == b.ino()
        });
    if same || !file.metadata().is_ok_and(|m| m.is_file()) {
        return unavailable("is not a separate origin binary");
    }
    let mut argv: Vec<OsString> = vec!["install".into()];
    argv.extend(args.iter().map(OsString::from));
    let error = exec_fd(&file, &OsString::from(path), &argv);
    Err((format!("cannot run the kit origin {path}: {error}"), 1))
}

/// `af install` (packaging r1 §5.1). Its stdout/stderr come from the
/// transaction report.
fn install(args: &[String]) -> Outcome {
    let opts = match inst::parse(args) {
        Ok(Parsed::Help) => return Ok((inst::USAGE.to_owned(), 0)),
        Ok(Parsed::Run(opts)) => opts,
        Err(e) => return Err((format!("install: {e}"), 2)),
    };
    match af_install::self_installation() {
        Some(af_install::kitjson::Installed::Present(record))
            if af_install::launcher::running_installed(&record) =>
        {
            return delegate_install(&record, args);
        }
        Some(_) => {
            return Err((
                "install: this installed binary cannot read its installation record; run \
                 `agent-flow-kit install --recover` from the origin (install.sh or npm) — nothing \
                 was written"
                    .to_owned(),
                2,
            ));
        }
        None => {}
    }
    let cwd = cwd()?;
    let exe =
        std::fs::read_link("/proc/self/exe").map_err(|e| (format!("/proc/self/exe: {e}"), 1))?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let bytes = std::fs::read("/proc/self/exe").map_err(|e| (format!("/proc/self/exe: {e}"), 1))?;
    let origin = inst::Origin {
        path: &exe,
        bytes: &bytes,
        version: VERSION,
    };
    let env = af_install::state_root::Env::from_process();
    let outcome = inst::install(&opts, &cwd, &env, &origin);
    let _ = io::stderr().lock().write_all(outcome.stderr.as_bytes());
    if outcome.code == 0 {
        Ok((outcome.stdout, 0))
    } else {
        let _ = io::stdout().lock().write_all(outcome.stdout.as_bytes());
        Err((String::new(), outcome.code))
    }
}

/// Resolve the run directory from the working directory. Never guesses:
/// no repository, a broken pointer or no such run is exit 2.
fn open_run(run: &str) -> Result<RunDir, (String, u8)> {
    let cwd = std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))?;
    let common = af_git::common_dir(&cwd).map_err(|e| (format!("{e}"), 2))?;
    match RunDir::open(&common, run) {
        Ok(dir) => Ok(dir),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err((format!("no such run: {run}"), 2)),
        Err(e) => Err((format!("cannot open run {run}: {e}"), 1)),
    }
}

fn line(value: &impl serde::Serialize) -> String {
    let mut text = serde_json::to_string(value).expect("output serialises");
    text.push('\n');
    text
}

fn replay(run: &str) -> Outcome {
    let dir = open_run(run)?;
    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let report = af_core::replay(&bytes, run, VERSION);
    let code = match report.verdict {
        Verdict::Reproduced => 0,
        Verdict::Diverged => 1,
        Verdict::Unverifiable => 2,
    };
    Ok((line(&report), code))
}

/// `YYYY-MM-DDTHH:MM:SSZ` (UTC). Record metadata only; `next()` never reads it.
pub(crate) fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

fn blocked_record(run: &str, decision: &Decision) -> Map<String, Value> {
    let Decision::Blocked(blocked) = decision else {
        unreachable!("only blocked Decisions are recorded");
    };
    let uid = rustix::process::getuid().as_raw();
    let record = json!({
        "ts": now_rfc3339(),
        "type": "run.blocked",
        "run": run,
        "actor": {"kind": "controller", "user": {"uid": uid}},
        "payload": blocked,
        "schema": af_core::record::SCHEMA,
    });
    match record {
        Value::Object(map) => map,
        _ => unreachable!("built as an object"),
    }
}

fn exit_code(decision: &Decision) -> u8 {
    if decision.is_blocked() { 2 } else { 0 }
}

/// The ledger half of `continue`: compute `next()` from the tail, and when
/// it blocks with a Decision the ledger does not already record, CAS-append
/// `run.blocked`; a lost race recomputes from the new tail.
fn continue_run(run: &str) -> Outcome {
    refuse_foreign_checkout(run)?;
    let dir = open_run(run)?;
    for _ in 0..64 {
        let bytes = dir
            .read_ledger()
            .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
        let read = af_core::read(&bytes, run);
        let decision = decide_read(&read);
        let report = |appended: Vec<u64>| {
            line(&json!({"run": run, "decision": decision, "appended": appended}))
        };
        if read.error.is_some() {
            // Damage and newer schemas are reported, never written to.
            return Ok((report(vec![]), exit_code(&decision)));
        }
        let decisions = column(&read.ledger.records);
        if !needs_blocked_record(&read.ledger.records, &decisions, &decision) {
            return Ok((report(vec![]), exit_code(&decision)));
        }
        match dir.append(blocked_record(run, &decision), read.ledger.tail_hash()) {
            Ok(seq) => return Ok((report(vec![seq]), exit_code(&decision))),
            Err(AppendError::Conflict) => continue,
            Err(AppendError::Io(e)) => return Err((format!("cannot append: {e}"), 1)),
        }
    }
    Err(("ledger tail kept moving; nothing appended".to_owned(), 1))
}

fn aborted_record(run: &str) -> Map<String, Value> {
    let uid = rustix::process::getuid().as_raw();
    // The principal derivation of design §13 arrives with the start PR; a CI
    // environment is recorded as such, everything else as the human at the
    // terminal (the CLI cannot see a chat session).
    let ci = std::env::var_os("CI").is_some_and(|v| !v.is_empty());
    let (kind, channel) = if ci { ("ci", "ci") } else { ("human", "chat") };
    let record = json!({
        "ts": now_rfc3339(),
        "type": "run.aborted",
        "run": run,
        "actor": {"kind": "controller", "user": {"uid": uid}},
        "payload": {
            "authorized_by": {"kind": kind, "channel": channel},
            "recorded_by": {"kind": "controller"},
        },
        "schema": af_core::record::SCHEMA,
    });
    match record {
        Value::Object(map) => map,
        _ => unreachable!("built as an object"),
    }
}

/// Whether `records` allocate the checkout `top` to their run as a live
/// workspace (`ws.allocated{path}` without a later `ws.released`) — the
/// checkout ↔ run projection of the ledger (design §5, INV-7·8).
fn run_owns_checkout(records: &[af_core::ledger::Record], top: &Path) -> bool {
    use af_core::record::Payload;
    let mut live: Vec<(String, std::path::PathBuf)> = Vec::new();
    for record in records {
        match &record.payload {
            Payload::WsAllocated(ws) => {
                let path =
                    std::fs::canonicalize(&ws.path).unwrap_or_else(|_| ws.path.clone().into());
                live.push((ws.ws.clone(), path));
            }
            Payload::WsReleased(ws) => live.retain(|(id, _)| *id != ws.ws),
            _ => {}
        }
    }
    live.iter().any(|(_, path)| path == top)
}

/// `_foreign_checkout_target` (design §6, #370·#371): inside an int ws
/// (a linked checkout some run's ledger allocates), `--run` may only name
/// that run; anything else is rc 2 before any write. A linked checkout no
/// run owns is not pinned to a run.
fn refuse_foreign_checkout(run: &str) -> Result<(), (String, u8)> {
    let cwd = cwd()?;
    let Ok(location) = af_git::locate(&cwd) else {
        return Ok(());
    };
    if !location.linked {
        return Ok(());
    }
    let owns = match RunDir::open(&location.common, run) {
        Ok(dir) => dir.read_ledger().is_ok_and(|bytes| {
            run_owns_checkout(&af_core::read(&bytes, run).ledger.records, &location.top)
        }),
        Err(_) => false,
    };
    if owns {
        return Ok(());
    }
    let owned_by_another = std::fs::read_dir(location.common.join("agent-flow").join("runs"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|other| other != run)
        .any(|other| {
            RunDir::open(&location.common, &other)
                .and_then(|dir| dir.read_ledger())
                .is_ok_and(|bytes| {
                    run_owns_checkout(&af_core::read(&bytes, &other).ledger.records, &location.top)
                })
        });
    if !owned_by_another {
        return Ok(());
    }
    Err((
        format!(
            "run {run} is not the run of this checkout ({}); name it from the leader checkout — nothing was written",
            location.top.display()
        ),
        2,
    ))
}

/// Release the claim; one that is already gone is released (concurrent
/// aborts, #371 — multi r1: idempotent).
fn release_claim(claim: &Path) -> Result<bool, (String, u8)> {
    match std::fs::remove_file(claim) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err((format!("cannot release the claim: {e}"), 1)),
    }
}

/// `abort --run <id>` (design §6·§14.1; the origin path of §20.2 PR 4).
///
/// From the leader any run of the repository may be aborted; from a linked
/// checkout only the run the ledger allocates that checkout to (#371·#372,
/// INV-8) — anything else is refused before any write. A readable ledger
/// whose run has not ended gets `run.aborted`; a damaged ledger is never
/// modified (INV-6): its bytes are kept as `ledger.corrupt.jsonl` and the
/// sidecar terminal marker `aborted.json{last_valid_hash}` is written. All of
/// it, including releasing the claim `.agent-flow/runs/<id>/active`, happens
/// under the run lock, so concurrent aborts record once and both succeed.
fn abort(run: &str) -> Outcome {
    let cwd = cwd()?;
    let location = af_git::locate(&cwd).map_err(|e| (format!("{e}"), 2))?;
    let common = location.common.clone();
    let leader = af_install::target::leader_of(&common).ok_or_else(|| {
        (
            format!("{}: unsupported repository layout", common.display()),
            2,
        )
    })?;
    let claim = leader
        .join(".agent-flow")
        .join("runs")
        .join(run)
        .join("active");
    let foreign = || {
        Err((
            format!(
                "run {run} is not the run of this checkout ({}); abort it from the leader \
                 checkout {} — nothing was written",
                location.top.display(),
                leader.display()
            ),
            2,
        ))
    };
    let dir = match RunDir::open(&common, run) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if location.linked {
                return foreign();
            }
            if std::fs::symlink_metadata(&claim).is_err() {
                return Err((format!("no such run: {run}"), 2));
            }
            let released = release_claim(&claim)?;
            return Ok((
                line(
                    &json!({"run": run, "action": "claim_released", "appended": [], "claim_released": released}),
                ),
                0,
            ));
        }
        Err(e) => return Err((format!("cannot open run {run}: {e}"), 1)),
    };
    if location.linked {
        let bytes = dir
            .read_ledger()
            .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
        if !run_owns_checkout(&af_core::read(&bytes, run).ledger.records, &location.top) {
            return foreign();
        }
    }
    let lock = dir.lock().map_err(|e| (format!("run lock: {e}"), 1))?;
    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let read = af_core::read(&bytes, run);
    let mut appended = Vec::new();
    let action = if read.error.is_some() {
        if dir.has("aborted.json") {
            "already_aborted"
        } else {
            if !dir.has("ledger.corrupt.jsonl") {
                dir.write_sidecar(&lock, "ledger.corrupt.jsonl", &bytes)
                    .map_err(|e| (format!("cannot archive the ledger: {e}"), 1))?;
            }
            let marker = json!({
                "run": run,
                "last_valid_hash": read.ledger.tail_hash(),
                "valid_records": read.ledger.records.len(),
                "corrupt": true,
                "archive": "ledger.corrupt.jsonl",
                "ts": now_rfc3339(),
            });
            dir.write_sidecar(&lock, "aborted.json", line(&marker).as_bytes())
                .map_err(|e| (format!("cannot write aborted.json: {e}"), 1))?;
            "marker_written"
        }
    } else if read
        .ledger
        .records
        .last()
        .is_some_and(|r| r.kind == "run.done" || r.kind == "run.aborted")
    {
        "already_ended"
    } else {
        match dir.append_locked(&lock, aborted_record(run), read.ledger.tail_hash()) {
            Ok(seq) => {
                appended.push(seq);
                "recorded"
            }
            Err(AppendError::Conflict) => {
                return Err((
                    "the ledger changed under the run lock; nothing appended".to_owned(),
                    1,
                ));
            }
            Err(AppendError::Io(e)) => return Err((format!("cannot append: {e}"), 1)),
        }
    };
    let released = release_claim(&claim)?;
    drop(lock);
    Ok((
        line(
            &json!({"run": run, "action": action, "appended": appended, "claim_released": released}),
        ),
        0,
    ))
}

fn run(command: &Command) -> Outcome {
    match command {
        Command::Replay(run) => replay(run),
        Command::Continue(run) => continue_run(run),
        Command::Decl(command) => decl::run(command),
        Command::Abort(run) => abort(run),
        Command::LauncherAsBare(word) => launcher_as_bare(word),
        Command::Install(args) => install(args),
        Command::Status => status(),
        Command::Schema(name) => schema(name),
        Command::Hook(name, host) => Ok(hook::run(name, host.as_deref())),
        Command::StackDetect(args) => stack::detect_command(args),
        Command::Host(command) => host::run(command),
        other => Ok((stub(other), 0)),
    }
}

fn write_all(stdout: &str, stderr: &str, code: u8) -> ExitCode {
    let _ = io::stderr().lock().write_all(stderr.as_bytes());
    let mut out = io::stdout().lock();
    match out.write_all(stdout.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::from(code),
        Err(_) => ExitCode::from(1),
    }
}

fn main() -> ExitCode {
    let raw: Vec<OsString> = std::env::args_os().collect();
    let argv0 = raw.first().cloned().unwrap_or_else(|| OsString::from("af"));
    let args: Vec<String> = raw
        .iter()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if relayable(&args) {
        let relay = match std::env::current_dir() {
            Ok(cwd) => af_install::relay(&cwd),
            Err(e) => af_install::Relay::NotFound(format!("working directory: {e}")),
        };
        let (word, why) = match relay {
            af_install::Relay::Here => ("", String::new()),
            af_install::Relay::Exec(file, path) => {
                let error = exec_fd(&file, &argv0, &raw[1..]);
                let _ = writeln!(
                    io::stderr().lock(),
                    "af: cannot run {}: {error}",
                    path.display()
                );
                return ExitCode::from(1);
            }
            af_install::Relay::NotFound(why) => ("found", why),
            af_install::Relay::Unverified(why) => ("verified", why),
        };
        if !word.is_empty() {
            if args[0] == "hook" {
                // A hook never blocks the host on an integrity failure (#203,
                // §14.1 v2.10.4): no judgement, exit 0, one stderr line.
                let _ = writeln!(
                    io::stderr().lock(),
                    "af hook: installation could not be {word} ({why}); no judgement made — see `af status` (hook_integrity)"
                );
                return ExitCode::SUCCESS;
            }
            if !RECOVERY.contains(&args[0].as_str()) {
                let _ = writeln!(
                    io::stderr().lock(),
                    "af: installation could not be {word}: {why} (only `status`, `abort` and \
                     `install` run; repair with `af install` or `af install --recover`)"
                );
                return ExitCode::from(2);
            }
        }
    }
    if args.first().is_some_and(|word| word == "sandbox") {
        return match sandbox_cmd::parse(&raw[2..]) {
            Ok(command) => {
                let reply = sandbox_cmd::run(command);
                write_all(&reply.stdout, &reply.stderr, reply.code)
            }
            Err(message) => write_all(
                "",
                &format!("af: {message}\nusage: {}\n", sandbox_cmd::USAGE),
                2,
            ),
        };
    }
    let Some(command) = parse(&args) else {
        let mut stderr = io::stderr().lock();
        let shown = args.join(" ");
        let _ = writeln!(stderr, "af: unknown or unsupported command: {shown:?}");
        let _ = writeln!(stderr, "{USAGE}");
        return ExitCode::from(2);
    };
    match run(&command) {
        Ok((text, code)) => {
            let mut stdout = io::stdout().lock();
            match stdout
                .write_all(text.as_bytes())
                .and_then(|()| stdout.flush())
            {
                Ok(()) => ExitCode::from(code),
                Err(_) => ExitCode::from(1),
            }
        }
        Err((message, code)) => {
            if !message.is_empty() {
                let _ = writeln!(io::stderr().lock(), "af: {message}");
            }
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    const ID: &str = "0192f3a4-5b6c-7000-8000-000000000001";

    #[test]
    fn only_the_known_commands_parse() {
        assert!(matches!(
            parse(&words(&["--version"])),
            Some(Command::Version)
        ));
        assert!(matches!(
            parse(&words(&["kit", "assets", "--list"])),
            Some(Command::KitAssetsList)
        ));
        assert!(matches!(
            parse(&words(&["boundary", "--dump-constants"])),
            Some(Command::BoundaryDumpConstants)
        ));
        assert!(matches!(
            parse(&words(&["replay", "--run", ID])),
            Some(Command::Replay(_))
        ));
        assert!(matches!(
            parse(&words(&["continue", "--run", ID])),
            Some(Command::Continue(_))
        ));
        for rejected in [
            &[][..],
            &["--versio"][..],
            &["-V"][..],
            &["kit", "assets"][..],
            &["boundary", "--dump"][..],
            &["status", "--all"][..],
            &["hook", "unknown-hook"][..],
            &["hook", "spool-command-run", "--host", "vim"][..],
            &["plan", "schema", "x"][..],
            &["start"][..],
            &["replay"][..],
            &["replay", "--run"][..],
            &["continue", "--run", "0192F3A4-5B6C-7000-8000-000000000001"][..],
            &["replay", "--run", "0192f3a4-5b6c-4000-8000-000000000001"][..],
            &["replay", "--run", "0192f3a4-5b6c-7000-c000-000000000001"][..],
            &["replay", "--run", ID, "--run", ID][..],
        ] {
            assert!(parse(&words(rejected)).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn install_entry_points_and_relay_classes() {
        assert!(
            matches!(parse(&words(&["install", "--ci"])), Some(Command::Install(a)) if a == ["--ci"])
        );
        assert!(
            matches!(parse(&words(&["run", "install", "--root", "x"])), Some(Command::Install(a)) if a == ["--root", "x"])
        );
        assert!(
            matches!(parse(&words(&["./p", "--ci"])), Some(Command::Install(a)) if a == ["--root", "./p", "--ci"])
        );
        assert!(matches!(parse(&words(&["status"])), Some(Command::Status)));
        assert!(!relayable(&words(&["install"])));
        assert!(!relayable(&words(&["run", "install"])));
        assert!(!relayable(&words(&["--version"])));
        assert!(relayable(&words(&["status"])));
        assert!(relayable(&words(&["frobnicate"])));
        assert!(relayable(&words(&["sandbox", "probe"])));
        assert!(KNOWN.contains(&"sandbox"));
        assert_eq!(HOOK_NAMES.len(), af_install::claude::HOOKS.len());
        for (name, hook) in HOOK_NAMES.iter().zip(af_install::claude::HOOKS.iter()) {
            assert_eq!(*name, hook.name);
        }
        for verb in af_boundary::LIFECYCLE_EXEMPT {
            assert!(KNOWN.contains(&verb));
        }
    }

    #[test]
    fn version_line_names_the_workspace_version() {
        assert_eq!(stub(&Command::Version), format!("af {VERSION}\n"));
    }

    #[test]
    fn timestamps_are_utc_rfc3339_seconds() {
        let ts = now_rfc3339();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z') && ts.as_bytes()[10] == b'T');
    }
}
