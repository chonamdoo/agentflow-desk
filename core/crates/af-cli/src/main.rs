//! `af` — the single agentFlow binary (packaging r1 K1).
//!
//! Stage 1a so far: `--version`, `kit assets --list`, `boundary
//! --dump-constants | --launcher-as-bare <word>`, `replay --run <id>`,
//! `start` (design §6·§7.1: the run, its int ws, claim and pins),
//! `status [--run|--worktree]` (the run projection and v1 `status_json:`
//! lines), `continue` (observation, take-over, approval, stale lock — render
//! arrives with the interpreter PR), `abort`, `verify-done [--run|--worktree]` (the
//! done verdict as an exit code),
//! `install` (also `run install` and the `af <dir>` shorthand),
//! `plan schema`, `plan submit`, `handoff schema`, `render --task`, `stack detect`, the
//! mid-run recorders `spec confirm|approve` and `policy override` (PR 13), the read-only declaration views
//! `af decl check|profile|stacks` (design §6 G-P15), the five registered `hook <name>`
//! entry points (design §6 `hook`, §7.2: guard 2·bind·tripwire·spool) and the
//! read-only host adapter views `af host …` (design §8.2) and `sandbox
//! probe|exec` (PR 8, relayed like every non-self-handled command), and
//! `stack list|check|confirm|set|remove` (PR 17) and `stack apply` (1b), and
//! `skill attach|detach|add|list|show|check` (PR 16), and the 1b `export
//! --run <id> --out <file>` / `replay --export <file>` (§32.x feat/1b-export). Arguments match
//! exactly; there is no prefix abbreviation. Anything else is a usage
//! error (exit 2) that writes nothing to stdout.
//!
//! Origin relay (packaging r1 §4.2): outside the installed binary, every
//! command except `install`·`--version`·`boundary` is handed to the
//! verified installed binary of the working directory's repository (exec of
//! the verified fd, argv and stdin unchanged). A damaged or unverified
//! installation runs only `status` and `abort` here.
#![forbid(unsafe_code)]

mod abort_request;
mod attach;
mod board;
mod capacity;
mod claim;
mod compose;
mod conformance;
mod contract;
mod control;
mod cost;
mod decl;
mod diag;
mod diag_read;
mod diag_state;
mod diag_store;
#[cfg(test)]
mod diag_tests;
mod doctor;
mod events;
mod export;
mod findings;
mod gitctl;
mod global_hold;
mod gradle;
mod hold;
mod hook;
mod host;
mod incident;
mod integrate;
mod interp;
mod journal;
mod judge_rules;
mod kit;
mod leader_ff;
mod lifecycle;
mod lint_gate;
mod live;
mod managed;
mod merge;
mod observe;
mod picker;
mod plan;
mod playbook;
mod principal;
mod project;
mod publish;
mod reconcile;
mod recorder;
mod registry;
mod remote;
mod render_cmd;
mod retro;
mod review;
mod review_excerpt;
mod review_unavailable;
mod roles;
mod routing;
mod runsel;
mod sandbox_cmd;
mod scope;
mod seams;
mod selected_inputs;
mod skill_apply;
mod skill_cmd;
mod skill_mcp;
mod skill_source;
mod skill_user;
mod skillset;
mod stack;
mod stack_apply;
mod stack_staging;
mod start;
mod stopgate;
mod store;
mod summary;
mod test_first;
mod tools;
mod verify;
mod watch;
mod workers;

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use af_core::{Decision, Verdict};
use af_install::install::{self as inst, Parsed};
use serde_json::{Value, json};

use store::RunDir;

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "usage: af --version | af kit assets --list | af boundary --dump-constants \
                     | af boundary --launcher-as-bare <word> | af replay --run <uuidv7> | af replay --export <file> \
                     | af export --run <uuidv7> --out <file> [--redact-free-text] [--support] \
                     | af start (--composition <id> [--route <file>] | --flow <id>@<v> --reason <text>) [--managed] [--selected-input <path>]… [options] \
                     | af composition list --routing [--brief] \
                     | af run-tasks --run <uuidv7> --provider <id> \
                     | af run-tasks --collect --run <uuidv7> \
                     | af cancel --run <uuidv7> (--task <id>|--all) \
                     | af status [--run <uuidv7>] [--worktree <int-<run>|path>] [--summary] | af status --board [--run <uuidv7>] \
                     | af continue [--run <uuidv7>] [--worktree <int-<run>|path>] [--take-over] \
                     [--approve <token>] [--clear-stale-lock] [--wait-max <s>] \
                     | af continue --command <file|-> | af continue --resolve-command <uuidv7> \
                     | af continue --inspect-action approve|takeover | af continue --command-schema \
                     | af providers --json | af cost (--run <uuidv7> | --since <UTC timestamp>) [--by kind|attempt|task|node|path|stage|model|composition|strata|run] \
                     | af retro [--run <uuidv7>] [--json] \
                     | af abort [--run <uuidv7>] \
                     | af pause [--run <uuidv7>] [--cause user|hold|request] \
                     | af resume [--run <uuidv7>] \
                     | af merge --run <run> (--expect <sha> | --observed) \
                     | af verify-done [--run <uuidv7> | --worktree int-<run>] \
                     | af install [options] | af uninstall [--root <dir>] [--purge-state [--apply]] \
                     | af gc [--apply] | af doctor [--refresh] \
                     | af plan schema | af plan submit <file|-> [--run <uuidv7>|--worktree int-<run>] \
                     | af spec confirm --worktree <int-<run>|path> [--run <uuidv7>] --spec-rev <n> --delta <digest> \
                     | af spec approve <spec-id> --worktree <int-<run>|path> [--run <uuidv7>] --spec-rev <n> \
                     | af spec approve --worktree <int-<run>|path> [--run <uuidv7>] --spec-rev <n> -- <spec-id> \
                     | af policy override <key> <value> --worktree <int-<run>|path> [--run <uuidv7>] \
                     | af decision answer (<id> | --id <id>) --worktree <int-<run>|path> [--run <uuidv7>] (--option <n> [--text <answer> | --if-unanswered] | --text <answer> | --text-stdin) \
                     | af review show [--seq <n>] [--run <uuidv7>|--worktree int-<run>] \
                     | af handoff schema | af render --task <id> [--run <uuidv7>|--worktree int-<run>] [--mcp] \
                     | af hook <name> [--host <host>] \
                     | af host normalize|capabilities --host <claude|codex|omp|pi|agy|generic> \
                     | af host collect --host <h> [--exit-code N|--signal N] \
                     | af host transcript --host <h> --transcript <path> --since <t> --until <t> \
                     | af decl check <kind> <path> | af decl profile <id> [--stack <id>] \
                     | af decl stacks | af stack detect [--json] [--max-depth N] \
                     | af sandbox probe | af sandbox exec ... \
                     | af scope init [--root <dir>] [--delegate] | af scope keeper | af scope exec --run <uuidv7> --role worker [--task <id>] --attempt <n> [--stdio inherit|pipe] [--status-fd <fd>|--status-file <path>] -- <argv…> \
                     | af work [--run <uuidv7>] [-- <argv…>] \
                     | af stack list [--run <uuidv7>] [--json] | af stack check \
                     | af stack confirm|set|remove … [--dry-run] | af stack apply [--drop <seq>] [--dry-run] \
                     | af skill attach|detach <name> --node <path> [--composition <id@ver>] [--local] [--dry-run] \
                     | af skill add <path> [<path> …] [--node <path>] [--dry-run] \
                     | af skill list [--node <path>] [--run <uuidv7>] [--json] | af skill show <name> | af skill check \
                     | af skill mcp (--run <uuidv7> | --worktree <int-<run>|path> | --pin-manifest <path>) \
                     | af remote add <alias> --ssh <user@host> [--af <abs-path>] | af remote list | af remote remove <alias> \
                     | af --remote <alias> <verb> [args...]\n\
                     At the project root, spec confirm and spec approve require --run <uuidv7>. \
                     For spec IDs starting with --, put -- <spec-id> after the options.";

/// Every verb of design §6 (and the v1 compatibility verbs): a directory
/// with one of these names never shadows the command (#200).
const KNOWN: [&str; 53] = [
    "abort",
    "boundary",
    "cancel",
    "composition",
    "continue",
    "cost",
    "decision",
    "decl",
    "doctor",
    "export",
    "fsck",
    "gc",
    "handoff",
    "hold",
    "hook",
    "host",
    "incident",
    "install",
    "kit",
    "merge",
    "metrics",
    "next",
    "pause",
    "plan",
    "policy",
    "project",
    "providers",
    "remote",
    "render",
    "replay",
    "resume",
    "retro",
    "review",
    "run",
    "run-tasks",
    "sandbox",
    "scope",
    "skill",
    "spec",
    "stack",
    "start",
    "state-root",
    "status",
    "supervise",
    "uninstall",
    "verify-done",
    "work",
    "worktree",
    "help",
    "publish",
    "reconcile",
    "tools",
    "--version",
];

/// Commands the origin runs itself (packaging r1 §4.2). `host` is the
/// read-only adapter view (design §8.2): a pure function of its input, like
/// `boundary`.
const SELF_HANDLED: [&str; 18] = [
    "--version",
    "install",
    "uninstall",
    "help",
    "boundary",
    "host",
    "incident",
    "scope",
    "work",
    "abort",
    "pause",
    "resume",
    "hold",
    "reconcile",
    "tools",
    "project",
    "remote",
    "state-root",
];

/// Commands that still run here when the installation does not verify.
const RECOVERY: [&str; 2] = ["status", "abort"];

/// The hook names registered by `install` (packaging r1 §4.5, 1a; 1b
/// `session-render`, §33.10; `comment-checker`·`stop-gate`, §32.x
/// `feat/1b-hooks-3`).
const HOOK_NAMES: [&str; 10] = [
    "bind-host-worktree",
    "comment-checker",
    "guard-host-worktree",
    "guard-protected-branch",
    "prompt-context",
    "session-compacting",
    "session-render",
    "spool-command-run",
    "stop-gate",
    "worktree-tripwire",
];

enum Command {
    Managed(managed::Options),
    Version,
    Help(&'static str),
    KitAssetsList,
    /// `composition list --routing`: the kit routing table's bytes
    /// (proposal work-type-router §3.1·§3.3; read only, writes nothing).
    RoutingTable,
    /// `composition list --routing --brief`: one line per entry
    /// (`<id>\t<ends_in>\t<use_when>`).
    RoutingBrief,
    BoundaryDumpConstants,
    LauncherAsBare(String),
    Replay(String),
    ReplayExport(String),
    Export(export::ExportOpts),
    Cost(cost::Opts),
    Providers,
    Retro(retro::Opts),
    Start(Vec<String>),
    Continue(lifecycle::ContinueOpts),
    Decl(decl::DeclCommand),
    Scope(scope::ScopeCommand),
    Work(scope::WorkOpts),
    Abort(lifecycle::AbortOpts),
    Pause(lifecycle::PauseOpts),
    Resume(lifecycle::ResumeOpts),
    Hold(hold::HoldOpts),
    VerifyDone(lifecycle::Select),
    Install(Vec<String>),
    Uninstall(Vec<String>),
    Status(lifecycle::StatusOpts),
    Publish(publish::PublishOpts),
    Merge(merge::MergeOpts),
    Tools(tools::ToolsCommand),
    ProjectSet(capacity::ProjectSetOpts),
    Reconcile(Vec<String>),
    Schema(&'static str),
    PlanSubmit(plan::PlanOpts),
    Render(render_cmd::RenderOpts),
    ReviewShow(render_cmd::ShowOpts),
    Hook(String, Option<String>),
    StackDetect(Vec<String>),
    Host(host::HostCommand),
    Incident(incident::Verb),
    Stack(Vec<String>),
    Skill(Vec<String>),
    Recorder(recorder::Recorder),
    Gc(bool),
    Doctor(bool),
    DoctorAll,
    ProjectAdd {
        path: Option<String>,
        rebind: bool,
    },
    ProjectRemove(String),
    ProjectList,
    StateRoot,
    #[cfg(feature = "test-seams")]
    DoctorSeamSelftest,
    #[cfg(feature = "test-seams")]
    TestSetRepoHold(String),
}

/// A full, lowercase, hyphenated UUIDv7 (design §6 `--run <id>`).
pub(crate) fn is_uuidv7(id: &str) -> bool {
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

/// `hook <name> [--host <host>]`. Every managed hook takes `--host` of a
/// host that registers hooks (design §32.x `feat/1b-codex-omp-adapters`:
/// Codex, OMP and Pi commands always carry it; Claude's recorders do).
fn is_hook(words: &[&str]) -> bool {
    match words {
        ["hook", name] => HOOK_NAMES.contains(name),
        ["hook", name, "--host", host] => {
            HOOK_NAMES.contains(name) && ["claude", "codex", "omp", "pi", "agy"].contains(host)
        }
        _ => false,
    }
}

/// #327 (design §32.x `feat/1b-codex-omp-adapters`): a lifecycle call that
/// printed its `status_json:` line and ends with rc 0 says so in its last
/// stdout line — the success proof a host without a result report (Codex
/// PostToolUse) gives the bind hook. Same bytes on every host; nothing is
/// stored.
fn with_receipt(verb: &str, text: String, code: u8) -> String {
    if code != 0 {
        return text;
    }
    let Some(run) = text
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("status_json: "))
        .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
        .and_then(|v| {
            v.get("run")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
    else {
        return text;
    };
    let mut out = text;
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!(
        "continue_receipt: {}\n",
        serde_json::json!({"schema": 1, "verb": verb, "run": run, "exit": 0})
    ));
    out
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
        ["help" | "--help" | "-h"] => Some(Command::Help(USAGE)),
        ["help", "skill", ..] => Some(Command::Help(skill_cmd::USAGE)),
        ["help", "stack", ..] => Some(Command::Help(stack_staging::USAGE)),
        ["help", "sandbox", ..] => Some(Command::Help(sandbox_cmd::USAGE)),
        ["help", "install", ..] => Some(Command::Help(inst::USAGE)),
        ["help", "merge", ..] | ["merge", "--help" | "-h"] => Some(Command::Help(merge::USAGE)),
        ["help", "retro", ..] | ["retro", "--help" | "-h"] => Some(Command::Help(retro::USAGE)),
        ["help", "incident", ..] => Some(Command::Help(incident::USAGE)),
        ["help", "uninstall", ..] => Some(Command::Help(af_install::uninstall::USAGE)),
        ["help", "pause", ..] => Some(Command::Help(lifecycle::PAUSE_USAGE)),
        ["help", "resume", ..] => Some(Command::Help(lifecycle::RESUME_USAGE)),
        ["help", "remote", ..] => Some(Command::Help(remote::USAGE)),
        ["help", ..] => Some(Command::Help(USAGE)),
        ["kit", "assets", "--list"] => Some(Command::KitAssetsList),
        ["composition", "list", "--routing"] => Some(Command::RoutingTable),
        ["composition", "list", "--routing", "--brief"] => Some(Command::RoutingBrief),
        ["boundary", "--dump-constants"] => Some(Command::BoundaryDumpConstants),
        ["boundary", "--launcher-as-bare", word] => {
            Some(Command::LauncherAsBare((*word).to_owned()))
        }
        ["replay", "--run", id] if is_uuidv7(id) => Some(Command::Replay((*id).to_owned())),
        ["replay", "--export", file] if !file.is_empty() => {
            Some(Command::ReplayExport((*file).to_owned()))
        }
        ["export", rest @ ..] => export::parse(rest).map(Command::Export),
        ["cost", rest @ ..] => cost::parse(rest).map(Command::Cost),
        ["providers", "--json"] => Some(Command::Providers),
        ["retro", rest @ ..] => retro::parse(rest).map(Command::Retro),
        ["run-tasks", rest @ ..] => managed::parse_run(rest).map(Command::Managed),
        ["cancel", rest @ ..] => managed::parse_cancel(rest).map(Command::Managed),
        ["start", ..] => Some(Command::Start(args[1..].to_vec())),
        ["continue", "--command-schema"] => Some(Command::Schema("command-request")),
        ["continue", rest @ ..] => lifecycle::parse_continue(rest).map(Command::Continue),
        ["decl", rest @ ..] => decl::parse(rest).map(Command::Decl),
        ["scope", rest @ ..] => scope::parse(rest).map(Command::Scope),
        ["work", rest @ ..] => scope::parse_work(rest).map(Command::Work),
        ["abort", rest @ ..] => lifecycle::parse_abort(rest).map(Command::Abort),
        ["pause", "--help" | "-h"] => Some(Command::Help(lifecycle::PAUSE_USAGE)),
        ["resume", "--help" | "-h"] => Some(Command::Help(lifecycle::RESUME_USAGE)),
        ["pause", rest @ ..] => lifecycle::parse_pause(rest).map(Command::Pause),
        ["resume", rest @ ..] => lifecycle::parse_resume(rest).map(Command::Resume),
        ["hold", rest @ ..] => hold::parse(rest).map(Command::Hold),
        ["verify-done", rest @ ..] => lifecycle::parse_verify_done(rest).map(Command::VerifyDone),
        ["install", ..] => Some(Command::Install(args[1..].to_vec())),
        ["run", "install", ..] => Some(Command::Install(args[2..].to_vec())),
        ["uninstall", ..] => Some(Command::Uninstall(args[1..].to_vec())),
        ["status", rest @ ..] => lifecycle::parse_status(rest).map(Command::Status),
        ["publish", rest @ ..] => publish::parse(rest).map(Command::Publish),
        ["merge", rest @ ..] => merge::parse(rest).map(Command::Merge),
        ["tools", rest @ ..] => tools::parse_tools(rest).map(Command::Tools),
        ["project", "set", ..] => capacity::parse_project(&words[1..]).map(Command::ProjectSet),
        ["reconcile", ..] => Some(Command::Reconcile(args[1..].to_vec())),
        ["spec", rest @ ..] => recorder::parse_spec(rest).map(Command::Recorder),
        ["policy", rest @ ..] => recorder::parse_policy(rest).map(Command::Recorder),
        ["decision", rest @ ..] => recorder::parse_decision(rest).map(Command::Recorder),
        ["review", "show", rest @ ..] => render_cmd::parse_show(rest).map(Command::ReviewShow),
        ["plan", "schema"] => Some(Command::Schema("plan-submit")),
        ["plan", rest @ ..] => plan::parse(rest).map(Command::PlanSubmit),
        ["render", rest @ ..] => render_cmd::parse(rest).map(Command::Render),
        ["handoff", "schema"] => Some(Command::Schema("handoff")),
        ["stack", ..] if stack_staging::is_help_args(&args[1..]) => {
            Some(Command::Help(stack_staging::USAGE))
        }
        ["skill", ..] if skill_cmd::is_help_args(&args[1..]) => {
            Some(Command::Help(skill_cmd::USAGE))
        }
        ["stack", "detect", ..] => Some(Command::StackDetect(args[2..].to_vec())),
        w if is_hook(w) => Some(Command::Hook(
            (*w.get(1)?).to_owned(),
            w.get(3).map(|h| (*h).to_owned()),
        )),
        ["host", rest @ ..] => host::parse(rest).map(Command::Host),
        ["incident", ..] if incident::is_help_args(&args[1..]) => {
            Some(Command::Help(incident::USAGE))
        }
        ["incident", rest @ ..] => incident::parse(rest).map(Command::Incident),
        ["gc", rest @ ..] => af_install::gc::parse(rest).map(Command::Gc),
        ["doctor"] => Some(Command::Doctor(false)),
        ["doctor", "--refresh"] => Some(Command::Doctor(true)),
        ["doctor", "--all"] => Some(Command::DoctorAll),
        #[cfg(feature = "test-seams")]
        ["doctor", "--seam-selftest"] => Some(Command::DoctorSeamSelftest),
        #[cfg(feature = "test-seams")]
        ["__test_set_repo_hold", mode] => Some(Command::TestSetRepoHold((*mode).to_owned())),
        ["project", "add", rest @ ..] => {
            let mut rebind = false;
            let mut path = None;
            for arg in rest {
                if *arg == "--rebind" {
                    rebind = true;
                } else if path.is_none() {
                    path = Some((*arg).to_owned());
                } else {
                    return None;
                }
            }
            Some(Command::ProjectAdd { path, rebind })
        }
        ["project", "remove", target] => Some(Command::ProjectRemove((*target).to_owned())),
        ["project", "list"] => Some(Command::ProjectList),
        ["state-root"] => Some(Command::StateRoot),
        ["stack", _, ..] => Some(Command::Stack(args[1..].to_vec())),
        ["skill", ..] => Some(Command::Skill(args[1..].to_vec())),
        _ => None,
    }
}

/// Whether the origin hands `args` to the installed binary.
fn relayable(args: &[String]) -> bool {
    if is_help_request(args) {
        return false;
    }
    match args.first().map(String::as_str) {
        None => false,
        #[cfg(feature = "test-seams")]
        Some("__test_set_repo_hold") => false,
        Some(first) if SELF_HANDLED.contains(&first) => false,
        Some("doctor") => args.len() == 1 || (args.len() == 2 && args[1] == "--refresh"),
        Some("hold") if args.iter().any(|a| a == "--global") => false,
        Some("status") if has_cli_flag(args, "--all") => false,
        Some("run") if args.get(1).is_some_and(|a| a == "install") => false,
        Some("cancel")
            if args
                .iter()
                .any(|a| a == "--task" || a.starts_with("--task=")) =>
        {
            false
        }
        // §32.x feat/1b-export: an export archive is checked without a repository.
        Some("replay") if args.get(1).is_some_and(|a| a == "--export") => false,
        Some("skill")
            if args
                .get(1)
                .is_some_and(|a| matches!(a.as_str(), "preset" | "user" | "mcp")) =>
        {
            false
        }
        Some(_) => !is_dir_shorthand(args),
    }
}

pub(crate) fn has_help_flag(args: &[String], value_flags: &[&str]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            break;
        }
        if value_flags.contains(&a) {
            i += 2;
            continue;
        }
        if matches!(a, "--help" | "-h") {
            return true;
        }
        i += 1;
    }
    false
}

/// Skip leading `--project <val>` / `--project=<val>` tokens before the command
/// verb for M1 §25.2 forward safety (M0 `parse()` does not implement `--project`).
/// Never strips mid-argv tokens so flag-value slots cannot shift help parity.
fn strip_leading_project_args(mut args: &[String]) -> &[String] {
    while let Some(first) = args.first().map(String::as_str) {
        if first == "--project" {
            args = args.get(2..).unwrap_or(&[]);
        } else if first.starts_with("--project=") {
            args = &args[1..];
        } else {
            break;
        }
    }
    args
}

fn is_help_request(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("help" | "--help" | "-h") => true,
        Some("merge") => matches!(args, [_, flag] if matches!(flag.as_str(), "--help" | "-h")),
        Some("retro") => matches!(args, [_, flag] if matches!(flag.as_str(), "--help" | "-h")),
        Some("skill") => skill_cmd::is_help_args(&args[1..]),
        Some("install") => install_help(&args[1..]),
        Some("run") if args.get(1).is_some_and(|arg| arg == "install") => install_help(&args[2..]),
        Some("stack") => stack_staging::is_help_args(&args[1..]),
        Some("pause" | "resume") => {
            args.get(1).map(String::as_str) == Some("--help")
                || args.get(1).map(String::as_str) == Some("-h")
        }
        Some("incident") => incident::is_help_args(&args[1..]),
        _ => false,
    }
}

fn gate_role_verb(
    args: &[String],
    inspect_role: impl FnOnce() -> io::Result<Option<String>>,
) -> Option<(u8, String)> {
    if is_help_request(args) || args.first().map(String::as_str) == Some("--version") {
        return None;
    }
    let role = match inspect_role() {
        Ok(Some(r)) => r,
        Ok(None) => return None,
        Err(e) => {
            return Some((
                2,
                format!("forbidden_role: cannot confirm caller outside role scope: {e}"),
            ));
        }
    };
    let effective = strip_leading_project_args(args);
    let words: Vec<&str> = effective.iter().map(String::as_str).collect();
    let verb = words.first().copied();
    let allowed = match role.as_str() {
        "pm" => {
            matches!(verb, Some("status" | "start"))
                || matches!(
                    words.as_slice(),
                    ["composition", "list", "--routing"] | ["kit", "assets", "--list"]
                )
        }
        "orchestrator" => matches!(verb, Some("status")),
        _ => false,
    };
    if allowed {
        return None;
    }
    let verb_label = verb.unwrap_or("");
    Some((
        2,
        format!("forbidden_role: role {role} does not permit command `{verb_label}`"),
    ))
}

/// Canonical label for the 14 pin-input write verbs gated pre-`relay` when
/// in-scope (CONTRACTS.md §5.3, M0 DC-1a), including `--dry-run` and bare
/// `af skill` (`Verb::Pick`). Evaluates `is_help_request(args)` strictly on raw
/// `args` BEFORE skipping leading `--project` prefixes so help exemption implies
/// `!relayable(args)` with zero parity differential.
fn pin_write_verb_label(args: &[String]) -> Option<&'static str> {
    if is_help_request(args) {
        return None;
    }
    let eff = strip_leading_project_args(args);
    match eff.first().map(String::as_str) {
        Some("skill") => match eff.get(1).map(String::as_str) {
            None => Some("skill"),
            Some("attach") => Some("skill attach"),
            Some("detach") => Some("skill detach"),
            Some("add") => Some("skill add"),
            Some("apply") => Some("skill apply"),
            Some("remove") => Some("skill remove"),
            Some("sync") => Some("skill sync"),
            Some("update") => Some("skill update"),
            Some("source") => match eff.get(2).map(String::as_str) {
                Some("add") => Some("skill source add"),
                Some("remove") => Some("skill source remove"),
                _ => None,
            },
            _ => None,
        },
        Some("stack") => match eff.get(1).map(String::as_str) {
            Some("confirm") => Some("stack confirm"),
            Some("set") => Some("stack set"),
            Some("remove") => Some("stack remove"),
            Some("apply") => Some("stack apply"),
            _ => None,
        },
        Some("incident") => incident::is_write_subcommand(eff.get(1).map(String::as_str)),
        _ => None,
    }
}

/// Evaluate the M0 `DC-1a` pre-`relay` pin-verb gate for `args` using `classify`.
fn gate_pin_verb(
    args: &[String],
    classify: impl FnOnce() -> (principal::ScopeClass, Option<String>),
) -> Option<(u8, String)> {
    let verb = pin_write_verb_label(args)?;
    let (cls, detail) = classify();
    let msg = match cls {
        principal::ScopeClass::Outside => return None,
        principal::ScopeClass::RoleScope => format!(
            "forbidden_role: `{verb}` is forbidden inside a role scope (CONTRACTS.md §5.3); nothing was written"
        ),
        principal::ScopeClass::WorkerLeaf => format!(
            "forbidden_in_leaf: `{verb}` is forbidden inside a worker leaf (CONTRACTS.md §5.3); nothing was written"
        ),
        principal::ScopeClass::ControlOrTaskLeaf => format!(
            "forbidden_in_leaf: `{verb}` is forbidden inside a control/task scope (CONTRACTS.md §5.3); nothing was written"
        ),
        principal::ScopeClass::StartScope => format!(
            "forbidden_in_leaf: `{verb}` is forbidden inside a start scope (CONTRACTS.md §5.3); nothing was written"
        ),
        principal::ScopeClass::Error => {
            let reason = detail
                .as_deref()
                .unwrap_or("missing/corrupt scope.json or unreadable /proc/self/cgroup");
            format!(
                "forbidden_in_leaf: scope classification failed ({reason}) — failing closed for `{verb}` (CONTRACTS.md §5.3); nothing was written"
            )
        }
    };
    Some((2, msg))
}

/// Replace this process with `file` (a verified fd): argv and stdin are
/// passed unchanged (#137). Returns only on failure.
fn exec_fd(file: &std::fs::File, argv0: &OsString, args: &[OsString]) -> io::Error {
    match relay_command(file, argv0, args) {
        Ok(mut cmd) => cmd.exec(),
        Err(e) => e,
    }
}

fn relay_command(
    file: &std::fs::File,
    argv0: &OsString,
    args: &[OsString],
) -> io::Result<std::process::Command> {
    relay_command_with_pin(file, argv0, args, true)
}

fn relay_command_with_pin(
    file: &std::fs::File,
    argv0: &OsString,
    args: &[OsString],
    apply_pin: bool,
) -> io::Result<std::process::Command> {
    // Linux runs the verified inode through its fd. macOS has no fexecve:
    // the fd's current path (F_GETPATH) is run — the window between the
    // check and the exec is the port's recorded TOCTOU (§32.x feat/1b-darwin-port).
    #[cfg(target_os = "linux")]
    let path = std::ffi::OsString::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    #[cfg(not(target_os = "linux"))]
    let path = {
        let p = rustix::fs::getpath(file)?;
        use std::os::unix::ffi::OsStrExt as _;
        std::ffi::OsString::from(std::ffi::OsStr::from_bytes(p.as_bytes()))
    };
    let mut cmd = std::process::Command::new(path);
    cmd.arg0(argv0).args(args);
    if apply_pin && let Some(pinned) = af_install::state_root::pinned_state_root() {
        cmd.env("AGENT_FLOW_STATE_ROOT", pinned);
    }
    Ok(cmd)
}

fn relay_board(file: &std::fs::File, argv0: &OsString, args: &[OsString]) -> io::Result<ExitCode> {
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;

    let child = relay_command(file, argv0, args)?
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()?;
    let mut stdout = child.stdout;
    if child.status.success() {
        let mut body: serde_json::Value = serde_json::from_slice(&stdout)?;
        let machine_sha = control::self_sha256();
        if let Some(kit) = body
            .get_mut("kit")
            .and_then(serde_json::Value::as_object_mut)
        {
            let differs =
                kit.get("digest").and_then(serde_json::Value::as_str) != Some(&machine_sha);
            kit.insert(
                "differs_from_machine".to_owned(),
                serde_json::Value::Bool(differs),
            );
        } else if body.is_object() {
            let common = af_git::common_dir(&std::env::current_dir()?)
                .map_err(|e| io::Error::other(e.to_string()))?;
            let leader = af_install::target::leader_of(&common)
                .ok_or_else(|| io::Error::other("repository has no leader checkout"))?;
            body["kit"] = registry::inspect_kit(&common, &leader, &machine_sha)
                .map_err(|(why, _)| io::Error::other(why))?;
        }
        stdout = line(&body).into_bytes();
    }
    io::stdout().lock().write_all(&stdout)?;
    Ok(ExitCode::from(
        child
            .status
            .code()
            .unwrap_or_else(|| 128 + child.status.signal().unwrap_or(0)) as u8,
    ))
}

fn relay_doctor(file: &std::fs::File, argv0: &OsString, args: &[OsString]) -> io::Result<ExitCode> {
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;

    let child = relay_command_with_pin(file, argv0, args, false)?
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()?;
    let code = child
        .status
        .code()
        .unwrap_or_else(|| 128 + child.status.signal().unwrap_or(0)) as u8;
    if matches!(code, 0 | 1)
        && !child.stdout.is_empty()
        && let Some((report, annotation_code)) =
            doctor::annotate_relayed_report(&child.stdout, &control::self_sha256())?
    {
        io::stdout().lock().write_all(report.as_bytes())?;
        return Ok(ExitCode::from(code.max(annotation_code)));
    }
    io::stdout().lock().write_all(&child.stdout)?;
    Ok(ExitCode::from(code))
}

/// A command's outcome: stdout text and exit code, or an error for stderr.
pub(crate) type Outcome = Result<(String, u8), (String, u8)>;

fn stub(command: &Command) -> String {
    match command {
        Command::Version => format!("af {VERSION}\n"),
        Command::Help(usage) => format!("{usage}\n"),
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

pub(crate) fn cwd() -> Result<std::path::PathBuf, (String, u8)> {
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
    let same = af_install::self_exe()
        .and_then(std::fs::metadata)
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

fn legacy_relay_uses_local_status(common: &Path, verb: &str) -> Result<bool, (String, u8)> {
    let _publication = if matches!(verb, "start" | "continue" | "run-tasks") {
        Some(
            control::TimedLock::acquire(
                &control::control_lock_path(common),
                "legacy-relay",
                std::time::Duration::from_secs(control::DEFAULT_LOCK_SECS),
                control::HolderKillPolicy::Never,
            )
            .map_err(|e| match e {
                control::LockError::Busy(why) => (format!("busy: {why}"), 3),
                control::LockError::Io(e) => (format!("control.lock: {e}"), 1),
            })?,
        )
    } else {
        None
    };
    legacy_relay_status_policy(verb, control::read(common))
}

fn legacy_relay_status_policy(
    verb: &str,
    state: Result<Option<control::ControlState>, control::ControlError>,
) -> Result<bool, (String, u8)> {
    match state {
        Ok(state) if state.as_ref().is_none_or(|state| state.latest_hold_gen == 0) => Ok(false),
        _ if verb == "status" => Ok(true),
        Ok(_) => Err((
            "kit_too_old: the installed kit cannot process hold history; use af abort or af reconcile for recovery".to_owned(),
            78,
        )),
        Err(e) => Err((format!("control ledger read: {e}"), 1)),
    }
}

fn install_help(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--help" || arg == "-h")
}

fn read_recovery_file(root: &af_install::fsutil::Root) -> Result<Option<inst::Recovery>, String> {
    let Some(bytes) = root
        .read(Path::new(inst::RECOVER))
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    inst::Recovery::parse(&bytes).map(Some)
}

fn archived_kit_rel(recovery: &inst::Recovery) -> std::path::PathBuf {
    Path::new(inst::KIT)
        .join(&recovery.archive)
        .join("kit.json")
}

fn linked_install_skip(
    layout: &af_install::kitjson::Layout,
    installed: &af_install::kitjson::Installed,
    recover: bool,
) -> Result<bool, (String, u8)> {
    use af_install::kitjson::Installed;
    match installed {
        Installed::Missing => {
            let staged_kit = || -> Option<()> {
                let root = af_install::fsutil::Root::open(&layout.leader).ok()?;
                let recovery = read_recovery_file(&root).ok()??;
                root.entry_exists(&archived_kit_rel(&recovery))
                    .ok()?
                    .then_some(())
            };
            if recover && staged_kit().is_some() {
                return Ok(false);
            }
            Err((
                format!(
                    "install from the leader checkout: {}",
                    layout.leader.display()
                ),
                2,
            ))
        }
        Installed::Present(record) => {
            let healthy = registry::check_install_journal(&layout.common, &layout.leader)
                .and_then(|()| inst::read_receipt(layout).map_err(|e| (e, 2)))
                .is_ok()
                && registry::kit_is_usable(&layout.common, record);
            if healthy || recover {
                return Ok(healthy);
            }
            Err((
                "install: leader kit needs repair; run `af install --recover`".to_owned(),
                2,
            ))
        }
        Installed::Damaged(_) if recover => Ok(false),
        Installed::Damaged(why) => Err((format!("install: {why} — run `af install --recover`"), 2)),
    }
}

fn finish_linked_recovery(
    layout: &af_install::kitjson::Layout,
    root: &af_install::fsutil::Root,
    installed: &af_install::kitjson::Installed,
    recovery: &inst::Recovery,
) -> Result<bool, (String, u8)> {
    let af_install::kitjson::Installed::Present(record) = installed else {
        return Ok(false);
    };
    let journal = inst::read_journal(layout).ok().flatten();
    if record.generation() != recovery.generation
        || !journal.is_some_and(|j| j.committed && j.generation == recovery.generation)
        || !inst::read_receipt(layout)
            .is_ok_and(|receipt| receipt.is_some_and(|r| r.generation == recovery.generation))
        || !registry::kit_is_usable(&layout.common, record)
    {
        return Ok(false);
    }
    root.remove(Path::new(inst::RECOVER))
        .map_err(|e| (format!("install: cannot remove recover.json: {e}"), 1))?;
    Ok(true)
}

/// `af install` (packaging r1 §5.1). Its stdout/stderr come from the
/// transaction report.
fn install(args: &[String]) -> Outcome {
    if install_help(args) {
        return Ok((inst::USAGE.to_owned(), 0));
    }
    if args.iter().any(|a| a == "--all") {
        if args.len() > 1 {
            return Err((
                "install: --all cannot be combined with other arguments".to_string(),
                2,
            ));
        }
        if af_install::self_installation().is_some() {
            return Err((
                "install: `af install --all` must run from the machine layer with a valid installation origin"
                    .to_owned(),
                2,
            ));
        }
        return registry::install_all();
    }
    let opts = match inst::parse(args) {
        Ok(Parsed::Help) => return Ok((inst::USAGE.to_owned(), 0)),
        Ok(Parsed::Run(opts)) => opts,
        Err(e) => return Err((format!("install: {e}"), 2)),
    };
    let cwd = cwd()?;
    let env = af_install::state_root::Env::from_process();
    let home = af_install::state_root::home(&env).ok();
    let target = af_install::target::resolve(opts.root.as_deref(), &cwd, home.as_deref())
        .map_err(|e| (format!("install: {e}"), 2))?;
    let (leader, common, linked) = match target {
        af_install::target::Target::Leader { leader, common } => (leader, common, false),
        af_install::target::Target::Linked { leader, common, .. } => (leader, common, true),
    };
    registry::check_state_root_pin(&common, "install", args)?;
    let layout = af_install::kitjson::Layout::new(&leader, &common);
    let skip_message = || format!("worktree install skipped: {}", leader.display());
    if linked
        && linked_install_skip(
            &layout,
            &registry::read_kit(&common, &leader)?,
            opts.recover,
        )?
    {
        return Ok((format!("{}\n", skip_message()), 0));
    }
    match af_install::self_installation() {
        Some(af_install::kitjson::Installed::Present(record))
            if af_install::launcher::verify_binary(&record)
                .is_ok_and(|file| af_install::launcher::is_running(&file)) =>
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
    let _relay_lock = registry::acquire_start_relay_lock(&common)?;
    let exe =
        af_install::self_exe_resolved().map_err(|e| (format!("this executable's path: {e}"), 1))?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let bytes = af_install::self_exe()
        .and_then(std::fs::read)
        .map_err(|e| (format!("this executable's bytes: {e}"), 1))?;
    let machine_sha = af_core::ledger::sha256_hex(&bytes);
    let origin = inst::Origin {
        path: &exe,
        bytes: &bytes,
        version: VERSION,
    };
    inst::check_executable_not_executing(&leader, &bytes)?;
    let install_locks = if linked {
        seams::fault("kit.recover_selected")?;
        let installed = af_install::kitjson::read(&layout);
        if linked_install_skip(&layout, &installed, opts.recover)? {
            return Ok((format!("{}\n", skip_message()), 0));
        }
        let root = af_install::fsutil::Root::open(&leader)
            .map_err(|e| (format!("install: {}: {e}", leader.display()), 2))?;
        if let Some(recovery) = read_recovery_file(&root).ok().flatten()
            && finish_linked_recovery(&layout, &root, &installed, &recovery)?
        {
            return Ok((format!("{}\n", skip_message()), 0));
        }
        registry::acquire_install_locks(&common, "install")?
    } else {
        registry::acquire_install_locks(&common, "install")?
    };
    registry::check_state_root_pin(&common, "install", args)?;
    let installed = af_install::kitjson::read(&layout);
    if linked && linked_install_skip(&layout, &installed, opts.recover)? {
        return Ok((format!("{}\n", skip_message()), 0));
    }
    let mut archived = None;
    if linked || opts.recover {
        let root = af_install::fsutil::Root::open(&leader)
            .map_err(|e| (format!("install: {}: {e}", leader.display()), 2))?;
        if (linked || matches!(installed, af_install::kitjson::Installed::Missing))
            && let Some(recovery) = read_recovery_file(&root).ok().flatten()
        {
            if linked && finish_linked_recovery(&layout, &root, &installed, &recovery)? {
                return Ok((format!("{}\n", skip_message()), 0));
            }
            archived = root
                .read(&archived_kit_rel(&recovery))
                .ok()
                .flatten()
                .and_then(|bytes| af_install::kitjson::KitRecord::parse(&bytes).ok())
                .filter(|record| record.generation() < recovery.generation)
                .map(af_install::kitjson::Installed::Present);
        }
    }
    let current = matches!(&installed, af_install::kitjson::Installed::Present(record)
        if record.binary_sha256() == machine_sha && registry::kit_is_usable(&common, record));
    let _executable = if current {
        None
    } else {
        let unfinished = registry::unfinished_runs(&common, &leader)?;
        if !unfinished.is_empty() {
            return Err((registry::kit_upgrade_blocked(&unfinished), 78));
        }
        registry::guard_kit_executable(&leader, &common)?
    };
    let mut opts = registry::upgrade_install_options(
        args,
        archived.as_ref().unwrap_or(&installed),
        linked || !current,
    )?;
    opts.root = None;
    let outcome = inst::install_under_create_lock(&opts, &leader, &env, &origin, |pin_common| {
        registry::check_state_root_pin(pin_common, "install", args).map(|_| ())
    });
    drop(install_locks);
    install_outcome(outcome)
}

fn install_outcome(outcome: inst::Outcome) -> Outcome {
    let _ = io::stderr().lock().write_all(outcome.stderr.as_bytes());
    if outcome.code == 0 {
        Ok((outcome.stdout, 0))
    } else {
        let _ = io::stdout().lock().write_all(outcome.stdout.as_bytes());
        Err((String::new(), outcome.code))
    }
}

/// `af gc [--apply]` (design §32.x `feat/1b-install-maint`): the run lock
/// is the ledger lock every appender takes (bounded wait).
fn gc(apply: bool) -> Outcome {
    let cwd = cwd()?;
    let outcome = af_install::gc::gc(&cwd, apply, |common, run| {
        RunDir::open(common, run)?.lock_timeout(std::time::Duration::from_secs(10))
    });
    let _ = io::stderr().lock().write_all(outcome.stderr.as_bytes());
    if outcome.code == 0 {
        Ok((outcome.stdout, 0))
    } else {
        let _ = io::stdout().lock().write_all(outcome.stdout.as_bytes());
        Err((String::new(), outcome.code))
    }
}

/// `af uninstall` (design §32.x `feat/1b-uninstall-v1`): the origin's own
/// code, also when the installed binary runs it (removal writes no trusted
/// bytes); the purge takes each run's ledger lock (bounded wait).
fn uninstall(args: &[String]) -> Outcome {
    use af_install::uninstall as un;
    let opts = match un::parse(args) {
        Ok(un::Parsed::Help) => return Ok((un::USAGE.to_owned(), 0)),
        Ok(un::Parsed::Run(opts)) => opts,
        Err(e) => {
            return Err((
                format!("uninstall: {e}\n{}", un::USAGE.lines().next().unwrap_or("")),
                2,
            ));
        }
    };
    let cwd = cwd()?;
    let env = af_install::state_root::Env::from_process();
    let outcome = un::uninstall(
        &opts,
        &cwd,
        &env,
        |common| registry::check_state_root_pin(common, "uninstall", args).map(|_| ()),
        |common, run| RunDir::open(common, run)?.lock_timeout(std::time::Duration::from_secs(10)),
    );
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
    RunDir::open(&common, run).map_err(|e| lifecycle::open_error(&common, run, &e))
}

pub(crate) fn line(value: &impl serde::Serialize) -> String {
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
    // §32.x feat/1b-export: the digest an export's manifest carries.
    let mut value = serde_json::to_value(&report).map_err(|e| (format!("report: {e}"), 1))?;
    value["decisions_sha256"] = json!(af_core::decisions_digest(&report));
    Ok((line(&value), code))
}

/// `YYYY-MM-DDTHH:MM:SSZ` (UTC). Record metadata only; `next()` never reads it.
pub(crate) fn now_rfc3339() -> String {
    rfc3339(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

/// `YYYY-MM-DDTHH:MM:SSZ` (UTC) of `secs` since the epoch.
pub(crate) fn rfc3339(secs: u64) -> String {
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

pub(crate) fn exit_code(decision: &Decision) -> u8 {
    if decision.is_blocked() { 2 } else { 0 }
}

fn run(
    command: &Command,
    global_all: bool,
    last_arg: Option<&OsStr>,
    pause_request_lock: &mut Option<scope::PauseRequestLock>,
) -> Outcome {
    // Out-of-scope tombstoned-request sweep before all lock-taking commands (CONTRACTS.md §6.6).
    // `Start` invokes sweep after Step 0 argument validation (#83 #10), and `Abort` accounts
    // sweep inside its single `--budget` deadline (#83 #7).
    if matches!(
        command,
        Command::PlanSubmit(_)
            | Command::Recorder(_)
            | Command::Managed(_)
            | Command::VerifyDone(_)
            | Command::Gc(true)
            | Command::Stack(_)
            | Command::Publish(_)
    ) || matches!(command, Command::Skill(args) if !args.first().is_some_and(|a| a == "mcp"))
        || matches!(command, Command::Merge(opts) if !opts.is_helper())
    {
        reconcile::sweep_current_repo();
    }
    match command {
        Command::Replay(run) => replay(run),
        Command::ReplayExport(file) => export::replay_export(file),
        Command::Export(opts) => export::run(opts),
        Command::Cost(opts) => cost::run(opts),
        Command::Providers => workers::run_providers(),
        Command::Retro(opts) => retro::run(opts),
        Command::Managed(opts) => managed::run(opts),
        Command::Start(args) => {
            start::run(args, last_arg).map(|(t, c)| (with_receipt("start", t, c), c))
        }
        Command::Continue(opts) => {
            lifecycle::continue_entry(opts).map(|(t, c)| (with_receipt("continue", t, c), c))
        }
        Command::Decl(command) => decl::run(command),
        Command::Scope(command) => scope::run(command),
        Command::Work(opts) => scope::run_work(opts),
        Command::Abort(opts) => {
            af_sandbox::ignore_sigpipe_and_sighup();
            if opts.request_guard {
                control::run_request_guard_cmd()
            } else if opts.request.is_some() || opts.origin.is_some() {
                abort_request::run(opts)
            } else {
                let budget_deadline = control::deadline_from_secs(opts.budget.unwrap_or(20));
                let sweep_cap =
                    (budget_deadline.saturating_duration_since(std::time::Instant::now()) / 4)
                        .min(std::time::Duration::from_secs(2));
                reconcile::sweep_current_repo_capped_excluding(
                    sweep_cap,
                    opts.select.run.as_deref(),
                );
                lifecycle::abort_cmd_with_opts(
                    &opts.select,
                    opts.cause.as_deref(),
                    Some(budget_deadline),
                )
            }
        }
        Command::Pause(opts) => lifecycle::pause_cmd(opts, pause_request_lock),
        Command::Resume(opts) => lifecycle::resume_cmd(opts),
        Command::Hold(opts) => hold::run(opts),
        Command::VerifyDone(sel) => lifecycle::verify_done_cmd(sel),
        Command::LauncherAsBare(word) => launcher_as_bare(word),
        Command::Install(args) => install(args),
        Command::Uninstall(args) => uninstall(args),
        Command::Status(sel) if sel.board => board::status_board_cmd(sel),
        Command::Publish(opts) => publish::run(opts),
        Command::Merge(opts) => merge::run(opts),
        Command::Tools(cmd) => tools::run(cmd),
        Command::ProjectSet(opts) => capacity::run_project_set(opts),
        Command::Reconcile(args) => reconcile::run_cmd(args, global_all),
        Command::Status(sel) if sel.diagnostics => lifecycle::diagnostics_cmd(sel),
        Command::Status(sel) if sel.summary => lifecycle::summary_cmd(sel),
        Command::Status(sel) => {
            lifecycle::status_cmd(sel).map(|(t, c)| (with_receipt("status", t, c), c))
        }
        Command::Schema(name) => schema(name),
        Command::PlanSubmit(opts) => plan::run(opts),
        Command::Recorder(cmd) => recorder::run(cmd),
        Command::Render(opts) => render_cmd::run(opts),
        Command::ReviewShow(opts) => render_cmd::show(opts),
        Command::Hook(name, host) => Ok(hook::run(name, host.as_deref())),
        Command::StackDetect(args) => stack::detect_command(args),
        Command::Host(command) => host::run(command),
        Command::Incident(verb) => incident::run(verb.clone()),
        Command::Stack(args) => stack_staging::run(args),
        Command::Skill(args) => skill_cmd::run(args),
        Command::Gc(apply) => gc(*apply),
        Command::Doctor(refresh) => doctor::run(*refresh),
        Command::DoctorAll => doctor::doctor_all(),
        Command::ProjectAdd { path, rebind } => registry::project_add(path.as_deref(), *rebind),
        Command::ProjectRemove(target) => registry::project_remove(target),
        Command::ProjectList => registry::project_list(),
        Command::StateRoot => {
            let env = af_install::state_root::Env::from_process();
            match af_install::state_root::state_root_and_source(&env) {
                Ok((sr, source)) => {
                    let out = json!({
                        "resolved": sr.display().to_string(),
                        "source": source,
                    });
                    Ok((line(&out), 0))
                }
                Err(e) => Err((format!("state-root: {e}"), 1)),
            }
        }
        #[cfg(feature = "test-seams")]
        Command::DoctorSeamSelftest => seams::selftest(),
        #[cfg(feature = "test-seams")]
        Command::TestSetRepoHold(mode) => control::set_repo_hold_for_test(&[mode]),
        Command::RoutingTable => routing::table_bytes()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .map(|text| (text.to_owned(), 0))
            .ok_or_else(|| {
                (
                    format!("{} is not embedded as UTF-8 text", routing::TABLE),
                    1,
                )
            }),
        Command::RoutingBrief => routing::brief().map(|text| (text, 0)).map_err(|e| (e, 1)),
        other => Ok((stub(other), 0)),
    }
}

fn hook_no_judgement(args: &[String]) -> String {
    match args {
        [_, name, flag, host] if flag == "--host" => af_host::Host::parse(host)
            .and_then(|h| af_host::decision::fallback_output(h, name))
            .unwrap_or_default(),
        _ => String::new(),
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

fn required_relay_cap(cwd: &Path, args: &[String]) -> Option<&'static str> {
    if seams::disabled("relay_capability") {
        return None;
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(words.first().copied(), Some("pause" | "resume" | "hold")) {
        return Some("afdesk/2");
    }
    if words.first().copied() == Some("providers") {
        return Some(af_install::kitjson::CODING_WORKERS);
    }
    let needs_afdesk4 = match words.as_slice() {
        ["decl", "check", kind, path] if matches!(*kind, "profile" | "profile-local") => {
            decl::file_uses_gate_mode(kind, &cwd.join(path))
        }
        ["decl", "profile", id] => decl::profile_arg_uses_gate_mode(cwd, id, None),
        ["decl", "profile", id, "--stack", stack] => {
            decl::profile_arg_uses_gate_mode(cwd, id, Some(stack))
        }
        ["decl", "stacks"] => decl::stacks_use_gate_mode(cwd),
        ["stack", ..] => stack_staging::parse(&args[1..])
            .is_ok_and(|verb| decl::stack_uses_gate_mode(cwd, &verb)),
        ["doctor"] | ["doctor", "--refresh"] => decl::stack_preview_uses_gate_mode(cwd),
        ["start", ..] => {
            start::parse(&args[1..]).is_ok_and(|opts| decl::start_uses_gate_mode(cwd, &opts))
        }
        ["continue", rest @ ..] => lifecycle::parse_continue(rest)
            .is_some_and(|opts| decl::run_uses_gate_mode(cwd, &opts.select)),
        ["status", rest @ ..] => lifecycle::parse_status(rest)
            .is_some_and(|opts| opts.summary && decl::run_uses_gate_mode(cwd, &opts.select)),
        _ => false,
    };
    Some(if needs_afdesk4 {
        "afdesk/4"
    } else {
        "afdesk/1"
    })
}

fn required_relay_caps(cwd: &Path, args: &[String]) -> Vec<&'static str> {
    let Some(primary) = required_relay_cap(cwd, args) else {
        return Vec::new();
    };
    let mut caps = vec!["afdesk/1"];
    let needs_afdesk2 = primary == "afdesk/2"
        || (matches!(args.first().map(String::as_str), Some("start"))
            && start::parse(&args[1..]).is_ok_and(|o| o.host.is_some()));
    if needs_afdesk2 {
        caps.push("afdesk/2");
    }
    let needs_afdesk3 = match args.first().map(String::as_str) {
        Some("merge") => true,
        Some("start") => start::parse(&args[1..]).is_ok_and(|o| !o.exec_args.is_empty()),
        _ => false,
    };
    if needs_afdesk3 {
        caps.push("afdesk/3");
    }
    if primary == "afdesk/4" {
        caps.push("afdesk/4");
    }
    if decl::relay_needs_afdesk5(cwd, args) {
        caps.push("afdesk/5");
    }
    if decl::relay_needs_afdesk12(cwd, args) {
        caps.push(af_install::kitjson::CUSTOM_REPORT_WORKFLOWS);
    }
    let needs_coding_workers = primary == af_install::kitjson::CODING_WORKERS
        || (args.first().is_some_and(|verb| verb == "start")
            && start::parse(&args[1..]).is_ok_and(|opts| {
                start::needs_coding_workers(&opts, af_git::common_dir(cwd).ok().as_deref())
            }));
    if needs_coding_workers {
        caps.push(af_install::kitjson::CODING_WORKERS);
    }
    if args.first().is_some_and(|verb| verb == "start") && has_cli_flag(args, "--selected-input") {
        caps.push(af_install::kitjson::SELECTED_INPUT);
    }
    caps
}

pub(crate) fn flag_takes_val(flag: &str) -> bool {
    matches!(
        flag,
        "--title"
            | "--reason"
            | "--origin"
            | "--request-id"
            | "--request"
            | "--run"
            | "--host"
            | "--provider"
            | "--budget"
            | "--task"
            | "--worktree"
            | "--expect"
            | "--internal-controller"
            | "--role"
            | "--grade"
            | "--root"
            | "--timeout"
            | "--max-events"
            | "--max-live-runs"
            | "--approve"
            | "--decision"
            | "--choice"
            | "--cause"
            | "--flow"
            | "--composition"
            | "--profile"
            | "--spec"
            | "--selected-input"
            | "--route"
            | "--action"
            | "--by"
            | "--port"
            | "--config"
            | "--repo"
            | "--output"
            | "--format"
            | "--gen"
            | "--mode"
            | "--target"
            | "--project"
            | "--exec-arg"
            | "--author"
            | "--message"
            | "--tag"
            | "--model"
            | "--effort"
            | "--transcript"
            | "--path"
            | "--pin-manifest"
            | "--status-file"
            | "--status-fd"
            | "--toolchain"
            | "--after-seq"
            | "--since-seq"
            | "--cursor"
            | "--attempt"
            | "--stdio"
            | "--af"
            | "--key"
            | "--cert"
            | "--skill"
            | "--stack"
            | "--text"
            | "--reject"
            | "--command"
            | "--resolve-command"
            | "--inspect-action"
            | "--base"
            | "--cache"
            | "--checkout"
            | "--claude"
            | "--codex"
            | "--delta"
            | "--depends-on"
            | "--drop"
            | "--exit-code"
            | "--export"
            | "--hosts"
            | "--internal-guard-spawner"
            | "--kind"
            | "--launcher-as-bare"
            | "--max-depth"
            | "--node"
            | "--option"
            | "--out"
            | "--output-limit"
            | "--protect-parent"
            | "--provider-state"
            | "--provision-root"
            | "--ref"
            | "--restore-backup"
            | "--scratch"
            | "--select"
            | "--seq"
            | "--sha256"
            | "--since"
            | "--signal"
            | "--spec-rev"
            | "--timeout-ms"
            | "--to"
            | "--toolchain-dir"
            | "--until"
            | "--url"
    )
}

fn cli_tokens(args: &[String]) -> impl Iterator<Item = (usize, &str)> {
    let mut index = 0;
    std::iter::from_fn(move || {
        let word = args.get(index)?.as_str();
        if word == "--" {
            return None;
        }
        let start = index;
        index += if flag_takes_val(word) { 2 } else { 1 };
        Some((start, word))
    })
}

pub(crate) fn has_cli_flag(args: &[String], flag: &str) -> bool {
    cli_tokens(args).any(|(_, word)| word == flag)
}

fn managed_checkout_refusal(args: &[String]) -> Option<ExitCode> {
    if !is_help_request(args) && args.first().map(String::as_str) != Some("--version") {
        let scope = std::env::current_dir()
            .map_err(|_| ())
            .and_then(|cwd| af_git::task::journal::managed_cwd(&cwd).map_err(|_| ()));
        let why = match scope {
            Ok(Some(scope)) => Some(format!("managed_task_workspace: controller commands must run from the registered controller or integration workspace; there use af status, af continue, or af abort --run {}", scope.run)),
            Err(()) => Some("managed_task_workspace: external task registration is unavailable; use the controller workspace for status, continue, or abort".to_owned()),
            Ok(None) => None,
        };
        if let Some(why) = why {
            if args.first().is_some_and(|arg| arg == "hook") {
                return Some(write_all(
                    &hook_no_judgement(args),
                    &format!("af hook: {why}; no judgement made\n"),
                    0,
                ));
            }
            return Some(write_all("", &format!("af: {why}\n"), 2));
        }
    }
    None
}

fn main() -> ExitCode {
    let raw_args: Vec<OsString> = std::env::args_os().collect();
    if raw_args.len() == 2 && raw_args[1] == "--internal-diag-writer" {
        let mut buf = Vec::new();
        let _ = io::Read::read_to_end(
            &mut io::Read::take(io::stdin().lock(), 32 * 1024 + 1),
            &mut buf,
        );
        if buf.len() <= 32 * 1024 {
            diag::run_internal_writer(&buf);
        }
        return ExitCode::SUCCESS;
    }
    if raw_args
        .get(1)
        .is_some_and(|arg| arg == reconcile::ENTRY_SWEEP)
    {
        if let Some(code) = managed_checkout_refusal(&["reconcile".to_owned()]) {
            return code;
        }
        return ExitCode::from(if reconcile::run_entry_sweep(&raw_args[2..]) {
            0
        } else {
            4
        });
    }
    if let Some(code) = remote::try_dispatch(&raw_args) {
        return code;
    }
    let argv0 = raw_args
        .first()
        .cloned()
        .unwrap_or_else(|| OsString::from("af"));
    let raw_words: Vec<String> = raw_args
        .iter()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();

    let command_words = strip_leading_project_args(&raw_words);
    if (matches!(command_words.first().map(String::as_str), Some("install"))
        || (command_words.first().is_some_and(|word| word == "run")
            && command_words.get(1).is_some_and(|word| word == "install")))
        && install_help(command_words)
    {
        return write_all(inst::USAGE, "", 0);
    }

    let mut project_target = None;
    let mut args = Vec::new();
    let mut raw = Vec::new();
    raw.push(argv0.clone());
    let mut copied = 0;
    let mut verb_pos = 0u8;
    for (index, word) in cli_tokens(&raw_words) {
        if !word.starts_with('-') {
            match verb_pos {
                0 if word == "scope" => verb_pos = 1,
                0 => verb_pos = 2,
                1 if matches!(word, "exec" | "end") => break,
                _ => verb_pos = 2,
            }
            continue;
        }
        let (target, end) = if word == "--project" {
            let Some(target) = raw_words.get(index + 1) else {
                return write_all("", "af: missing argument for --project\n", 2);
            };
            (target.as_str(), index + 2)
        } else if let Some(target) = word.strip_prefix("--project=") {
            (target, index + 1)
        } else {
            continue;
        };
        if target.is_empty() {
            return write_all("", "af: empty argument for --project\n", 2);
        }
        project_target = Some(target);
        args.extend_from_slice(&raw_words[copied..index]);
        raw.extend_from_slice(&raw_args[copied + 1..index + 1]);
        copied = end;
    }
    args.extend_from_slice(&raw_words[copied..]);
    raw.extend_from_slice(&raw_args[copied + 1..]);

    let verb = args.first().map(String::as_str).unwrap_or("");
    let diagnostic = |message: &str| {
        if verb == "reconcile"
            || (verb == "project" && args.get(1).is_some_and(|word| word == "add"))
        {
            registry::public_diagnostic(message).to_owned()
        } else {
            message.to_owned()
        }
    };
    let all_target = matches!(verb, "status" | "doctor" | "install" | "reconcile")
        && has_cli_flag(&args, "--all");
    if all_target && project_target.is_some() && verb != "reconcile" {
        return write_all("", "af: --project and --all cannot be used together\n", 2);
    }
    let global_all = all_target && project_target.is_none();

    if let Some(code) = managed_checkout_refusal(&args) {
        return code;
    }

    if let Some((code, why)) = gate_role_verb(&args, || {
        principal::caller_role_from_cgroup().map(|opt| opt.map(|(role, _, _)| role))
    }) {
        return write_all("", &format!("af: {why}\n"), code);
    }
    if verb == "hold" {
        let scope_cls = principal::classify_scope(None, None);
        if matches!(
            scope_cls,
            principal::ScopeClass::WorkerLeaf
                | principal::ScopeClass::ControlOrTaskLeaf
                | principal::ScopeClass::StartScope
                | principal::ScopeClass::RoleScope
                | principal::ScopeClass::Error
        ) {
            return write_all(
                "",
                "af: forbidden_in_leaf: hold is forbidden inside a leaf (CONTRACTS.md §5.3); nothing was written\n",
                2,
            );
        }
    }
    if !seams::disabled("pin_verb_guard")
        && let Some((code, why)) =
            gate_pin_verb(&args, || principal::classify_scope_detail(None, None))
    {
        return write_all("", &format!("af: {why}\n"), code);
    }

    if let Some(target_str) = project_target {
        let recovery = registry::is_pin_recovery_verb(verb, &args);
        let target = match registry::resolve_project_target(target_str, recovery) {
            Ok(p) => p,
            Err((msg, code)) => return write_all("", &format!("af: {}\n", diagnostic(&msg)), code),
        };
        if let Err(e) = std::env::set_current_dir(&target) {
            return write_all(
                "",
                &format!(
                    "af: {}\n",
                    diagnostic(&format!(
                        "cannot change directory to {}: {e}",
                        target.display()
                    ))
                ),
                2,
            );
        }
        if let Some(code) = managed_checkout_refusal(&args) {
            return code;
        }
    }

    let is_install = verb == "install"
        || (verb == "run" && args.get(1).is_some_and(|arg| arg == "install"))
        || is_dir_shorthand(&args);
    if verb != "project"
        && verb != "state-root"
        && args.as_slice() != ["--version"]
        && !is_install
        && verb != "uninstall"
        && !global_all
        && !is_help_request(&args)
        && let Ok(cwd) = std::env::current_dir()
        && let Ok(common) = af_git::common_dir(&cwd)
    {
        match registry::check_state_root_pin(&common, verb, &args) {
            Ok(Some(pinned)) => {
                af_install::state_root::pin_process_state_root(pinned);
            }
            Ok(None) => {}
            Err((msg, code)) => return write_all("", &format!("af: {}\n", diagnostic(&msg)), code),
        }
    }
    let mut foreign_installed_start = false;
    let start_repo = if verb == "start" && !is_help_request(&args) && !seams::disabled("kit_check")
    {
        std::env::current_dir().ok().and_then(|cwd| {
            let common = af_git::common_dir(&cwd).ok()?;
            let leader = af_install::target::leader_of(&common)?;
            if let Some(af_install::kitjson::Installed::Present(record)) =
                af_install::self_installation()
            {
                let own_common = record
                    .str_at("root", "common_dir")
                    .and_then(|cp| std::fs::canonicalize(cp).ok());
                let cwd_common = std::fs::canonicalize(&common).ok();
                if own_common.is_some() && own_common != cwd_common {
                    foreign_installed_start = true;
                    return None;
                }
            }
            Some((cwd, common, leader))
        })
    } else {
        None
    };
    let (start_relay_lock, installed_catalog, start_capabilities) =
        if let Some((cwd, common, leader)) = &start_repo {
            let capabilities = match start::start_kit_requirements(&args[1..], cwd, common) {
                Ok(capabilities) => capabilities,
                Err((msg, code)) => return write_all("", &format!("af: {msg}\n"), code),
            };
            let kit = registry::StartKit::read(common, leader, &capabilities);
            let read_catalog = kit.catalog_binary(common, leader).map(|file| {
                |args: &[&str]| {
                    let args = args.iter().map(OsString::from).collect::<Vec<_>>();
                    relay_command(file, &argv0, &args)?.output()
                }
            });
            let catalog =
                match start::validate_before_install(&args[1..], cwd, leader, common, read_catalog)
                {
                    Ok(catalog) => catalog,
                    Err((msg, code)) => return write_all("", &format!("af: {msg}\n"), code),
                };
            let lock = match kit.prepare(common, leader, &capabilities, || {
                start::validate_machine_composition(&args[1..], cwd, leader, common)
            }) {
                Ok(lock) => lock,
                Err((msg, code)) => return write_all("", &format!("af: {msg}\n"), code),
            };
            (lock, catalog.map(|catalog| (kit, catalog)), capabilities)
        } else {
            (None, None, Vec::new())
        };
    if relayable(&args) {
        // CONTRACTS.md §14:707: every relayable verb requires `afdesk/1` on the target kit;
        // only SELF_HANDLED verbs (`abort`, `reconcile`, `scope`, `work`, `tools`, etc.) bypass relay.
        let relay = match std::env::current_dir() {
            Ok(cwd) => {
                let mut required_caps = required_relay_caps(&cwd, &args);
                if !seams::disabled("relay_capability") {
                    for capability in &start_capabilities {
                        if *capability != "afdesk/1" && !required_caps.contains(capability) {
                            required_caps.push(capability);
                        }
                    }
                }
                af_install::relay_with_caps(&cwd, &required_caps)
            }
            Err(e) => af_install::Relay::NotFound(format!("working directory: {e}")),
        };
        let (word, why) = match relay {
            af_install::Relay::Here => ("", String::new()),
            af_install::Relay::Exec {
                file,
                path,
                common,
                stale,
                hold_protocol,
                start_args_m0,
            } => {
                if verb == "start"
                    && let Err((message, code)) =
                        start::validate_relay_task(&args[1..], raw.last().map(OsString::as_os_str))
                {
                    return write_all("", &format!("af: {message}\n"), code);
                }
                let mut recover_status_here = false;
                if !hold_protocol {
                    if args[0] == "start"
                        && start_args_m0
                        && let Err(r) = start::validate_legacy_relay(&args[1..])
                    {
                        drop(start_relay_lock);
                        return write_all(
                            &line(&json!({"refused": r.code, "message": r.message})),
                            &format!("af: {}: {}\n", r.code, r.message),
                            r.rc,
                        );
                    }
                    match legacy_relay_uses_local_status(&common, &args[0]) {
                        Ok(local_status) => recover_status_here = local_status,
                        Err((why, _)) if args[0] == "hook" => {
                            drop(start_relay_lock);
                            return write_all(
                                &hook_no_judgement(&args),
                                &format!("af hook: {why}; no judgement made\n"),
                                0,
                            );
                        }
                        Err((why, code)) => {
                            drop(start_relay_lock);
                            return write_all("", &format!("af: {why}\n"), code);
                        }
                    }
                }
                if recover_status_here {
                    ("", String::new())
                } else {
                    if verb != "doctor"
                        && let Some(warning) = stale
                    {
                        let _ = writeln!(io::stderr().lock(), "{warning}");
                    }
                    let legacy_start = if let (Some((kit, catalog)), Some((cwd, common, leader))) =
                        (&installed_catalog, &start_repo)
                    {
                        if !kit.matches_catalog_binary(&file) {
                            return write_all(
                                "",
                                "af: the kit changed during start; run af start again\n",
                                3,
                            );
                        }
                        if let Err((msg, code)) = start::validate_installed_start(
                            &args[1..],
                            cwd,
                            leader,
                            common,
                            catalog,
                        ) {
                            return write_all("", &format!("af: {msg}\n"), code);
                        }
                        kit.needs_legacy_start().then_some((cwd, common, leader))
                    } else {
                        None
                    };
                    if let Some((cwd, common, leader)) = legacy_start {
                        if let Err((msg, code)) = registry::auto_register_legacy(common, leader) {
                            return write_all("", &format!("af: {msg}\n"), code);
                        }
                        let relay_args = start::rewrite_legacy_c0_spec(&raw[1..], cwd, leader);
                        let status = match relay_command(&file, &argv0, &relay_args)
                            .and_then(|mut cmd| af_sandbox::spawn_with_pdeathsig(&mut cmd))
                        {
                            Ok(mut child) => {
                                drop(start_relay_lock);
                                child.wait()
                            }
                            Err(e) => {
                                drop(start_relay_lock);
                                Err(e)
                            }
                        };
                        return match status {
                            Ok(status) => {
                                use std::os::unix::process::ExitStatusExt;
                                ExitCode::from(
                                    status
                                        .code()
                                        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
                                        as u8,
                                )
                            }
                            Err(e)
                                if e.raw_os_error()
                                    == Some(rustix::io::Errno::TXTBSY.raw_os_error()) =>
                            {
                                write_all(
                                    "",
                                    "af: busy: installed kit replacement is in progress; retry the command\n",
                                    3,
                                )
                            }
                            Err(e) => write_all(
                                "",
                                &format!("af: cannot run {}: {e}\n", path.display()),
                                1,
                            ),
                        };
                    }
                    drop(start_relay_lock);
                    let error = if matches!(parse(&args), Some(Command::Status(opts)) if opts.board)
                        && af_install::self_installation().is_none()
                    {
                        match relay_board(&file, &argv0, &raw[1..]) {
                            Ok(code) => return code,
                            Err(error) => error,
                        }
                    } else if verb == "doctor" {
                        match relay_doctor(&file, &argv0, &raw[1..]) {
                            Ok(code) => return code,
                            Err(error) => error,
                        }
                    } else {
                        exec_fd(&file, &argv0, &raw[1..])
                    };
                    if error.raw_os_error() == Some(rustix::io::Errno::TXTBSY.raw_os_error()) {
                        if args[0] == "hook" {
                            return write_all(
                                &hook_no_judgement(&args),
                                "af hook: busy: installed kit replacement is in progress; no judgement made\n",
                                0,
                            );
                        }
                        return write_all(
                            "",
                            "af: busy: installed kit replacement is in progress; retry the command\n",
                            3,
                        );
                    }
                    let _ = writeln!(
                        io::stderr().lock(),
                        "af: cannot run {}: {error}",
                        path.display()
                    );
                    return ExitCode::from(1);
                }
            }
            af_install::Relay::KitTooOld {
                required,
                installed,
            } => {
                if args[0] == "hook" {
                    let _ = writeln!(
                        io::stderr().lock(),
                        "af hook: kit_too_old: installed kit lacks capability {required:?} (has {installed:?}); no judgement made"
                    );
                    return write_all(&hook_no_judgement(&args), "", 0);
                }
                let _ = writeln!(
                    io::stderr().lock(),
                    "af: kit_too_old: installed kit lacks required capability {required:?} (installed: {installed:?}) — run `af install` to upgrade"
                );
                return ExitCode::from(78);
            }
            af_install::Relay::NotFound(_) if foreign_installed_start => ("", String::new()),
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
                return write_all(&hook_no_judgement(&args), "", 0);
            }
            if verb != "doctor" && !RECOVERY.contains(&args[0].as_str()) {
                // §16 v2.10.15 R3: a clone without an installation is told the
                // team's minimum kit (read only; never a Decision input).
                let team = (word == "found")
                    .then(|| {
                        std::env::current_dir()
                            .ok()
                            .and_then(|cwd| team_min_version(&cwd))
                    })
                    .flatten()
                    .map(|v| format!("; the team requires kit >= {v} (.agent-flow/team.yaml)"))
                    .unwrap_or_default();
                let _ = writeln!(
                    io::stderr().lock(),
                    "af: installation could not be {word}: {why}{team} (only `status`, `abort` and \
                     `install` run; repair with `af install` or `af install --recover`)"
                );
                return ExitCode::from(2);
            }
        }
    } else if matches!(verb, "pause" | "resume" | "hold")
        && !is_help_request(&args)
        && !seams::disabled("relay_capability")
        && let Ok(cwd) = std::env::current_dir()
        && let Ok(common) = af_git::common_dir(&cwd)
        && let Some(leader) = af_install::target::leader_of(&common)
    {
        let layout = af_install::kitjson::Layout::new(&leader, &common);
        if let af_install::kitjson::Installed::Present(record) = af_install::kitjson::read(&layout)
        {
            let required_caps = required_relay_caps(&cwd, &args);
            if let Some(&missing) = required_caps
                .iter()
                .find(|&&cap| !record.has_capability(cap))
            {
                let installed: Vec<String> = record
                    .capabilities()
                    .into_iter()
                    .map(str::to_owned)
                    .collect();
                let _ = writeln!(
                    io::stderr().lock(),
                    "af: kit_too_old: installed kit lacks required capability {missing:?} (installed: {installed:?}) — run `af install` to upgrade"
                );
                return ExitCode::from(78);
            }
        }
    }
    drop(start_relay_lock);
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
        if args.first().is_some_and(|w| w == "abort") {
            let _ = writeln!(
                stderr,
                "af: invalid_args: invalid abort arguments: {shown:?}"
            );
        } else {
            let _ = writeln!(stderr, "af: unknown or unsupported command: {shown:?}");
        }
        let _ = writeln!(stderr, "{USAGE}");
        return ExitCode::from(2);
    };
    let mut pause_request_lock = None;
    let exit_code = match run(
        &command,
        global_all,
        raw.last().map(OsString::as_os_str),
        &mut pause_request_lock,
    ) {
        Ok((text, code)) => {
            let written = {
                let mut stdout = io::stdout().lock();
                stdout
                    .write_all(text.as_bytes())
                    .and_then(|()| stdout.flush())
            };
            let exit_code = exit_code_for_stdout_result(
                &command,
                pause_request_lock.is_some(),
                code,
                written.is_ok(),
            );
            if pause_request_lock.is_some() {
                std::process::exit(i32::from(exit_code));
            }
            ExitCode::from(exit_code)
        }
        Err((message, code)) => {
            if !message.is_empty() {
                let _ = writeln!(io::stderr().lock(), "af: {}", diagnostic(&message));
            }
            ExitCode::from(code)
        }
    };
    if matches!(
        command,
        Command::Start(_) | Command::Continue(_) | Command::Abort(_)
    ) && let Some(common) = diag::resolve_common_dir_best_effort()
    {
        diag::evict_on_write_exit(&common);
    }
    exit_code
}

fn exit_code_for_stdout_result(
    command: &Command,
    pause_request_held: bool,
    code: u8,
    write_ok: bool,
) -> u8 {
    if write_ok {
        return code;
    }
    if pause_request_held && code == 4 {
        return code;
    }
    if matches!(
        command,
        Command::Abort(_) | Command::Pause(_) | Command::Resume(_)
    ) && (code == 0 || code == 4)
    {
        return code;
    }
    1
}

/// `kit.min_version` of the leader's tracked team pin file, if it parses.
fn team_min_version(cwd: &std::path::Path) -> Option<String> {
    let common = af_git::common_dir(cwd).ok()?;
    let leader = af_install::target::leader_of(&common)?;
    let bytes = af_install::fsutil::read_regular(&leader.join(".agent-flow/team.yaml"))
        .ok()
        .flatten()?;
    let doc = af_decl::yaml::load(&bytes, "team.yaml", 0).ok()?.to_json();
    let min = doc.get("kit")?.get("min_version")?.as_str()?;
    (af_core::secret::secret_shaped(min).is_none() && min.len() <= 64).then(|| min.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn x47_grade_d_pin_verbs_refuse_when_run_pin_is_missing_or_invalid() {
        use af_sandbox::cgroup::{GRADE_D, SCOPE_SCHEMA, ScopeJson, read_scope_json};
        use std::time::{SystemTime, UNIX_EPOCH};

        const RUN: &str = "0194b8c0-1234-7000-8000-000000000047";
        if std::env::var("AF_RUN").as_deref() == Ok(RUN) {
            let common = af_git::common_dir(&std::env::current_dir().unwrap()).unwrap();
            assert_eq!(
                principal::caller_scope(Some(&common), Some(RUN)),
                principal::CallerScope::Run(RUN.to_owned())
            );
            for args in [
                ["skill", "attach", "house-rules"],
                ["stack", "set", "default"],
            ] {
                let (code, text) = gate_pin_verb(&args.map(str::to_owned), || {
                    principal::classify_scope_detail(None, None)
                })
                .unwrap();
                assert_eq!(code, 2);
                assert!(text.starts_with("forbidden_in_leaf:"), "{text}");
            }
            return;
        }
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo = std::env::temp_dir().join(format!("af-x47-pin-{suffix}"));
        let common = repo.join(".git");
        std::fs::create_dir_all(common.join("objects")).unwrap();
        std::fs::write(common.join("HEAD"), b"ref: refs/heads/main\n").unwrap();
        std::fs::create_dir_all(common.join("agent-flow")).unwrap();
        let dir = crate::store::RunDir::create(&common, RUN).unwrap();
        let lock = dir.lock().unwrap();
        let run_dir = common.join("agent-flow/runs").join(RUN);
        let cfg = ScopeJson {
            schema: SCOPE_SCHEMA,
            grade: GRADE_D.to_owned(),
            delegated: false,
            root: common.join("scope"),
            state_root: Some(common.join("state")),
            path_env: None,
        };
        dir.write_sidecar(&lock, "scope.json", &serde_json::to_vec(&cfg).unwrap())
            .unwrap();
        drop(lock);
        assert_eq!(read_scope_json(&run_dir).unwrap(), Some(cfg));
        let assert_refusal = || {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::x47_grade_d_pin_verbs_refuse_when_run_pin_is_missing_or_invalid",
                ])
                .current_dir(&repo)
                .env("AF_SCOPE_LEAF", "worker-1")
                .env("AF_RUN", RUN)
                .env("AGENT_FLOW_STATE_ROOT", common.join("state"))
                .env_remove("AF_TEST_DISABLE")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert!(
                result.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{stderr}"
            );
        };
        assert_refusal();

        let renamed = common.join("displaced-pin");
        std::fs::rename(run_dir.join("scope.json"), &renamed).unwrap();
        assert!(read_scope_json(&run_dir).unwrap().is_none());
        assert_refusal();

        std::fs::create_dir(run_dir.join("scope.json")).unwrap();
        let invalid = read_scope_json(&run_dir).unwrap_err();
        assert_eq!(invalid.kind(), io::ErrorKind::InvalidData);
        assert!(
            invalid.to_string().contains("not a regular file"),
            "{invalid}"
        );
        assert_refusal();
        assert!(run_dir.join("scope.json").is_dir());
        std::fs::remove_dir(run_dir.join("scope.json")).unwrap();
        std::fs::write(run_dir.join("scope.json"), b"{corrupt-pin").unwrap();
        assert!(read_scope_json(&run_dir).is_err());
        assert_refusal();
        std::fs::remove_dir_all(repo).unwrap();
    }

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
        assert!(matches!(
            parse(&words(&["status"])),
            Some(Command::Status(_))
        ));
        assert!(!relayable(&words(&["install"])));
        assert!(!relayable(&words(&["run", "install"])));
        assert!(!relayable(&words(&["--version"])));
        assert!(relayable(&words(&["status"])));
        assert!(relayable(&words(&["doctor"])));
        assert!(relayable(&words(&["doctor", "--refresh"])));
        assert!(!relayable(&words(&["doctor", "--all"])));
        assert!(!relayable(&words(&["doctor", "--seam-selftest"])));
        assert!(relayable(&words(&["frobnicate"])));
        assert!(relayable(&words(&["sandbox", "probe"])));
        assert!(KNOWN.contains(&"sandbox"));
        assert!(KNOWN.contains(&"scope"));
        assert!(!relayable(&words(&["scope", "init"])));
        assert!(!relayable(&words(&["work"])));
        assert!(!relayable(&words(&["abort"])));
        assert!(!relayable(&words(&["reconcile"])));
        assert!(!relayable(&words(&["pause"])));
        assert!(!relayable(&words(&["resume"])));
        assert!(!relayable(&words(&["hold"])));
        assert!(KNOWN.contains(&"work"));
        assert!(KNOWN.contains(&"pause"));
        assert!(KNOWN.contains(&"resume"));
        assert!(KNOWN.contains(&"hold"));
        assert!(matches!(
            parse(&words(&["scope", "init"])),
            Some(Command::Scope(_))
        ));
        let hooks = &af_install::claude::HOOKS_WITH_PROMPT_CONTEXT;
        assert_eq!(HOOK_NAMES.len(), hooks.len());
        for (name, hook) in HOOK_NAMES.iter().zip(hooks.iter()) {
            assert_eq!(*name, hook.name);
        }
        for verb in af_boundary::LIFECYCLE_EXEMPT {
            assert!(KNOWN.contains(&verb));
        }
    }

    #[test]
    fn legacy_relay_refuses_execution_after_a_hold_even_when_cleared() {
        let active_hold = control::HoldSet {
            r#gen: 1,
            mode: "pause".into(),
            by: "human".into(),
        };
        for verb in ["status", "start", "continue", "run-tasks", "hook"] {
            assert_eq!(legacy_relay_status_policy(verb, Ok(None)), Ok(false));
            assert_eq!(
                legacy_relay_status_policy(verb, Ok(Some(control::ControlState::default()))),
                Ok(false)
            );
        }
        for active_hold in [Some(active_hold), None] {
            let mut state = control::ControlState::default();
            state.active_hold = active_hold;
            state.latest_hold_gen = 1;
            assert_eq!(
                legacy_relay_status_policy("status", Ok(Some(state.clone()))),
                Ok(true)
            );
            for verb in ["start", "continue", "run-tasks", "hook"] {
                let (why, code) =
                    legacy_relay_status_policy(verb, Ok(Some(state.clone()))).unwrap_err();
                assert_eq!(code, 78, "{verb}");
                assert!(why.starts_with("kit_too_old:"), "{why}");
            }
        }
    }

    #[test]
    fn the_success_receipt_follows_only_an_rc_0_status_line() {
        let text = "{}\nstatus_json: {\"run\":\"r1\"}\nnext_command: af continue\n".to_owned();
        let with = with_receipt("continue", text.clone(), 0);
        let last = with.lines().last().unwrap();
        let body: serde_json::Value =
            serde_json::from_str(last.strip_prefix("continue_receipt: ").unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"schema": 1, "verb": "continue", "run": "r1", "exit": 0})
        );
        assert_eq!(with_receipt("continue", text.clone(), 2), text);
        assert_eq!(with_receipt("status", "{}\n".to_owned(), 0), "{}\n");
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

    #[test]
    fn pin_verb_gate_table() {
        use principal::ScopeClass;

        let write_cases: &[&[&str]] = &[
            &["skill"],
            &["skill", "attach", "s1", "--node", "work"],
            &["skill", "attach", "s1", "--node", "work", "--dry-run"],
            &["skill", "detach", "s1", "--node", "work"],
            &["skill", "detach", "s1", "--node", "work", "--dry-run"],
            &["skill", "add", ".agent-flow/local-skills/s1"],
            &["skill", "add", ".agent-flow/local-skills/s1", "--dry-run"],
            &["skill", "add", "s1@src"],
            &["skill", "add", "s1@src", "--dry-run"],
            &["skill", "apply"],
            &["skill", "apply", "--dry-run"],
            &["skill", "remove", "s1"],
            &["skill", "remove", "s1", "--dry-run"],
            &[
                "skill", "source", "add", "src", "--kind", "path", "--url", "../src",
            ],
            &[
                "skill",
                "source",
                "add",
                "src",
                "--kind",
                "path",
                "--url",
                "../src",
                "--dry-run",
            ],
            &["skill", "source", "remove", "src"],
            &["skill", "source", "remove", "src", "--dry-run"],
            &["skill", "sync"],
            &["skill", "sync", "--dry-run"],
            &["skill", "update", "--all"],
            &["skill", "update", "--all", "--dry-run"],
            &["stack", "confirm", "--select", "rust"],
            &["stack", "confirm", "--select", "rust", "--dry-run"],
            &["stack", "set", "api", "--profile", "rust", "--root", "."],
            &[
                "stack",
                "set",
                "api",
                "--profile",
                "rust",
                "--root",
                ".",
                "--dry-run",
            ],
            &["stack", "remove", "api"],
            &["stack", "remove", "api", "--dry-run"],
            &["stack", "apply"],
            &["stack", "apply", "--dry-run"],
        ];

        let in_scope_classes = [
            (ScopeClass::RoleScope, "forbidden_role:"),
            (ScopeClass::WorkerLeaf, "forbidden_in_leaf:"),
            (ScopeClass::ControlOrTaskLeaf, "forbidden_in_leaf:"),
            (ScopeClass::StartScope, "forbidden_in_leaf:"),
            (ScopeClass::Error, "forbidden_in_leaf:"),
        ];

        for raw in write_cases {
            let argv = words(raw);
            assert!(
                gate_pin_verb(&argv, || (ScopeClass::Outside, None)).is_none(),
                "Outside must allow write verb {raw:?}"
            );
            for (scope, prefix) in in_scope_classes {
                let res = gate_pin_verb(&argv, || (scope, None));
                let Some((code, msg)) = res else {
                    panic!("expected refusal for {raw:?} in {scope:?}");
                };
                assert_eq!(code, 2, "{raw:?} in {scope:?}");
                assert!(
                    msg.starts_with(prefix),
                    "expected {prefix:?} for {raw:?} in {scope:?}, got {msg:?}"
                );
                if scope == ScopeClass::Error {
                    assert!(
                        msg.contains("scope classification failed"),
                        "Error message must explain scope failure: {msg:?}"
                    );
                }
            }
        }

        let read_and_help_cases: &[&[&str]] = &[
            &["skill", "list"],
            &["skill", "list", "--json"],
            &["skill", "show", "s1"],
            &["skill", "check"],
            &["skill", "search", "term"],
            &["skill", "source", "list"],
            &["skill", "completion", "bash"],
            &["skill", "mcp", "--run", ID],
            &["skill", "mcp", "--pin-manifest", "/tmp/pin.json"],
            &["stack", "list"],
            &["stack", "check"],
            &["stack", "detect"],
            &["help"],
            &["--help"],
            &["-h"],
            &["help", "skill"],
            &["help", "stack"],
            &["skill", "help"],
            &["skill", "--help"],
            &["skill", "-h"],
            &["skill", "apply", "--help"],
            &["skill", "attach", "-h"],
            &["skill", "source", "add", "--help"],
            &["skill", "source", "help"],
            &["skill", "show", "help"],
            &["skill", "search", "help"],
            &["stack", "help"],
            &["stack", "--help"],
            &["stack", "-h"],
            &["stack", "set", "--help"],
            &["stack", "confirm", "--help"],
            &["stack", "detect", "--help"],
            &["status"],
            &["continue"],
            &["abort"],
        ];

        let all_classes = [
            ScopeClass::Outside,
            ScopeClass::RoleScope,
            ScopeClass::WorkerLeaf,
            ScopeClass::ControlOrTaskLeaf,
            ScopeClass::StartScope,
            ScopeClass::Error,
        ];

        for raw in read_and_help_cases {
            let argv = words(raw);
            for scope in all_classes {
                assert_eq!(
                    gate_pin_verb(&argv, || (scope, None)),
                    None,
                    "read/help/other verb {raw:?} must be allowed in {scope:?}"
                );
            }
        }

        // Global `--project`, operand `"help"`, and flag value `-h` MUST NOT bypass the pin-verb gate!
        for bypass_attempt in [
            &["--project", "p1", "skill", "apply"][..],
            &[
                "--project=p1",
                "stack",
                "set",
                "api",
                "--profile",
                "rust",
                "--root",
                ".",
            ][..],
            &["--project", "p1", "skill"][..],
            &["skill", "add", "help"][..],
            &["skill", "remove", "help"][..],
            &["skill", "source", "remove", "help"][..],
            &["stack", "confirm", "help"][..],
            &["stack", "remove", "help"][..],
            &[
                "skill", "source", "add", "x", "--kind", "path", "--url", "-h",
            ][..],
            &[
                "stack",
                "set",
                "default",
                "--profile",
                "fixture",
                "--root",
                "--project=x",
                "--provision-root",
                "-h",
                "--gates-always",
            ][..],
            &[
                "skill",
                "add",
                "s1@src",
                "--path",
                "--project=x",
                "--node",
                "-h",
            ][..],
        ] {
            let argv = words(bypass_attempt);
            let res = gate_pin_verb(&argv, || (ScopeClass::WorkerLeaf, None));
            assert!(
                matches!(res, Some((2, ref msg)) if msg.starts_with("forbidden_in_leaf:")),
                "{bypass_attempt:?} -> {res:?}"
            );
            assert!(!is_help_request(&argv), "{bypass_attempt:?}");
        }

        // All valid help requests must run locally (`!relayable`) and match raw `is_help_request`.
        for h in [
            &["help"][..],
            &["--help"][..],
            &["-h"][..],
            &["skill", "--help"][..],
            &["skill", "apply", "--help"][..],
            &["skill", "source", "help"][..],
            &["stack", "--help"][..],
            &["stack", "set", "--help"][..],
            &["stack", "confirm", "--help"][..],
        ] {
            let argv = words(h);
            assert!(is_help_request(&argv), "{h:?}");
            assert!(!relayable(&argv), "help command must not relay: {h:?}");
            assert_eq!(pin_write_verb_label(&argv), None, "{h:?}");
        }

        // Invariant: `pin_write_verb_label` NEVER exempts a `skill`/`stack` argv as help unless
        // `is_help_request(raw_args) && !relayable(raw_args)` also holds.
        for raw in read_and_help_cases {
            let argv = words(raw);
            if matches!(argv.first().map(String::as_str), Some("skill" | "stack")) {
                assert_eq!(pin_write_verb_label(&argv), None);
                if is_help_request(&argv) {
                    assert!(!relayable(&argv), "{raw:?}");
                }
            }
        }

        // Top-level & nested help routes cleanly to usage text with rc 0.
        for (argv, expected) in [
            (&["help"][..], USAGE),
            (&["--help"][..], USAGE),
            (&["-h"][..], USAGE),
            (&["skill", "--help"][..], skill_cmd::USAGE),
            (&["skill", "apply", "--help"][..], skill_cmd::USAGE),
            (&["skill", "source", "add", "-h"][..], skill_cmd::USAGE),
            (&["stack", "--help"][..], stack_staging::USAGE),
            (&["stack", "set", "--help"][..], stack_staging::USAGE),
            (&["stack", "detect", "--help"][..], stack_staging::USAGE),
        ] {
            let cmd = parse(&words(argv)).expect("help command must parse");
            let (out, code) = run(&cmd, false, None, &mut None).expect("help command must succeed");
            assert_eq!(code, 0, "{argv:?}");
            assert_eq!(out, format!("{expected}\n"), "{argv:?}");
        }
        assert!(USAGE.contains(
            "af status [--run <uuidv7>] [--worktree <int-<run>|path>] [--summary] | af status --board [--run <uuidv7>]"
        ));
        assert!(USAGE.contains(
            "af decision answer (<id> | --id <id>) --worktree <int-<run>|path> [--run <uuidv7>] (--option <n> [--text <answer> | --if-unanswered] | --text <answer> | --text-stdin)"
        ));
        assert!(matches!(
            parse(&words(&[
                "status",
                "--run",
                ID,
                "--worktree",
                "/abs/ws",
                "--summary"
            ])),
            Some(Command::Status(_))
        ));
        assert!(matches!(
            parse(&words(&[
                "decision",
                "answer",
                "--id",
                "d1",
                "--worktree",
                "/abs/ws",
                "--run",
                ID,
                "--option",
                "1",
                "--text",
                "note"
            ])),
            Some(Command::Recorder(_))
        ));
        assert!(!relayable(&words(&[
            "cancel", "--run", "r1", "--task", "t1"
        ])));
        assert!(!relayable(&words(&["cancel", "--run", "r1", "--task=t1"])));
        assert!(relayable(&words(&["cancel", "--run", "r1"])));
        assert!(!relayable(&words(&["skill", "mcp", "--run", ID])));
        assert!(!relayable(&words(&[
            "skill",
            "mcp",
            "--pin-manifest",
            "/tmp/pin.json"
        ])));
    }

    #[test]
    fn pause_and_resume_preserve_0_and_4_on_stdout_write_error() {
        for cmd in [
            Command::Pause(lifecycle::PauseOpts::default()),
            Command::Resume(lifecycle::ResumeOpts::default()),
            Command::Abort(lifecycle::AbortOpts::default()),
        ] {
            assert_eq!(exit_code_for_stdout_result(&cmd, false, 0, false), 0);
            assert_eq!(exit_code_for_stdout_result(&cmd, false, 4, false), 4);
            assert_eq!(exit_code_for_stdout_result(&cmd, false, 2, false), 1);
            assert_eq!(exit_code_for_stdout_result(&cmd, false, 0, true), 0);
        }
        assert_eq!(
            exit_code_for_stdout_result(&Command::Version, false, 0, false),
            1
        );
    }

    #[test]
    fn start_exec_arg_requires_afdesk_3_capability() {
        let cwd = std::env::temp_dir();
        assert_eq!(
            required_relay_caps(&cwd, &words(&["start", "--composition", "bugfix@1"])),
            vec!["afdesk/1"]
        );
        assert_eq!(
            required_relay_caps(
                &cwd,
                &words(&[
                    "start",
                    "--composition",
                    "bugfix@1",
                    "--title",
                    "--exec-arg"
                ])
            ),
            vec!["afdesk/1"]
        );
        assert_eq!(
            required_relay_caps(
                &cwd,
                &words(&[
                    "start",
                    "--composition",
                    "bugfix@1",
                    "--exec-arg",
                    "--model"
                ])
            ),
            vec!["afdesk/1", "afdesk/3"]
        );
        assert_eq!(
            required_relay_caps(
                &cwd,
                &words(&["start", "--composition", "bugfix@1", "--exec-arg=--model"])
            ),
            vec!["afdesk/1", "afdesk/3"]
        );
        assert_eq!(
            required_relay_caps(&cwd, &words(&["merge"])),
            vec!["afdesk/1", "afdesk/3"]
        );
    }

    #[test]
    fn pause_resume_and_hold_require_afdesk_2_capability() {
        let cwd = Path::new(".");
        for verb in ["pause", "resume", "hold"] {
            assert_eq!(
                required_relay_caps(
                    cwd,
                    &words(&[verb, "--run", "0192f3a4-5b6c-7000-8000-000000000001"])
                ),
                vec!["afdesk/1", "afdesk/2"],
                "{verb}"
            );
        }
        assert_eq!(
            required_relay_caps(
                cwd,
                &words(&["start", "--composition", "bugfix@1", "--host", "desk"])
            ),
            vec!["afdesk/1", "afdesk/2"]
        );
    }

    #[test]
    fn role_verb_gate_restricts_pm_and_orchestrator_from_cgroup_role() {
        let words = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        for allowed in [
            &["status"][..],
            &["status", "--board"][..],
            &["--project", "p1", "status"][..],
            &["start", "--origin", "x"][..],
            &["composition", "list", "--routing"][..],
            &["kit", "assets", "--list"][..],
        ] {
            assert_eq!(
                gate_role_verb(&words(allowed), || Ok(Some("pm".to_owned()))),
                None
            );
        }
        for forbidden in [
            &["abort", "--run", "r1"][..],
            &["pause", "--run", "r1"][..],
            &["resume", "--run", "r1"][..],
            &["approve", "--run", "r1"][..],
            &["merge", "--run", "r1"][..],
            &["hold"][..],
            &["continue", "--run", "r1"][..],
            &["cancel", "--run", "r1"][..],
            &["scope", "end", "--role", "pm", "--project", "p1"][..],
            &["doctor"][..],
            &["reconcile"][..],
            &["--project", "p1", "abort", "--run", "r1"][..],
            &["skill"][..],
            &["kit", "install"][..],
            &["composition", "list"][..],
        ] {
            let err = gate_role_verb(&words(forbidden), || Ok(Some("pm".to_owned())))
                .expect("pm verb must be blocked");
            assert_eq!(err.0, 2);
            assert!(err.1.contains("forbidden_role:"));
        }
        assert_eq!(
            gate_role_verb(&words(&["status", "--board"]), || {
                Ok(Some("orchestrator".to_owned()))
            }),
            None
        );
        let orch_start = gate_role_verb(&words(&["start", "--origin", "x"]), || {
            Ok(Some("orchestrator".to_owned()))
        })
        .expect("orchestrator cannot start");
        assert_eq!(orch_start.0, 2);
        assert!(orch_start.1.contains("forbidden_role:"));
        assert_eq!(gate_role_verb(&words(&["pause"]), || Ok(None)), None);
        let read_err = gate_role_verb(&words(&["abort"]), || {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "proc"))
        })
        .expect("procfs read error must fail closed");
        assert_eq!(read_err.0, 2);
        assert!(read_err.1.contains("forbidden_role:"));
    }
}
