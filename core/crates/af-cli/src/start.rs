//! `af start` (design §6 `start`, §7.1 "start가 1회 하는 것", §5 pins; R15
//! r1 §2.3 선택 순서·V30·W-P1–W-P5; multi r1 ws 생성 규칙; §20.2 PR 9).
//!
//! One pass, two phases. The **read phase** reads every input once — the
//! team pin and the personal and staged declarations (strict, G-P15), the
//! detection proposal, the profile, the repository configuration, the
//! registered worktrees and the leader's three axes — and builds the whole
//! genesis ledger in memory (sealed record by record, so the common secret
//! check runs before anything exists). Every refusal happens there and
//! writes nothing (#81). The **write phase** runs under the repository's
//! `worktree-create.lock`: it undoes interrupted starts, re-checks the
//! adoption, journals every effect before taking it (`journal`), creates
//! the int ws in the central root with `git worktree add -b int-<run>
//! --no-track <path> <base_oid>` (#142), seals the
//! genesis with the checkout identity, writes the SPEC through directory
//! fds, the run directory (lock, secret, bundle copy, ledger) and finally
//! the claim; a failure undoes exactly what the journal names (a reused
//! checkout is never removed).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use af_boundary::PROTECTED_BRANCHES;
use af_core::detect::{Confidence, Report};
use af_decl::profile::{Resolved, gate_is_required, required_gate_count};
use af_decl::schema::Cx;
use af_decl::stacks::{self, LocalStacks, Stack};
use af_decl::staging::{self, Kind};
use af_decl::{DeclError, team, yaml};
use af_install::kitjson::{Installed, KitRecord};
use serde_json::{Map, Value, json};

use crate::gitctl::{self, Ctl};
use crate::journal::{self, Journal};
use crate::observe;
use crate::principal::{self, Principal};
use crate::store::RunDir;
use crate::{VERSION, claim, decl, project, stack};

pub const USAGE: &str = "usage: af start (--composition <id>[@<version>] [--route <file>] | \
                         --flow <id>@<version> --reason <text>) [--spec <file>] [--selected-input <path>]… \
                         [--profile <id>[:<root>]] [--model worker=<name>] [--effort worker=<level>] [--allow-dirty] \
                         [--reuse-existing-worktree] [--no-approval] [--budget <USD>] [--managed] \
                         [--request-id <uuid>] [--origin <origin>] [--title <text>] [--provider <id>] \
                         [--exec-arg <arg>]… [<task>]";

pub const RENDER_FORMAT: &str = af_core::render::RENDER_FORMAT;
const LOADER_FORMAT: &str = af_core::graph::LOADER_FORMAT;
const TASK: &str = "t1";
/// The session attempt's task id of a run whose graph fans out (proposal
/// parallel-fanout §3.2, unit brief P1).
const SESSION_TASK_PARALLEL: &str = "_run";

#[derive(Debug, Default)]
pub struct Options {
    composition: Option<String>,
    /// Proposal work-type-router §3.1: the agent's `route.json` (its choice
    /// of `--composition`, recorded as advice only).
    route: Option<String>,
    /// Auto-assembly (proposal auto-assemble §3): `--flow <id>@<v> --reason
    /// <text>` is `--composition <flow>` with an in-memory route record
    /// `{schema 1, choice: flow, considered: [], reason, supersedes: null}`.
    /// `composition` then holds the flow.
    flow: Option<String>,
    reason: Option<String>,
    spec: Option<String>,
    selected_paths: Vec<String>,
    selected_inputs: Vec<crate::selected_inputs::Snapshot>,
    pub(crate) profile: Option<String>,
    models: Vec<String>,
    efforts: Vec<String>,
    budget: Option<f64>,
    allow_dirty: bool,
    reuse: bool,
    no_approval: bool,
    /// §35 6 (H1): the scenario harness pins `run.created.principal: harness`.
    harness: bool,
    managed: bool,
    /// M0 K7 (CONTRACTS.md §3.4): idempotent request UUID, origin tag, title, provider.
    request_id: Option<String>,
    origin: Option<String>,
    title: Option<String>,
    provider: Option<String>,
    pub(crate) host: Option<String>,
    task: Option<String>,
    start_args: Vec<String>,
    pub(crate) exec_args: Vec<String>,
}

pub fn parse(args: &[String]) -> Result<Options, String> {
    parse_with_start_args(args).map(|(opts, _)| opts)
}

pub fn takes_value(arg: &str) -> bool {
    matches!(
        arg,
        "--composition"
            | "--route"
            | "--flow"
            | "--reason"
            | "--spec"
            | "--selected-input"
            | "--profile"
            | "--model"
            | "--effort"
            | "--budget"
            | "--request-id"
            | "--origin"
            | "--title"
            | "--provider"
            | "--host"
            | "--exec-arg"
    )
}

fn parse_with_start_args(args: &[String]) -> Result<(Options, Vec<String>), String> {
    let mut start_args = Vec::new();
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let flag_index = args.len() - it.len() - 1;
        let mut value = |flag: &str| -> Result<String, String> {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match arg.as_str() {
            "--managed" if !o.managed => o.managed = true,
            "--composition" if o.composition.is_none() => o.composition = Some(value(arg)?),
            "--route" if o.route.is_none() => o.route = Some(value(arg)?),
            "--flow" if o.flow.is_none() => o.flow = Some(value(arg)?),
            "--reason" if o.reason.is_none() => o.reason = Some(value(arg)?),
            "--selected-input" => o.selected_paths.push(value(arg)?),
            "--spec" if o.spec.is_none() => o.spec = Some(value(arg)?),
            "--profile" if o.profile.is_none() => o.profile = Some(value(arg)?),
            "--model" => o.models.push(value(arg)?),
            "--effort" => o.efforts.push(value(arg)?),
            "--budget" if o.budget.is_none() => {
                let raw = value(arg)?;
                o.budget =
                    Some(usd_number(&raw).ok_or_else(|| {
                        "--budget needs a finite nonnegative USD amount".to_owned()
                    })?);
            }
            "--allow-dirty" if !o.allow_dirty => o.allow_dirty = true,
            "--reuse-existing-worktree" if !o.reuse => o.reuse = true,
            "--no-approval" if !o.no_approval && !o.harness => o.no_approval = true,
            "--harness" if !o.harness && !o.no_approval => o.harness = true,
            "--request-id" if o.request_id.is_none() => o.request_id = Some(value(arg)?),
            "--origin" if o.origin.is_none() => o.origin = Some(value(arg)?),
            "--title" if o.title.is_none() => o.title = Some(value(arg)?),
            "--provider" if o.provider.is_none() => o.provider = Some(value(arg)?),
            "--host" if o.host.is_none() => o.host = Some(value(arg)?),
            "--exec-arg" => o.exec_args.push(value(arg)?),
            _ if arg.starts_with("--exec-arg=") => {
                o.exec_args.push(arg["--exec-arg=".len()..].to_owned());
            }
            task if it.as_slice().is_empty() && !task.trim_start().starts_with('-') => {
                o.task = Some(task.to_owned());
            }
            _ => return Err("unexpected argument".to_owned()),
        }
        if !matches!(arg.as_str(), "--request-id" | "--origin" | "--host") {
            start_args.extend_from_slice(&args[flag_index..args.len() - it.len()]);
        }
    }
    if o.flow.is_some() || o.reason.is_some() {
        if o.flow.is_none() || o.reason.is_none() {
            return Err("--flow and --reason are given together".to_owned());
        }
        if o.composition.is_some() || o.route.is_some() {
            return Err("--flow with --reason replaces --composition and --route".to_owned());
        }
        o.composition = o.flow.clone();
    }
    Ok((o, start_args))
}

fn usd_number(raw: &str) -> Option<f64> {
    let usd = raw.parse::<f64>().ok()?;
    af_core::budget::cap_micros(usd).map(|_| usd)
}

/// Apply only new-run lowering constraints; no runtime policy mutation.
fn pin_controller_budget(opts: &Options, limits: &mut af_core::policy::Limits) -> R<Option<f64>> {
    let Some(budget) = limits.controller_budget.as_mut() else {
        return if opts.budget.is_some() {
            Err(refuse(
                "budget_configuration",
                "--budget requires an explicit policy_envelope.controller_budget with run_usd and call_usd; nothing was written",
            ))
        } else {
            Ok(None)
        };
    };
    if let Some(requested) = opts.budget {
        budget.run_usd = budget.run_usd.min(requested);
    }
    if let Some(raw) = std::env::var_os("AF_JOB_BUDGET_USD") {
        let amount = raw.to_str().and_then(usd_number).ok_or_else(|| {
            refuse(
                "budget_configuration",
                "AF_JOB_BUDGET_USD must be a finite nonnegative USD ceiling; nothing was written",
            )
        })?;
        budget.job_ceiling_usd = Some(amount);
        budget.run_usd = budget.run_usd.min(amount);
    }
    Ok(opts.budget.filter(|requested| *requested > budget.run_usd))
}

/// A refusal: rc, stable code, one-line message and extra report keys.
#[derive(Debug)]
pub struct Refusal {
    pub rc: u8,
    pub code: &'static str,
    pub message: String,
    pub extra: Map<String, Value>,
}

fn refuse(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal {
        rc: 2,
        code,
        message: message.into(),
        extra: Map::new(),
    }
}

fn fail(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal {
        rc: 1,
        code,
        message: message.into(),
        extra: Map::new(),
    }
}

fn validate_start_fields(opts: &mut Options, check_reason_and_models: bool) -> R<()> {
    if let Some(req_id) = opts.request_id.take() {
        let Some(canon) = crate::control::canonicalize_uuid(&req_id) else {
            return Err(refuse(
                "invalid_request_id",
                format!(
                    "--request-id {req_id:?} is not a valid RFC 9562 36-char UUID — nothing was recorded"
                ),
            ));
        };
        opts.request_id = Some(canon);
    }
    validate_text_args_step0(opts)?;
    let text_fields = [
        (
            "--reason",
            opts.reason.as_deref().filter(|_| check_reason_and_models),
        ),
        ("--origin", opts.origin.as_deref()),
        ("--flow", opts.flow.as_deref()),
        ("--composition", opts.composition.as_deref()),
        ("--profile", opts.profile.as_deref()),
        ("--spec", opts.spec.as_deref()),
        ("--route", opts.route.as_deref()),
        ("--host", opts.host.as_deref()),
    ];
    for (flag, val) in text_fields {
        if let Some(text) = val
            && af_core::secret::secret_shaped(text).is_some()
        {
            return Err(refuse(
                "secret_shaped",
                format!("{flag} is secret-shaped — nothing was recorded"),
            ));
        }
    }
    if check_reason_and_models
        && opts
            .models
            .iter()
            .any(|model| af_core::secret::secret_shaped(model).is_some())
    {
        return Err(refuse(
            "secret_shaped",
            "--model is secret-shaped — nothing was recorded",
        ));
    }
    if check_reason_and_models
        && opts
            .efforts
            .iter()
            .any(|effort| af_core::secret::secret_shaped(effort).is_some())
    {
        return Err(refuse(
            "secret_shaped",
            "--effort is secret-shaped — nothing was recorded",
        ));
    }
    Ok(())
}

pub(crate) fn validate_legacy_relay(args: &[String]) -> R<()> {
    let mut opts = parse(args).map_err(|e| refuse("invalid_args", e))?;
    let request_form = opts.request_id.is_some() || opts.origin.is_some();
    validate_start_fields(&mut opts, request_form).map_err(|mut refusal| {
        scrub_report(&mut refusal);
        refusal
    })
}

fn decl_refusal(e: DeclError) -> Refusal {
    refuse("declaration", e.to_string())
}

fn route_refusal(r: crate::routing::Refused) -> Refusal {
    let mut refusal = refuse(r.code, r.message);
    refusal.extra = r.extra;
    refusal
}

#[derive(Debug)]
enum StartInputError {
    Missing(Refusal),
    Invalid(Refusal),
}

impl StartInputError {
    fn read(error: io::Error, refusal: impl FnOnce(String) -> Refusal) -> Self {
        let kind = error.kind();
        let refusal = refusal(error.to_string());
        if kind == io::ErrorKind::NotFound {
            Self::Missing(refusal)
        } else {
            Self::Invalid(refusal)
        }
    }
}

impl From<Refusal> for StartInputError {
    fn from(refusal: Refusal) -> Self {
        Self::Invalid(refusal)
    }
}

impl From<StartInputError> for Refusal {
    fn from(error: StartInputError) -> Self {
        match error {
            StartInputError::Missing(refusal) | StartInputError::Invalid(refusal) => refusal,
        }
    }
}

/// `--route <file>` (proposal work-type-router §3.1·§3.4): the file read once
/// (at most 64 KiB) and checked against the kit routing table.
fn read_route_at(
    opened: Option<&OpenedStartCheckout>,
    cwd: &Path,
    path: &str,
    ids: &[String],
) -> Result<Value, StartInputError> {
    const MAX: u64 = 64 * 1024;
    let full = cwd.join(path);
    let invalid = |why: String| refuse("route_invalid", format!("--route {path}: {why}"));
    let file = open_start_input(opened, &full).map_err(|e| StartInputError::read(e, invalid))?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(invalid("not a regular file".into()).into());
    }
    let mut bytes = Vec::new();
    file.take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| invalid(e.to_string()))?;
    if bytes.len() as u64 > MAX {
        return Err(invalid(format!("larger than {MAX} bytes")).into());
    }
    crate::routing::read(&format!("--route {path}"), &bytes, ids)
        .map_err(|error| route_refusal(error).into())
}

/// `--flow <id>@<v> --reason <text>`: the route record `start` builds itself,
/// checked by the same path as a `--route` file (closed shape, 512-byte
/// reason, routing table, secret check at append).
fn flow_route(flow: &str, reason: &str, ids: &[String]) -> R<Value> {
    let doc = json!({
        "schema": 1,
        "choice": flow,
        "considered": [],
        "reason": reason,
        "supersedes": null,
    });
    crate::routing::read("--flow/--reason", doc.to_string().as_bytes(), ids).map_err(route_refusal)
}

/// The C0 spec path: the one file a start may exempt from its dirty check.
const C0_SPEC: &str = ".agent-flow/spec.md";
/// The most bytes of an exempt spec the start reads (a larger one is not
/// exempt: `dirty_leader`). The snapshot hashes any size by streaming.
const SPEC_EXEMPT_MAX: u64 = 1024 * 1024;

/// This start as a command (argv words), rebuilt from the parsed options
/// (never from the raw words, which cannot tell a flag from a value that looks
/// like one): `af start --flow <flow> --reason <r>` — or `--composition <c>
/// [--route <r>]` when the start did not use `--flow` — and then every other
/// option given, in a fixed order. `flow` replaces the `--flow` value (a string,
/// or the `{"answer_of": key}` object an agent fills). `None` when the start
/// has neither flow nor composition, or when any string word is secret-shaped:
/// the refusal is printed before the genesis secret check, so it must not echo
/// a credential.
fn start_command(opts: &Options, flow: Option<Value>) -> Option<Vec<Value>> {
    let mut words: Vec<Value> = vec![json!("af"), json!("start")];
    match (&opts.flow, &opts.reason, &opts.composition) {
        (Some(own), Some(reason), _) => {
            words.extend([
                json!("--flow"),
                flow.unwrap_or_else(|| json!(own)),
                json!("--reason"),
                json!(reason),
            ]);
        }
        (None, _, Some(composition)) => {
            words.extend([json!("--composition"), json!(composition)]);
            if let Some(route) = &opts.route {
                words.extend([json!("--route"), json!(route)]);
            }
        }
        _ => return None,
    }
    let mut pair = |flag: &str, value: &str| words.extend([json!(flag), json!(value)]);
    if let Some(spec) = &opts.spec {
        pair("--spec", spec);
    }
    for path in &opts.selected_paths {
        pair("--selected-input", path);
    }
    if let Some(profile) = &opts.profile {
        pair("--profile", profile);
    }
    for model in &opts.models {
        pair("--model", model);
    }
    for effort in &opts.efforts {
        pair("--effort", effort);
    }
    for exec_arg in &opts.exec_args {
        pair("--exec-arg", exec_arg);
    }
    if let Some(budget) = opts.budget {
        pair("--budget", &budget.to_string());
    }
    for (on, flag) in [
        (opts.allow_dirty, "--allow-dirty"),
        (opts.reuse, "--reuse-existing-worktree"),
        (opts.no_approval, "--no-approval"),
        (opts.harness, "--harness"),
        (opts.managed, "--managed"),
    ] {
        if on {
            words.push(json!(flag));
        }
    }
    if let Some(task) = &opts.task {
        words.extend([json!("--request-id"), json!(opts.request_id.as_ref()?)]);
        for (flag, value) in [
            ("--origin", &opts.origin),
            ("--host", &opts.host),
            ("--title", &opts.title),
            ("--provider", &opts.provider),
        ] {
            if let Some(value) = value {
                words.extend([json!(flag), json!(value)]);
            }
        }
        words.push(json!(task));
    }
    words
        .iter()
        .filter_map(Value::as_str)
        .all(|w| af_core::secret::secret_shaped(w).is_none())
        .then_some(words)
}

/// A team-pin refusal's guidance (proposal auto-assemble §3.6 D6, §3.7): when
/// the start used `--flow` and the pin is a routing-table id, between two code
/// flows (`ends_in: pr` both) the `retry` argv is the same start with the pin;
/// when the result kind changes (report ↔ code, outside property P) it is an
/// `ask` whose only choice is the pin or `stop` (recommended) and whose `then`
/// is the one command that starts the pin's flow — the original start is not
/// part of it.
fn pin_guidance(r: &mut Refusal, opts: &Options) {
    if opts.flow.is_none() {
        return;
    }
    let Some(label) = r
        .extra
        .get("team_pin")
        .filter(|p| p["routable"] == json!(true))
        .and_then(|p| p["label"].as_str())
        .map(str::to_owned)
    else {
        return;
    };
    let flow = opts.flow.as_deref().unwrap_or("");
    let (Some(want), Some(pinned)) = (
        crate::routing::ends_in(flow),
        crate::routing::ends_in(&label),
    ) else {
        return;
    };
    if want == "pr" && pinned == "pr" {
        if let Some(argv) = start_command(opts, Some(json!(label))) {
            r.extra.insert("retry".into(), json!(argv));
        }
    } else if let Some(command) = start_command(opts, Some(json!({"answer_of": "c1"}))) {
        r.extra.insert(
            "ask".into(),
            json!({
                "question": format!(
                    "The team pins {label} (ends in a {pinned}) and the team pin wins, but this request chose {flow} (ends in a {want}). Start the team's flow instead?"
                ),
                "choices": [{"key": "c1", "label": "flow", "options": [label, "stop"], "recommended": "stop"}],
                "then": [command],
            }),
        );
    }
}

/// The ambiguous-stacks `ask` built by `select` carries the confirmation only;
/// the start it unblocks belongs after it in `then` (rebuilt from the parsed
/// options), so an agent runs the list once and never re-issues the start. A
/// start that cannot be rebuilt safely (secret-shaped word) drops the `ask`.
fn finish_stack_ask(r: &mut Refusal, opts: &Options) {
    if r.code != "ambiguous_stacks" {
        return;
    }
    let Some(then) = r
        .extra
        .get_mut("ask")
        .and_then(|a| a.get_mut("then"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    match start_command(opts, None) {
        Some(command) => then.push(json!(command)),
        None => {
            r.extra.remove("ask");
        }
    }
}

/// Every string of a JSON value, for the secret check of a report.
pub(crate) fn any_secret(value: &Value) -> bool {
    match value {
        Value::String(s) => af_core::secret::secret_shaped(s).is_some(),
        Value::Array(items) => items.iter().any(any_secret),
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| af_core::secret::secret_shaped(k).is_some() || any_secret(v)),
        _ => false,
    }
}

/// The refusals that carry guidance or detection detail (`ambiguous_stacks`,
/// the two team-pin conflicts) hold strings that came from the project (root
/// names, a team pin, a `--composition`). When any string of the report —
/// message included — is secret-shaped, the guidance, the candidates and the
/// options are dropped and the message says so; code, rc and residue stay.
fn scrub_report(r: &mut Refusal) {
    scrub_report_for(r, "start");
}

/// The line that closes a withheld message: it names the way out, no value.
pub(crate) fn withheld_message(short: &str, again: &str) -> String {
    format!(
        "{short}; a value in the report is secret-shaped, so its details are withheld — nothing was written\nfix the secret-shaped value in the repository or declaration and {again} again"
    )
}

/// [`scrub_report`] for a verb that says `again` (`start`, `confirm`).
pub(crate) fn scrub_report_for(r: &mut Refusal, again: &str) {
    let short = match r.code {
        "ambiguous_stacks" => "stack detection is ambiguous",
        "route_conflicts_team_pin" | "composition_conflicts_team_pin" => {
            "the team pin conflicts with the requested flow"
        }
        "composition_invalid" => "the custom composition is invalid",
        _ => return,
    };
    let extra = Value::Object(r.extra.clone());
    if af_core::secret::secret_shaped(&r.message).is_none() && !any_secret(&extra) {
        return;
    }
    for key in ["ask", "retry", "select_options", "candidates", "errors"] {
        r.extra.remove(key);
    }
    if r.extra.get("team_pin").is_some_and(any_secret) {
        r.extra.remove("team_pin");
    }
    r.message = withheld_message(short, again);
}

/// `path` with `.` and `..` resolved by the words alone: no filesystem
/// access, no symlink followed. `None` when `..` leaves the root.
fn lexical(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                out.push(part.as_os_str());
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            std::path::Component::Normal(name) => out.push(name),
        }
    }
    Some(out)
}

/// D8 (proposal auto-assemble §3.7): the dirty check exempts the leader's
/// dirt iff it is exactly one raw `git status` entry (UTF-8, counted on the
/// bytes before paths turn lossy), the one status path is the fixed C0 spec
/// path, and `--spec` resolves to that path by words alone (cwd-relative,
/// `.`/`..` handled, no canonicalisation).
fn spec_dirty_exemption(
    leader: &Path,
    cwd: &Path,
    spec: Option<&str>,
    paths: &[String],
    raw_entries: usize,
    non_utf8: bool,
) -> bool {
    let ([only], Some(spec), 1, false) = (paths, spec, raw_entries, non_utf8) else {
        return false;
    };
    only == C0_SPEC && is_lexical_c0_spec(leader, cwd, spec)
}

fn is_lexical_c0_spec(leader: &Path, cwd: &Path, spec: &str) -> bool {
    let (Some(full), Some(leader)) = (lexical(&cwd.join(spec)), lexical(leader)) else {
        return false;
    };
    full.strip_prefix(&leader).ok() == Some(Path::new(C0_SPEC))
}

/// The bytes of `<leader>/<rel>`, opened once: the leader directory with
/// `O_NOFOLLOW|O_DIRECTORY`, each directory component with `openat` and the
/// same flags, the file with `O_NOFOLLOW`, and `fstat` must say regular file.
/// No path is resolved twice, so a swap of a component for a symlink after
/// the snapshot cannot send the read elsewhere.
fn read_nofollow(leader: &Path, rel: &str, max: u64) -> std::io::Result<Vec<u8>> {
    read_nofollow_limited(leader, rel, Some(max))
}

fn read_nofollow_limited(leader: &Path, rel: &str, max: Option<u64>) -> std::io::Result<Vec<u8>> {
    use rustix::fs::{FileType, Mode, OFlags, fstat, open, openat};
    let io = std::io::Error::from;
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir = open(leader, dir_flags, Mode::empty()).map_err(io)?;
    let parts: Vec<&str> = rel.split('/').collect();
    let Some((file, dirs)) = parts.split_last() else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    };
    for part in dirs {
        dir = openat(&dir, *part, dir_flags, Mode::empty()).map_err(io)?;
    }
    let fd = openat(
        &dir,
        *file,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io)?;
    let stat = fstat(&fd).map_err(io)?;
    if !FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    if let Some(limit) = max
        && u64::try_from(stat.st_size).is_ok_and(|size| size > limit)
    {
        return Err(std::io::Error::other("larger than the exempt spec limit"));
    }
    let mut bytes = Vec::new();
    let mut file = fs::File::from(fd);
    if let Some(limit) = max {
        file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(std::io::Error::other("larger than the exempt spec limit"));
        }
    } else {
        file.read_to_end(&mut bytes)?;
    }
    Ok(bytes)
}

/// The exempt spec's bytes, read once with [`read_nofollow`], and required to
/// hash to the digest the same snapshot recorded for the path
/// (`<xy>:<sha256>`): a mismatch means the file changed after the snapshot.
fn read_exempt_spec(leader: &Path, status_value: Option<&str>) -> Result<Vec<u8>, &'static str> {
    let bytes = read_nofollow(leader, C0_SPEC, SPEC_EXEMPT_MAX).map_err(|_| "unreadable")?;
    let expected = status_value.and_then(|v| v.split_once(':')).map(|(_, h)| h);
    if expected == Some(af_core::ledger::sha256_hex(&bytes).as_str()) {
        Ok(bytes)
    } else {
        Err("changed")
    }
}

fn measure_leader(ctx: &Ctx) -> R<observe::Measured> {
    observe::measure(&ctx.leader, &ctx.common, &ctx.ctl).map_err(|e| {
        fail(
            "git_unavailable",
            format!("the leader could not be observed: {e}"),
        )
    })
}

fn dirty_leader(measured: &observe::Measured) -> Refusal {
    refuse(
        "dirty_leader",
        format!(
            "the leader has uncommitted changes ({}); commit or stash them, or pass --allow-dirty",
            measured.status_paths.join(", ")
        ),
    )
}

fn measured_exempt_spec(leader: &Path, measured: &observe::Measured) -> R<Vec<u8>> {
    let value = measured
        .snapshot
        .status
        .as_ref()
        .and_then(|m| m.get(C0_SPEC))
        .map(String::as_str);
    read_exempt_spec(leader, value).map_err(|e| {
        if e == "changed" {
            refuse(
                "dirty_leader",
                format!(
                    "the spec {C0_SPEC} changed while start ran; start again — nothing was created"
                ),
            )
        } else {
            dirty_leader(measured)
        }
    })
}

fn git_refusal(e: gitctl::Failure) -> Refusal {
    fail("git_unavailable", e.detail)
}

type R<T> = Result<T, Refusal>;

// --- inputs ------------------------------------------------------------------------------

struct Ctx {
    cwd: PathBuf,
    top: PathBuf,
    linked: bool,
    leader: PathBuf,
    common: PathBuf,
    record: KitRecord,
    ctl: Ctl,
    principal: Principal,
    registration: crate::registry::StartRegistration,
    reuse_checkout: Option<crate::control::StartCheckout>,
    opened_checkout: Option<OpenedStartCheckout>,
}

fn context(opts: &Options) -> R<Ctx> {
    let principal = start_principal(opts)?;
    let cwd =
        std::env::current_dir().map_err(|e| refuse("cwd", format!("working directory: {e}")))?;
    let location = af_git::locate(&cwd).map_err(|e| refuse("repository", e.to_string()))?;
    let leader = af_install::target::leader_of(&location.common).ok_or_else(|| {
        refuse(
            "repository",
            "unsupported repository layout (no leader checkout)",
        )
    })?;
    let record = match af_install::self_installation() {
        Some(Installed::Present(record)) => record,
        _ => {
            return Err(refuse(
                "installation",
                "start runs from the installed kit binary; run `af install` first",
            ));
        }
    };
    // The installed binary belongs to one clone (#164, design §7.1 #75): run
    // from a checkout of another repository it makes no run there.
    let recorded = canonical(Path::new(record.str_at("root", "common_dir").unwrap_or("")));
    if recorded != canonical(&location.common) {
        return Err(refuse(
            "installation",
            format!(
                "this installed binary belongs to {}; {} is another repository — run its own `af` (`af install` there first)",
                record.str_at("root", "leader").unwrap_or(""),
                leader.display()
            ),
        ));
    }
    let ctl = Ctl::from_record(&record, &location.common).ok_or_else(|| {
        refuse(
            "installation",
            "git is not pinned in kit.json (toolchain.git); rerun `af install` with git on PATH",
        )
    })?;
    Ok(Ctx {
        cwd,
        top: canonical(&location.top),
        linked: location.linked,
        leader: canonical(&leader),
        common: location.common,
        record,
        ctl,
        principal,
        registration: crate::registry::StartRegistration::default(),
        reuse_checkout: None,
        opened_checkout: None,
    })
}

fn start_principal(opts: &Options) -> R<Principal> {
    // D10 (§13 v2.10.10): `--no-approval` is for a CI principal only.
    let derived = principal::derive();
    if opts.no_approval && derived == Principal::Human {
        return Err(refuse(
            "no_approval",
            "--no-approval is for a CI principal (D10); this call comes from a host session or a terminal \
             — start without it (the human approves at the chat)",
        ));
    }
    // §35 6: `--harness` is the scenario harness, never a host session.
    if opts.harness && principal::session_marker() {
        return Err(refuse(
            "harness",
            "--harness is for the scenario harness; this call comes from a host session — start without it",
        ));
    }
    Ok(if opts.no_approval {
        Principal::Ci
    } else if opts.harness {
        Principal::Harness
    } else {
        derived
    })
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) struct Decls {
    pub(crate) team: Option<team::Team>,
    pub(crate) team_bytes: Option<Vec<u8>>,
    pub(crate) local: Option<LocalStacks>,
    pub(crate) staging: Vec<Value>,
    pub(crate) skills_local: Option<Value>,
    pub(crate) skills_local_bytes: Option<Vec<u8>>,
    pub(crate) skills_staging: Vec<Value>,
    /// The state root of the `user` skill tier (§32.x 1b-skill-apply);
    /// `None` with the reason when it cannot be determined.
    pub(crate) user_root: Option<PathBuf>,
    pub(crate) user_unavailable: Option<String>,
    pub(crate) user_view: Option<af_install::user_skills::View>,
    pub(crate) user_lock: Option<af_install::user_skills::Lock>,
    /// Team skill trees to resolve in place of the materialized copies
    /// (`af skill sync|update|add` check the copies they are about to
    /// write, §32.x 1b-skill-sources); empty = read the copies.
    pub(crate) team_trees: BTreeMap<String, af_install::skill_source::Tree>,
    /// Leave `AGENT_FLOW_PROFILE` out of the stack selection (`af stack
    /// apply` compares declarations, and env is a shell's diagnostic, not a
    /// declaration — §32.x feat/1b-stack-apply). `false` everywhere else.
    pub(crate) ignore_env: bool,
    cx: Cx,
}

fn load(cx: &mut Cx, root: &Path, rel: &str) -> Result<Option<(yaml::Node, Vec<u8>)>, DeclError> {
    let Some(source) = decl::read_optional_under(root, Path::new(rel))? else {
        return Ok(None);
    };
    let src = cx.add(source.label.clone());
    let node = yaml::load(&source.bytes, &source.label, src)?;
    Ok(Some((node, source.bytes)))
}

pub(crate) const USER_SKILLS_BUSY: &str = "user skills are being updated — retry";

pub(crate) fn lock_user_skills() -> Result<Option<af_install::user_skills::Lock>, String> {
    let Ok(root) = af_install::state_root::state_root(&af_install::state_root::Env::from_process())
    else {
        return Ok(None);
    };
    if unsafe_dir(&root).is_some() {
        return Ok(None);
    }
    af_install::user_skills::lock_shared_if_present(&root, af_install::user_skills::READ_WAIT)
        .map_err(|failure| match failure {
            af_install::user_skills::Failure::Busy => USER_SKILLS_BUSY.to_owned(),
            other => format!("user skills lock: {other}"),
        })
}

pub(crate) fn settle_user_skills<T>(
    decls: &mut Decls,
    mut read: impl FnMut(&Decls) -> T,
) -> Result<T, String> {
    let first = read(decls);
    if decls.user_lock.is_some() {
        return Ok(first);
    }
    let Some(lock) = lock_user_skills()? else {
        return Ok(first);
    };
    decls.user_lock = Some(lock);
    decls.user_view = decls
        .user_root
        .as_deref()
        .map(af_install::user_skills::View::load);
    Ok(read(decls))
}

fn locked_declarations(leader: &Path, common: &Path) -> R<Decls> {
    let lock = lock_user_skills().map_err(|message| refuse("user_skills_busy", message))?;
    let mut decls = declarations_at(leader, common).map_err(decl_refusal)?;
    decls.user_lock = lock;
    Ok(decls)
}

/// The declarations of the leader `leader` and the staging of `common`.
pub(crate) fn declarations_at(leader: &Path, common: &Path) -> Result<Decls, DeclError> {
    declarations_with(leader, common, None)
}

/// Declaration bytes to read in place of the files (`af skill apply` checks
/// the files it is about to write, §32.x 1b-skill-apply): `None` = absent.
pub(crate) struct Overrides {
    pub(crate) team: Option<Vec<u8>>,
    pub(crate) skills_local: Option<Vec<u8>>,
    pub(crate) skills_staging: Vec<Value>,
    pub(crate) team_trees: BTreeMap<String, af_install::skill_source::Tree>,
    /// `stacks.local.yaml` and the stack staging (`af stack apply`, §32.x
    /// feat/1b-stack-apply); `None` reads them from disk.
    pub(crate) stacks: Option<StackOverrides>,
}

/// The stack declaration inputs `af stack apply` checks before writing them.
pub(crate) struct StackOverrides {
    pub(crate) local: Option<Vec<u8>>,
    pub(crate) staging: Vec<Value>,
}

fn load_bytes(
    cx: &mut Cx,
    path: &Path,
    bytes: Option<&Vec<u8>>,
) -> Result<Option<(yaml::Node, Vec<u8>)>, DeclError> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let label = path.display().to_string();
    let src = cx.add(label.clone());
    let node = yaml::load(bytes, &label, src)?;
    Ok(Some((node, bytes.clone())))
}

/// [`declarations_at`], with the skill declaration files (and the skill
/// staging) taken from `over` when given.
pub(crate) fn declarations_with(
    leader: &Path,
    common: &Path,
    over: Option<&Overrides>,
) -> Result<Decls, DeclError> {
    let mut cx = Cx::new();
    let dir = leader.join(".agent-flow");
    let team_file = match over {
        Some(o) => load_bytes(&mut cx, &dir.join("team.yaml"), o.team.as_ref())?,
        None => load(&mut cx, leader, ".agent-flow/team.yaml")?,
    };
    let stack_over = over.and_then(|o| o.stacks.as_ref());
    let local_file = match stack_over {
        Some(o) => load_bytes(&mut cx, &dir.join("stacks.local.yaml"), o.local.as_ref())?,
        None => load(&mut cx, leader, ".agent-flow/stacks.local.yaml")?,
    };
    let skills_file = match over {
        Some(o) => load_bytes(
            &mut cx,
            &dir.join("skills.local.yaml"),
            o.skills_local.as_ref(),
        )?,
        None => load(&mut cx, leader, ".agent-flow/skills.local.yaml")?,
    };
    let team = match &team_file {
        Some((node, _)) => Some(team::validate(&cx, node)?),
        None => None,
    };
    let local = match &local_file {
        Some((node, _)) => Some(stacks::local(&cx, node)?),
        None => None,
    };
    let skills_local = match &skills_file {
        Some((node, _)) => Some(af_decl::skills::local(&cx, node)?),
        None => None,
    };
    let staging = match stack_over {
        Some(o) => o.staging.clone(),
        None => staging::read(common, Kind::Stacks)?.entries,
    };
    let skills_staging = match over {
        Some(o) => o.skills_staging.clone(),
        None => staging::read(common, Kind::Skills)?.entries,
    };
    let (user_root, user_unavailable) =
        match af_install::state_root::state_root(&af_install::state_root::Env::from_process()) {
            Ok(root) => (Some(root), None),
            Err(e) => (None, Some(e)),
        };
    let user_view = user_root
        .as_deref()
        .map(af_install::user_skills::View::load);
    Ok(Decls {
        team,
        team_bytes: team_file.map(|(_, b)| b),
        local,
        staging,
        skills_local,
        skills_local_bytes: skills_file.map(|(_, b)| b),
        skills_staging,
        user_root,
        user_unavailable,
        user_view,
        user_lock: None,
        team_trees: over.map(|o| o.team_trees.clone()).unwrap_or_default(),
        ignore_env: false,
        cx,
    })
}

// --- composition -------------------------------------------------------------------------

pub(crate) struct Composition {
    pub(crate) id: String,
    pub(crate) version: u64,
    pub(crate) bytes: Vec<u8>,
    pub(crate) selected_by: &'static str,
    pub(crate) is_custom: bool,
    pub(crate) source_label: String,
    pub(crate) dir_rel: PathBuf,
    pub(crate) expanded: Option<af_core::graph::Expanded>,
}

struct ValidatedCustomSnapshot {
    comp: Composition,
    loaded: crate::compose::Loaded,
}

pub(crate) fn kit_compositions() -> BTreeMap<String, Vec<u64>> {
    kit_compositions_from(af_install::asset_paths().iter().map(String::as_str))
}

fn kit_compositions_from<'a>(
    paths: impl IntoIterator<Item = &'a str>,
) -> BTreeMap<String, Vec<u64>> {
    let mut out: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for path in paths {
        let parts: Vec<&str> = path.split('/').collect();
        if let ["compositions", id, file] = parts.as_slice()
            && let Some(Ok(version)) = file.strip_suffix(".yaml").map(str::parse::<u64>)
        {
            out.entry((*id).to_owned()).or_default().push(version);
        }
    }
    for versions in out.values_mut() {
        af_core::sort::ord(versions);
    }
    out
}

/// Opt-in candidate graphs (proposal parallel-fanout §8): started only by an
/// explicit `--composition <id>@<v>`, never listed in the kit composition
/// list or the routing table, never a team pin or a default.
/// `orchestrate@1` (proposal orchestrate-mode §9 결정 1) is opt-in the same way.
pub(crate) const OPT_IN: &[(&str, u64)] = &[("parallel", 1), ("orchestrate", 1), ("doc-stage1", 1)];

#[cfg(test)]
pub(crate) fn opt_in(id: &str, version: u64) -> bool {
    OPT_IN.contains(&(id, version))
}

fn composition_request(opts: &Options, decls: &Decls) -> Option<(String, &'static str)> {
    if let Some(wanted) = &opts.composition {
        return Some((wanted.clone(), "explicit"));
    }
    let pin = decls.team.as_ref()?.json.get("composition")?;
    Some((
        format!(
            "{}@{}",
            pin.get("id")?.as_str()?,
            pin.get("version")?.as_u64()?
        ),
        "team_pin",
    ))
}

fn composition_selector(wanted: &str) -> (&str, Option<u64>) {
    match wanted.split_once('@') {
        Some((id, version)) => (id, version.parse().ok()),
        None => (wanted, None),
    }
}

fn is_custom_path_selector(wanted: &str) -> bool {
    wanted.contains('/')
        || wanted.contains('\\')
        || wanted.ends_with(".yaml")
        || wanted.ends_with(".yml")
}

fn safe_custom_composition_rel(wanted: &str) -> Option<PathBuf> {
    if wanted.is_empty()
        || wanted.starts_with('-')
        || wanted.starts_with('/')
        || wanted.contains('\\')
        || wanted.bytes().any(|b| b < 0x20 || b == 0x7f)
        || !(wanted.ends_with(".yaml") || wanted.ends_with(".yml"))
    {
        return None;
    }
    let mut trimmed = wanted;
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.starts_with('/')
        || trimmed.starts_with('~')
        || (trimmed
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && trimmed.as_bytes().get(1) == Some(&b':'))
        || trimmed.contains("//")
    {
        return None;
    }
    let mut rel = PathBuf::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
        rel.push(segment);
    }
    (!rel.as_os_str().is_empty()).then_some(rel)
}

fn is_builtin_selector(
    wanted: &str,
    kit: &BTreeMap<String, Vec<u64>>,
    available_opt_in: &[(&str, u64)],
) -> bool {
    let (id, version) = composition_selector(wanted);
    if available_opt_in
        .iter()
        .any(|(i, v)| *i == id && version.is_none_or(|w| w == *v))
        && !kit.contains_key(id)
    {
        return true;
    }
    kit.get(id)
        .is_some_and(|versions| version.is_none_or(|v| versions.contains(&v)))
}

fn custom_load_refusal(err: crate::compose::CustomLoadError) -> Refusal {
    let mut r = refuse(
        "composition_invalid",
        format!("{} — nothing was written", err.message),
    );
    if !err.findings.is_empty() {
        r.extra.insert("errors".into(), json!(err.findings));
    }
    scrub_report(&mut r);
    r
}

fn custom_composition_from_source(
    source: af_decl::profile::Source,
    rel: &Path,
    label: &str,
    expected_id: Option<&str>,
    expected_version: Option<u64>,
    limits: Option<&af_core::policy::Limits>,
) -> R<Composition> {
    let exp =
        crate::compose::check_custom(&source.bytes, label, limits).map_err(custom_load_refusal)?;
    if kit_compositions().contains_key(&exp.graph.id)
        || OPT_IN.iter().any(|(i, _)| *i == exp.graph.id)
    {
        return Err(refuse(
            "composition_invalid",
            format!(
                "{label}: custom composition id {:?} collides with a built-in composition — nothing was written",
                exp.graph.id
            ),
        ));
    }
    if let Some(id) = expected_id
        && exp.graph.id != id
    {
        return Err(refuse(
            "composition_invalid",
            format!(
                "{label}: declared id {:?} does not match requested {id:?} — nothing was written",
                exp.graph.id
            ),
        ));
    }
    if let Some(version) = expected_version
        && exp.graph.version != version
    {
        return Err(refuse(
            "composition_invalid",
            format!(
                "{label}: declared version {} does not match requested {version} — nothing was written",
                exp.graph.version
            ),
        ));
    }
    let id = exp.graph.id.clone();
    let version = exp.graph.version;
    Ok(Composition {
        id,
        version,
        bytes: source.bytes,
        selected_by: "explicit",
        is_custom: true,
        source_label: label.to_owned(),
        dir_rel: rel.parent().unwrap_or_else(|| Path::new("")).to_path_buf(),
        expanded: Some(exp),
    })
}

fn custom_file_composition(
    leader: &Path,
    rel: &Path,
    label: &str,
    expected_id: Option<&str>,
    expected_version: Option<u64>,
    limits: Option<&af_core::policy::Limits>,
) -> R<Composition> {
    let source = match crate::decl::read_optional_under_capped(
        leader,
        rel,
        crate::compose::MAX_CUSTOM_COMPOSITION_BYTES,
    ) {
        Ok(Some(source)) => source,
        Ok(None) => {
            return Err(refuse(
                "composition_invalid",
                format!("custom composition {label:?} not found — nothing was written"),
            ));
        }
        Err(e) => {
            return Err(refuse(
                "composition_invalid",
                format!("{label}: {e} — nothing was written"),
            ));
        }
    };
    custom_composition_from_source(source, rel, label, expected_id, expected_version, limits)
}

fn resolve_custom_composition(
    wanted: &str,
    leader: &Path,
    limits: Option<&af_core::policy::Limits>,
) -> R<Option<Composition>> {
    if wanted.starts_with('-') {
        return Err(refuse(
            "composition_invalid",
            format!("invalid composition selector {wanted:?} — nothing was written"),
        ));
    }
    if is_custom_path_selector(wanted) {
        let Some(rel) = safe_custom_composition_rel(wanted) else {
            return Err(refuse(
                "composition_invalid",
                format!(
                    "custom composition path {wanted:?} must be a safe repository-relative .yaml/.yml path — nothing was written"
                ),
            ));
        };
        return custom_file_composition(leader, &rel, wanted, None, None, limits).map(Some);
    }
    let (id, version) = composition_selector(wanted);
    if !af_core::graph::is_graph_id(id) || (wanted.contains('@') && version.is_none()) {
        return Ok(None);
    }
    let primary = PathBuf::from(format!(".agent-flow/compositions/{id}.yaml"));
    match crate::decl::read_optional_under_capped(
        leader,
        &primary,
        crate::compose::MAX_CUSTOM_COMPOSITION_BYTES,
    ) {
        Ok(Some(source)) => {
            let label = primary.to_string_lossy().into_owned();
            return custom_composition_from_source(
                source,
                &primary,
                &label,
                Some(id),
                version,
                limits,
            )
            .map(Some);
        }
        Ok(None) => {}
        Err(e) => {
            return Err(refuse(
                "composition_invalid",
                format!("{}: {e} — nothing was written", primary.display()),
            ));
        }
    }
    if let Some(v) = version {
        let versioned = PathBuf::from(format!(".agent-flow/compositions/{id}/{v}.yaml"));
        match crate::decl::read_optional_under_capped(
            leader,
            &versioned,
            crate::compose::MAX_CUSTOM_COMPOSITION_BYTES,
        ) {
            Ok(Some(source)) => {
                let label = versioned.to_string_lossy().into_owned();
                return custom_composition_from_source(
                    source,
                    &versioned,
                    &label,
                    Some(id),
                    Some(v),
                    limits,
                )
                .map(Some);
            }
            Ok(None) => {}
            Err(e) => {
                return Err(refuse(
                    "composition_invalid",
                    format!("{}: {e} — nothing was written", versioned.display()),
                ));
            }
        }
    }
    Ok(None)
}

pub(crate) fn is_custom_composition_start(cwd: &Path, opts: &Options) -> bool {
    let Some(wanted) = opts.composition.as_deref() else {
        return false;
    };
    let kit = kit_compositions();
    if is_builtin_selector(wanted, &kit, OPT_IN) {
        return false;
    }
    if wanted.starts_with('-') {
        return false;
    }
    if is_custom_path_selector(wanted) {
        return safe_custom_composition_rel(wanted).is_some();
    }
    let (id, version) = composition_selector(wanted);
    if !af_core::graph::is_graph_id(id) || (wanted.contains('@') && version.is_none()) {
        return false;
    }
    let Ok(common) = af_git::common_dir(cwd) else {
        return false;
    };
    let Some(leader) = af_install::target::leader_of(&common) else {
        return false;
    };
    let primary = leader.join(format!(".agent-flow/compositions/{id}.yaml"));
    if fs::symlink_metadata(&primary).is_ok() {
        return true;
    }
    version.is_some_and(|v| {
        fs::symlink_metadata(leader.join(format!(".agent-flow/compositions/{id}/{v}.yaml"))).is_ok()
    })
}

fn load_composition(
    comp: &Composition,
    leader: &Path,
    limits: &af_core::policy::Limits,
) -> R<crate::compose::Loaded> {
    if comp.is_custom {
        if let Some(exp) = &comp.expanded {
            let findings = af_core::graph::validate_custom(exp, Some(limits));
            if !findings.is_empty() {
                let codes: Vec<&str> = findings.iter().map(|f| f.code.as_str()).collect();
                return Err(custom_load_refusal(crate::compose::CustomLoadError {
                    message: format!(
                        "{} failed static validation ({}): {}",
                        comp.source_label,
                        codes.join(", "),
                        findings[0].message
                    ),
                    findings,
                }));
            }
            crate::compose::load_custom_prompts(
                exp.clone(),
                &comp.source_label,
                leader,
                &comp.dir_rel,
            )
            .map_err(custom_load_refusal)
        } else {
            crate::compose::load_custom(
                &comp.bytes,
                &comp.source_label,
                leader,
                &comp.dir_rel,
                limits,
            )
            .map_err(custom_load_refusal)
        }
    } else {
        crate::compose::load(&comp.id, comp.version, &comp.bytes, limits)
            .map_err(|e| refuse("bundle_invalid", e))
    }
}

fn is_report_composition(comp: &Composition) -> bool {
    comp.expanded
        .as_ref()
        .is_some_and(af_core::graph::is_report_graph)
        || (!comp.is_custom
            && af_core::graph::builtin(&comp.id, comp.version)
                .is_some_and(|g| af_core::graph::is_report_graph(&af_core::graph::expand(&g))))
}

pub(crate) fn is_custom_report_composition_start(cwd: &Path, opts: &Options) -> bool {
    if !is_custom_composition_start(cwd, opts) {
        return false;
    }
    let Some(wanted) = opts.composition.as_deref() else {
        return false;
    };
    let Ok(common) = af_git::common_dir(cwd) else {
        return false;
    };
    let Some(leader) = af_install::target::leader_of(&common) else {
        return false;
    };
    resolve_custom_composition(wanted, &leader, None)
        .ok()
        .flatten()
        .and_then(|comp| comp.expanded)
        .is_some_and(|exp| af_core::graph::is_report_graph(&exp))
}

fn validate_custom_composition_kit(record: &KitRecord, comp: &Composition) -> R<()> {
    if !comp.is_custom || crate::seams::disabled("relay_capability") {
        return Ok(());
    }
    if !record.has_capability("afdesk/5") {
        return Err(Refusal {
            rc: 78,
            code: "kit_too_old",
            message: format!(
                "custom composition {}@{} requires kit capability \"afdesk/5\" (installed: {:?}) — run `af install` to upgrade",
                comp.id,
                comp.version,
                record.capabilities()
            ),
            extra: Map::new(),
        });
    }
    if comp
        .expanded
        .as_ref()
        .is_some_and(af_core::graph::is_report_graph)
        && !record.has_capability(af_install::kitjson::CUSTOM_REPORT_WORKFLOWS)
    {
        return Err(Refusal {
            rc: 78,
            code: "kit_too_old",
            message: format!(
                "custom composition {}@{} requires kit capability \"{}\" (installed: {:?}) — run `af install` to upgrade",
                comp.id,
                comp.version,
                af_install::kitjson::CUSTOM_REPORT_WORKFLOWS,
                record.capabilities()
            ),
            extra: Map::new(),
        });
    }
    Ok(())
}

pub(crate) fn composition(opts: &Options, decls: &Decls) -> R<Composition> {
    composition_at(opts, decls, None, None)
}

fn composition_at(
    opts: &Options,
    decls: &Decls,
    leader: Option<&Path>,
    limits: Option<&af_core::policy::Limits>,
) -> R<Composition> {
    let kit = kit_compositions();
    if let Some(wanted) = opts.composition.as_deref()
        && !is_builtin_selector(wanted, &kit, OPT_IN)
        && let Some(leader) = leader
        && let Some(custom) = resolve_custom_composition(wanted, leader, limits)?
    {
        return Ok(custom);
    }
    let (id, version, selected_by) = resolve_composition(opts, decls, &kit, OPT_IN)?;
    let dir = if kit.contains_key(&id) {
        format!("compositions/{id}")
    } else {
        crate::compose::asset_dir(&id)
    };
    let bytes = af_install::asset_bytes(&format!("{dir}/{version}.yaml")).expect("listed asset");
    Ok(Composition {
        id: id.clone(),
        version,
        bytes: bytes.to_vec(),
        selected_by,
        is_custom: false,
        source_label: format!("kit:{dir}/{version}.yaml"),
        dir_rel: PathBuf::new(),
        expanded: None,
    })
}

fn resolve_composition(
    opts: &Options,
    decls: &Decls,
    kit: &BTreeMap<String, Vec<u64>>,
    available_opt_in: &[(&str, u64)],
) -> R<(String, u64, &'static str)> {
    if let Some(wanted) = &opts.composition {
        let (id, version) = composition_selector(wanted);
        if let Some((id, version)) = available_opt_in
            .iter()
            .find(|(i, v)| *i == id && version.is_none_or(|w| w == *v))
            && !kit.contains_key(*id)
        {
            return Ok(((*id).to_owned(), *version, "explicit"));
        }
    }
    let Some((wanted, selected_by)) = composition_request(opts, decls) else {
        let mut r = refuse(
            "composition_required",
            format!(
                "--composition is required while no composition is the default (§10.6); \
                 available: {}",
                kit.keys().cloned().collect::<Vec<_>>().join(", ")
            ),
        );
        r.extra
            .insert("available".into(), json!(kit.keys().collect::<Vec<_>>()));
        return Err(r);
    };
    let (id, version) = composition_selector(&wanted);
    let Some(versions) = kit.get(id) else {
        let mut r = refuse("unknown_composition", format!("no composition {wanted:?}"));
        r.extra
            .insert("available".into(), json!(kit.keys().collect::<Vec<_>>()));
        return Err(r);
    };
    let version = match version {
        Some(v) if versions.contains(&v) => v,
        Some(_) => {
            return Err(refuse(
                "unknown_composition",
                format!("no composition {wanted:?}"),
            ));
        }
        None => *versions.last().expect("listed"),
    };
    Ok((id.to_owned(), version, selected_by))
}

// --- stacks (R15 selection order) ---------------------------------------------------------

#[derive(Clone, Debug)]
struct Chosen {
    id: String,
    profile: String,
    root: String,
    provision_root: String,
    depends_on: Vec<String>,
    gates_always: bool,
    selected_by: &'static str,
    overrides_team: bool,
    signals: Vec<String>,
}

impl Chosen {
    fn of(s: &Stack, by: &'static str) -> Chosen {
        Chosen {
            id: s.id.clone(),
            profile: s.profile.clone(),
            root: s.root.clone(),
            provision_root: s.provision_root.clone(),
            depends_on: s.depends_on.clone(),
            gates_always: s.gates_always,
            selected_by: by,
            overrides_team: false,
            signals: Vec::new(),
        }
    }

    fn single(profile: &str, root: &str, by: &'static str) -> Chosen {
        Chosen {
            id: "default".to_owned(),
            profile: profile.to_owned(),
            root: root.to_owned(),
            provision_root: root.to_owned(),
            depends_on: Vec::new(),
            gates_always: false,
            selected_by: by,
            overrides_team: false,
            signals: Vec::new(),
        }
    }
}

fn explicit_stack(value: &str) -> R<Chosen> {
    let (profile, root) = value.split_once(':').unwrap_or((value, "."));
    if !af_decl::schema::is_name(profile) || !(root == "." || af_decl::schema::is_rel_path(root)) {
        return Err(refuse(
            "unknown_profile",
            format!("--profile takes <id>[:<root>], got {value:?}"),
        ));
    }
    Ok(Chosen::single(profile, root, "explicit"))
}

/// The staged stack declaration applied over `base` in seq order.
fn apply_staging(base: &[Chosen], entries: &[Value]) -> Vec<Chosen> {
    let mut out = base.to_vec();
    let mut sorted: Vec<&Value> = entries.iter().collect();
    af_core::sort::by_key(&mut sorted, |e| e["seq"].as_u64().unwrap_or(0));
    for entry in sorted {
        let id = entry["id"].as_str().unwrap_or("").to_owned();
        match entry["op"].as_str() {
            Some("set") => {
                let s = &entry["stack"];
                let root = s["root"].as_str().unwrap_or(".").to_owned();
                let chosen = Chosen {
                    id: id.clone(),
                    profile: s["profile"].as_str().unwrap_or("").to_owned(),
                    provision_root: s["provision_root"].as_str().unwrap_or(&root).to_owned(),
                    root,
                    depends_on: s["depends_on"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_owned)
                                .collect()
                        })
                        .unwrap_or_default(),
                    gates_always: s["gates_always"].as_bool().unwrap_or(false),
                    selected_by: "staging",
                    overrides_team: false,
                    signals: Vec::new(),
                };
                match out.iter_mut().find(|c| c.id == id) {
                    Some(slot) => *slot = chosen,
                    None => out.push(chosen),
                }
            }
            Some("remove") => out.retain(|c| c.id != id),
            _ => {}
        }
    }
    out
}

fn apply_local(cx: &Cx, base: &[Chosen], local: &LocalStacks) -> R<Vec<Chosen>> {
    // Merge through the declaration module (same id replaces, remove drops).
    let as_stacks: Vec<Stack> = base
        .iter()
        .map(|c| Stack {
            id: c.id.clone(),
            profile: c.profile.clone(),
            root: c.root.clone(),
            provision_root: c.provision_root.clone(),
            depends_on: c.depends_on.clone(),
            gates_always: c.gates_always,
            node: local.node.clone(),
            path: String::new(),
            sugar: false,
        })
        .collect();
    let merged = stacks::merge(cx, &as_stacks, local).map_err(decl_refusal)?;
    Ok(merged
        .iter()
        .map(|s| {
            let was = base.iter().find(|c| {
                c.id == s.id
                    && c.profile == s.profile
                    && c.root == s.root
                    && c.provision_root == s.provision_root
            });
            match was {
                Some(c) => c.clone(),
                None => Chosen::of(s, "local"),
            }
        })
        .collect())
}

fn mark_overrides(before: &[Chosen], after: Vec<Chosen>) -> Vec<Chosen> {
    after
        .into_iter()
        .map(|mut c| {
            let same = before.iter().any(|b| {
                b.id == c.id
                    && b.profile == c.profile
                    && b.root == c.root
                    && b.provision_root == c.provision_root
            });
            if !same {
                c.overrides_team = true;
            }
            c
        })
        .collect()
}

struct Selection {
    stacks: Vec<Chosen>,
    ignored: Vec<String>,
    disagreement: Option<Value>,
    fallback: bool,
    team_declared: bool,
}

fn candidates_value(report: &Report) -> Value {
    serde_json::to_value(&report.candidates).expect("candidates serialise")
}

/// The refusal of a declaration that selects no stack (v2.10.12 §32.12,
/// INV-9): `af stack set` runs in that state and is the recovery verb.
pub(crate) fn no_stacks() -> Refusal {
    refuse(
        "no_stacks",
        "the stack declarations select no stack (team.yaml ∪ staging ∪ stacks.local.yaml removed \
         every declared stack); declare one with `af stack set <id> --profile <p> --root <path>` \
         (or in .agent-flow/team.yaml / stacks.local.yaml) and start again — nothing was created",
    )
}

fn plain_selection(stacks: Vec<Chosen>) -> Selection {
    Selection {
        stacks,
        ignored: Vec::new(),
        disagreement: None,
        fallback: false,
        team_declared: false,
    }
}

fn declared_selection(
    profile: Option<&str>,
    decls: &Decls,
    env_profile: Option<&str>,
) -> R<Option<Selection>> {
    let env = env_profile.filter(|v| !v.is_empty() && !decls.ignore_env);
    let explicit = profile.map(explicit_stack).transpose()?;
    let team_stacks = decls.team.as_ref().and_then(|t| t.stacks.clone());
    if let Some(team) = &team_stacks {
        let allow: Vec<String> = decls
            .team
            .as_ref()
            .map(|t| t.envelope.allow_override.clone())
            .unwrap_or_default();
        let base: Vec<Chosen> = team.iter().map(|s| Chosen::of(s, "team")).collect();
        let mut out = base.clone();
        let mut ignored = Vec::new();
        if env.is_some() {
            ignored.push("env".to_owned());
        }
        if !decls.staging.is_empty() {
            if allow.iter().any(|a| a == "staging") {
                out = apply_staging(&out, &decls.staging);
            } else {
                ignored.push("staging".to_owned());
            }
        }
        if let Some(local) = &decls.local {
            if allow.iter().any(|a| a == "local") {
                out = apply_local(&decls.cx, &out, local)?;
            } else {
                ignored.push("local".to_owned());
            }
        }
        if let Some(explicit) = explicit {
            if allow.iter().any(|a| a == "explicit") {
                match out.iter_mut().find(|c| c.id == explicit.id) {
                    Some(slot) => *slot = explicit,
                    None => out.push(explicit),
                }
            } else {
                ignored.push("explicit".to_owned());
            }
        }
        let out = mark_overrides(&base, out);
        if out.is_empty() {
            return Err(no_stacks());
        }
        af_core::sort::ord(&mut ignored);
        return Ok(Some(Selection {
            stacks: out,
            ignored,
            disagreement: None,
            fallback: false,
            team_declared: true,
        }));
    }
    if let Some(env) = env {
        if !af_decl::schema::is_name(env) {
            return Err(refuse(
                "unknown_profile",
                format!("AGENT_FLOW_PROFILE={env:?} is not a profile id"),
            ));
        }
        return Ok(Some(plain_selection(vec![Chosen::single(env, ".", "env")])));
    }
    if let Some(explicit) = explicit {
        return Ok(Some(plain_selection(vec![explicit])));
    }
    let staged = apply_staging(&[], &decls.staging);
    if !staged.is_empty() {
        return Ok(Some(plain_selection(staged)));
    }
    if let Some(local) = &decls.local {
        let merged = apply_local(&decls.cx, &[], local)?;
        if !merged.is_empty() {
            return Ok(Some(plain_selection(merged)));
        }
    }
    Ok(None)
}

fn select(
    profile: Option<&str>,
    decls: &Decls,
    report: &Report,
    env_profile: Option<&str>,
) -> R<Selection> {
    let Some(mut selection) = declared_selection(profile, decls, env_profile)? else {
        return detected_selection(report);
    };
    if selection.team_declared {
        let out = &selection.stacks;
        // Detection is comparison only (W-P2, #295): never a block.
        let unpinned: Vec<String> = report
            .candidates
            .iter()
            .filter(|c| c.confidence == Confidence::Exact)
            .filter(|c| {
                !out.iter()
                    .any(|s| s.root == c.root && Some(&s.profile) == c.profile.as_ref())
            })
            .map(|c| c.root.clone())
            .collect();
        let missing: Vec<String> = out
            .iter()
            .filter(|s| !report.candidates.iter().any(|c| c.root == s.root))
            .map(|s| s.id.clone())
            .collect();
        selection.disagreement = (!unpinned.is_empty())
            .then(|| json!({"unpinned": unpinned, "missing_signals": missing}));
    }
    Ok(selection)
}

fn detected_selection(report: &Report) -> R<Selection> {
    let unsure: Vec<_> = report
        .candidates
        .iter()
        .filter(|c| c.confidence != Confidence::Exact)
        .collect();
    if !unsure.is_empty() {
        let mut r = refuse(
            "ambiguous_stacks",
            format!(
                "stack detection is ambiguous ({}); confirm one with `af stack confirm --from-detect \
                 --select <profile>[:<root>]` (or declare it in .agent-flow/stacks.local.yaml) and start again — \
                 nothing was created",
                unsure
                    .iter()
                    .map(|c| format!("{}:{}", c.root, c.profile.as_deref().unwrap_or("?")))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
        r.extra
            .insert("candidates".into(), candidates_value(report));
        // Proposal auto-assemble §3.4 K2·§3.6 B3: `select_options` is what
        // `af stack confirm --from-detect --select` takes, one per ambiguous
        // candidate. `ask` is one choice per ambiguous root (recommended: the
        // most signals within that root, ties → first); `then` selects every
        // confirmed (exact) candidate too, because `confirm` replaces the
        // staged selection with the set it is given.
        let ambiguous: Vec<_> = report
            .candidates
            .iter()
            .filter(|c| c.confidence == Confidence::Ambiguous && c.profile.is_some())
            .collect();
        let option = |c: &&af_core::detect::Candidate| {
            format!("{}:{}", c.profile.as_deref().unwrap_or(""), c.root)
        };
        let options: Vec<String> = ambiguous.iter().map(option).collect();
        if !options.is_empty() {
            r.extra.insert("select_options".into(), json!(options));
            let mut roots: Vec<&str> = Vec::new();
            for c in &ambiguous {
                if !roots.contains(&c.root.as_str()) {
                    roots.push(&c.root);
                }
            }
            let mut confirm: Vec<Value> =
                ["af", "stack", "confirm", "--from-detect", "--each-root"]
                    .iter()
                    .map(|w| json!(w))
                    .collect();
            for c in &report.candidates {
                if c.confidence == Confidence::Exact && c.profile.is_some() {
                    confirm.push(json!("--select"));
                    confirm.push(json!(option(&c)));
                }
            }
            let mut choices = Vec::new();
            for (i, root) in roots.iter().enumerate() {
                let own: Vec<_> = ambiguous.iter().filter(|c| c.root == *root).collect();
                let mut best = 0;
                for (k, c) in own.iter().enumerate() {
                    if c.signals.len() > own[best].signals.len() {
                        best = k;
                    }
                }
                let key = format!("c{}", i + 1);
                choices.push(json!({
                    "key": key,
                    "label": root,
                    "options": own.iter().map(|c| option(c)).collect::<Vec<_>>(),
                    "recommended": option(own[best]),
                }));
                confirm.push(json!("--select"));
                confirm.push(json!({"answer_of": key}));
            }
            if confirm
                .iter()
                .filter_map(Value::as_str)
                .all(|w| af_core::secret::secret_shaped(w).is_none())
            {
                r.extra.insert(
                    "ask".into(),
                    json!({
                        "question": format!(
                            "Which stack does each of these project roots use? ({})",
                            roots.join(", ")
                        ),
                        "choices": choices,
                        "then": [confirm],
                    }),
                );
            }
        }
        return Err(r);
    }
    let exact: Vec<Chosen> = report
        .candidates
        .iter()
        .map(|c| {
            let mut chosen =
                Chosen::single(c.profile.as_deref().unwrap_or("generic"), &c.root, "auto");
            chosen.signals = c
                .signals
                .iter()
                .map(|s| format!("{}:{}", s.rule, s.path))
                .collect();
            chosen
        })
        .collect();
    if exact.is_empty() {
        let mut s = plain_selection(vec![Chosen::single("generic", ".", "fallback")]);
        s.fallback = true;
        return Ok(s);
    }
    // Several exact candidates: the ids `af stack confirm --from-detect`
    // would give them (root-derived; one candidate stays `default`, §32.x
    // feat/1b-stack-verify).
    let mut exact = exact;
    if exact.len() > 1 {
        let mut taken: Vec<String> = Vec::new();
        for c in &mut exact {
            c.id = crate::stack_staging::candidate_id(&c.root, false, &taken);
            taken.push(c.id.clone());
        }
    }
    Ok(plain_selection(exact))
}

// --- profile and policy -------------------------------------------------------------------

pub(crate) struct Pinned {
    stack: Chosen,
    resolved: Resolved,
    /// The bundle copy of the resolved profile files (PR 10 verify reads it).
    copy: Value,
}

impl Pinned {
    /// The resolved profile (gates, `skills.install`, `architecture`).
    pub(crate) fn profile(&self) -> &Value {
        &self.resolved.profile
    }

    pub(crate) fn id(&self) -> &str {
        &self.stack.id
    }

    pub(crate) fn profile_name(&self) -> &str {
        &self.stack.profile
    }

    pub(crate) fn root(&self) -> &str {
        &self.stack.root
    }

    pub(crate) fn provision_root(&self) -> &str {
        &self.stack.provision_root
    }

    /// Whether a `.local.yaml`/`@<stack>.local.yaml` override declares the
    /// stack's `gates` (v1 "local gates" precedence, §32.x feat/1b-stack-verify).
    fn gates_overridden(&self) -> bool {
        ["local", "stack_local"].iter().any(|k| {
            self.copy[*k]["text"].as_str().is_some_and(|text| {
                let mut cx = af_decl::schema::Cx::new();
                let src = cx.add("override");
                af_decl::yaml::load(text.as_bytes(), "override", src)
                    .is_ok_and(|node| node.get("gates").is_some())
            })
        })
    }
}

/// The stack pin `start` computes (and `af stack list|check` previews).
pub(crate) struct StackPins {
    pub(crate) pinned: Vec<Pinned>,
    pub(crate) stack_pins: Vec<Value>,
    pub(crate) policy: Value,
    pub(crate) report: Report,
    pub(crate) declaration_digest: String,
    pub(crate) effective_digest: String,
    pub(crate) banners: Vec<Value>,
}

/// What makes stack banners repeat: the declaration projection and the
/// provenance a banner reports (W-P1 auto, W-P2 disagreement, W-P5 ignored
/// overrides, staging).
fn banner_key(stack_pins: &[Value], effective_digest: &str) -> Value {
    let provenance: Vec<Value> = stack_pins
        .iter()
        .map(|s| {
            json!([
                s["id"],
                s["selected_by"],
                s["ignored_overrides"],
                s["disagreement"]
            ])
        })
        .collect();
    json!({"effective_digest": effective_digest, "provenance": provenance})
}

/// The banner key of the latest earlier run whose ledger reads cleanly and
/// pinned stacks (a damaged or foreign-schema ledger is skipped, INV-8: it
/// changes only a banner's size, never the pin).
pub(crate) fn previous_stack_pin(views: &[crate::runsel::RunView]) -> Option<Value> {
    views
        .iter()
        .filter_map(|v| {
            let bundle = v.records.as_ref()?.iter().find_map(|r| match &r.payload {
                af_core::record::Payload::BundlePinned(b) => Some(b),
                _ => None,
            })?;
            let pins = serde_json::to_value(&bundle.profile.stacks).ok()?;
            let pins = pins.as_array()?.clone();
            Some((
                v.run.clone(),
                banner_key(&pins, &bundle.profile.effective_digest),
            ))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, key)| key)
}

/// No declared string of a stack is secret-shaped (§5·§13(d), v2.10.12):
/// the refusal names the field, never the text.
fn secret_free(stacks: &[Chosen]) -> R<()> {
    for (i, s) in stacks.iter().enumerate() {
        let fields = [
            ("id", &s.id),
            ("profile", &s.profile),
            ("root", &s.root),
            ("provision_root", &s.provision_root),
        ];
        let deps = s
            .depends_on
            .iter()
            .enumerate()
            .map(|(j, d)| (format!("depends_on[{j}]"), d));
        let all = fields
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .chain(deps);
        for (field, value) in all {
            if af_core::secret::secret_shaped(value).is_some() {
                return Err(refuse(
                    "declaration",
                    format!(
                        "stacks[{i}].{field} is secret-shaped (value not shown); a stack declaration \
                         never carries a credential"
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Set rules over the selected stacks (V29: `depends_on` names a selected
/// id, no cycle, no duplicate `(profile, root)`), whatever layer they came
/// from.
fn check_selection(stacks: &[Chosen]) -> R<()> {
    for (i, s) in stacks.iter().enumerate() {
        if stacks[..i]
            .iter()
            .any(|o| o.profile == s.profile && o.root == s.root)
        {
            return Err(refuse(
                "declaration",
                format!(
                    "stack {}: duplicate (profile, root) ({}, {})",
                    s.id, s.profile, s.root
                ),
            ));
        }
        for dep in &s.depends_on {
            if !stacks.iter().any(|o| &o.id == dep) || dep == &s.id {
                return Err(refuse(
                    "declaration",
                    format!("stack {}: depends_on names no other stack {dep:?}", s.id),
                ));
            }
        }
    }
    // A cycle: some stack reaches itself through depends_on.
    for s in stacks {
        let mut seen: Vec<&str> = Vec::new();
        let mut todo: Vec<&str> = s.depends_on.iter().map(String::as_str).collect();
        while let Some(id) = todo.pop() {
            if id == s.id {
                return Err(refuse(
                    "declaration",
                    format!("stack {}: depends_on cycle", s.id),
                ));
            }
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            if let Some(o) = stacks.iter().find(|o| o.id == id) {
                todo.extend(o.depends_on.iter().map(String::as_str));
            }
        }
    }
    Ok(())
}

fn symlink_component(root: &Path, rel: &str) -> Option<String> {
    let mut at = root.to_path_buf();
    for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
        at.push(part);
        if fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return Some(part.to_owned());
        }
    }
    None
}

fn resolve_one(top: &Path, leader: &Path, s: &Chosen) -> R<Pinned> {
    for rel in [&s.root, &s.provision_root] {
        if let Some(part) = symlink_component(top, rel) {
            return Err(refuse(
                "declaration",
                format!("stack {}: {rel:?} has a symlink component {part:?}", s.id),
            ));
        }
        // V29 "inside the checkout" is a directory of it (v2.10.12 §32.12).
        if !top.join(rel).is_dir() {
            return Err(refuse(
                "declaration",
                format!("stack {}: {rel:?} is not a directory of the checkout", s.id),
            ));
        }
    }
    let classify = |e: DeclError| {
        if e.file.is_empty() {
            refuse("unknown_profile", e.to_string())
        } else {
            decl_refusal(e)
        }
    };
    let sources = decl::profile_sources(leader, &s.profile, Some(&s.id)).map_err(classify)?;
    let copy = decl::profile_copy(&sources);
    let (catalog, project, local, stack_local) = sources;
    let resolved = af_decl::profile::resolve(&s.profile, catalog, project, local, stack_local)
        .map_err(classify)?;
    Ok(Pinned {
        stack: s.clone(),
        resolved,
        copy,
    })
}

fn resolve_stacks(top: &Path, leader: &Path, stacks: &[Chosen]) -> R<Vec<Pinned>> {
    secret_free(stacks)?;
    check_selection(stacks)?;
    stacks.iter().map(|s| resolve_one(top, leader, s)).collect()
}

/// V29 over the staged declaration as it would apply — the team's stacks
/// (if any) with every staged entry, whether or not this selection uses
/// staging (env, a team pin that does not allow it): the messages of what
/// a staged stack breaks (v2.10.12 §32.12, Codex 2), with `stacks.local.yaml`
/// applied the same way. Empty = clean.
pub(crate) fn staged_violations(top: &Path, leader: &Path, decls: &Decls) -> Vec<String> {
    // Each staged declaration on its own, before a local declaration can
    // replace it (re-review Codex 2).
    let staged = stacks_with_staging(decls);
    if let Err(r) = secret_free(&staged) {
        return vec![r.message];
    }
    let mut out = Vec::new();
    for s in staged.iter().filter(|s| s.selected_by == "staging") {
        if let Err(r) = resolve_one(top, leader, s) {
            out.push(r.message);
        }
    }
    // Set rules over the declaration as it applies, local included.
    let mut merged = staged;
    if let Some(local) = &decls.local
        && let Ok(m) = apply_local(&decls.cx, &merged, local)
    {
        merged = m;
    }
    if let Err(r) = secret_free(&merged).and_then(|()| check_selection(&merged)) {
        out.push(r.message);
    }
    out
}

fn stacks_with_staging(decls: &Decls) -> Vec<Chosen> {
    let base: Vec<Chosen> = decls
        .team
        .as_ref()
        .and_then(|t| t.stacks.as_ref())
        .map(|s| s.iter().map(|s| Chosen::of(s, "team")).collect())
        .unwrap_or_default();
    apply_staging(&base, &decls.staging)
}

pub(crate) fn staged_profile_uses_gate_mode(top: &Path, leader: &Path, decls: &Decls) -> bool {
    let staged = stacks_with_staging(decls);
    secret_free(&staged).is_ok()
        && staged
            .iter()
            .filter(|s| s.selected_by == "staging")
            .any(|s| resolve_one(top, leader, s).is_ok_and(|p| p.resolved.uses_gate_mode))
}

/// The run-level profile sections every pinned stack must agree on (§32.x
/// feat/1b-stack-verify): one run has one base and target branch, one
/// worktree setup and one reviewer rule set.
const RUN_SECTIONS: [&str; 3] = ["branching", "pr", "execution"];

fn run_sections_agree(pinned: &[Pinned]) -> R<()> {
    let Some(first) = pinned.first() else {
        return Ok(());
    };
    for section in RUN_SECTIONS {
        let want = af_core::ledger::canonical(&first.resolved.profile[section]);
        let differ: Vec<&str> = pinned
            .iter()
            .filter(|p| af_core::ledger::canonical(&p.resolved.profile[section]) != want)
            .map(|p| p.stack.id.as_str())
            .collect();
        if !differ.is_empty() {
            return Err(refuse(
                "stack_conflict",
                format!(
                    "stacks {} and {} resolve different `{section}` sections; one run has one \
                     `branching`, `pr` and `execution` — declare the same value for every stack \
                     (.agent-flow/profiles/<id>.local.yaml or <id>@<stack>.local.yaml) — nothing was created",
                    first.stack.id,
                    differ.join(", ")
                ),
            ));
        }
    }
    Ok(())
}

/// The JVM build-tool markers of a stack root (§32.x feat/1b-stack-verify).
const BUILD_TOOL_MARKERS: [(&str, &str); 5] = [
    ("maven", "pom.xml"),
    ("gradle", "build.gradle"),
    ("gradle", "build.gradle.kts"),
    ("gradle", "settings.gradle"),
    ("gradle", "settings.gradle.kts"),
];

/// A graph with a `test_first` or `contract` node judges its evidence on the
/// test closure (§9 `evidence.test_first`, proposal refactor-contract-graph
/// §3.2). The kit's default closure describes Python test layouts, so a JVM
/// stack (`provision.gradle`) must declare `test_paths[]` and
/// `test_config_paths[]` itself: the defaults would match none of its test
/// files and every RED/contract check would fail closed in a loop.
/// Decision 2026-11-10 (#12 W); Python stacks keep the kit defaults.
fn closure_declared(loaded: &crate::compose::Loaded, pinned: &[Pinned]) -> R<()> {
    let gated = loaded.expanded.graph.nodes.iter().any(|n| {
        matches!(
            n.kind,
            af_core::graph::Kind::TestFirst | af_core::graph::Kind::Contract
        )
    });
    if !gated {
        return Ok(());
    }
    for p in pinned {
        let profile = p.profile();
        if !profile["provision"]["gradle"].is_object() {
            continue;
        }
        let missing: Vec<&str> = ["test_paths", "test_config_paths"]
            .into_iter()
            .filter(|k| profile[*k].as_array().is_none_or(|a| a.is_empty()))
            .collect();
        if !missing.is_empty() {
            return Err(refuse(
                "test_closure_undeclared",
                format!(
                    "stack {}: a graph with a test_first or contract node needs {} declared \
                     in the profile (a JVM stack has no kit default) — nothing was written",
                    p.stack.id,
                    missing.join(" and ")
                ),
            ));
        }
    }
    Ok(())
}

/// Whether a gate calls a JVM build tool (`gradlew`·`gradle`·`mvnw`·`mvn`).
fn calls_jvm_build_tool(gate: &Value) -> bool {
    gate["command"][0].as_str().is_some_and(|w| {
        let name = w.rsplit('/').next().unwrap_or(w);
        matches!(name, "gradlew" | "gradle" | "mvnw" | "mvn")
    })
}

/// The build-tool conflict rule (R15 K-P3, §32.x feat/1b-stack-verify): a
/// stack whose gates call a JVM build tool, without an override declaring its
/// `gates`, is refused when its root holds the markers of more than one tool.
/// `present` says whether a checkout-relative path is in the tree judged —
/// `start` asks the base commit, `af stack check` HEAD (§32.x
/// feat/1b-stack-apply): one rule, two inputs.
pub(crate) fn build_tool_conflict(
    pinned: &[Pinned],
    present: &mut dyn FnMut(&str) -> bool,
) -> R<()> {
    for p in pinned {
        let calls = p.resolved.profile["gates"]
            .as_array()
            .is_some_and(|g| g.iter().any(calls_jvm_build_tool));
        if !calls || p.gates_overridden() {
            continue;
        }
        let root = p.stack.root.trim_end_matches('/');
        let mut found: Vec<(&str, String)> = Vec::new();
        for (tool, marker) in BUILD_TOOL_MARKERS {
            let rel = match root {
                "." | "" => marker.to_owned(),
                r => format!("{r}/{marker}"),
            };
            if present(&rel) {
                found.push((tool, rel));
            }
        }
        let tools: std::collections::BTreeSet<&str> =
            af_core::sort::btree_set(found.iter().map(|(t, _)| *t));
        if tools.len() > 1 {
            return Err(refuse(
                "build_tool_conflict",
                format!(
                    "stack {}: its root holds more than one build tool ({}), so the gates of profile {} \
                     cannot tell which one runs — declare the stack's gates in \
                     .agent-flow/profiles/{}@{}.local.yaml (or {}.local.yaml) — nothing was created",
                    p.stack.id,
                    found
                        .iter()
                        .map(|(_, r)| r.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    p.stack.profile,
                    p.stack.profile,
                    p.stack.id,
                    p.stack.profile
                ),
            ));
        }
    }
    Ok(())
}

pub(crate) fn envelope(decls: &Decls) -> Value {
    decls
        .team
        .as_ref()
        .map(|t| t.envelope.json.clone())
        .unwrap_or(Value::Null)
}

/// `bundle.pinned.policy_envelope.override_max` (§6·§16): per enumerated
/// key, the kit constant narrowed by the team's declaration
/// (`policy_envelope.override_max.<key>`; `render.max_tokens` by
/// `policy_envelope.render.max_tokens`). Pinned once; a later `team.yaml`
/// does not move it.
fn override_max(decls: &Decls) -> Value {
    let env = envelope(decls);
    let mut out = serde_json::Map::new();
    for (key, kit) in crate::recorder::OVERRIDE_MAX {
        let team = if *key == "render.max_tokens" {
            env.get("render").and_then(|r| r.get("max_tokens"))
        } else {
            env.get("override_max").and_then(|m| m.get(*key))
        }
        .and_then(Value::as_u64);
        out.insert((*key).to_owned(), json!(team.map_or(*kit, |t| t.min(*kit))));
    }
    Value::Object(out)
}

/// `policy.pinned` = the kit values with the team envelope's policy keys
/// over them (§5: every key spelled out; never filled later).
pub(crate) fn policy_pinned(decls: &Decls) -> R<Value> {
    let mut limits = serde_json::to_value(af_decl::policy::kit_defaults()).expect("serialises");
    let env = envelope(decls);
    for key in af_decl::policy::POLICY_KEYS {
        let Some(value) = env.get(*key) else { continue };
        match (key, value) {
            (&"verify", Value::Object(v)) => {
                if let Some(n) = v.get("rerun_on_fail") {
                    limits["verify"]["rerun_on_fail"] = n.clone();
                }
            }
            (_, Value::Object(v)) if limits[*key].is_object() => {
                for (k, item) in v {
                    limits[*key][k] = item.clone();
                }
            }
            _ => limits[*key] = value.clone(),
        }
    }
    serde_json::from_value::<af_core::policy::Limits>(limits.clone())
        .map_err(|e| refuse("declaration", format!("policy_envelope: {e}")))?;
    Ok(limits)
}

// --- models (G-P2) --------------------------------------------------------------------------

fn models_table() -> (Vec<String>, BTreeMap<String, String>) {
    let pricing: Value = af_install::asset_bytes("pricing.json")
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or(Value::Null);
    let names: Vec<String> = pricing["models"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let mut families: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for name in &names {
        if let Some(family) = af_host::launcher::WORKERS
            .iter()
            .find_map(|spec| name.strip_prefix(spec.bare_model_prefix?))
            .and_then(|r| r.split('-').next())
        {
            families
                .entry(family.to_owned())
                .or_default()
                .push(name.clone());
        }
    }
    let aliases =
        af_core::sort::btree_map(families.into_iter().filter_map(|(family, mut full)| {
            af_core::sort::ord(&mut full);
            full.pop().map(|latest| (family, latest))
        }));
    (names, aliases)
}

fn is_managed_model_pin(pin: &str, families: &BTreeMap<String, String>) -> bool {
    let Some((provider, full)) = pin.split_once(':') else {
        return false;
    };
    let Some(spec) = af_host::launcher::find(&af_host::launcher::WORKERS, provider)
        .filter(|spec| spec.launchable())
    else {
        return false;
    };
    let is_alias = |name: &str| {
        families
            .keys()
            .any(|family| family.eq_ignore_ascii_case(name))
            || spec
                .model_aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
    };
    (3..=128).contains(&full.len())
        && full.as_bytes()[0].is_ascii_alphanumeric()
        && full
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
        && !is_alias(full)
        && af_core::secret::secret_shaped(full).is_none()
}

fn providers(opts: &Options) -> R<Vec<Value>> {
    let (names, aliases) = models_table();
    let mut out: Vec<Value> = Vec::new();
    for spec in &opts.models {
        let Some((role, name)) = spec.split_once('=') else {
            return Err(refuse(
                "unknown_model",
                format!("--model takes <role>=<name>, got {spec:?}"),
            ));
        };
        if role == "reviewer" {
            return Err(refuse(
                "unknown_model",
                "--model reviewer=<name> is not supported: configure reviewer models via execution.reviewers in the project profile",
            ));
        }
        if role != "worker" {
            return Err(refuse(
                "unknown_model",
                format!("--model role must be worker, got {role:?}"),
            ));
        }
        if out.iter().any(|p| p["role"] == role) {
            return Err(refuse(
                "unknown_model",
                format!("--model {role} given twice"),
            ));
        }
        let full = if opts.managed && role == "worker" && name.contains(':') {
            if !is_managed_model_pin(name, &aliases) {
                return Err(refuse(
                    "unknown_model",
                    format!(
                        "managed worker model requires provider:full-model-id ({}); no aliases or secret-shaped values",
                        af_host::launcher::enabled_managed_providers().join(" or ")
                    ),
                ));
            }
            name.to_owned()
        } else if names.iter().any(|n| n == name) {
            name.to_owned()
        } else if let Some(full) = aliases.get(name) {
            full.clone()
        } else {
            return Err(refuse(
                "unknown_model",
                format!(
                    "unknown model {name:?} (full names: {}; aliases: {})",
                    names.join(", "),
                    aliases.keys().cloned().collect::<Vec<_>>().join(", ")
                ),
            ));
        };
        out.push(json!({"role": role, "model": full}));
    }
    let mut effort_by_role: BTreeMap<&str, &str> = BTreeMap::new();
    for spec in &opts.efforts {
        let Some((role, level)) = spec.split_once('=') else {
            return Err(refuse(
                "unknown_effort",
                format!("--effort takes <role>=<level>, got {spec:?}"),
            ));
        };
        if role == "reviewer" {
            return Err(refuse(
                "unknown_effort",
                "--effort reviewer=<level> is not supported: configure reviewer effort via execution.reviewers in the project profile",
            ));
        }
        if role != "worker" {
            return Err(refuse(
                "unknown_effort",
                format!("--effort role must be worker, got {role:?}"),
            ));
        }
        if effort_by_role.contains_key(role) {
            return Err(refuse(
                "unknown_effort",
                format!("--effort {role} given twice"),
            ));
        }
        if !matches!(level, "low" | "medium" | "high" | "xhigh") {
            return Err(refuse(
                "unknown_effort",
                format!("unknown effort {level:?} (expected one of: low, medium, high, xhigh)"),
            ));
        }
        effort_by_role.insert(role, level);
    }
    for (role, level) in effort_by_role {
        let Some(entry) = out.iter_mut().find(|p| p["role"] == role) else {
            return Err(refuse(
                "unknown_effort",
                format!("--effort {role}={level} requires --model {role}=<model>"),
            ));
        };
        entry["effort"] = json!(level);
    }
    af_core::sort::by(&mut out, &mut |a, b| {
        a["role"].as_str().cmp(&b["role"].as_str())
    });
    Ok(out)
}

// --- spec (#162, §13(d)) --------------------------------------------------------------------

const SPEC_ID_MAX: usize = 64;
/// §3·§31 2026-10-29: each trace section holds at most 32 entries of at most 1 KiB.
const TRACE_MAX: usize = 32;
const TRACE_BYTES: usize = 1024;

/// A parsed SPEC artifact: the criteria and the entry-skill C0 trace
/// (`## Assumptions`, `## Decision Sources`) — the trace is pinned beside the
/// items and is never a criterion (design §3 Spec revision, 2026-10-29).
pub struct SpecDoc {
    pub items: Vec<Value>,
    pub assumptions: Vec<Value>,
    pub decision_sources: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Items,
    Assumptions,
    DecisionSources,
}

pub fn parse_spec(text: &str) -> Result<Vec<Value>, String> {
    parse_spec_doc(text).map(|doc| doc.items)
}

fn valid_id(id: &str) -> bool {
    // §6 v2.10.11: at most 64 characters (and a free string, §5).
    !id.is_empty()
        && id.len() <= SPEC_ID_MAX
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub fn parse_spec_doc(text: &str) -> Result<SpecDoc, String> {
    let mut items: Vec<Value> = Vec::new();
    let mut assumptions: Vec<Value> = Vec::new();
    let mut decision_sources: Vec<String> = Vec::new();
    let mut section = Section::Items;
    for (n, line) in text.lines().enumerate() {
        let at = n + 1;
        // §6 v2.10.10: item lines, blank lines and `#` lines only; the two
        // trace headings open their section, any other `#` line closes it.
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with('#') {
            section = match line.trim_end() {
                "## Assumptions" => Section::Assumptions,
                "## Decision Sources" => Section::DecisionSources,
                _ => Section::Items,
            };
            continue;
        }
        match section {
            Section::Items => items_line(line, at, &mut items)?,
            Section::Assumptions => assumption_line(line, at, &mut assumptions)?,
            Section::DecisionSources => {
                let text = line
                    .strip_prefix("- ")
                    .map(str::trim)
                    .filter(|t| !t.is_empty() && t.len() <= TRACE_BYTES)
                    .ok_or_else(|| {
                        format!("line {at}: a decision source is `- <text>` (at most {TRACE_BYTES} bytes)")
                    })?;
                if decision_sources.len() == TRACE_MAX {
                    return Err(format!("line {at}: at most {TRACE_MAX} decision sources"));
                }
                decision_sources.push(text.to_owned());
            }
        }
    }
    if items.is_empty() {
        return Err("the SPEC has no item (`- <id>: <requirement> (verify: …)`)".to_owned());
    }
    Ok(SpecDoc {
        items,
        assumptions,
        decision_sources,
    })
}

fn start_spec_payload(path: &Path, bytes: &[u8]) -> R<Value> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| refuse("spec_invalid", format!("{}: not UTF-8", path.display())))?;
    let doc = parse_spec_doc(text)
        .map_err(|e| refuse("spec_invalid", format!("{}: {e}", path.display())))?;
    let mut payload = json!({"rev": 1, "cause": "initial", "artifact_path": ".agent-flow/spec.md",
                             "artifact_digest": af_core::ledger::sha256_hex(bytes), "items": doc.items});
    if !doc.assumptions.is_empty() {
        payload["assumptions"] = Value::Array(doc.assumptions);
    }
    if !doc.decision_sources.is_empty() {
        payload["decision_sources"] = json!(doc.decision_sources);
    }
    for (field, text) in af_core::secret::free_strings("spec.baselined", &payload) {
        if af_core::secret::secret_shaped(text).is_some() {
            return Err(refuse(
                "secret_shaped",
                format!(
                    "spec.baselined.{field} is secret-shaped; remove the credential \
                     from the SPEC and start again — nothing was recorded"
                ),
            ));
        }
    }
    Ok(payload)
}

fn assumption_line(line: &str, at: usize, out: &mut Vec<Value>) -> Result<(), String> {
    let bad = || {
        format!(
            "line {at}: an assumption is `- A<n>: <text> (source: user|agent|doc <ref>)` \
             (at most {TRACE_BYTES} bytes)"
        )
    };
    let rest = line.strip_prefix("- ").ok_or_else(bad)?;
    let (id, rest) = rest.split_once(": ").ok_or_else(bad)?;
    if !valid_id(id) {
        return Err(bad());
    }
    let rest = rest.trim_end();
    let open = rest.rfind(" (source: ").ok_or_else(bad)?;
    let text = rest[..open].trim();
    let source = rest[open + " (source: ".len()..]
        .strip_suffix(')')
        .ok_or_else(bad)?;
    let source_ok = matches!(source, "user" | "agent")
        || source
            .strip_prefix("doc ")
            .is_some_and(|r| !r.trim().is_empty() && !r.contains(' '));
    if text.is_empty() || line.len() > TRACE_BYTES || !source_ok {
        return Err(bad());
    }
    if out.iter().any(|a| a["id"] == id) {
        return Err(format!("line {at}: duplicate assumption id {id:?}"));
    }
    if out.len() == TRACE_MAX {
        return Err(format!("line {at}: at most {TRACE_MAX} assumptions"));
    }
    out.push(json!({"id": id, "text": text, "source": source}));
    Ok(())
}

fn items_line(line: &str, at: usize, items: &mut Vec<Value>) -> Result<(), String> {
    let Some(rest) = line.strip_prefix("- ") else {
        return Err(format!(
            "line {at}: not a SPEC item (`- <id>: <requirement> (verify: …)`), a blank line or a `#` line"
        ));
    };
    let bad = || {
        format!(
            "line {at}: a SPEC item is `- <id>: <requirement> (verify: test|symbol <target> | manual)`"
        )
    };
    let (id, rest) = rest.split_once(": ").ok_or_else(bad)?;
    if !valid_id(id) {
        return Err(bad());
    }
    let rest = rest.trim_end();
    let open = rest.rfind(" (verify: ").ok_or_else(bad)?;
    let requirement = rest[..open].trim();
    let verifier = rest[open + " (verify: ".len()..]
        .strip_suffix(')')
        .ok_or_else(bad)?;
    if verifier == "open" {
        // §3 2026-10-29: an open question is not run state.
        return Err(format!(
            "line {at}: an open question is not a SPEC item — answer it, or record the chosen answer \
             under `## Assumptions` as `- A<n>: <text> (source: agent)`"
        ));
    }
    let (kind, target) = match verifier.split_once(' ') {
        Some((k, t)) => (k, Some(t.trim())),
        None => (verifier, None),
    };
    let verifier = match (kind, target) {
        ("test" | "symbol", Some(t)) if !t.is_empty() && !t.contains(' ') => {
            json!({"kind": kind, "target": t})
        }
        ("manual", None) => json!({"kind": "manual", "target": null}),
        _ => {
            return Err(format!(
                "line {at}: verifier must be `test <name>`, `symbol <name>` or `manual`"
            ));
        }
    };
    if requirement.is_empty() {
        return Err(bad());
    }
    if items.iter().any(|i| i["spec_id"] == id) {
        return Err(format!("line {at}: duplicate spec id {id:?}"));
    }
    items.push(json!({"spec_id": id, "requirement": requirement, "verifier": verifier}));
    Ok(())
}

// --- skills overlay (R14, §7.1 (6)) -----------------------------------------------------------

struct Overlay {
    skills: Map<String, Value>,
    placements: Map<String, Value>,
    eval_custom: Option<Value>,
    copies: Vec<(String, Vec<u8>)>,
    banners: Vec<Value>,
    set: crate::skillset::Set,
    /// §32.x `feat/1b-skill-index`: `{node: index}` (empty = all inline).
    forms: Map<String, Value>,
    /// The T inputs the index nodes add.
    index: Option<Value>,
}

/// The bytes an index node's skills add to its render: the P3 rule and
/// index blocks plus the S6 path lines (§32.x `feat/1b-skill-index`).
fn index_floor(
    set: &crate::skillset::Set,
    skills: &serde_json::Map<String, Value>,
    node: &str,
    skills_dir: &str,
) -> usize {
    let mut total = af_core::render::SKILL_INDEX_RULE.len();
    for (name, _) in set.nodes.get(node).into_iter().flatten() {
        let Some(s) = set.skills.get(name) else {
            continue;
        };
        let files: Vec<(String, String, u64)> = skills[name]["files"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| {
                (
                    f["path"].as_str().unwrap_or("").to_owned(),
                    f["sha256"].as_str().unwrap_or("").to_owned(),
                    f["bytes"].as_u64().unwrap_or(0),
                )
            })
            .collect();
        let inject: Vec<(String, String, Vec<u8>)> = s
            .inject
            .iter()
            .map(|(p, b)| (p.clone(), af_core::ledger::sha256_hex(b), b.clone()))
            .collect();
        let body = af_core::render::SkillBody {
            name,
            sha256: &s.sha256,
            body: &s.bytes,
            cause: "",
            tier: s.tier,
            inject: inject
                .iter()
                .map(|(p, h, b)| (p.as_str(), h.as_str(), b.as_slice()))
                .collect(),
            index: None,
            mcp_index: None,
            required_read_dir: None,
        };
        let refs: Vec<(&str, &str, u64)> = files
            .iter()
            .map(|(p, h, b)| (p.as_str(), h.as_str(), *b))
            .collect();
        total += af_core::render::skill_index_block(&body, &refs).len();
        // S6: ` · read <name>/SKILL.md` and ` <name>/<inject>` per skill.
        total += name.len() + 17;
        total += inject
            .iter()
            .map(|(p, _, _)| name.len() + p.len() + 2)
            .sum::<usize>();
    }
    // S6: `skill files: <dir>/` once.
    total + skills_dir.len() + 15
}

/// Shared next-start floor for V27 and skill preflight. Callers supply the
/// captured companion pins; start never rereads a mutable skill directory here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn node_render_floor(
    loaded: &crate::compose::Loaded,
    node: &af_core::graph::Node,
    set: &crate::skillset::Set,
    forms: &serde_json::Map<String, Value>,
    skills: &serde_json::Map<String, Value>,
    items: &[af_core::record::SpecItem],
    digest: Option<&str>,
    copy_dir: &str,
    subagents: af_core::policy::Subagents,
    reviewers: usize,
) -> Option<(af_core::render::Floor, usize)> {
    let reference = node.param_str("prompt_ref").unwrap_or("");
    let prompt = loaded
        .prompts
        .iter()
        .find(|(r, _)| r == reference)
        .map(|(r, b)| (r.as_str(), b.as_slice()));
    let mut floor = af_core::render::floor(
        &node.name,
        node.kind,
        prompt,
        &[],
        (!items.is_empty()).then_some((1, items)),
        digest.map(|d| (".agent-flow/spec.md", d)),
        &[],
        reviewers.max(2),
        copy_dir,
        subagents,
    )?;
    let skill_bytes = if forms.contains_key(&node.name) {
        index_floor(
            set,
            skills,
            &node.name,
            &format!("{copy_dir}/../bundle/skills"),
        )
    } else {
        set.nodes
            .get(&node.name)
            .into_iter()
            .flatten()
            .filter_map(|(name, _)| set.skills.get(name))
            .map(|s| {
                s.bytes.len() + 160 + s.inject.iter().map(|(_, b)| b.len() + 160).sum::<usize>()
            })
            .sum()
    };
    if skill_bytes > 0 {
        floor.sections.push(("skills", skill_bytes));
    }
    Some((floor, skill_bytes))
}

/// The floor under-counts the real bound render by 1.2–2.4 KB (#12 L,
/// 2026-11-08: five attach sets, `start` estimate vs the hook output); this
/// margin makes all five measured cases classify right (warned ⇔ the render
/// left `full`).
const HOOK_ESTIMATE_GAP: usize = 2500;

pub(crate) fn hook_warning(
    node: &str,
    floor: &af_core::render::Floor,
    skill_bytes: usize,
) -> Option<crate::skillset::Finding> {
    // The measured gap came from skill-attached nodes only (#12 L).
    let gap = if skill_bytes > 0 {
        HOOK_ESTIMATE_GAP
    } else {
        0
    };
    let cap = af_host::caps::capabilities(af_host::Host::Claude)
        .and_then(|c| c.inject_render.max_bytes)
        .and_then(|m| usize::try_from(m).ok())
        .filter(|cap| floor.bytes() + gap > *cap)?;
    Some(crate::skillset::Finding {
        code: "W-HOOK",
        refusal: None,
        reason: None,
        message: format!(
            "hook size: node {node} render floor ≈{} B (skills {skill_bytes} B) + the measured estimate gap {gap} B > the Claude hook context limit {cap} B — in a stage-1 Claude session that render goes as a file pointer and only the variable suffix is inline (`render.submitted.scope: suffix`); an estimate, nothing is blocked",
            floor.bytes()
        ),
    })
}

/// Decide each agent-step node's skill form and pin the index nodes'
/// skill directories (§32.x `feat/1b-skill-index`): companion files go into
/// `skills[name].files`, and SKILL.md, the inject files and the companions
/// are copied at `bundle/skills/<name>/<path>`.
fn index_overlay(overlay: &mut Overlay, loaded: &crate::compose::Loaded) {
    let steps: Vec<&str> = loaded
        .expanded
        .graph
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.kind,
                af_core::graph::Kind::AgentStep | af_core::graph::Kind::Plan
            )
        })
        .map(|n| n.name.as_str())
        .collect();
    overlay.forms = overlay.set.forms(|node| steps.contains(&node));
    let mut file_inputs = serde_json::Map::new();
    let mut copies = Vec::new();
    let mut banners = Vec::new();
    for s in overlay.set.indexed(&overlay.forms) {
        let (files, mut skipped) = overlay.set.companions_in(s);
        // T, the pin and the copies must describe the same captured bytes.
        // A second directory scan can race a local companion edit.
        file_inputs.insert(
            s.name.clone(),
            json!(crate::skillset::companion_digest(&files)),
        );
        // A skipped path enters the pin and a banner: never a secret-shaped one.
        skipped.retain(|(path, _)| af_core::secret::secret_shaped(path).is_none());
        let name = &s.name;
        copies.push((format!("skills/{name}/SKILL.md"), s.bytes.clone()));
        for (path, bytes) in s.inject.iter().chain(&files) {
            copies.push((format!("skills/{name}/{path}"), bytes.clone()));
        }
        if let Some(pin) = overlay.skills.get_mut(name) {
            if !files.is_empty() {
                pin["files"] = crate::skillset::companion_pin(&files);
            }
            if !skipped.is_empty() {
                pin["skipped"] = Value::Array(
                    skipped
                        .iter()
                        .map(|(path, reason)| json!({"path": path, "reason": reason}))
                        .collect(),
                );
            }
        }
        if !skipped.is_empty() {
            banners.push(banner(
                "W-SKILL-FILES",
                format!(
                    "skill {name}: {} companion file(s) not pinned ({}) — the index names only the pinned files",
                    skipped.len(),
                    skipped
                        .iter()
                        .map(|(p, r)| format!("{p}: {r}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
    }
    overlay.index = (!overlay.forms.is_empty())
        .then(|| json!({"skill_forms": overlay.forms, "skill_files": file_inputs}));
    overlay.copies.extend(copies);
    overlay.banners.extend(banners);
}

fn overlay_with_experiences(
    ctx: &Ctx,
    decls: &Decls,
    comp: &Composition,
    skip_ctx: Option<&crate::skillset::SkipContext>,
) -> R<Overlay> {
    let mut ov = overlay(ctx, decls, comp, skip_ctx)?;
    for exp_file in crate::playbook::discover_experience(&ctx.leader) {
        ov.copies.push((
            format!("experience/{}/{}", exp_file.domain, exp_file.rel_in_domain),
            exp_file.bytes,
        ));
    }
    Ok(ov)
}

/// The attach overlay of `comp` (the resolver `af skill` shares,
/// `crate::skillset`): V22–V28 errors refuse the start, warnings are banners.
fn overlay(
    ctx: &Ctx,
    decls: &Decls,
    comp: &Composition,
    skip_ctx: Option<&crate::skillset::SkipContext>,
) -> R<Overlay> {
    let key = format!("{}@{}", comp.id, comp.version);
    let set = crate::skillset::overlay_with_context(
        &ctx.leader,
        decls,
        &decls.skills_staging,
        &key,
        skip_ctx,
    );
    if let Some(first) = set.errors.first() {
        // V22 keeps the refusal code `unknown_skill`, the other checks are
        // declaration errors (§32.x PR 16), except where §33.3·§33.9 name
        // their own (`unsupported_manifest`, `skill_encoding`,
        // `skill_dependency`), and a team-source copy that is not the pin is
        // `skills_out_of_sync` (§32.x `feat/1b-skill-sources`).
        let mut r = refuse(
            first.refusal(),
            format!("{}: {} — nothing was written", first.code, first.message),
        );
        r.extra.insert(
            "errors".into(),
            Value::Array(
                set.errors
                    .iter()
                    .map(crate::skillset::Finding::value)
                    .collect(),
            ),
        );
        return Err(r);
    }
    let mut skills = Map::new();
    let mut copies = Vec::new();
    for (node, list) in &set.nodes {
        for (name, cause) in list {
            let s = &set.skills[name];
            if !skills.contains_key(name) {
                let mut pin = json!({
                    "sha256": s.sha256, "tier": s.tier, "bytes": s.bytes.len(), "inject": s.inject_pin(),
                    "available": [], "source": s.source,
                    "eval_status": if s.tier == "kit" { "candidate" } else { "custom" },
                    "shadows": s.shadows, "host_delivery": "offered", "attached_to": [],
                    "locked": s.locked, "shadowable": s.shadowable,
                });
                if s.required_read || s.locked {
                    pin["required_read"] = json!(true);
                }
                skills.insert(name.clone(), pin);
                copies.push((format!("skill-{name}.md"), s.bytes.clone()));
                for (k, (_, bytes)) in s.inject.iter().enumerate() {
                    copies.push((crate::interp::inject_copy(name, k), bytes.clone()));
                }
            }
            // The pin's cause is `dependency_of` (§11 R14·§33.9); the
            // requirer stays in the `af skill` rows.
            let cause = if cause.starts_with("dependency_of:") {
                "dependency_of"
            } else {
                cause.as_str()
            };
            skills[name]["attached_to"]
                .as_array_mut()
                .expect("array")
                .push(json!({"path": node, "cause": cause}));
        }
    }
    let placements = set.placements();
    let team_attach = decls
        .team
        .as_ref()
        .is_some_and(|t| t.skills["attach"][&key].is_object());
    let eval_custom = (!set.nodes.is_empty()).then(|| {
        json!({"custom": {
            "cause": "attach_overlay",
            "overlay": {
                "team": decls.team_bytes.as_ref().filter(|_| team_attach)
                    .map(|b| json!({"path": ".agent-flow/team.yaml", "sha256": af_core::ledger::sha256_hex(b)})),
                "local": decls.skills_local_bytes.as_ref().map(|b| json!({"sha256": af_core::ledger::sha256_hex(b)})),
                "staging": set.staged_seq_max.map(|seq| json!({"seq_max": seq})),
            },
        }})
    });
    let mut banners: Vec<Value> = set
        .warnings
        .iter()
        .map(crate::skillset::Finding::banner)
        .collect();
    if let Some(seq) = set.staged_seq_max {
        banners.push(banner(
            "W-SKILL-STAGED",
            format!(
                "staging 선언 적용(이 run의 bundle만): 스킬 staging seq ≤ {seq} — pending — `af skill apply`로 선언 파일에 반영"
            ),
        ));
    }
    Ok(Overlay {
        skills,
        placements,
        eval_custom,
        copies,
        banners,
        set,
        forms: Map::new(),
        index: None,
    })
}

// --- repository checks (§7.1 (2)) ------------------------------------------------------------

const EXECUTABLE_KEYS: [&str; 9] = [
    "core.hookspath",
    "core.sshcommand",
    "core.pager",
    "core.editor",
    "core.askpass",
    "sequence.editor",
    "credential.helper",
    "gpg.program",
    "core.gitproxy",
];

fn falsy(v: &str) -> bool {
    matches!(
        v.to_ascii_lowercase().as_str(),
        "false" | "no" | "off" | "0" | ""
    )
}

fn repository_checks(ctx: &Ctx) -> R<()> {
    if fs::symlink_metadata(ctx.common.join("shallow")).is_ok() {
        return Err(refuse(
            "repository",
            "a shallow repository cannot prove ancestry (`--is-ancestor`); unshallow it first",
        ));
    }
    let config = ctx.common.join("config");
    let config_arg = config.to_string_lossy().into_owned();
    let out = ctx
        .ctl
        .observe(
            &ctx.leader,
            &[
                "config",
                "--file",
                &config_arg,
                "--includes",
                "--list",
                "-z",
            ],
        )
        .map_err(git_refusal)?;
    for entry in out.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let text = String::from_utf8_lossy(entry);
        let (key, value) = text.split_once('\n').unwrap_or((&text, ""));
        let key = key.to_ascii_lowercase();
        let why = match key.as_str() {
            "extensions.worktreeconfig" if !falsy(value) => {
                Some("extensions.worktreeConfig is set")
            }
            "extensions.refstorage" if value.eq_ignore_ascii_case("reftable") => {
                Some("reftable ref storage")
            }
            "core.logallrefupdates" if falsy(value) => {
                Some("core.logAllRefUpdates=false (no ff could be recorded)")
            }
            "core.fsmonitor" if !falsy(value) && !value.eq_ignore_ascii_case("true") => {
                Some("core.fsmonitor names an executable")
            }
            // §7.1 (2) v2.10.10: an include brings config the check did not
            // read as the repository's own — refused outright (B1).
            k if k.starts_with("include.") || k.starts_with("includeif.") => {
                Some("the repository config includes another config file")
            }
            k if EXECUTABLE_KEYS.contains(&k)
                || (k.starts_with("credential.") && k.ends_with(".helper")) =>
            {
                Some("the repository config names an executable")
            }
            k if (k.starts_with("filter.")
                && (k.ends_with(".clean")
                    || k.ends_with(".smudge")
                    || k.ends_with(".process")))
                || (k.starts_with("diff.")
                    && (k.ends_with(".textconv") || k.ends_with(".command")))
                || (k.starts_with("merge.") && k.ends_with(".driver"))
                || (k.starts_with("gpg.") && k.ends_with(".program")) =>
            {
                Some("the repository config names an executable")
            }
            _ => None,
        };
        if let Some(why) = why {
            return Err(refuse(
                "repository",
                format!(
                    "{why} ({key}); the run cannot observe this repository safely \
                     (policy.repo_config_executables: refuse)"
                ),
            ));
        }
    }
    Ok(())
}

/// A ref name an untrusted repository could make into a git option or a
/// revision expression is refused before it reaches git (multi r1 rule (2)).
fn check_branch_name(ctx: &Ctx, name: &str, what: &str) -> R<()> {
    let bad = name.is_empty()
        || name.starts_with('-')
        || name.contains(char::is_whitespace)
        || name.contains("..");
    if bad
        || ctx
            .ctl
            .observe(&ctx.leader, &["check-ref-format", "--branch", name])
            .is_err()
    {
        return Err(refuse(
            "bad_ref",
            format!("{what} {name:?} is not a branch name git accepts as a ref"),
        ));
    }
    Ok(())
}

// --- state root (#6·#161, packaging r1 P5) ------------------------------------------------------

fn state_root() -> R<PathBuf> {
    af_install::state_root::state_root(&af_install::state_root::Env::from_process())
        .map_err(|e| refuse("state_root", e))
}

pub(crate) fn unsafe_dir(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    unsafe_dir_metadata(path, &meta)
}

fn unsafe_dir_metadata(path: &Path, meta: &fs::Metadata) -> Option<String> {
    if meta.file_type().is_symlink() {
        return Some(format!("{} is a symlink", path.display()));
    }
    if !meta.is_dir() {
        return Some(format!("{} is not a directory", path.display()));
    }
    if meta.uid() != rustix::process::getuid().as_raw() {
        return Some(format!("{} is owned by another user", path.display()));
    }
    if meta.permissions().mode() & 0o022 != 0 {
        return Some(format!("{} is writable by group or others", path.display()));
    }
    None
}

fn check_state_root(state: &Path, repo_id: Option<&str>) -> R<()> {
    if let Some(parent) = state.parent()
        && let Ok(meta) = fs::metadata(parent)
    {
        let mode = meta.permissions().mode();
        if mode & 0o002 != 0 && mode & 0o1000 == 0 {
            return Err(refuse(
                "state_root",
                format!(
                    "{} is world-writable without the sticky bit",
                    parent.display()
                ),
            ));
        }
    }
    let worktrees = state.join("worktrees");
    for path in [state.to_path_buf(), worktrees.clone()]
        .into_iter()
        .chain(repo_id.map(|id| worktrees.join(id)))
    {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(refuse(
                    "state_root",
                    format!("cannot inspect {}: {e}", path.display()),
                ));
            }
        };
        if let Some(why) = unsafe_dir_metadata(&path, &meta) {
            return Err(refuse(
                "state_root",
                format!("unsafe state root: {why} (the central workspace root is never shared)"),
            ));
        }
    }
    Ok(())
}

/// The repository id (§3 v2.10.10·v2.10.11, #140): `af_install::repoid` —
/// created once, restored from the runs' `run.created.repo_id` when damaged,
/// `InvalidData` when damaged with nothing recorded.
pub fn repo_id(common: &Path) -> io::Result<String> {
    af_install::repoid::resolve(common)
}

// --- ids, records ------------------------------------------------------------------------------

fn random_bytes(n: usize) -> io::Result<Vec<u8>> {
    crate::seams::random_bytes(n)
}

/// A UUIDv7 (ms timestamp, version 7, variant 10), lowercase.
pub fn uuidv7() -> io::Result<String> {
    crate::seams::uuidv7()
}

fn hex_string(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn nonce() -> io::Result<String> {
    random_bytes(16).map(|b| hex_string(&b))
}

pub fn record(
    kind: &str,
    payload: Value,
    actor: Value,
    task: Option<&str>,
    attempt: Option<u64>,
) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("ts".into(), json!(crate::seams::record_ts()));
    map.insert("type".into(), json!(kind));
    map.insert("actor".into(), actor);
    map.insert("payload".into(), payload);
    map.insert("schema".into(), json!(af_core::record::SCHEMA));
    if let Some(task) = task {
        map.insert("task".into(), json!(task));
    }
    if let Some(attempt) = attempt {
        map.insert("attempt".into(), json!(attempt));
    }
    map
}

pub fn controller_actor() -> Value {
    json!({"kind": "controller", "user": {"uid": rustix::process::getuid().as_raw()}})
}

fn principal_actor(p: Principal) -> Value {
    let mut actor = json!({"kind": p.kind(), "user": {"uid": rustix::process::getuid().as_raw()}});
    if let Some(host) = p.host() {
        actor["host"] = json!(host);
    }
    actor
}

/// Seal `records` into a genesis ledger (the common secret check of §5 runs here).
fn seal_all(run: &str, records: Vec<Map<String, Value>>) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    for mut r in records {
        r.insert("run".into(), json!(run));
        let line = if bytes.is_empty() {
            af_core::ledger::seal_genesis(run, r)?
        } else {
            af_core::seal_next(&bytes, run, r)?
        };
        bytes.extend_from_slice(&line);
    }
    Ok(bytes)
}

fn prompt_protocol_digest() -> String {
    let mut parts = Map::new();
    for path in af_install::asset_paths() {
        if path == "skills/agent-flow/SKILL.md" || path.starts_with("templates/") {
            let bytes = af_install::asset_bytes(&path).expect("listed");
            parts.insert(path.clone(), json!(af_core::ledger::sha256_hex(bytes)));
        }
    }
    af_core::ledger::sha256_hex(&af_core::ledger::canonical(&json!({
        "render_format": RENDER_FORMAT,
        "assets": parts,
        "render": af_core::ledger::sha256_hex(af_core::render::protocol_text().as_bytes()),
        "review": af_core::ledger::sha256_hex(af_review::prompt::protocol_text().as_bytes()),
    })))
}

// --- the base (#159·#208) ------------------------------------------------------------------------

struct Base {
    oid: String,
    selected_by: &'static str,
}

fn upstream_candidates(ctx: &Ctx, base: &str) -> R<Vec<String>> {
    let mut out = vec![format!("refs/heads/{base}")];
    let remote = ctx
        .ctl
        .run(
            &ctx.leader,
            gitctl::Mode::Observe,
            &["config", "--get", &format!("branch.{base}.remote")],
        )
        .map_err(git_refusal)?;
    let merge = ctx
        .ctl
        .run(
            &ctx.leader,
            gitctl::Mode::Observe,
            &["config", "--get", &format!("branch.{base}.merge")],
        )
        .map_err(git_refusal)?;
    let value = |a: &(i32, Vec<u8>, Vec<u8>)| -> Option<String> {
        (a.0 == 0).then(|| String::from_utf8_lossy(&a.1).trim().to_owned())
    };
    if let (Some(remote), Some(merge)) = (value(&remote), value(&merge))
        && let Some(branch) = merge.strip_prefix("refs/heads/")
        && !remote.starts_with('-')
        && remote != "."
    {
        out.push(format!("refs/remotes/{remote}/{branch}"));
    }
    let origin = format!("refs/remotes/origin/{base}");
    if !out.contains(&origin) {
        out.push(origin);
    }
    Ok(out)
}

/// v1 #208 on `--reuse-existing-worktree`: of the merge-bases of the
/// checkout with the declared base and its upstream candidates, the most
/// descendant; when no order is provable, the remote's (already integrated).
fn reuse_base(ctx: &Ctx, base: &str, head: &str) -> R<Base> {
    let mut bases: Vec<(String, bool)> = Vec::new();
    for candidate in upstream_candidates(ctx, base)? {
        if ctx
            .ctl
            .commit_of(&ctx.leader, &candidate)
            .map_err(git_refusal)?
            .is_none()
        {
            continue;
        }
        let out = ctx
            .ctl
            .observe(
                &ctx.leader,
                &["merge-base", "--end-of-options", head, &candidate],
            )
            .map_err(git_refusal)?;
        let oid = String::from_utf8_lossy(&out).trim().to_owned();
        if !oid.is_empty() && !bases.iter().any(|(b, _)| *b == oid) {
            bases.push((oid, candidate.starts_with("refs/remotes/")));
        }
    }
    if bases.is_empty() {
        return Err(refuse(
            "missing_base",
            format!("the declared base {base:?} does not exist"),
        ));
    }
    for (oid, _) in &bases {
        let mut descendant = true;
        for (other, _) in &bases {
            if other != oid
                && !ctx
                    .ctl
                    .is_ancestor(&ctx.leader, other, oid)
                    .map_err(git_refusal)?
            {
                descendant = false;
                break;
            }
        }
        if descendant {
            return Ok(Base {
                oid: oid.clone(),
                selected_by: "reuse_merge_base",
            });
        }
    }
    let remote = bases
        .iter()
        .find(|(_, remote)| *remote)
        .unwrap_or(&bases[0]);
    Ok(Base {
        oid: remote.0.clone(),
        selected_by: "reuse_merge_base",
    })
}

// --- machine config carry (#142) -----------------------------------------------------------------

fn matches_glob(pattern: &str, name: &str) -> bool {
    fn go(p: &[u8], n: &[u8]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some(b'*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some(b'?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    go(pattern.as_bytes(), name.as_bytes())
}

/// Copy the `cwd`-scope host registrations into a new int ws (design §32.x
/// `feat/1b-multi` 2; U2 (4), P17) through the #142 [`carry`] — the same
/// refusals, the same journal — and say what `ws.allocated` records:
/// `{host: {file, digest, carry: none|copied|skipped}}`, `null` with no host.
/// A Codex copy needs Codex's per-path trust there (`setup.host_notes`).
fn carry_registrations(
    record: &af_install::kitjson::KitRecord,
    leader: &Path,
    ws: &Path,
    setup: &mut Value,
) -> Value {
    let Some(regs) = record.value["host_registrations"].as_object() else {
        return Value::Null;
    };
    if regs.is_empty() {
        return Value::Null;
    }
    let mut out = Map::new();
    let mut notes = Vec::new();
    for (host, reg) in regs {
        let Some(file) = reg.get("file").and_then(Value::as_str) else {
            continue;
        };
        let scope = af_host::Host::parse(host)
            .and_then(af_host::caps::capabilities)
            .and_then(|c| {
                c.registration
                    .iter()
                    .find(|r| r.file == file)
                    .map(|r| r.scope)
            });
        if scope != Some(af_host::caps::RegistrationScope::Cwd) {
            out.insert(
                host.clone(),
                json!({"file": file, "digest": reg.get("digest").cloned().unwrap_or(Value::Null),
                       "carry": "none"}),
            );
            continue;
        }
        let copied = carry(leader, ws, &[file.to_owned()]);
        let ok = copied["copied"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c == file));
        for key in ["copied", "skipped"] {
            if let (Some(into), Some(items)) = (setup[key].as_array_mut(), copied[key].as_array()) {
                into.extend(items.iter().cloned());
            }
        }
        let digest = ok
            .then(|| {
                af_install::fsutil::read_regular(&ws.join(file))
                    .ok()
                    .flatten()
            })
            .flatten()
            .map(|b| af_core::ledger::sha256_hex(&b));
        let carried = if digest.is_some() {
            "copied"
        } else {
            "skipped"
        };
        out.insert(
            host.clone(),
            json!({"file": file, "digest": digest, "carry": carried}),
        );
        if carried == "copied"
            && let Some(trust) =
                af_host::Host::parse(host).and_then(af_host::caps::copied_hooks_trust)
        {
            notes.push(format!(
                "{host}: the agent-flow hooks were copied into {} — {trust}",
                ws.join(file).display()
            ));
        }
    }
    if !notes.is_empty() {
        setup["host_notes"] = json!(notes);
    }
    Value::Object(out)
}

/// Carry the `af skill apply` copies of the `cwd`-scope hosts that were
/// carried (design §32.x `feat/1b-multi` 2): a host that reads its
/// registration from the session checkout reads its skill root there too.
/// Only copies apply still owns (the leader bytes = the recorded sha256)
/// follow, through the same #142 [`carry`]; a user-edited or unreadable
/// copy stays behind. Returns the `{path, sha256}` rows `ws.allocated`
/// records (`skill_exports`).
fn carry_skill_exports(
    host_registrations: &Value,
    leader: &Path,
    ws: &Path,
    setup: &mut Value,
) -> Vec<Value> {
    let carried_hosts: Vec<&str> = host_registrations
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(_, r)| r["carry"] == "copied")
                .map(|(h, _)| h.as_str())
                .collect()
        })
        .unwrap_or_default();
    if carried_hosts.is_empty() {
        return Vec::new();
    }
    let Ok(root) = af_install::fsutil::Root::open(leader) else {
        return Vec::new();
    };
    let Ok((_, Some(files))) = af_install::skill_export::read_record(&root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (path, rec) in &files {
        let for_carried = rec["hosts"].as_array().is_some_and(|hs| {
            hs.iter()
                .any(|h| h.as_str().is_some_and(|h| carried_hosts.contains(&h)))
        });
        let Some(recorded) = rec["sha256"].as_str() else {
            continue;
        };
        let owned = af_install::fsutil::read_regular(&leader.join(path))
            .ok()
            .flatten()
            .is_some_and(|b| af_core::ledger::sha256_hex(&b) == recorded);
        if !for_carried || !owned {
            continue;
        }
        let copied = carry(leader, ws, std::slice::from_ref(path));
        for key in ["copied", "skipped"] {
            if let (Some(into), Some(items)) = (setup[key].as_array_mut(), copied[key].as_array()) {
                into.extend(items.iter().cloned());
            }
        }
        if copied["copied"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c == path.as_str()))
        {
            out.push(json!({"path": path, "sha256": recorded}));
        }
    }
    out
}

fn carry(leader: &Path, ws: &Path, patterns: &[String]) -> Value {
    let mut copied = Vec::new();
    let mut skipped = Vec::new();
    for pattern in patterns {
        let (dir, last) = pattern.rsplit_once('/').unwrap_or(("", pattern.as_str()));
        let names: Vec<String> = if last.contains(['*', '?']) {
            fs::read_dir(leader.join(dir))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| matches_glob(last, n))
                .map(|n| {
                    if dir.is_empty() {
                        n
                    } else {
                        format!("{dir}/{n}")
                    }
                })
                .collect()
        } else {
            vec![pattern.clone()]
        };
        if names.is_empty() {
            skipped.push(json!({"path": pattern, "why": "missing"}));
        }
        for rel in names {
            let why = if rel.split('/').any(|p| p == ".." || p.is_empty()) {
                Some("escapes")
            } else if symlink_component(leader, &rel).is_some()
                || symlink_component(ws, &rel).is_some()
            {
                Some("symlink")
            } else if fs::symlink_metadata(ws.join(&rel)).is_ok() {
                Some("exists")
            } else if !fs::metadata(leader.join(&rel)).is_ok_and(|m| m.is_file()) {
                Some("missing")
            } else {
                None
            };
            if let Some(why) = why {
                skipped.push(json!({"path": rel, "why": why}));
                continue;
            }
            let result = (|| -> io::Result<()> {
                let bytes = fs::read(leader.join(&rel))?;
                let target = ws.join(&rel);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mode = fs::metadata(leader.join(&rel))?.permissions().mode() & 0o777;
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?;
                std::io::Write::write_all(&mut file, &bytes)?;
                fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;
                Ok(())
            })();
            match result {
                Ok(()) => copied.push(json!(rel)),
                Err(e) => skipped.push(json!({"path": rel, "why": format!("copy failed: {e}")})),
            }
        }
    }
    json!({"copied": copied, "skipped": skipped})
}

// --- the command ---------------------------------------------------------------------------------

struct Plan {
    run: String,
    request_id: Option<String>,
    origin: Option<String>,
    scope_root: Option<String>,
    scope_delegated: bool,
    ws_name: String,
    ws_path: PathBuf,
    reuse: bool,
    adopted_head: Option<String>,
    base: String,
    branch: String,
    state: PathBuf,
    repo_id: String,
    records: Vec<Map<String, Value>>,
    secret: String,
    composition: Vec<u8>,
    selected_inputs: Vec<crate::selected_inputs::Snapshot>,
    /// `(prompt_ref, bytes)`: copied to `bundle/<prompt_ref>`.
    prompt_copies: Vec<(String, Vec<u8>)>,
    skill_copies: Vec<(String, Vec<u8>)>,
    profile_copies: Vec<(String, Vec<u8>)>,
    spec: Option<Vec<u8>>,
    carry: Vec<String>,
    report: Value,
}

pub(crate) fn detect_stacks(top: &Path, leader: &Path, git: &Path, decls: &Decls) -> R<Report> {
    let depth = envelope(decls)
        .get("detect")
        .and_then(|d| d.get("max_depth"))
        .and_then(Value::as_u64)
        .map_or(af_core::detect::DEFAULT_MAX_DEPTH, |d| d as u32);
    stack::detect_at(top, leader, git, depth)
        .map_err(|e| fail("git_unavailable", format!("stack detection: {e}")))
}

pub(crate) fn selected_profile_uses_gate_mode(
    top: &Path,
    leader: &Path,
    profile: Option<&str>,
    decls: &Decls,
    env_profile: Option<&str>,
    detect: impl FnOnce() -> Option<Report>,
) -> bool {
    let selection = match declared_selection(profile, decls, env_profile) {
        Ok(Some(selection)) => Some(selection),
        Ok(None) => detect().and_then(|report| detected_selection(&report).ok()),
        Err(_) => None,
    };
    selection.is_some_and(|selection| {
        secret_free(&selection.stacks).is_ok()
            && check_selection(&selection.stacks).is_ok()
            && selection
                .stacks
                .iter()
                .filter_map(|stack| resolve_one(top, leader, stack).ok())
                .any(|stack| stack.resolved.uses_gate_mode)
    })
}

/// The stack pin of a `start` (R15 K-P2·V30·V31·W-P1–W-P5): detection is a
/// proposal, the selection order applies once, the result is checked against
/// the catalogue and the team envelope. `af stack list|check` and the
/// staging previews call the same function (PR 17), so what they show is
/// what the next `start` pins. `previous` is the stack pin of the latest
/// readable earlier run: banners are full on a new pin and a badge when the
/// pin repeats (R14 review #16); it never changes the pin.
pub(crate) fn pin_stacks(
    top: &Path,
    leader: &Path,
    tool: &Path,
    profile: Option<&str>,
    decls: &Decls,
    previous: Option<&Value>,
) -> R<StackPins> {
    let env_profile = std::env::var("AGENT_FLOW_PROFILE").ok();
    let report = detect_stacks(top, leader, tool, decls)?;
    let selection = select(profile, decls, &report, env_profile.as_deref())?;
    secret_free(&selection.stacks)?;
    let pinned = resolve_stacks(top, leader, &selection.stacks)?;
    let first = pinned.first().ok_or_else(no_stacks)?;
    run_sections_agree(&pinned)?;
    // `require_gates` per stack (§32.x feat/1b-stack-verify): a stack whose
    // verify proves nothing.
    let empty: Vec<&str> = pinned
        .iter()
        .filter(|p| required_gate_count(&p.resolved.profile) == 0)
        .map(|p| p.stack.id.as_str())
        .collect();
    let required = if empty.is_empty() { 1 } else { 0 };
    let require = envelope(decls)
        .get("require_gates")
        .and_then(Value::as_str)
        .unwrap_or("warn")
        .to_owned();
    let mut banners: Vec<Value> = Vec::new();
    let require_reason = (required == 0).then_some(if selection.fallback {
        "unsupported_stack"
    } else {
        "declared_no_gates"
    });
    if let Some(reason) = require_reason {
        if require == "refuse" {
            return Err(refuse(
                "require_gates",
                format!(
                    "the pinned profile {} has no required gate ({reason}) and the team envelope \
                 requires gates; declare a gate or change the team envelope",
                    if pinned.len() == 1 {
                        first.stack.profile.clone()
                    } else {
                        format!("of stack(s) {}", empty.join(", "))
                    }
                ),
            ));
        }
        banners.push(banner(
            "W-P3",
            if pinned.len() == 1 {
                format!("필수 gate 0: verify가 아무것도 증명하지 않음 ({reason})")
            } else {
                format!(
                    "필수 gate 0: 스택 {}의 verify가 아무것도 증명하지 않음 ({reason})",
                    empty.join(", ")
                )
            },
        ));
    }
    let verify_stacks = if selection.team_declared {
        envelope(decls)
            .get("verify")
            .and_then(|v| v.get("stacks"))
            .and_then(Value::as_str)
            .unwrap_or("all")
            .to_owned()
    } else {
        "all".to_owned()
    };
    let policy = json!({
        "verify": {"stacks": verify_stacks},
        "require_gates": require,
        "require_gates_reason": require_reason,
    });
    let projection: Vec<Value> = pinned
        .iter()
        .map(|p| {
            json!({
                "id": p.stack.id, "profile": p.stack.profile, "digest": p.resolved.digest,
                "root": p.stack.root, "provision_root": p.stack.provision_root,
                "depends_on": p.stack.depends_on, "gates_always": p.stack.gates_always,
            })
        })
        .collect();
    let effective_digest = af_core::ledger::sha256_hex(&af_core::ledger::canonical(
        &json!({"stacks": projection, "policy": policy}),
    ));
    let stack_pins: Vec<Value> = pinned
    .iter()
    .enumerate()
    .map(|(i, p)| {
        json!({
            "id": p.stack.id, "profile": p.stack.profile, "digest": p.resolved.digest,
            "root": p.stack.root, "provision_root": p.stack.provision_root,
            "depends_on": p.stack.depends_on, "gates_always": p.stack.gates_always,
            "selected_by": p.stack.selected_by, "overrides_team": p.stack.overrides_team,
            "ignored_overrides": selection.ignored, "signals": p.stack.signals,
            "disagreement": if i == 0 { selection.disagreement.clone().unwrap_or(Value::Null) } else { Value::Null },
            "local_override_digest": p.resolved.local_override_digest,
        })
    })
    .collect();
    let team_stacks = decls.team.as_ref().and_then(|t| t.stacks.clone());
    let allow: Vec<String> = decls
        .team
        .as_ref()
        .map(|t| t.envelope.allow_override.clone())
        .unwrap_or_default();
    let declaration_digest = stacks::declaration_digest(
        team_stacks.as_deref().map(|s| (s, allow.as_slice())),
        decls.local.as_ref(),
        &decls.staging,
    );
    if pinned.iter().any(|p| p.stack.selected_by == "auto") {
        banners.push(banner(
            "W-P1",
            "확정되지 않은 스택(auto) — `af stack confirm --from-detect`로 확정",
        ));
    }
    if selection.disagreement.is_some() {
        banners.push(banner(
            "W-P2",
            "팀 pin과 탐지가 다름 — 차단 아님, 다음 확인 때 반영",
        ));
    }
    if !selection.ignored.is_empty() {
        banners.push(banner(
            "W-P5",
            format!(
                "팀 pin이 정본 — 무시한 override: {}",
                selection.ignored.join(", ")
            ),
        ));
    }

    let staged = pinned
        .iter()
        .filter(|p| p.stack.selected_by == "staging")
        .count();
    if staged > 0 {
        banners.push(banner(
            "W-STAGED",
            format!(
                "staging 선언 적용(이 run의 bundle만): 스택 {staged}개 — pending — `af stack apply`로 선언 파일에 반영"
            ),
        ));
    }
    let repeated = previous.is_some_and(|p| *p == banner_key(&stack_pins, &effective_digest));
    for b in &mut banners {
        b["size"] = json!(if repeated { "badge" } else { "full" });
    }
    Ok(StackPins {
        pinned,
        stack_pins,
        policy,
        report,
        declaration_digest,
        effective_digest,
        banners,
    })
}

/// The largest Gradle init script `start` pins (§32.x feat/1a-gradle-home-provision).
const INIT_SCRIPT_MAX: u64 = 64 * 1024;

/// A bundle copy: `(name, bytes)`.
type BundleCopy = (String, Vec<u8>);

/// The stack's declared Gradle init scripts, read once and checked: the pin
/// entries `{source, name, sha256}` (declaration order) and the bundle
/// copies. A script inside a root an agent or the run can write (`roots`)
/// is refused — its code would run inside verify.
fn pin_init_scripts(p: &Pinned, roots: &[PathBuf]) -> R<(Vec<Value>, Vec<BundleCopy>)> {
    let Some(declared) = p.profile()["provision"]["gradle"]["init_scripts"].as_array() else {
        return Ok((vec![], vec![]));
    };
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute());
    let mut pins = Vec::new();
    let mut copies = Vec::new();
    for (i, item) in declared.iter().enumerate() {
        let source = item.as_str().unwrap_or("");
        let field = format!("stack {}: provision.gradle.init_scripts[{i}]", p.stack.id);
        let no = |why: &str| {
            refuse(
                "provision_gradle",
                format!("{field} {why} — nothing was written"),
            )
        };
        if af_core::secret::secret_shaped(source).is_some() {
            return Err(refuse(
                "secret_shaped",
                format!("{field} is secret-shaped (value not shown) — nothing was written"),
            ));
        }
        let name = af_decl::profile::init_script_name(source)
            .ok_or_else(|| no("is not a Gradle init script name"))?
            .to_owned();
        let lexical = match source.strip_prefix("~/") {
            Some(rest) => home
                .as_ref()
                .ok_or_else(|| no("uses ~/ but HOME is not an absolute path"))?
                .join(rest),
            None => PathBuf::from(source),
        };
        let real = fs::canonicalize(&lexical).map_err(|_| no("does not exist"))?;
        let meta = fs::metadata(&real).map_err(|_| no("cannot be read"))?;
        if !meta.is_file() {
            return Err(no("is not a regular file"));
        }
        if roots.iter().any(|r| real.starts_with(r)) {
            return Err(no(
                "lies inside the repository, its worktrees or the agent-flow state root (code an agent can write never runs inside verify)",
            ));
        }
        if meta.len() > INIT_SCRIPT_MAX {
            return Err(no(&format!("is larger than {INIT_SCRIPT_MAX} bytes")));
        }
        let bytes = fs::read(&real).map_err(|_| no("cannot be read"))?;
        if bytes.len() as u64 > INIT_SCRIPT_MAX {
            return Err(no(&format!("is larger than {INIT_SCRIPT_MAX} bytes")));
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| no("is not UTF-8"))?;
        if af_core::secret::secret_shaped(text).is_some() {
            return Err(refuse(
                "secret_shaped",
                format!(
                    "{field} is secret-shaped (content not shown); a pinned init script never carries a \
                     credential — nothing was written"
                ),
            ));
        }
        pins.push(json!({"source": source, "name": name,
                         "sha256": af_core::ledger::sha256_hex(&bytes)}));
        copies.push((
            crate::verify::gradle_init_copy_name(&p.stack.id, &name),
            bytes,
        ));
    }
    Ok((pins, copies))
}

/// The stack's Gradle files that name Robolectric (the version catalog and
/// the build scripts up to three directories down; display only).
fn uses_robolectric(root: &Path) -> bool {
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && depth < 3 && !name.starts_with('.') && name != "build" {
                stack.push((entry.path(), depth + 1));
            } else if kind.is_file()
                && (name == "libs.versions.toml" || name.starts_with("build.gradle"))
                && std::fs::read(entry.path())
                    .is_ok_and(|b| String::from_utf8_lossy(&b).contains("robolectric"))
            {
                return true;
            }
        }
    }
    false
}

/// #103 (design §32.x `feat/1a-gradle-home-provision` 한계): what verify
/// cannot classify yet, said before the run starts. Warnings only — the
/// gates, their offline mode and the Decision are unchanged.
fn gradle_offline_banners(p: &Pinned, leader: &Path, init: &[BundleCopy]) -> Vec<Value> {
    if !p.profile()["provision"]["gradle"].is_object() {
        return Vec::new();
    }
    let id = &p.stack.id;
    let mut out = vec![banner(
        "W-GRADLE-OFFLINE",
        format!(
            "stack {id}: verify runs Gradle offline against provision.gradle.ro_dep_cache — a dependency missing from it \
             fails the gate as `fail` and routes to rework, not `unavailable` (#103). Fill the cache first: run the \
             gate tasks once outside agentFlow"
        ),
    )];
    let offline = init
        .iter()
        .any(|(_, bytes)| String::from_utf8_lossy(bytes).contains("robolectric.offline"));
    if !offline && uses_robolectric(&leader.join(&p.stack.root)) {
        out.push(banner(
            "W-ROBOLECTRIC",
            format!(
                "stack {id}: Robolectric fetches its runtime jars while tests run — offline in verify they fail as \
                 `fail` (#103). Copy the android-all jars under ro_dep_cache and set `robolectric.offline=true` and \
                 `robolectric.dependency.dir=<that dir>` on Test tasks in a provision.gradle.init_scripts file"
            ),
        ));
    }
    out
}

fn banner(code: &str, text: impl Into<String>) -> Value {
    json!({"code": code, "text": text.into()})
}

/// `W-SPEC-DELTA` (design §32.x `feat/1b-prompt-context`, midrun r1 J L6):
/// the latest SPEC rev of the most recent ended run (with a SPEC baseline)
/// whose int ws was this checkout, against the SPEC this run starts from —
/// the `--spec` bytes, else the checkout's `.agent-flow/spec.md`. Only
/// `<kind> <spec_id>` is said; nothing is recorded and nothing is refused
/// (#162: the initial SPEC is a baseline without a separate confirmation).
fn reuse_spec_banner(
    views: &[crate::runsel::RunView],
    top: &Path,
    spec: Option<&[u8]>,
) -> Option<Value> {
    let top = canonical(top);
    let (run, rev, latest) = views
        .iter()
        .filter(|v| v.ws.as_ref().is_some_and(|(_, p)| canonical(p) == top))
        .filter_map(|v| {
            let records = v.records.as_deref()?;
            if !crate::runsel::ended(records) {
                return None;
            }
            let (rev, items) = af_core::next::spec_latest(records)?;
            Some((v.run.as_str(), rev, items))
        })
        .max_by(|a, b| a.0.cmp(b.0))?;
    let (what, bytes) = match spec {
        Some(bytes) => ("the SPEC this run starts from", bytes.to_vec()),
        None => {
            let path = top.join(".agent-flow").join("spec.md");
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file()) {
                return None;
            }
            (".agent-flow/spec.md here", fs::read(&path).ok()?)
        }
    };
    let text = String::from_utf8(bytes).ok()?;
    let items = parse_spec(&text)
        .ok()?
        .into_iter()
        .map(serde_json::from_value::<af_core::record::SpecItem>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let delta = af_core::specdelta::delta(&latest, &items);
    if delta.is_empty() {
        return None;
    }
    let kinds: Vec<String> = delta
        .iter()
        .map(|i| {
            let kind = serde_json::to_value(i.kind)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            format!("{kind} {}", i.spec_id)
        })
        .collect();
    Some(banner(
        "W-SPEC-DELTA",
        format!(
            "the previous run {run} on this checkout ended at SPEC rev {rev}; {what} differs by a delta \
             that run never confirmed: {} — this run takes it as its starting SPEC without a separate \
             confirmation (#162); show it to the user",
            kinds.join(", ")
        ),
    ))
}

fn start_route_at(opts: &Options, cwd: &Path, ids: &[String]) -> R<Option<Value>> {
    match (&opts.route, &opts.flow, &opts.reason) {
        (Some(path), _, _) => read_route_at(None, cwd, path, ids)
            .map(Some)
            .map_err(Refusal::from),
        (None, Some(flow), Some(reason)) => flow_route(flow, reason, ids).map(Some),
        _ => Ok(None),
    }
}

fn validate_composition_selection(
    opts: &Options,
    decls: &Decls,
    route: Option<&Value>,
    leader: &Path,
    common: &Path,
    (id, version, is_custom): (&str, u64, bool),
    ids: &[String],
) -> R<()> {
    // Design §6 `start` (a composition mismatch is rc 2), proposal
    // work-type-router §1: the team pin wins over an explicit --composition,
    // an opt-in graph included. With --route, `routing::bind` makes the same
    // check (`route_conflicts_team_pin`).
    if (route.is_none() || is_custom)
        && let Some(pin) = decls.team.as_ref().and_then(|t| t.json.get("composition"))
    {
        let resolved = format!("{id}@{version}");
        let pinned = crate::routing::pin_label(pin);
        if is_custom || pinned != resolved {
            let hint = if pin.get("id").is_some() {
                format!(" (start without --composition, or with --composition {pinned})")
            } else {
                " (af start does not run a path-pinned team graph yet: change or remove `composition` in \
                 .agent-flow/team.yaml to start a kit graph)"
                    .to_owned()
            };
            let mut r = refuse(
                "composition_conflicts_team_pin",
                format!(
                    "the team pins {pinned} (.agent-flow/team.yaml composition) and the team pin wins; \
                     --composition asked for {resolved}{hint} — nothing was written"
                ),
            );
            r.extra
                .insert("team_pin".into(), crate::routing::team_pin_value(pin, ids));
            return Err(r);
        }
    }
    // A fan-out branch is a managed worker only (proposal parallel-fanout §8):
    // no host session ever owns a branch.
    if matches!((id, version), ("parallel", 1) | ("orchestrate", 1)) && !opts.managed {
        return Err(refuse(
            "managed_required",
            format!(
                "{id}@{version} runs its branches as managed workers only: start it with --managed — nothing was written"
            ),
        ));
    }
    if let Some(route) = route {
        let team_pin = decls.team.as_ref().and_then(|t| t.json.get("composition"));
        crate::routing::bind(
            route,
            opts.composition.as_deref(),
            &format!("{id}@{version}"),
            team_pin,
            ids,
        )
        .map_err(|r| {
            let mut refusal = route_refusal(r);
            pin_guidance(&mut refusal, opts);
            refusal
        })?;
        crate::routing::check_supersedes(route, &crate::runsel::all(leader, common))
            .map_err(route_refusal)?;
    }
    Ok(())
}

fn plan_inputs(
    opts: &Options,
    ctx: &Ctx,
    decls: &Decls,
    route: Option<&Value>,
    limits: Option<&af_core::policy::Limits>,
) -> R<Composition> {
    if let Some(route) = route
        && opts.composition.is_none()
    {
        return Err(route_refusal(crate::routing::without_composition(route)));
    }
    let mut comp = composition_at(opts, decls, Some(&ctx.leader), limits)?;
    let ids = crate::routing::table_ids().map_err(|e| fail("internal", e))?;
    validate_composition_selection(
        opts,
        decls,
        route,
        &ctx.leader,
        &ctx.common,
        (&comp.id, comp.version, comp.is_custom),
        &ids,
    )?;
    if route.is_some() {
        comp.selected_by = "agent";
    }
    Ok(comp)
}

fn start_composition(
    opts: &Options,
    decls: &Decls,
    route: Option<&Value>,
    leader: &Path,
    common: &Path,
    ids: &[String],
    limits: Option<&af_core::policy::Limits>,
) -> R<Composition> {
    if let Some(route) = route
        && opts.composition.is_none()
    {
        return Err(route_refusal(crate::routing::without_composition(route)));
    }
    let mut comp = composition_at(opts, decls, Some(leader), limits)?;
    validate_composition_selection(
        opts,
        decls,
        route,
        leader,
        common,
        (&comp.id, comp.version, comp.is_custom),
        ids,
    )?;
    if route.is_some() {
        comp.selected_by = "agent";
    }
    Ok(comp)
}

fn start_route(opts: &Options, ctx: &Ctx) -> Result<Option<Value>, StartInputError> {
    let ids = crate::routing::table_ids().map_err(|e| fail("internal", e))?;
    match (&opts.route, &opts.flow, &opts.reason) {
        (Some(path), _, _) => {
            read_route_at(ctx.opened_checkout.as_ref(), &ctx.cwd, path, &ids).map(Some)
        }
        (None, Some(flow), Some(reason)) => Ok(Some(flow_route(flow, reason, &ids)?)),
        _ => Ok(None),
    }
}

fn detached_checkout() -> Refusal {
    refuse(
        "detached_head",
        "the checkout has a detached HEAD; check out a branch first",
    )
}

fn plan(
    opts: &Options,
    ctx: &Ctx,
    preallocated_run: Option<String>,
    scope_root: Option<String>,
    scope_delegated: bool,
    custom_snapshot: Option<ValidatedCustomSnapshot>,
) -> R<Plan> {
    verify_opened_checkout(ctx)?;
    let mut decls = locked_declarations(&ctx.leader, &ctx.common)?;
    let route = start_route(opts, ctx)?;
    let (comp, snapshot_loaded) = match custom_snapshot {
        Some(snapshot) => {
            let ids = crate::routing::table_ids().map_err(|e| fail("internal", e))?;
            validate_composition_selection(
                opts,
                &decls,
                route.as_ref(),
                &ctx.leader,
                &ctx.common,
                (
                    &snapshot.comp.id,
                    snapshot.comp.version,
                    snapshot.comp.is_custom,
                ),
                &ids,
            )?;
            let mut comp = snapshot.comp;
            if route.is_some() {
                comp.selected_by = "agent";
            }
            (comp, Some(snapshot.loaded))
        }
        None => (plan_inputs(opts, ctx, &decls, route.as_ref(), None)?, None),
    };
    if let Some(min) = decls
        .team
        .as_ref()
        .and_then(|t| t.json.get("kit"))
        .and_then(|k| k.get("min_version"))
        .and_then(Value::as_str)
    {
        let have = af_install::install::version_key(VERSION);
        let want = af_install::install::version_key(min);
        if want.is_none() || have < want {
            return Err(refuse(
                "kit_too_old",
                format!("team.yaml needs kit {min} or newer; this kit is {VERSION}"),
            ));
        }
    }

    repository_checks(ctx)?;

    // The checkout the run will work in.
    let registry = gitctl::worktrees(&ctx.ctl, &ctx.leader).map_err(|e| {
        fail(
            "git_unavailable",
            format!("cannot list the registered worktrees: {e}"),
        )
    })?;
    let views = crate::runsel::all(&ctx.leader, &ctx.common);
    let mut reused: Option<(PathBuf, String, String)> = None;
    if ctx.linked {
        if !opts.reuse {
            return Err(refuse(
                "linked_checkout",
                format!(
                    "start runs from the leader checkout {}; to make this linked checkout the run's \
                     integration workspace pass --reuse-existing-worktree",
                    ctx.leader.display()
                ),
            ));
        }
        let (branch, head) = if let Some(opened) = &ctx.opened_checkout {
            let (branch, head) = opened.head(ctx)?;
            (branch, head)
        } else {
            let entry = registry
                .iter()
                .find(|r| canonical(&r.path) == ctx.top)
                .ok_or_else(|| {
                    refuse(
                        "unregistered",
                        format!("{} is not a registered worktree", ctx.top.display()),
                    )
                })?;
            let branch = entry.branch.clone().ok_or_else(detached_checkout)?;
            (branch, entry.head.clone().unwrap_or_default())
        };
        if let Some(name) = branch.strip_prefix("refs/heads/")
            && PROTECTED_BRANCHES.contains(&name)
        {
            return Err(refuse(
                "protected_branch",
                format!("the checkout is on the protected branch {name}; use a work branch"),
            ));
        }
        // An ended run's int ws is adopted (Σ: `abort` → `start
        // --reuse-existing-worktree`, design §14.1 G24·INV-9; §32.x
        // feat/1b-prompt-context); only a run that has not ended owns it.
        if let Some(owner) = crate::runsel::owner_of_checkout(&views, &ctx.top) {
            return Err(refuse(
                "owned_by_run",
                format!(
                    "{} is the integration workspace of run {}",
                    ctx.top.display(),
                    owner.run
                ),
            ));
        }
        reused = Some((ctx.top.clone(), branch, head));
    } else if opts.reuse {
        return Err(refuse(
            "not_linked",
            "--reuse-existing-worktree names a linked checkout; run it there",
        ));
    }
    if reused.is_some() {
        let active: Vec<&crate::runsel::RunView> = views.iter().filter(|v| v.active).collect();
        if !active.is_empty() {
            return Err(refuse(
                "active_run",
                format!(
                    "a checkout is not adopted while a run is active (#152): {} — end it first (`af abort --run <id>`)",
                    active
                        .iter()
                        .map(|v| v.run.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
    }

    // The leader's three axes (one snapshot: dirty check and baseline).
    let measured = measure_leader(ctx)?;
    // D8 (proposal auto-assemble §3.7): the one dirty path may be the fixed
    // C0 spec; judged on this snapshot, and its bytes are read once, here.
    let mut exempt_spec: Option<Vec<u8>> = None;
    if !measured.status_paths.is_empty() && !opts.allow_dirty {
        if !spec_dirty_exemption(
            &ctx.leader,
            &ctx.cwd,
            opts.spec.as_deref(),
            &measured.status_paths,
            measured.status_raw_entries,
            measured.status_non_utf8,
        ) {
            return Err(dirty_leader(&measured));
        }
        exempt_spec = Some(measured_exempt_spec(&ctx.leader, &measured)?);
    }

    // Stacks: detection (a proposal), then the selection order (shared with
    // `af stack list|check` and the staging previews, PR 17).
    let previous = previous_stack_pin(&views);
    let StackPins {
        pinned,
        mut stack_pins,
        policy,
        report,
        declaration_digest,
        effective_digest,
        mut banners,
    } = in_start_checkout(ctx, |top| {
        pin_stacks(
            top,
            &ctx.leader,
            &ctx.ctl.path,
            opts.profile.as_deref(),
            &decls,
            previous.as_ref(),
        )
    })
    .map_err(|mut r| {
        finish_stack_ask(&mut r, opts);
        r
    })?;
    let first = pinned.first().ok_or_else(no_stacks)?;
    if !crate::seams::disabled("relay_capability") && !ctx.record.has_capability("afdesk/4") {
        for p in &pinned {
            if p.resolved.uses_gate_mode {
                return Err(Refusal {
                    rc: 78,
                    code: "kit_too_old",
                    message: format!(
                        "kit_too_old: profile {} uses gate `mode` which requires kit capability \"afdesk/4\" (installed: {:?}) — run `af install` to upgrade",
                        p.stack.profile,
                        ctx.record.capabilities()
                    ),
                    extra: Map::new(),
                });
            }
        }
    }

    // Base and target (#159; #208 on reuse).
    let profile = &first.resolved.profile;
    let base_name = profile["branching"]["base"]
        .as_str()
        .unwrap_or("main")
        .to_owned();
    check_branch_name(ctx, &base_name, "branching.base")?;
    let target_name = profile["pr"]["target_branch"]
        .as_str()
        .map_or_else(|| base_name.clone(), str::to_owned);
    check_branch_name(ctx, &target_name, "pr.target_branch")?;
    let base = match &reused {
        Some((_, _, head)) => reuse_base(ctx, &base_name, head)?,
        None => match ctx
            .ctl
            .commit_of(&ctx.leader, &format!("refs/heads/{base_name}"))
            .map_err(git_refusal)?
        {
            Some(oid) => Base {
                oid,
                selected_by: "profile",
            },
            None => {
                return Err(refuse(
                    "missing_base",
                    format!(
                        "the profile's base branch {base_name:?} does not exist (refs/heads/{base_name})"
                    ),
                ));
            }
        },
    };

    // §9: a required project-tool gate needs a lock@base at the stack's
    // provision root (`uv.lock`, or `package-lock.json` — §32.x
    // feat/1b-node-npm-ci) or a profile `provision.packages` declaration.
    for p in &pinned {
        let declared = p.resolved.profile["provision"]["packages"]
            .as_array()
            .is_some_and(|a| !a.is_empty());
        let lock_rel = |name: &str| match p.stack.provision_root.trim_end_matches('/') {
            "." | "" => name.to_owned(),
            root => format!("{root}/{name}"),
        };
        let locked = || {
            ["uv.lock", "package-lock.json"].iter().any(|name| {
                ctx.ctl
                    .run(
                        &ctx.leader,
                        gitctl::Mode::Observe,
                        &[
                            "cat-file",
                            "-e",
                            &format!("{}:{}", base.oid, lock_rel(name)),
                        ],
                    )
                    .is_ok_and(|(code, _, _)| code == 0)
            })
        };
        let undeclared: Vec<String> = p.resolved.profile["gates"]
            .as_array()
            .map(|gates| {
                gates
                    .iter()
                    .filter(|g| gate_is_required(g, true))
                    .filter(|g| {
                        let argv: Vec<String> = g["command"]
                            .as_array()
                            .map(|c| {
                                c.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_owned)
                                    .collect()
                            })
                            .unwrap_or_default();
                        crate::verify::is_project_tool(&argv)
                    })
                    .filter_map(|g| g["id"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if !undeclared.is_empty() && !declared && !locked() {
            return Err(refuse(
                "undeclared_project_tool",
                format!(
                    "stack {}: required gate(s) {} run a project tool, but neither {} nor {} is in the \
                     base commit and the profile declares no provision.packages — commit a lock or declare \
                     the packages (design §9)",
                    p.stack.id,
                    undeclared.join(", "),
                    lock_rel("uv.lock"),
                    lock_rel("package-lock.json")
                ),
            ));
        }
    }

    // A JVM build-tool conflict in a stack root needs local gates (R15 K-P3,
    // v1 `gate_variants`; §32.x feat/1b-stack-verify): judged on the base
    // commit's tree (`af stack check` previews it on HEAD's, §32.x
    // feat/1b-stack-apply).
    build_tool_conflict(&pinned, &mut |rel| {
        ctx.ctl
            .run(
                &ctx.leader,
                gitctl::Mode::Observe,
                &["cat-file", "-e", &format!("{}:{rel}", base.oid)],
            )
            .is_ok_and(|(code, _, _)| code == 0)
    })?;
    let judge_inputs = crate::judge_rules::from_pinned(&pinned);
    let base_tree = crate::judge_rules::read_tree(&ctx.ctl, &ctx.leader, &base.oid)
        .map_err(|e| fail("git", e))?;
    let judge_findings =
        crate::judge_rules::check_declared(&judge_inputs, &base_tree, &mut |oid| {
            ctx.ctl
                .observe(&ctx.leader, &["cat-file", "blob", oid])
                .map_err(|e| e.to_string())
        })
        .map_err(|e| fail("git", e))?;
    if !judge_findings.is_empty() {
        let code = judge_findings
            .iter()
            .find(|f| f.code == "unsafe_path")
            .unwrap_or(&judge_findings[0])
            .code;
        let combined = judge_findings
            .iter()
            .map(|f| f.message.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(refuse(code, format!("{combined} — nothing was written")));
    }
    let link_count = crate::judge_rules::out_of_root_link_count(&judge_inputs, &base_tree);
    if link_count > 0 {
        banners.push(banner(
            "W-LINKS",
            crate::judge_rules::link_banner_text(link_count),
        ));
    }
    let dirty_decls = crate::judge_rules::dirty_declaration_paths(&ctx.ctl, &ctx.leader)
        .map_err(|e| fail("git", e))?;
    if !dirty_decls.is_empty() {
        banners.push(banner(
            "W-DECL-DIRTY",
            crate::judge_rules::decl_dirty_banner_text(&dirty_decls),
        ));
    }

    // Spec, models, skills.
    let spec = match &opts.spec {
        None => None,
        Some(spec) => {
            let (path, bytes) = match exempt_spec.take() {
                Some(bytes) => (ctx.leader.join(C0_SPEC), bytes),
                None => read_step0_spec(
                    &ctx.leader,
                    &ctx.cwd,
                    spec,
                    opts.allow_dirty,
                    ctx.opened_checkout.as_ref(),
                )?,
            };
            let payload = start_spec_payload(&path, &bytes)?;
            Some((bytes, payload))
        }
    };
    let providers = providers(opts)?;
    let worker = worker_choice(opts, &providers, Some(&comp.id))?;
    let skip_ctx = crate::skillset::SkipContext {
        mode: if is_report_composition(&comp) {
            "doc".to_owned()
        } else {
            "code".to_owned()
        },
        architecture: decls.team.as_ref().and_then(|t| t.architecture.clone()),
        stacks: pinned.iter().map(|p| p.stack.profile.clone()).collect(),
    };
    let mut overlay = match overlay_with_experiences(ctx, &decls, &comp, Some(&skip_ctx)) {
        Ok(ov) => ov,
        Err(first_err) => {
            if decls.user_lock.is_none()
                && let Some(lock) = lock_user_skills().map_err(|m| refuse("user_skills_busy", m))?
            {
                decls.user_lock = Some(lock);
                decls.user_view = decls
                    .user_root
                    .as_deref()
                    .map(af_install::user_skills::View::load);
                overlay_with_experiences(ctx, &decls, &comp, Some(&skip_ctx))?
            } else {
                return Err(first_err);
            }
        }
    };
    if let Some((path, _, _)) = &reused
        && let Some(b) = reuse_spec_banner(&views, path, spec.as_ref().map(|s| s.0.as_slice()))
    {
        banners.push(b);
    }
    // The graph (V01–V21 on the kit asset, V19 built-in only) and the attach
    // overlay's node paths (V25·V26), before anything is written.
    let (mut policy_pinned, mut limits, ineffective_budget_request) = start_policy(opts, &decls)?;
    validate_custom_composition_kit(&ctx.record, &comp)?;
    let loaded = match snapshot_loaded {
        Some(loaded) => {
            let findings = af_core::graph::validate_custom(&loaded.expanded, Some(&limits));
            if !findings.is_empty() {
                let codes: Vec<&str> = findings.iter().map(|f| f.code.as_str()).collect();
                return Err(custom_load_refusal(crate::compose::CustomLoadError {
                    message: format!(
                        "{} failed static validation ({}): {}",
                        comp.source_label,
                        codes.join(", "),
                        findings[0].message
                    ),
                    findings,
                }));
            }
            loaded
        }
        None => load_composition(&comp, &ctx.leader, &limits)?,
    };
    // `policy.max_parallel` (proposal parallel-fanout §3.5): pinned for a
    // graph with a fan_out only (first unit 2); every other pin is unchanged.
    let fans_out = loaded
        .expanded
        .graph
        .nodes
        .iter()
        .any(|n| n.kind == af_core::graph::Kind::FanOut);
    if fans_out {
        limits.max_parallel = Some(2);
        policy_pinned["max_parallel"] = json!(2);
    }
    index_overlay(&mut overlay, &loaded);
    if decls.user_lock.is_none()
        && let Some(lock) = lock_user_skills().map_err(|m| refuse("user_skills_busy", m))?
    {
        decls.user_lock = Some(lock);
        decls.user_view = decls
            .user_root
            .as_deref()
            .map(af_install::user_skills::View::load);
        overlay = overlay_with_experiences(ctx, &decls, &comp, Some(&skip_ctx))?;
        index_overlay(&mut overlay, &loaded);
    }
    banners.extend(overlay.banners.iter().cloned());
    // 1a dispatches the kit generalist angle only (§32 PR 12): an attach to a
    // profile angle would never be delivered, so it is refused (V26).
    let angles = [crate::review::GENERALIST.to_owned()];
    if let Err(f) = crate::compose::check_attach(&loaded.expanded, &overlay.placements, &angles) {
        let mut r = refuse(
            "declaration",
            format!("{}: {} — nothing was written", f.code, f.message),
        );
        r.extra.insert("errors".into(), json!([f]));
        return Err(r);
    }
    closure_declared(&loaded, &pinned)?;
    let prompts: Map<String, Value> = af_core::sort::json_map(
        loaded
            .prompts
            .iter()
            .map(|(r, b)| (r.clone(), json!(af_core::ledger::sha256_hex(b)))),
    );

    // The state root and the workspace path.
    let state = state_root()?;
    let repo_id = repo_id(&ctx.common).map_err(|e| Refusal {
        rc: if e.kind() == io::ErrorKind::InvalidData {
            2
        } else {
            1
        },
        code: "repo_id",
        message: format!("the repository id: {e} (it is created once and never replaced)"),
        extra: Map::new(),
    })?;
    check_state_root(&state, Some(&repo_id))?;
    // Gradle init scripts are code run inside verify: pinned here, once
    // (§32.x feat/1a-gradle-home-provision).
    let mut writable_roots: Vec<PathBuf> = vec![
        ctx.leader.clone(),
        canonical(&ctx.common),
        canonical(&state),
        ctx.top.clone(),
    ];
    writable_roots.extend(registry.iter().map(|r| canonical(&r.path)));
    let mut init_copies: Vec<BundleCopy> = Vec::new();
    for (p, pin) in pinned.iter().zip(stack_pins.iter_mut()) {
        let (pins, copies) = pin_init_scripts(p, &writable_roots)?;
        if !pins.is_empty() {
            pin["gradle_init"] = Value::Array(pins);
        }
        banners.extend(gradle_offline_banners(p, &ctx.leader, &copies));
        init_copies.extend(copies);
    }
    let run = match preallocated_run {
        Some(id) => id,
        None => uuidv7().map_err(|e| fail("io", format!("random: {e}")))?,
    };
    let ws_name = format!("int-{run}");
    let (ws_path, branch, reuse) = match &reused {
        Some((path, branch, _)) => (path.clone(), branch.clone(), true),
        None => (
            state.join("worktrees").join(&repo_id).join(&ws_name),
            format!("refs/heads/{ws_name}"),
            false,
        ),
    };
    let carry: Vec<String> = profile["branching"]["worktree_setup"]["copy"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    // The genesis ledger.
    let pricing =
        af_core::ledger::sha256_hex(af_install::asset_bytes("pricing.json").unwrap_or(b""));
    let protocol = prompt_protocol_digest();
    let hosts: Vec<String> = ctx.record.value["hooks"]["hosts"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    // §32.x feat/1b-codex-omp-adapters: the observed session host when it is
    // registered, else the first registered host (enum order), else generic.
    let registered_hosts: Vec<af_host::Host> = af_host::KNOWN_HOSTS
        .into_iter()
        .filter(|h| hosts.iter().any(|n| n == h.name()))
        .collect();
    let observed_host = ctx.principal.host().and_then(af_host::Host::parse);
    let recorded = observed_host
        .filter(|h| registered_hosts.contains(h))
        .or_else(|| registered_hosts.first().copied())
        .unwrap_or(af_host::Host::Generic);
    let registered = registered_hosts.contains(&recorded);
    // §32.x feat/1b-host-conformance: display only — the available roles, the
    // lowest of their conformance grades and the last verified host version.
    let (roles, grade, last_verified) = crate::conformance::host_compat(recorded);
    let mut host_compat = json!({
        "host": recorded.name(),
        "registered": registered,
        "observed": ctx.principal.host(),
        "roles": roles,
        "grade": grade,
        "last_verified_version": last_verified,
    });
    // G-P21 (§32.x feat/1b-observability 4): a stage-1 worker is a host
    // session — `read_only`·`off` are advisory there (display only).
    if limits.subagents.unwrap_or_default() != af_core::policy::Subagents::On {
        host_compat["degraded_delta"] = json!({"subagents_policy": "advisory"});
    }
    let digest_source = af_core::ledger::sha256_hex(&comp.bytes);
    let execution_models = declared_execution_models(&providers, profile);
    let treatment = treatment_digest(
        &digest_source,
        &prompts,
        &overlay.placements,
        &decls,
        overlay.index.as_ref(),
        execution_models.as_ref(),
    );
    let eval_status: Value = af_install::asset_bytes("compositions/eval_status.json")
        .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        .and_then(|v| v.get(&treatment).and_then(|e| e.get("status")).cloned())
        .unwrap_or_else(|| json!("candidate"));
    if eval_status == "retired" {
        return Err(refuse(
            "unknown_composition",
            format!("{}@{} is retired", comp.id, comp.version),
        ));
    }
    let eval_status = overlay.eval_custom.clone().unwrap_or(eval_status);
    let team_pin = match &decls.team_bytes {
        None => Value::Null,
        Some(bytes) => {
            let rel = ".agent-flow/team.yaml";
            let blob = ctx
                .ctl
                .observe(&ctx.leader, &["hash-object", "--no-filters", "--", rel])
                .map_err(git_refusal)?;
            json!({
                "path": rel,
                "blob_oid": String::from_utf8_lossy(&blob).trim(),
                "digest": af_core::ledger::sha256_hex(bytes),
                "kit_version_observed": VERSION,
                "profile_digest": first.resolved.digest,
                "final_policy_digest": af_core::ledger::sha256_hex(&af_core::ledger::canonical(&policy_pinned)),
                "override_sources": pinned.iter().filter(|p| p.stack.overrides_team)
                    .map(|p| p.stack.selected_by).collect::<Vec<_>>(),
            })
        }
    };
    let mut bundle_prompts = prompts;
    bundle_prompts.insert(
        crate::judge_rules::RESERVED_KEY.to_owned(),
        json!(af_evidence::judge::judge_rules_ledger_digest()),
    );
    let mut graph_pin = json!({
        "id": comp.id, "version": comp.version, "digest_source": digest_source,
        "digest_expanded": loaded.expanded.digest(), "treatment_digest": treatment, "subgraphs": {},
        "node_types": {}, "prompts": bundle_prompts, "loader_format": LOADER_FORMAT, "source": null,
        "eval_status": eval_status, "selected_by": comp.selected_by,
    });
    if comp.is_custom {
        graph_pin["definition"] = loaded.expanded.graph.to_value();
    }
    let mut bundle = json!({
        "graph": graph_pin,
        "team": team_pin,
        "policy_envelope": {"override_max": override_max(&decls)},
        "skills": overlay.skills,
        "skills_placements": overlay.placements,
        "profile": {
            "stacks": stack_pins,
            "policy": policy,
            "detect_rules_digest": report.detect_rules_digest,
            "stacks_declaration_digest": declaration_digest,
            "effective_digest": effective_digest,
        },
    });
    if !overlay.forms.is_empty() {
        bundle["skills_form"] = Value::Object(overlay.forms.clone());
    }
    if !overlay.set.skipped.is_empty() {
        let skipped_map: Map<String, Value> = overlay
            .set
            .skipped
            .iter()
            .map(|(node, items)| {
                (
                    node.clone(),
                    Value::Array(
                        items
                            .iter()
                            .map(|(name, reason)| json!({"name": name, "reason": reason}))
                            .collect(),
                    ),
                )
            })
            .collect();
        bundle["skills_skipped"] = Value::Object(skipped_map);
    }
    // §32.x feat/1b-network-gates: the run's verify network mode, pinned once.
    let net_probe = af_sandbox::network::probe();
    let net_errno = net_probe
        .err()
        .map(|errno| errno.map_or_else(|| "child_failed".to_owned(), af_sandbox::errno_name));
    let mut created = json!({
        "kit_version": VERSION,
        "render_format": RENDER_FORMAT,
        "pricing_digest": pricing,
        "prompt_protocol_digest": protocol,
        "providers": providers,
        "host_compat": host_compat,
        "enforcement": "none",
        "integration_base_oid": base.oid,
        "cost": {"coverage": "controller_spawned_only"},
        "target_ref": format!("refs/heads/{target_name}"),
        "security_digest": measured.snapshot.security,
        "base_selected_by": base.selected_by,
        "verify_network": if net_errno.is_none() { "none_enforced" } else { "inherit" },
        "verify_network_probe": {"available": net_errno.is_none(), "errno": net_errno},
        "repo_id": repo_id,
        "worker": worker,
    });
    if !opts.selected_inputs.is_empty() {
        created["selected_inputs"] = json!(
            opts.selected_inputs
                .iter()
                .map(|input| &input.pin)
                .collect::<Vec<_>>()
        );
    }
    if opts.managed {
        if opts.reuse {
            return Err(refuse(
                "managed_layout",
                "managed runs create their own integration workspace",
            ));
        }
        created["managed_worker"] = json!(true);
    }
    if opts.no_approval {
        // D10: the run's principal is pinned; no later session approves for it.
        created["principal"] = json!("ci");
    } else if opts.harness {
        // §35 6: the harness answers for this run (recorded as `harness`).
        created["principal"] = json!("harness");
    }
    if created["providers"].is_null() {
        created["providers"] = json!([]);
    }
    if let Some(origin) = &opts.origin {
        created["origin"] = json!(origin);
    }
    if let Some(request_id) = &opts.request_id {
        created["request_id"] = json!(request_id);
    }
    let head = observe::head_oid(&measured.snapshot);
    let nonce = nonce().map_err(|e| fail("io", format!("random: {e}")))?;
    let actor = controller_actor();
    let mut records = vec![
        record(
            "run.created",
            created,
            principal_actor(ctx.principal),
            None,
            None,
        ),
        record("policy.pinned", policy_pinned, actor.clone(), None, None),
        record("bundle.pinned", bundle, actor.clone(), None, None),
        record(
            "leader.observed",
            observe::payload(1, &head, &measured, None),
            actor.clone(),
            None,
            None,
        ),
        record(
            "ws.allocated",
            json!({"ws": ws_name, "kind": "integration", "path": ws_path.to_string_lossy(),
                   "branch": branch, "base_oid": base.oid, "host_registrations": null}),
            actor.clone(),
            None,
            None,
        ),
    ];
    // Proposal work-type-router §3.4: the agent's statement, right after
    // `run.created` (advice only; its `reason` passes the writer's secret check).
    if let Some(route) = &route {
        records.insert(
            1,
            record(
                "route.recorded",
                crate::routing::payload(route),
                actor.clone(),
                None,
                None,
            ),
        );
    }
    if let Some(requested) = ineffective_budget_request {
        records.push(record(
            "policy.override",
            json!({"key": "controller_budget.run_usd", "value": requested,
            "source": "cli", "effective": false}),
            actor.clone(),
            None,
            None,
        ));
    }
    let mut spec_bytes = None;
    if let Some((bytes, payload)) = spec {
        records.push(record("spec.baselined", payload, actor.clone(), None, None));
        spec_bytes = Some(bytes);
    }
    // V27 (§35 15, review M1): the never-truncate floor of every work node
    // render against the pinned budget — refused only when even the floor
    // does not fit; the capped sections' worst case is a warning.
    let reviewers_n =
        crate::review::available(&ctx.record, profile, crate::review::backend()).len();
    let copy_dir = format!(
        "{}/agent-flow/runs/{run}/render",
        ctx.common.to_string_lossy()
    );
    if let Some(max) = limits.render.as_ref().map(|r| r.max_tokens) {
        let items: Vec<af_core::record::SpecItem> = records
            .iter()
            .find(|r| r["type"] == "spec.baselined")
            .and_then(|r| serde_json::from_value(r["payload"]["items"].clone()).ok())
            .unwrap_or_default();
        let digest = records
            .iter()
            .find(|r| r["type"] == "spec.baselined")
            .and_then(|r| r["payload"]["artifact_digest"].as_str().map(str::to_owned));
        for node in &loaded.expanded.graph.nodes {
            if !matches!(
                node.kind,
                af_core::graph::Kind::AgentStep | af_core::graph::Kind::Plan
            ) {
                continue;
            }
            let Some((floor, skill_bytes)) = node_render_floor(
                &loaded,
                node,
                &overlay.set,
                &overlay.forms,
                &overlay.skills,
                &items,
                digest.as_deref(),
                &copy_dir,
                limits.subagents.unwrap_or_default(),
                reviewers_n,
            ) else {
                continue;
            };
            if node.kind == af_core::graph::Kind::AgentStep && floor.est_tokens() > max {
                let mut r = refuse(
                    "V27",
                    format!(
                        "V27: the render floor of node {} is {} est_tokens (prefix, criteria and the fixed suffix — never cut), over policy.render.max_tokens {max}; shorten the SPEC or the attached skills, or raise the budget — nothing was written",
                        node.name,
                        floor.est_tokens()
                    ),
                );
                r.extra.insert(
                    "floor".into(),
                    json!({"node": node.name, "est_tokens": floor.est_tokens(), "max": max,
                           "sections": floor.sections.iter().map(|(n, b)| json!({"name": n, "bytes": b})).collect::<Vec<_>>()}),
                );
                return Err(r);
            }
            // W-HOOK (#102 r3 6.1a, §33.13): an estimate against the Claude
            // hook context limit — a warning only (host caps are display, never
            // a gate or run input). Below the floor is no promise of `full`:
            // the variable suffix grows during the run.
            if let Some(warning) = hook_warning(&node.name, &floor, skill_bytes) {
                banners.push(warning.banner());
            }
            if node.kind == af_core::graph::Kind::AgentStep
                && floor.est_tokens_with_headroom() > max
            {
                banners.push(banner(
                    "W-V27",
                    format!(
                        "render headroom: node {} floor {} est_tokens + capped sections' worst case {} est_tokens > policy.render.max_tokens {max} — a long rework or many decisions can reach render_overflow",
                        node.name,
                        floor.est_tokens(),
                        floor.est_tokens_with_headroom() - floor.est_tokens()
                    ),
                ));
            }
        }
    }
    let entry_node = loaded
        .expanded
        .node(&loaded.expanded.graph.entry)
        .ok_or_else(|| fail("internal", "validated composition has no entry node"))?;
    records.push(record(
        "node.entered",
        json!({
            "invocation": "i1",
            "path": entry_node.name,
            "kind": entry_node.kind.name(),
            "scope": entry_node.scope,
            "cause": "start",
            "inputs": {}
        }),
        actor.clone(),
        None,
        None,
    ));
    // The run-level session's attempt. In a graph with a fan_out its task id
    // is one no plan task can take (task ids are `[a-z0-9-]`): branch attempts
    // are reserved per plan task and never supersede the session's (unit
    // brief P1).
    let session_task = if fans_out {
        SESSION_TASK_PARALLEL
    } else {
        TASK
    };
    records.push(record(
        "attempt.reserved",
        json!({"task": session_task, "attempt": 1, "nonce": nonce, "cause": "initial"}),
        actor.clone(),
        Some(session_task),
        Some(1),
    ));
    records.push(record(
        "cost.call",
        host_cost_call(1).map_err(|e| fail("io", format!("random: {e}")))?,
        actor,
        Some(session_task),
        Some(1),
    ));
    let genesis = seal_all(&run, records.clone()).map_err(|why| {
        if why.starts_with(af_core::secret::SECRET_REFUSAL) {
            refuse("secret_shaped", format!("{why} — nothing was recorded"))
        } else {
            fail(
                "internal",
                format!("the genesis ledger does not seal: {why}"),
            )
        }
    })?;
    let secret = nonce_secret()?;
    banners.push(banner(
        "W-ENF",
        "격리 미보장(v1 경계 강도) — enforcement: none",
    ));
    if let Some(errno) = &net_errno {
        banners.push(banner(
            "W-NET",
            format!(
                "verify 네트워크 미격리(inherit): 이 host는 network namespace를 만들 수 없음 ({errno}) — `network: none` gate도 host 네트워크로 돈다"
            ),
        ));
    }
    if eval_status_is_candidate(&json!(eval_status_value(&genesis, &run))) {
        banners.push(banner(
            "W-EVAL",
            format!("{}@{}: 미측정(candidate)", comp.id, comp.version),
        ));
    }
    // The reviewers `done` will need (§9, multi r1 §4.5): the launchable pool
    // now, never a gate on the run's creation.
    let backend = crate::review::backend();
    let pool = crate::review::available(&ctx.record, profile, backend);
    let reviewers = json!({
        "available": pool.len(), "required": 2,
        "pool": pool.iter().map(|r| r.provider.clone()).collect::<Vec<_>>(),
        "backend": backend.name().map_or(Value::Null, |n| json!(n)),
    });
    banners.push(banner(
        "W-REVIEW",
        if pool.len() >= 2 {
            format!(
                "reviewers available: {} ({}) — they run in an isolated HOME without login files and authenticate from the environment `af continue` runs in",
                pool.len(),
                reviewers["pool"]
            )
        } else if !backend.is_available() && cfg!(target_os = "macos") {
            format!(
                "reviewers available: {} of 2 required — no Seatbelt sandbox backend ({} does not run); the review node will block review_unavailable",
                pool.len(),
                af_sandbox::seatbelt::SANDBOX_EXEC
            )
        } else if !backend.is_available() {
            format!(
                "reviewers available: {} of 2 required — no Landlock sandbox backend (ABI ≥ {}); the review node will block review_unavailable",
                pool.len(),
                af_sandbox::REQUIRED_ABI
            )
        } else if crate::review::available(&ctx.record, &json!({}), backend).len() > pool.len() {
            // The pinned profile's `execution.reviewers` narrowed the pool
            // (#179): it is never widened, so installing more CLIs would not
            // help and no other reviewer may stand in.
            format!(
                "reviewers available: {} of 2 required — the pinned profile's execution.reviewers narrows the pool to {} and is never widened (a declaration with no rule matching review/correctness is an empty pool); the review node will block review_unavailable — another reviewer never stands in: declare two providers and start a new run",
                pool.len(),
                reviewers["pool"]
            )
        } else {
            format!(
                "reviewers available: {} of 2 required — pin the claude and codex CLIs (`af install --toolchain claude=<path> --toolchain codex=<path>`); the review node will block review_unavailable",
                pool.len()
            )
        },
    ));
    banners.push(banner(
        "W-WRITE",
        match limits.subagents.unwrap_or_default() {
            af_core::policy::Subagents::ReadOnly => {
                "쓰기 분담은 subagent에 맡기지 말 것(읽기·분석·검증 분담만) — 한 int ws 동시 쓰기는 막지 않는다"
            }
            af_core::policy::Subagents::Off => {
                "subagent를 쓰지 말 것(policy.subagents: off — 1단계 host 세션에서는 advisory, 막지 않는다)"
            }
            af_core::policy::Subagents::On => {
                "subagent 쓰기 허용(policy.subagents: on) — 한 int ws 동시 쓰기는 막지 않는다"
            }
        },
    ));
    let mut report = json!({
        "run": run,
        "ws": {"name": ws_name, "path": ws_path.to_string_lossy(), "branch": branch, "base_oid": base.oid},
        "composition": {"id": comp.id, "version": comp.version, "selected_by": comp.selected_by},
        "stacks": pinned.iter().map(|p| json!({"id": p.stack.id, "profile": p.stack.profile,
            "root": p.stack.root, "selected_by": p.stack.selected_by})).collect::<Vec<_>>(),
        "banners": banners,
        "reviewers": reviewers,
        "spec_rev": spec_bytes.as_ref().map(|_| 1),
    });
    if let Some(route) = &route {
        report["route"] = crate::routing::payload(route);
    }
    Ok(Plan {
        run,
        request_id: opts.request_id.clone(),
        origin: opts.origin.clone(),
        scope_root,
        scope_delegated,
        ws_name,
        ws_path,
        reuse,
        adopted_head: reused.as_ref().map(|(_, _, h)| h.clone()),
        base: base.oid,
        branch,
        state,
        repo_id,
        records,
        secret,
        composition: comp.bytes,
        selected_inputs: opts.selected_inputs.clone(),
        prompt_copies: {
            let mut copies: Vec<(String, Vec<u8>)> = loaded.prompts;
            copies.push((
                crate::judge_rules::RESERVED_KEY.to_owned(),
                af_evidence::judge::judge_rules_bytes(),
            ));
            copies
        },
        skill_copies: overlay.copies,
        profile_copies: pinned
            .iter()
            .map(|p| {
                (
                    crate::verify::profile_copy_name(&p.stack.id),
                    af_core::ledger::canonical(&p.copy),
                )
            })
            .chain(init_copies)
            .collect(),
        spec: spec_bytes,
        carry,
        report,
    })
}

fn declared_execution_models(providers: &[Value], profile: &Value) -> Option<Value> {
    let mut reviewers: Vec<Value> = Vec::new();
    for rule in profile["execution"]["reviewers"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let phase = rule
            .get("match")
            .and_then(|m| m.get("phase"))
            .and_then(Value::as_str);
        let angle = rule
            .get("match")
            .and_then(|m| m.get("angle"))
            .and_then(Value::as_str);
        for cand in rule["candidates"].as_array().into_iter().flatten() {
            let model = cand.get("model").and_then(Value::as_str);
            let effort = cand.get("effort").and_then(Value::as_str);
            if model.is_none() && effort.is_none() {
                continue;
            }
            let Some(provider) = cand.get("provider").and_then(Value::as_str) else {
                continue;
            };
            reviewers.push(json!({
                "phase": phase,
                "angle": angle,
                "provider": provider,
                "model": model,
                "effort": effort,
            }));
        }
    }
    if providers.is_empty() && reviewers.is_empty() {
        return None;
    }
    Some(json!({"providers": providers, "reviewers": reviewers}))
}

/// The treatment digest T (§10.6, R14 K-S6: placements are its skills input).
pub(crate) fn treatment_digest(
    digest_source: &str,
    prompts: &Map<String, Value>,
    placements: &Map<String, Value>,
    decls: &Decls,
    index: Option<&Value>,
    execution_models: Option<&Value>,
) -> String {
    let mut input = json!({
        "graph": digest_source, "subgraphs": {}, "node_types": {}, "prompts": prompts,
        "skills": placements, "skill_rules_digest": null, "loader_format": LOADER_FORMAT,
        "render_format": RENDER_FORMAT, "prompt_protocol_digest": prompt_protocol_digest(),
        "policy_envelope": envelope(decls),
    });
    // §32.x `feat/1b-skill-index`: only a run with an index node adds keys.
    if let Some(Value::Object(extra)) = index {
        for (k, v) in extra {
            input[k] = v.clone();
        }
    }
    if let Some(models) = execution_models {
        input["execution_models"] = models.clone();
    }
    af_core::ledger::sha256_hex(&af_core::ledger::canonical(&input))
}

fn eval_status_value(genesis: &[u8], run: &str) -> Value {
    let read = af_core::read(genesis, run);
    read.ledger
        .records
        .iter()
        .find_map(|r| match &r.payload {
            af_core::record::Payload::BundlePinned(b) => Some(b.graph.eval_status.clone()),
            _ => None,
        })
        .unwrap_or(Value::Null)
}

fn eval_status_is_candidate(v: &Value) -> bool {
    v == "candidate"
}

fn nonce_secret() -> R<String> {
    random_bytes(32)
        .map(|b| hex_string(&b))
        .map_err(|e| fail("io", format!("random: {e}")))
}

/// The pre-record of a host-session attempt (`cost.call{kind: host,
/// incomplete}`, §16.2: the usage is observed from the transcript later).
pub fn host_cost_call(attempt: u64) -> io::Result<Value> {
    let mut call = json!({
        "call_id": nonce()?,
        "kind": "host",
        "model_requested": null,
        "kit_version": VERSION,
        "status": "incomplete",
        "attempt": attempt,
    });
    crate::cost::stamp_v2(&mut call, None, None, None);
    Ok(call)
}

/// The fault seam of the write phase (design §19 T3 kill-injection seam):
/// `AF_TEST_START_FAULT=<step>` makes `start` fail or die at that step.
fn fault(step: &str) -> bool {
    std::env::var("AF_TEST_START_FAULT").is_ok_and(|v| v == step)
}

fn injected(step: &str) -> Refusal {
    fail("injected", format!("AF_TEST_START_FAULT={step}"))
}

fn make_dir(path: &Path, journal: &mut Journal, common: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(()),
        Err(_) => {
            journal.dirs.push(path.to_string_lossy().into_owned());
            journal.save(common)?;
            fs::create_dir(path)?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        }
    }
}

/// Write the SPEC into the int ws through directory fds (§6 v2.10.10,
/// Codex 1): `<ws>/.agent-flow` opened `O_NOFOLLOW|O_DIRECTORY` (made when
/// absent), `spec.md` created `O_EXCL|O_NOFOLLOW` — a symlinked component
/// is refused, never followed (INV-3).
fn write_spec(ws: &Path, spec: &[u8], journal: &mut Journal, ctx: &Ctx) -> R<()> {
    use rustix::fs::{Mode, OFlags};
    let common = &ctx.common;
    let io_fail = |what: &str, e: io::Error| fail("io", format!("{what}: {e}"));
    let dir_flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY;
    let fresh;
    let root = if let Some(opened) = &ctx.opened_checkout {
        verify_opened_checkout(ctx)?;
        &opened.workspace
    } else {
        fresh = open_at(rustix::fs::CWD, ws, OFlags::DIRECTORY | OFlags::CLOEXEC)
            .map_err(|e| io_fail(&ws.display().to_string(), e))?;
        &fresh
    };
    let unsafe_dir = |e: rustix::io::Errno| {
        refuse(
            "unsafe_path",
            format!(
                "{}/.agent-flow is not a real directory ({e}); the SPEC is never written through a symlink",
                ws.display()
            ),
        )
    };
    let agent_flow = match rustix::fs::openat(root, ".agent-flow", dir_flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => {
            journal.agent_flow_dir = true;
            journal
                .save(common)
                .map_err(|e| io_fail("start journal", e))?;
            rustix::fs::mkdirat(root, ".agent-flow", Mode::from_raw_mode(0o755))
                .map_err(|e| io_fail(".agent-flow", e.into()))?;
            rustix::fs::openat(root, ".agent-flow", dir_flags, Mode::empty()).map_err(unsafe_dir)?
        }
        Err(e) => return Err(unsafe_dir(e)),
    };
    let create_flags =
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut replacing = false;
    let fd = match rustix::fs::openat(
        &agent_flow,
        "spec.md",
        create_flags,
        Mode::from_raw_mode(0o644),
    ) {
        Ok(fd) => fd,
        // §32.x feat/1b-freeze-defaults V4: an adopted checkout's artifact
        // with exactly these bytes is this run's SPEC as it stands — nothing
        // is written and nothing journaled (an undo never touches it).
        Err(rustix::io::Errno::EXIST) if same_spec(&agent_flow, spec) => return Ok(()),
        Err(rustix::io::Errno::EXIST) if !journal.reuse && plain_file(&agent_flow, "spec.md") => {
            replacing = true;
            rustix::fs::openat(
                &agent_flow,
                SPEC_REPLACEMENT,
                create_flags,
                Mode::from_raw_mode(0o644),
            )
            .map_err(|e| io_fail(".agent-flow/spec.md", e.into()))?
        }
        Err(e) => {
            return Err(if e == rustix::io::Errno::EXIST {
                fail(
                    "io",
                    format!(
                        "{}/.agent-flow/spec.md already exists and is never overwritten — start this \
                         checkout without `--spec`, or adopt another checkout",
                        ws.display()
                    ),
                )
            } else {
                unsafe_dir(e)
            });
        }
    };
    let mut file = fs::File::from(fd);
    let created = if replacing {
        SPEC_REPLACEMENT
    } else {
        "spec.md"
    };
    let written = file
        .write_all(spec)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            if replacing {
                rustix::fs::renameat(&agent_flow, SPEC_REPLACEMENT, &agent_flow, "spec.md")?;
            }
            Ok(())
        });
    if let Err(e) = written {
        // This process created it (`O_EXCL`): a partial SPEC goes with it.
        let _ = rustix::fs::unlinkat(&agent_flow, created, rustix::fs::AtFlags::empty());
        return Err(io_fail(".agent-flow/spec.md", e));
    }
    // The digest is journaled only after the `O_EXCL` create and the write
    // (3차 리뷰): a journal never claims a file this start did not make.
    journal.spec_digest = Some(af_core::ledger::sha256_hex(spec));
    journal
        .save(common)
        .map_err(|e| io_fail("start journal", e))?;
    if fault("kill_after_spec") {
        std::process::abort();
    }
    Ok(())
}

const SPEC_REPLACEMENT: &str = "spec.md.start";

fn plain_file(dir: &rustix::fd::OwnedFd, name: &str) -> bool {
    use rustix::fs::{AtFlags, FileType, statat};
    statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)
        .is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode).is_file())
}

/// Whether `<ws>/.agent-flow/spec.md` (under the already opened directory
/// fd, `O_NOFOLLOW`, judged on the opened fd) is a regular file holding
/// exactly `spec` (§32.x feat/1b-freeze-defaults V4).
fn same_spec(agent_flow: &rustix::fd::OwnedFd, spec: &[u8]) -> bool {
    use rustix::fs::{Mode, OFlags};
    let Ok(fd) = rustix::fs::openat(
        agent_flow,
        "spec.md",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let file = fs::File::from(fd);
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() == spec.len() as u64)
    {
        return false;
    }
    let mut bytes = Vec::with_capacity(spec.len());
    file.take(spec.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .is_ok_and(|_| bytes == spec)
}

/// The adoption check again, under the creation lock (Codex 3): two starts
/// racing for one checkout adopt it once.
fn recheck_adoption(ctx: &Ctx, plan: &Plan) -> R<()> {
    if !plan.reuse {
        return Ok(());
    }
    verify_opened_checkout(ctx)?;
    let views = crate::runsel::all(&ctx.leader, &ctx.common);
    if let Some(owner) = crate::runsel::owner_of_checkout(&views, &plan.ws_path) {
        return Err(refuse(
            "owned_by_run",
            format!(
                "{} is the integration workspace of run {}",
                plan.ws_path.display(),
                owner.run
            ),
        ));
    }
    if let Some(active) = views.iter().find(|v| v.active) {
        return Err(refuse(
            "active_run",
            format!(
                "a checkout is not adopted while a run is active (#152): {} — end it first (`af abort --run <id>`)",
                active.run
            ),
        ));
    }
    // Re-verify adopted checkout branch & HEAD did not drift while waiting for create lock (#114 #11).
    let (now_branch, now_head) = if let Some(opened) = &ctx.opened_checkout {
        let (branch, head) = opened.head(ctx)?;
        (branch, Some(head))
    } else {
        let head = ctx
            .ctl
            .commit_of(&plan.ws_path, "HEAD")
            .map_err(|e| fail("io", format!("recheck adoption HEAD: {e}")))?;
        let branch = ctx
            .ctl
            .observe(&plan.ws_path, &["symbolic-ref", "-q", "HEAD"])
            .ok()
            .map(|b| String::from_utf8_lossy(&b).trim().to_owned())
            .unwrap_or_default();
        (branch, head)
    };
    if let Some(expected_head) = plan.adopted_head.as_deref()
        && !expected_head.is_empty()
        && now_head.as_deref() != Some(expected_head)
    {
        return Err(refuse(
            "conflict_state",
            format!(
                "adopted checkout {} HEAD changed while waiting for lock — run start again",
                plan.ws_path.display()
            ),
        ));
    }
    if now_branch != plan.branch {
        return Err(refuse(
            "conflict_state",
            format!(
                "adopted checkout {} branch changed while waiting for lock — run start again",
                plan.ws_path.display()
            ),
        ));
    }
    Ok(())
}

enum WriteOutcome {
    Committed(Value, Vec<u8>),
    AlreadyCommitted(String),
}

fn seam_fault(point: &str) -> R<()> {
    crate::seams::fault(point).map_err(|(msg, rc)| Refusal {
        rc,
        code: "fault",
        message: msg,
        extra: Map::new(),
    })
}

fn start_policy(opts: &Options, decls: &Decls) -> R<(Value, af_core::policy::Limits, Option<f64>)> {
    let mut policy_pinned = policy_pinned(decls)?;
    let mut limits: af_core::policy::Limits = serde_json::from_value(policy_pinned.clone())
        .map_err(|e| fail("internal", format!("policy.pinned does not parse: {e}")))?;
    let ineffective_budget_request = pin_controller_budget(opts, &mut limits)?;
    if let Some(budget) = &limits.controller_budget {
        policy_pinned["controller_budget"] = serde_json::to_value(budget).expect("serialises");
    }
    Ok((policy_pinned, limits, ineffective_budget_request))
}

enum StartCatalog<'a> {
    Embedded { defer_unknown_composition: bool },
    Installed(&'a InstalledStartCatalog),
}

#[derive(Debug)]
pub struct InstalledStartCatalog {
    route_ids: Vec<String>,
    compositions: BTreeMap<String, Vec<u64>>,
    opt_in: Vec<(&'static str, u64)>,
}

impl InstalledStartCatalog {
    fn read(mut run: impl FnMut(&[&str]) -> io::Result<std::process::Output>) -> R<Self> {
        let mut read = |args: &[&str]| {
            let output = run(args).map_err(|error| fail("kit_catalog", error.to_string()))?;
            if !output.status.success() {
                return Err(fail(
                    "kit_catalog",
                    format!("cannot read the installed kit's {}", args.join(" ")),
                ));
            }
            Ok(output.stdout)
        };
        let routing = read(&["composition", "list", "--routing"])?;
        let route_ids = crate::routing::table_ids_from_bytes(&routing)
            .map_err(|error| fail("kit_catalog", error))?;
        let assets = read(&["kit", "assets", "--list"])?;
        let assets =
            std::str::from_utf8(&assets).map_err(|error| fail("kit_catalog", error.to_string()))?;
        let compositions = kit_compositions_from(assets.lines());
        let opt_in = OPT_IN
            .iter()
            .copied()
            .filter(|(id, version)| {
                let path = format!("{}/{version}.yaml", crate::compose::asset_dir(id));
                assets.lines().any(|asset| asset == path)
            })
            .collect();
        Ok(Self {
            route_ids,
            compositions,
            opt_in,
        })
    }
}

/// Step 0 (CONTRACTS.md §3.4): validate ALL text, request, route, model, spec, and policy
/// arguments BEFORE sweep and BEFORE touching `control.jsonl` (#83 #10, #85 #3, Design Change #62).
fn validate_prestart(
    opts: &Options,
    cwd: &Path,
    leader: &Path,
    common: &Path,
    before_install: bool,
) -> R<()> {
    validate_prestart_with_catalog(
        opts,
        cwd,
        leader,
        common,
        StartCatalog::Embedded {
            defer_unknown_composition: before_install,
        },
    )
}

fn validate_prestart_with_catalog(
    opts: &Options,
    cwd: &Path,
    leader: &Path,
    common: &Path,
    catalog: StartCatalog<'_>,
) -> R<()> {
    if let Err((msg, code)) = crate::registry::check_state_root_pin(common, "start", &[]) {
        return Err(Refusal {
            rc: code,
            code: "state_root_mismatch",
            message: msg,
            extra: Map::new(),
        });
    }
    let k7_mode = opts.request_id.is_some() || opts.origin.is_some();
    if k7_mode {
        validate_spec_arg(cwd, leader, opts)?;
    }
    let decls = locked_declarations(leader, common)?;
    let route_and_composition = (|| -> R<(Option<Value>, Option<String>, Option<Composition>)> {
        let embedded;
        let ids = match catalog {
            StartCatalog::Embedded { .. } => {
                embedded = crate::routing::table_ids().map_err(|e| fail("internal", e))?;
                &embedded
            }
            StartCatalog::Installed(catalog) => &catalog.route_ids,
        };
        let route = start_route_at(opts, cwd, ids)?;
        if k7_mode {
            validate_deferred_secrets(opts, route.as_ref())?;
        }
        match catalog {
            StartCatalog::Installed(catalog) => {
                if let Some(wanted) = opts.composition.as_deref()
                    && !is_builtin_selector(wanted, &catalog.compositions, &catalog.opt_in)
                    && let Some(custom) = resolve_custom_composition(wanted, leader, None)?
                {
                    validate_composition_selection(
                        opts,
                        &decls,
                        route.as_ref(),
                        leader,
                        common,
                        (&custom.id, custom.version, custom.is_custom),
                        ids,
                    )?;
                    Ok((route, Some(custom.id.clone()), Some(custom)))
                } else {
                    let (id, version, _) =
                        resolve_composition(opts, &decls, &catalog.compositions, &catalog.opt_in)?;
                    validate_composition_selection(
                        opts,
                        &decls,
                        route.as_ref(),
                        leader,
                        common,
                        (&id, version, false),
                        ids,
                    )?;
                    Ok((route, Some(id), None))
                }
            }
            StartCatalog::Embedded {
                defer_unknown_composition,
            } => match start_composition(opts, &decls, route.as_ref(), leader, common, ids, None) {
                Ok(comp) => {
                    let id = comp.id.clone();
                    Ok((route, Some(id), comp.is_custom.then_some(comp)))
                }
                Err(r) if defer_unknown_composition && r.code == "unknown_composition" => {
                    Ok((route, None, None))
                }
                Err(r) => Err(r),
            },
        }
    })();
    let route_and_composition = match route_and_composition {
        Err(r)
            if !k7_mode
                && matches!(
                    r.code,
                    "route_conflicts_team_pin" | "composition_conflicts_team_pin"
                ) =>
        {
            return Err(r);
        }
        result => result,
    };
    if !k7_mode {
        validate_spec_arg(cwd, leader, opts)?;
    }
    let (route, composition, custom_comp) = route_and_composition?;
    if !k7_mode {
        validate_deferred_secrets(opts, route.as_ref())?;
    }
    if let Some(profile) = &opts.profile {
        explicit_stack(profile)?;
    }
    worker_choice(opts, &providers(opts)?, composition.as_deref())?;
    let (_, limits, _) = start_policy(opts, &decls)?;
    if let Some(comp) = custom_comp {
        load_composition(&comp, leader, &limits)?;
    }
    Ok(())
}

fn validate_spec(path: &Path, bytes: &[u8]) -> R<SpecDoc> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| refuse("spec_invalid", format!("{}: not UTF-8", path.display())))?;
    let doc = parse_spec_doc(text)
        .map_err(|e| refuse("spec_invalid", format!("{}: {e}", path.display())))?;
    let payload = json!({
        "items": &doc.items,
        "assumptions": &doc.assumptions,
        "decision_sources": &doc.decision_sources,
    });
    for (field, text) in af_core::secret::free_strings("spec.baselined", &payload) {
        if af_core::secret::secret_shaped(text).is_some() {
            return Err(refuse(
                "secret_shaped",
                format!(
                    "spec.baselined.payload.{field} is secret-shaped; remove \
                     the credential from the SPEC and start again — nothing was recorded"
                ),
            ));
        }
    }
    let trace = doc
        .assumptions
        .iter()
        .enumerate()
        .flat_map(|(i, a)| {
            [
                (
                    format!("assumptions[{i}].text"),
                    a["text"].as_str().unwrap_or(""),
                ),
                (
                    format!("assumptions[{i}].source"),
                    a["source"].as_str().unwrap_or(""),
                ),
            ]
        })
        .chain(
            doc.decision_sources
                .iter()
                .enumerate()
                .map(|(i, d)| (format!("decision_sources[{i}]"), d.as_str())),
        );
    for (field, text) in trace {
        if af_core::secret::secret_shaped(text).is_some() {
            return Err(refuse(
                "secret_shaped",
                format!(
                    "spec.baselined.payload.{field} is secret-shaped; remove the credential \
                     from the SPEC and start again — nothing was recorded"
                ),
            ));
        }
    }
    Ok(doc)
}

fn validate_deferred_secrets(opts: &Options, route: Option<&Value>) -> R<()> {
    if let Some(reason) = route.and_then(|route| route["reason"].as_str())
        && af_core::secret::secret_shaped(reason).is_some()
    {
        return Err(refuse(
            "secret_shaped",
            "route.recorded.payload.reason is secret-shaped — nothing was recorded",
        ));
    }
    if let Some(reason) = &opts.reason
        && af_core::secret::secret_shaped(reason).is_some()
    {
        return Err(refuse(
            "secret_shaped",
            "--reason is secret-shaped — nothing was recorded",
        ));
    }
    for model in &opts.models {
        if af_core::secret::secret_shaped(model).is_some() {
            return Err(refuse(
                "secret_shaped",
                "--model is secret-shaped — nothing was recorded",
            ));
        }
    }
    for effort in &opts.efforts {
        if af_core::secret::secret_shaped(effort).is_some() {
            return Err(refuse(
                "secret_shaped",
                "--effort is secret-shaped — nothing was recorded",
            ));
        }
    }
    Ok(())
}

fn validate_start_args(opts: &mut Options) -> R<()> {
    if let Some(req_id) = opts.request_id.take() {
        let Some(canon) = crate::control::canonicalize_uuid(&req_id) else {
            return Err(refuse(
                "invalid_request_id",
                format!(
                    "--request-id {req_id:?} is not a valid RFC 9562 36-char UUID — nothing was recorded"
                ),
            ));
        };
        opts.request_id = Some(canon);
    }
    if let Some(origin) = &opts.origin
        && !crate::control::valid_origin(origin)
    {
        return Err(refuse(
            "invalid_origin",
            format!(
                "--origin {origin:?} must match ^[a-z]+:[A-Za-z0-9_-]{{1,64}}$ — nothing was recorded"
            ),
        ));
    }
    check_provider(opts)?;
    if let Some(title) = &opts.title
        && af_core::secret::secret_shaped(title).is_some()
    {
        return Err(refuse(
            "secret_shaped",
            "--title is secret-shaped — nothing was recorded",
        ));
    }
    let early_text_fields: [(&str, Option<&str>); 7] = [
        ("--origin", opts.origin.as_deref()),
        ("--flow", opts.flow.as_deref()),
        ("--composition", opts.composition.as_deref()),
        ("--profile", opts.profile.as_deref()),
        ("--spec", opts.spec.as_deref()),
        ("--route", opts.route.as_deref()),
        ("--host", opts.host.as_deref()),
    ];
    for (flag, val) in early_text_fields {
        if let Some(text) = val
            && af_core::secret::secret_shaped(text).is_some()
        {
            return Err(refuse(
                "secret_shaped",
                format!("{flag} is secret-shaped — nothing was recorded"),
            ));
        }
    }
    if opts
        .exec_args
        .iter()
        .any(|arg| af_core::secret::secret_shaped(arg).is_some())
    {
        return Err(refuse(
            "secret_shaped",
            "--exec-arg is secret-shaped — nothing was recorded",
        ));
    }
    if opts.request_id.is_some() || opts.origin.is_some() {
        validate_deferred_secrets(opts, None)?;
    }
    start_principal(opts).map(|_| ())
}

fn read_spec_arg(
    cwd: &Path,
    leader: &Path,
    spec: &str,
    allow_dirty: bool,
    exempt: Option<Vec<u8>>,
) -> Result<(PathBuf, Vec<u8>), StartInputError> {
    if !is_lexical_c0_spec(leader, cwd, spec) {
        let path = cwd.join(spec);
        let bytes = open_start_input(None, &path).and_then(|mut file| {
            if !file.metadata()?.is_file() {
                return Err(io::Error::other("not a regular file"));
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            Ok(bytes)
        });
        let bytes = bytes.map_err(|e| {
            StartInputError::read(e, |why| {
                refuse("spec_invalid", format!("{}: {why}", path.display()))
            })
        })?;
        return Ok((path, bytes));
    }
    let path = leader.join(C0_SPEC);
    let bytes = match exempt {
        Some(bytes) => bytes,
        None => read_nofollow(leader, C0_SPEC, SPEC_EXEMPT_MAX).map_err(|e| {
            let code =
                if !allow_dirty && e.to_string().contains("larger than the exempt spec limit") {
                    "dirty_leader"
                } else {
                    "spec_invalid"
                };
            StartInputError::read(e, |why| refuse(code, format!("{}: {why}", path.display())))
        })?,
    };
    Ok((path, bytes))
}

fn validate_spec_arg(cwd: &Path, leader: &Path, opts: &Options) -> R<()> {
    if let Some(spec) = &opts.spec {
        let (path, bytes) = read_spec_arg(cwd, leader, spec, opts.allow_dirty, None)?;
        validate_spec(&path, &bytes)?;
    }
    Ok(())
}

fn validate_step0(
    opts: &Options,
    ctx: &Ctx,
    replay: bool,
) -> Result<Option<ValidatedCustomSnapshot>, StartInputError> {
    validate_text_args_step0(opts)?;
    // For K7 request/origin starts (which touch control.jsonl), run ALL Step 0 secret and
    // static plan validations BEFORE sweep and BEFORE writing control.jsonl. Legacy starts
    // without --request-id/--origin keep baseline `plan()` refusal ordering (e.g. team pin
    // before seal_all secret check in `tests/test_auto_assemble.py`).
    let legacy = opts.request_id.is_none() && opts.origin.is_none();
    let text_fields = [
        ("--title", opts.title.as_deref()),
        ("--origin", opts.origin.as_deref()),
        ("--flow", opts.flow.as_deref()),
        ("--composition", opts.composition.as_deref()),
        ("--profile", opts.profile.as_deref()),
        ("--spec", opts.spec.as_deref()),
        ("--route", opts.route.as_deref()),
        ("--host", opts.host.as_deref()),
    ];
    for (flag, val) in text_fields {
        if let Some(text) = val
            && af_core::secret::secret_shaped(text).is_some()
        {
            return Err(refuse(
                "secret_shaped",
                format!("{flag} is secret-shaped — nothing was recorded"),
            )
            .into());
        }
    }
    if opts
        .exec_args
        .iter()
        .any(|arg| af_core::secret::secret_shaped(arg).is_some())
    {
        return Err(refuse(
            "secret_shaped",
            "--exec-arg is secret-shaped — nothing was recorded",
        )
        .into());
    }
    let delayed_secret = if opts
        .reason
        .as_deref()
        .is_some_and(|reason| af_core::secret::secret_shaped(reason).is_some())
    {
        Some("--reason")
    } else if opts
        .models
        .iter()
        .any(|model| af_core::secret::secret_shaped(model).is_some())
    {
        Some("--model")
    } else if opts
        .efforts
        .iter()
        .any(|effort| af_core::secret::secret_shaped(effort).is_some())
    {
        Some("--effort")
    } else {
        None
    };
    let refuse_secret = |field| {
        refuse(
            "secret_shaped",
            format!("{field} is secret-shaped — nothing was recorded"),
        )
    };
    if let Some(field) = delayed_secret
        && !legacy
    {
        return Err(refuse_secret(field).into());
    }
    let redact_on_error = |error| delayed_secret.map_or(error, refuse_secret);
    let decls = locked_declarations(&ctx.leader, &ctx.common).map_err(redact_on_error)?;
    let route = start_route(opts, ctx)
        .map_err(|error| delayed_secret.map_or(error, |field| refuse_secret(field).into()))?;
    let secret_field = delayed_secret.or_else(|| {
        route
            .as_ref()
            .and_then(|r| r.get("reason"))
            .and_then(Value::as_str)
            .filter(|reason| af_core::secret::secret_shaped(reason).is_some())
            .map(|_| "route.recorded.payload.reason")
    });
    if let Some(field) = secret_field {
        if legacy
            && let Err(conflict) = plan_inputs(opts, ctx, &decls, route.as_ref(), None)
            && conflict.code == "route_conflicts_team_pin"
        {
            return Err(conflict.into());
        }
        return Err(refuse_secret(field).into());
    }
    let comp = plan_inputs(opts, ctx, &decls, route.as_ref(), None)?;
    let providers = providers(opts)?;
    if !replay {
        worker_choice(opts, &providers, Some(&comp.id))?;
    }
    validate_spec_text(opts, ctx)?;
    let (_, limits, _) = start_policy(opts, &decls)?;
    if comp.is_custom {
        validate_custom_composition_kit(&ctx.record, &comp)?;
        let loaded = load_composition(&comp, &ctx.leader, &limits)?;
        return Ok(Some(ValidatedCustomSnapshot { comp, loaded }));
    }
    Ok(None)
}

fn matches_saved_start_args(opts: &Options, request: &crate::control::StartRequested) -> bool {
    opts.origin
        .as_ref()
        .is_none_or(|origin| *origin == request.origin)
        && request.start_args.as_deref() == Some(opts.start_args.as_slice())
}

fn ensure_current_kit(ctx: &Ctx) -> R<()> {
    crate::registry::check_state_root_pin(&ctx.common, "start", &[]).map_err(|(message, rc)| {
        Refusal {
            rc,
            code: "state_root_mismatch",
            message,
            extra: Map::new(),
        }
    })?;

    let installed =
        crate::registry::read_start_kit(&ctx.common, &ctx.leader).map_err(|(message, rc)| {
            Refusal {
                rc,
                code: "kit_check",
                message,
                extra: Map::new(),
            }
        })?;
    if matches!(installed, Installed::Present(record)
        if record.binary_sha256() == ctx.record.binary_sha256()
            && af_install::launcher::running_installed(&record))
    {
        return Ok(());
    }
    Err(Refusal {
        rc: 3,
        code: "busy",
        message: "the kit changed during start; run af start again".to_owned(),
        extra: Map::new(),
    })
}

fn saved_start_replay(
    opts: &Options,
    common: &Path,
) -> R<Option<(crate::control::StartRequested, bool)>> {
    let Some(request_id) = &opts.request_id else {
        return Ok(None);
    };
    let control = crate::control::read(common).map_err(|e| fail("io", format!("{e}")))?;
    Ok(control.and_then(|state| {
        let request = state.request(request_id)?;
        matches_saved_start_args(opts, request)
            .then(|| (request.clone(), state.cancellation(request_id).is_some()))
    }))
}

struct OpenedStartCheckout {
    path: PathBuf,
    common: fs::File,
    workspace: fs::File,
    gitdir: fs::File,
}

fn open_at(
    dir: impl rustix::fd::AsFd,
    name: impl rustix::path::Arg,
    kind: rustix::fs::OFlags,
) -> io::Result<fs::File> {
    use rustix::fs::{Mode, OFlags, openat};
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | kind;
    Ok(fs::File::from(openat(dir, name, flags, Mode::empty())?))
}

fn opened_at(dir: impl rustix::fd::AsFd, path: &Path, file: &fs::File) -> bool {
    use rustix::fs::{AtFlags, fstat, statat};
    fstat(file).is_ok_and(|opened| {
        statat(dir, path, AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|st| opened.st_dev == st.st_dev && opened.st_ino == st.st_ino)
    })
}

fn read_checkout_metadata(file: &fs::File) -> io::Result<String> {
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular Git metadata file"));
    }
    let mut value = String::new();
    file.take(4097).read_to_string(&mut value)?;
    if value.len() > 4096 {
        return Err(io::Error::other("Git metadata exceeds its size limit"));
    }
    Ok(value)
}

fn read_checkout_pointer(dir: &fs::File, name: &str) -> io::Result<String> {
    read_checkout_metadata(&open_at(dir, name, rustix::fs::OFlags::NONBLOCK)?)
}

impl OpenedStartCheckout {
    fn open(common: &Path, checkout: &crate::control::StartCheckout) -> R<Self> {
        use rustix::fs::{CWD, OFlags};
        let workspace = open_at(CWD, &checkout.path, OFlags::DIRECTORY | OFlags::CLOEXEC)
            .map_err(|_| unverified_reuse_checkout())?;
        Self::with_workspace(common, checkout, workspace)
    }

    fn with_workspace(
        common: &Path,
        checkout: &crate::control::StartCheckout,
        workspace: fs::File,
    ) -> R<Self> {
        use rustix::fs::{CWD, OFlags};
        let dir_flags = OFlags::DIRECTORY | OFlags::CLOEXEC;
        let opened = (|| -> io::Result<Self> {
            let common = open_at(CWD, common, dir_flags)?;
            let worktrees = open_at(&common, "worktrees", dir_flags)?;
            let gitdir = open_at(&worktrees, checkout.registration.entry.as_str(), dir_flags)?;
            Ok(Self {
                path: checkout.path.clone(),
                common,
                workspace,
                gitdir,
            })
        })()
        .map_err(|_| unverified_reuse_checkout())?;
        opened.verify(common, checkout)?;
        Ok(opened)
    }

    fn verify(&self, common: &Path, checkout: &crate::control::StartCheckout) -> R<()> {
        use rustix::fs::{CWD, OFlags};
        let entry = Path::new("worktrees").join(&checkout.registration.entry);
        let correct = (|| -> io::Result<bool> {
            let dot_git = open_at(&self.workspace, ".git", OFlags::NONBLOCK)?;
            let forward = read_checkout_metadata(&dot_git)?;
            let Some(forward) = forward.trim_end().strip_prefix("gitdir: ") else {
                return Ok(false);
            };
            let back = read_checkout_pointer(&self.gitdir, "gitdir")?;
            let common_pointer = read_checkout_pointer(&self.gitdir, "commondir")?;
            let git_common = open_at(&self.gitdir, common_pointer.trim_end(), OFlags::DIRECTORY)?;
            let same_common = opened_at(&git_common, Path::new("."), &self.common);
            Ok(self.path == checkout.path
                && opened_at(CWD, &self.path, &self.workspace)
                && opened_at(CWD, common, &self.common)
                && opened_at(&self.common, &entry, &self.gitdir)
                && checkout
                    .registration
                    .matches_opened(&common.join(entry), &self.gitdir)
                && opened_at(&self.workspace, Path::new(forward), &self.gitdir)
                && opened_at(&self.gitdir, Path::new(back.trim_end()), &dot_git)
                && same_common)
        })();
        if matches!(correct, Ok(true)) {
            Ok(())
        } else {
            Err(unverified_reuse_checkout())
        }
    }

    fn branch(&self) -> R<String> {
        let head =
            read_checkout_pointer(&self.gitdir, "HEAD").map_err(|_| unverified_reuse_checkout())?;
        let head = head.trim_end();
        if let Some(branch) = head
            .strip_prefix("ref: ")
            .filter(|name| name.starts_with("refs/"))
        {
            return Ok(branch.to_owned());
        }
        if matches!(head.len(), 40 | 64) && head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(detached_checkout());
        }
        Err(unverified_reuse_checkout())
    }

    fn head(&self, ctx: &Ctx) -> R<(String, String)> {
        let branch = self.branch()?;
        let head = ctx
            .ctl
            .commit_of(&ctx.leader, &branch)
            .map_err(git_refusal)?
            .ok_or_else(|| {
                fail(
                    "git_unavailable",
                    "cannot resolve the linked checkout's HEAD",
                )
            })?;
        Ok((branch, head))
    }
}

fn in_start_checkout<T>(ctx: &Ctx, call: impl FnOnce(&Path) -> R<T>) -> R<T> {
    use rustix::fs::{CWD, OFlags};
    use rustix::process::fchdir;

    let Some(opened) = &ctx.opened_checkout else {
        return call(&ctx.top);
    };
    let cwd = open_at(CWD, ".", OFlags::DIRECTORY | OFlags::CLOEXEC)
        .map_err(|e| fail("io", format!("open caller directory: {e}")))?;
    fchdir(&opened.workspace).map_err(|_| unverified_reuse_checkout())?;
    let result = call(Path::new("."));
    fchdir(&cwd).map_err(|e| fail("io", format!("restore caller directory: {e}")))?;
    result
}

fn open_nonblock_readonly(path: &Path) -> io::Result<fs::File> {
    use rustix::fs::{Mode, OFlags, open};

    let fd = open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    Ok(fs::File::from(fd))
}

fn open_start_input(opened: Option<&OpenedStartCheckout>, path: &Path) -> io::Result<fs::File> {
    use rustix::fs::{OFlags, readlinkat};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    let Some(opened) = opened.filter(|opened| path.starts_with(&opened.path)) else {
        return open_nonblock_readonly(path);
    };
    let mut target = path.to_path_buf();
    'resolve: for _ in 0..40 {
        let Ok(relative) = target.strip_prefix(&opened.path) else {
            return open_nonblock_readonly(&target);
        };
        let mut parts = relative.components();
        let mut dir = opened.workspace.try_clone()?;
        let mut prefix = opened.path.clone();
        while let Some(part) = parts.next() {
            let rest = parts.as_path();
            let last = rest.as_os_str().is_empty();
            if part == Component::ParentDir {
                prefix.pop();
                target = prefix.join(rest);
                continue 'resolve;
            }
            let name = part.as_os_str();
            let flags = if last {
                OFlags::NONBLOCK | OFlags::CLOEXEC
            } else {
                OFlags::DIRECTORY | OFlags::CLOEXEC
            };
            match open_at(&dir, name, flags) {
                Ok(file) if last => return Ok(file),
                Ok(child) => {
                    dir = child;
                    prefix.push(name);
                }
                Err(error) => {
                    let link = readlinkat(&dir, name, Vec::new()).map_err(|_| error)?;
                    target = prefix.join(OsStr::from_bytes(link.to_bytes())).join(rest);
                    continue 'resolve;
                }
            }
        }
        return Ok(dir);
    }
    Err(rustix::io::Errno::LOOP.into())
}

fn pin_reuse_checkout(ctx: &mut Ctx, checkout: crate::control::StartCheckout) -> R<()> {
    if let Some(opened) = &ctx.opened_checkout {
        opened.verify(&ctx.common, &checkout)?;
    } else {
        ctx.opened_checkout = Some(OpenedStartCheckout::open(&ctx.common, &checkout)?);
    }
    ctx.top.clone_from(&checkout.path);
    ctx.linked = true;
    ctx.reuse_checkout = Some(checkout);
    Ok(())
}

fn verify_opened_checkout(ctx: &Ctx) -> R<()> {
    if let Some(checkout) = &ctx.reuse_checkout {
        ctx.opened_checkout
            .as_ref()
            .ok_or_else(unverified_reuse_checkout)?
            .verify(&ctx.common, checkout)?;
    }
    Ok(())
}

fn linked_start_registration(
    common: &Path,
    path: &Path,
) -> Option<af_boundary::repo::Registration> {
    if !path.is_absolute() || fs::canonicalize(path).ok().as_deref() != Some(path) {
        return None;
    }
    let location = af_git::locate(path).ok()?;
    if !location.linked || location.top != path || location.common != common {
        return None;
    }
    af_boundary::repo::registration(common, path)
}

fn unverified_reuse_checkout() -> Refusal {
    refuse(
        "reuse_checkout_unverified",
        "cannot verify the linked worktree recorded for this start request",
    )
}

pub(crate) fn verify_reuse_checkout(
    common: &Path,
    path: &Path,
    checkout: &crate::control::StartCheckout,
) -> Option<af_boundary::repo::Registration> {
    if path != checkout.path {
        return None;
    }
    OpenedStartCheckout::open(common, checkout).ok()?;
    Some(checkout.registration.clone())
}

pub(crate) fn reuse_checkout_matches_open_dir(
    common: &Path,
    path: &Path,
    checkout: &crate::control::StartCheckout,
    dir: &rustix::fd::OwnedFd,
) -> bool {
    if path != checkout.path {
        return false;
    }
    let Ok(workspace) = dir.try_clone() else {
        return false;
    };
    OpenedStartCheckout::with_workspace(common, checkout, fs::File::from(workspace)).is_ok()
}

fn recorded_reuse_checkout(
    reuse: bool,
    request: &crate::control::StartRequested,
) -> R<Option<crate::control::StartCheckout>> {
    let recorded_reuse = request
        .start_args
        .as_deref()
        .is_some_and(|args| crate::has_cli_flag(args, "--reuse-existing-worktree"));
    if !reuse && !recorded_reuse && request.reuse_checkout.is_none() {
        return Ok(None);
    }
    let checkout = request
        .reuse_checkout
        .as_deref()
        .filter(|_| reuse && recorded_reuse)
        .ok_or_else(unverified_reuse_checkout)?;
    Ok(Some(checkout.clone()))
}

fn capture_reuse_checkout(ctx: &Ctx) -> R<crate::control::StartCheckout> {
    if !ctx.linked {
        return Err(refuse(
            "not_linked",
            "--reuse-existing-worktree names a linked checkout; run it there",
        ));
    }
    let registration =
        linked_start_registration(&ctx.common, &ctx.top).ok_or_else(unverified_reuse_checkout)?;
    let check = |text: &str| af_core::secret::secret_shaped(text).is_some();
    if ctx.top.to_str().is_none_or(check)
        || ctx.top.iter().filter_map(OsStr::to_str).any(check)
        || check(&registration.entry)
    {
        return Err(refuse(
            "invalid_args",
            "the linked worktree path and registration must be UTF-8 and safe to record",
        ));
    }
    Ok(crate::control::StartCheckout {
        path: ctx.top.clone(),
        registration,
    })
}

fn registration_refusal((message, rc): (String, u8)) -> Refusal {
    let code = if message.starts_with("project_moved:") {
        "project_moved"
    } else if message.starts_with("project_registration_changed:") {
        "project_registration_changed"
    } else if rc == 78 {
        "state_root_mismatch"
    } else {
        "io"
    };
    Refusal {
        rc,
        code,
        message,
        extra: Map::new(),
    }
}

fn verify_registration(ctx: &Ctx) -> R<()> {
    crate::registry::verify_start_registration(&ctx.common, ctx.registration)
        .map_err(registration_refusal)
}

fn check_hold(common: &Path, ctl: &crate::control::ControlState) -> R<()> {
    if ctl.is_held() {
        return Err(refuse("on_hold", "the repository is on hold"));
    }
    if crate::registry::read_global_hold_for_repo(common)
        .map_err(|(msg, _)| fail("io", msg))?
        .is_some_and(|(_, st)| st.is_held())
    {
        return Err(refuse("on_hold", "global hold is active"));
    }
    Ok(())
}

fn is_repo_or_global_held(common: &Path, ctl: &crate::control::ControlState) -> R<bool> {
    if ctl.is_held() {
        return Ok(true);
    }
    Ok(crate::registry::read_global_hold_for_repo(common)
        .map_err(|(msg, _)| fail("io", msg))?
        .is_some_and(|(_, st)| st.is_held()))
}

fn read_step0_spec(
    leader: &Path,
    cwd: &Path,
    spec_arg: &str,
    _allow_dirty: bool,
    opened: Option<&OpenedStartCheckout>,
) -> Result<(PathBuf, Vec<u8>), StartInputError> {
    if is_lexical_c0_spec(leader, cwd, spec_arg) {
        let path = leader.join(C0_SPEC);
        let bytes = read_nofollow_limited(leader, C0_SPEC, None).map_err(|e| {
            StartInputError::read(e, |why| {
                refuse("spec_invalid", format!("{}: {why}", path.display()))
            })
        })?;
        return Ok((path, bytes));
    }
    let path = cwd.join(spec_arg);
    let bytes = open_start_input(opened, &path)
        .and_then(|mut file| {
            if !file.metadata()?.is_file() {
                return Err(io::Error::other("not a regular file"));
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .map_err(|e| {
            StartInputError::read(e, |why| {
                refuse("spec_invalid", format!("{}: {why}", path.display()))
            })
        })?;
    Ok((path, bytes))
}

fn validate_spec_text(opts: &Options, ctx: &Ctx) -> Result<(), StartInputError> {
    if let Some(spec_arg) = &opts.spec {
        let (path, bytes) = read_step0_spec(
            &ctx.leader,
            &ctx.cwd,
            spec_arg,
            opts.allow_dirty,
            ctx.opened_checkout.as_ref(),
        )?;
        let text = String::from_utf8(bytes)
            .map_err(|_| refuse("spec_invalid", format!("{}: not UTF-8", path.display())))?;
        let doc = parse_spec_doc(&text)
            .map_err(|e| refuse("spec_invalid", format!("{}: {e}", path.display())))?;
        let payload = json!({
            "items": &doc.items,
            "assumptions": &doc.assumptions,
            "decision_sources": &doc.decision_sources,
        });
        for (field, text) in af_core::secret::free_strings("spec.baselined", &payload) {
            if af_core::secret::secret_shaped(text).is_some() {
                return Err(refuse(
                    "secret_shaped",
                    format!(
                        "spec.baselined.payload.{field} is secret-shaped; remove the credential from the SPEC and start again — nothing was recorded"
                    ),
                )
                .into());
            }
        }
        let trace = doc
            .assumptions
            .iter()
            .enumerate()
            .flat_map(|(i, a)| {
                [
                    (
                        format!("assumptions[{i}].text"),
                        a["text"].as_str().unwrap_or(""),
                    ),
                    (
                        format!("assumptions[{i}].source"),
                        a["source"].as_str().unwrap_or(""),
                    ),
                ]
            })
            .chain(
                doc.decision_sources
                    .iter()
                    .enumerate()
                    .map(|(i, d)| (format!("decision_sources[{i}]"), d.as_str())),
            );
        for (field, text) in trace {
            if af_core::secret::secret_shaped(text).is_some() {
                return Err(refuse(
                    "secret_shaped",
                    format!(
                        "spec.baselined.payload.{field} is secret-shaped; remove the credential from the SPEC and start again — nothing was recorded"
                    ),
                ).into());
            }
        }
    }
    Ok(())
}

fn check_provider(opts: &Options) -> R<()> {
    let refused = opts.provider.as_deref().and_then(|provider| {
        crate::workers::refused_provider(&af_host::launcher::WORKERS, provider, opts.managed)
            .map(|names| (provider, names))
    });
    match refused {
        None => Ok(()),
        Some((provider, names)) => Err(refuse(
            "invalid_provider",
            format!("--provider {provider:?} must be {names} — nothing was recorded"),
        )),
    }
}

fn worker_choice(
    opts: &Options,
    providers: &[Value],
    composition: Option<&str>,
) -> R<af_core::record::WorkerChoice> {
    let ask = crate::workers::WorkerAsk {
        provider: opts.provider.as_deref(),
        model_pin: providers
            .iter()
            .find(|p| p["role"] == "worker")
            .and_then(|p| p["model"].as_str()),
        managed: opts.managed,
        composition,
        exec_args: &opts.exec_args,
    };
    crate::workers::choose(&af_host::launcher::WORKERS, &ask)
        .map_err(|refused| refuse(refused.code, refused.message))
}

fn validate_text_args_step0(opts: &Options) -> R<()> {
    if let Some(origin) = &opts.origin
        && !crate::control::valid_origin(origin)
    {
        return Err(refuse(
            "invalid_origin",
            format!(
                "--origin {origin:?} must match ^[a-z]+:[A-Za-z0-9_-]{{1,64}}$ — nothing was recorded"
            ),
        ));
    }
    check_provider(opts)?;
    if let Some(title) = &opts.title
        && af_core::secret::secret_shaped(title).is_some()
    {
        return Err(refuse(
            "secret_shaped",
            "--title is secret-shaped — nothing was recorded",
        ));
    }
    for exec_arg in &opts.exec_args {
        if af_core::secret::secret_shaped(exec_arg).is_some() {
            return Err(refuse(
                "secret_shaped",
                "--exec-arg is secret-shaped — nothing was recorded",
            ));
        }
    }
    Ok(())
}

enum PreparedRequest {
    AlreadyCommitted(String),
    Proceed {
        run_id: Option<String>,
        scope_root: Option<String>,
        scope_delegated: bool,
        caller_in_scope: bool,
    },
}

fn no_start_scope(message: String) -> Refusal {
    Refusal {
        rc: 78,
        code: "no_scope",
        message,
        extra: Map::new(),
    }
}

fn latest_origin_cancelled_or_aborted(
    common: &Path,
    ctl_state: &crate::control::ControlState,
    origin: &str,
    exclude_req: Option<&str>,
    exclude_run: Option<&str>,
) -> Option<(String, bool)> {
    let mut latest: Option<(String, bool)> = None;
    let mut consider = |run_id: String, cancelled_or_aborted: bool| {
        let replace = match &latest {
            None => true,
            Some((prev_run, prev_bad)) => {
                run_id > *prev_run || (run_id == *prev_run && cancelled_or_aborted && !prev_bad)
            }
        };
        if replace {
            latest = Some((run_id, cancelled_or_aborted));
        }
    };

    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if req.origin != origin
            || exclude_req == Some(req.request_id.as_str())
            || exclude_run == Some(req.run.as_str())
        {
            continue;
        }
        let cancelled = ctl_state.cancellation(&req.request_id).is_some();
        let aborted = (crate::control::ledger_exists(common, &req.run)
            && crate::control::run_desired(common, &req.run) == "aborted")
            || crate::scope::read_abort_intent(common, &req.run).is_ok_and(|i| i.is_some());
        consider(req.run.clone(), cancelled || aborted);
    }

    let runs_dir = common.join("agent-flow").join("runs");
    if let Ok(entries) = std::fs::read_dir(runs_dir) {
        for entry in entries.flatten() {
            let rid = entry.file_name().to_string_lossy().into_owned();
            if exclude_run == Some(rid.as_str())
                || !crate::runsel::is_uuidv7(&rid)
                || !crate::control::ledger_exists(common, &rid)
            {
                continue;
            }
            let (run_origin, _) = crate::control::run_created_meta(common, &rid);
            if run_origin.as_deref() == Some(origin) {
                let aborted = crate::control::run_desired(common, &rid) == "aborted"
                    || crate::scope::read_abort_intent(common, &rid).is_ok_and(|i| i.is_some());
                consider(rid, aborted);
            }
        }
    }

    latest
}

fn pm_cancelled_origin_needs_human(
    common: &Path,
    ctl_state: &crate::control::ControlState,
    origin: &str,
    exclude_req: Option<&str>,
    exclude_run: Option<&str>,
) -> R<()> {
    let is_pm = match crate::principal::caller_role_from_cgroup() {
        Ok(Some((role, _, _))) => role == "pm",
        Ok(None) => false,
        Err(e) => {
            return Err(refuse(
                "needs_human",
                format!("cannot confirm caller role from /proc/self/cgroup: {e}"),
            ));
        }
    };
    if !is_pm {
        return Ok(());
    }
    if let Some((run_id, true)) =
        latest_origin_cancelled_or_aborted(common, ctl_state, origin, exclude_req, exclude_run)
    {
        return Err(refuse(
            "needs_human",
            format!(
                "origin {origin} latest run/request ({run_id}) was cancelled or aborted; human approval needed"
            ),
        ));
    }
    Ok(())
}

fn legacy_start_root_may_be_delegated(root: &Path) -> bool {
    root.parent()
        .and_then(Path::file_name)
        .is_some_and(|unit| unit == "afdesk-root.service")
        && root
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name == "afdesk"
                    || (cfg!(feature = "test-seams") && name.starts_with("afdesk-unfixed-"))
            })
}

fn start_scope(
    common: &Path,
    state: &Path,
    request: Option<&crate::control::StartRequested>,
) -> R<(Option<af_sandbox::cgroup::Root>, bool)> {
    use af_sandbox::cgroup::{GRADE_A, Root, SCOPE_SCHEMA, ScopeJson, read_scope_json};

    let config = if let Some(request) = request {
        let Some(path) = request.scope_root.as_deref().map(Path::new) else {
            return Ok((None, false));
        };
        let pin = crate::control::read_start_scope_pin(common, request)
            .map_err(|e| no_start_scope(format!("start scope pin: {e}")))?;
        let keeper_root = legacy_start_root_may_be_delegated(path);
        let delegated = match (pin, request.scope_delegated) {
            (Some(pin), Some(legacy)) if pin != legacy => {
                return Err(no_start_scope("conflicting start scope provenance".into()));
            }
            (Some(delegated), _) | (None, Some(delegated)) => delegated,
            (None, None) if keeper_root => {
                let template = read_scope_json(state)
                    .map_err(|e| no_start_scope(format!("scope.json: {e}")))?;
                if !template.is_some_and(|config| config.root == path) {
                    return Err(no_start_scope(
                        "recorded keeper root has no matching scope configuration".into(),
                    ));
                }
                true
            }
            (None, None) => false,
        };
        let template_grade = read_scope_json(state)
            .ok()
            .flatten()
            .filter(|config| config.root == path)
            .map(|config| config.grade);
        let grade = template_grade.unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                af_sandbox::cgroup::GRADE_D.to_owned()
            } else {
                GRADE_A.to_owned()
            }
        });
        ScopeJson {
            schema: SCOPE_SCHEMA,
            root: path.to_path_buf(),
            grade,
            delegated,
            state_root: None,
            path_env: None,
        }
    } else {
        let Some(config) =
            read_scope_json(state).map_err(|e| no_start_scope(format!("scope.json: {e}")))?
        else {
            return Ok((None, false));
        };
        if config.grade == af_sandbox::cgroup::GRADE_C {
            return Ok((None, false));
        }
        config
    };
    #[cfg(target_os = "linux")]
    if config.delegated {
        Root::inspect_grade_a_root(&config).map_err(|e| no_start_scope(e.to_string()))?;
    }
    let root = Root::open_existing_path(&config.root)
        .map_err(|e| no_start_scope(format!("start scope root: {e}")))?
        .ok_or_else(|| {
            no_start_scope(format!(
                "start scope root {} is unavailable",
                config.root.display()
            ))
        })?;
    if request.is_some() && root.path() != config.root {
        return Err(no_start_scope("recorded start scope root changed".into()));
    }
    Ok((Some(root), config.delegated))
}

fn terminal_start_request(
    common: &Path,
    state: &crate::control::ControlState,
    request_id: &str,
) -> R<Option<String>> {
    if state.cancellation(request_id).is_some() {
        return Err(refuse(
            "start_cancelled",
            format!("start request {request_id} was cancelled"),
        ));
    }
    let Some(request) = state.request(request_id) else {
        return Ok(None);
    };
    match crate::control::run_ledger_state(common, &request.run) {
        crate::control::LedgerState::Valid(_, _) => Ok(Some(request.run.clone())),
        crate::control::LedgerState::Corrupt(why) => Err(fail("io", why)),
        crate::control::LedgerState::Absent => Ok(None),
    }
}

fn check_capacity_locked(
    leader: &Path,
    common: &Path,
    ctl_state: &crate::control::ControlState,
    exclude_run: Option<&str>,
) -> R<()> {
    let eff_state =
        crate::capacity::resolve_effective_state_root(common).map_err(|(m, _)| fail("io", m))?;
    let pid = crate::capacity::project_id_for_common(common)
        .map_err(|e| fail("io", format!("project id: {e}")))?;
    let max_live_runs =
        crate::capacity::read_project_max_live_runs(&eff_state, &pid).map_err(|m| fail("io", m))?;
    if max_live_runs > 0 {
        let counted = crate::board::count_capacity_runs(leader, common, ctl_state, exclude_run);
        if counted >= max_live_runs {
            return Err(refuse(
                "at_capacity",
                format!("project is at live run capacity ({counted}/{max_live_runs})"),
            ));
        }
    }
    Ok(())
}

fn check_capacity_pre_worktree_in(
    leader: &Path,
    common: &Path,
    run: &str,
    request_id: Option<&str>,
    origin: Option<&str>,
    caller_in_scope: bool,
) -> R<Option<String>> {
    let has_ctl = request_id.is_some() || origin.is_some();
    if !has_ctl && crate::seams::disabled("start_common_checks") {
        return Ok(None);
    }
    let cap_policy = if caller_in_scope {
        crate::control::HolderKillPolicy::Never
    } else {
        crate::control::HolderKillPolicy::AfterOwnerAge
    };
    let cap_lock = crate::control::TimedLock::acquire(
        &crate::control::control_lock_path(common),
        "start-capacity-check",
        std::time::Duration::from_secs(crate::control::DEFAULT_LOCK_SECS),
        cap_policy,
    )
    .map_err(|e| match e {
        crate::control::LockError::Busy(m) => Refusal {
            rc: 3,
            code: "busy",
            message: m,
            extra: Map::new(),
        },
        crate::control::LockError::Io(ioe) => fail("io", format!("control.lock: {ioe}")),
    })?;
    let ctl_state = crate::control::read(common)
        .map_err(|e| fail("io", format!("{e}")))?
        .unwrap_or_default();
    let check_res = (|| -> R<Option<String>> {
        check_hold(common, &ctl_state)?;
        if let Some(req_id) = request_id
            && let Some(committed) = terminal_start_request(common, &ctl_state, req_id)?
        {
            return Ok(Some(committed));
        }
        match crate::control::run_ledger_state(common, run) {
            crate::control::LedgerState::Valid(_, _) => return Ok(Some(run.to_owned())),
            crate::control::LedgerState::Corrupt(why) => return Err(fail("io", why)),
            crate::control::LedgerState::Absent => {}
        }
        if let Some(orig) = origin {
            pm_cancelled_origin_needs_human(common, &ctl_state, orig, None, Some(run))?;
            if !crate::seams::disabled("origin_single_run")
                && crate::control::has_live_run_for_origin(common, &ctl_state, orig, Some(run))
            {
                return Err(refuse(
                    "conflict_state",
                    format!("origin {orig} already has a non-terminal run"),
                ));
            }
        }
        check_capacity_locked(leader, common, &ctl_state, Some(run))?;
        Ok(None)
    })();
    drop(cap_lock);
    check_res
}

fn should_tombstone_refusal(refusal: &Refusal) -> bool {
    refusal.rc == 2
        && !matches!(
            refusal.code,
            "at_capacity" | "on_hold" | "busy" | "reuse_checkout_unverified" | "start_cancelled"
        )
}

fn maybe_tombstone_refusal(
    ctx: &Ctx,
    request_id: Option<&str>,
    pre_run: Option<&str>,
    refusal: &Refusal,
) -> R<()> {
    if let Some(req_id) = request_id
        && pre_run.is_some()
        && should_tombstone_refusal(refusal)
    {
        tombstone_refused_request(ctx, req_id, refusal.code)?;
    }
    Ok(())
}

fn check_capacity_pre_worktree(ctx: &Ctx, plan: &Plan, caller_in_scope: bool) -> R<Option<String>> {
    check_capacity_pre_worktree_in(
        &ctx.leader,
        &ctx.common,
        &plan.run,
        plan.request_id.as_deref(),
        plan.origin.as_deref(),
        caller_in_scope,
    )
}

fn prepare_request(
    opts: &mut Options,
    ctx: &mut Ctx,
    state: &Path,
    missing_input: Option<Refusal>,
    unanchored_args: Option<&[String]>,
) -> R<PreparedRequest> {
    let classify = |root| {
        crate::control::self_in_scope_checked(None, None, root)
            .map_err(|e| no_start_scope(format!("scope check failed: {e}")))
    };
    if opts.request_id.is_none() && opts.origin.is_none() {
        let ctl_state = crate::control::read(&ctx.common)
            .map_err(|e| fail("io", format!("{e}")))?
            .unwrap_or_default();
        if !crate::seams::disabled("start_common_checks") {
            check_hold(&ctx.common, &ctl_state)?;
        }
        let (root, delegated) = start_scope(&ctx.common, state, None)?;
        let scope_root = root.map(|root| root.path().to_string_lossy().into_owned());
        let caller_in_scope = classify(scope_root.as_deref())?;
        if !crate::seams::disabled("start_common_checks") {
            let ctl_policy = if caller_in_scope {
                crate::control::HolderKillPolicy::Never
            } else {
                crate::control::HolderKillPolicy::AfterOwnerAge
            };
            let ctl_lock = crate::control::TimedLock::acquire(
                &crate::control::control_lock_path(&ctx.common),
                "start-check",
                std::time::Duration::from_secs(crate::control::DEFAULT_LOCK_SECS),
                ctl_policy,
            )
            .map_err(|e| match e {
                crate::control::LockError::Busy(m) => Refusal {
                    rc: 3,
                    code: "busy",
                    message: m,
                    extra: Map::new(),
                },
                crate::control::LockError::Io(ioe) => fail("io", format!("control.lock: {ioe}")),
            })?;
            let ctl_state = crate::control::read(&ctx.common)
                .map_err(|e| fail("io", format!("{e}")))?
                .unwrap_or_default();
            if let Err(err) = check_hold(&ctx.common, &ctl_state) {
                drop(ctl_lock);
                return Err(err);
            }
            drop(ctl_lock);
        }
        return Ok(PreparedRequest::Proceed {
            run_id: None,
            scope_root,
            scope_delegated: delegated,
            caller_in_scope,
        });
    }

    let ctl_policy = if classify(None).unwrap_or(true) {
        crate::control::HolderKillPolicy::Never
    } else {
        crate::control::HolderKillPolicy::AfterOwnerAge
    };
    let ctl_lock = crate::control::TimedLock::acquire(
        &crate::control::control_lock_path(&ctx.common),
        "start",
        std::time::Duration::from_secs(crate::control::DEFAULT_LOCK_SECS),
        ctl_policy,
    )
    .map_err(|e| match e {
        crate::control::LockError::Busy(m) => Refusal {
            rc: 3,
            code: "busy",
            message: m,
            extra: Map::new(),
        },
        crate::control::LockError::Io(ioe) => fail("io", format!("control.lock: {ioe}")),
    })?;

    verify_registration(ctx)?;
    ensure_current_kit(ctx)?;
    let ctl_state = crate::control::read(&ctx.common)
        .map_err(|e| fail("io", format!("{e}")))?
        .unwrap_or_default();
    let existing = opts
        .request_id
        .as_deref()
        .and_then(|id| ctl_state.request(id));
    let missing_input = match missing_input {
        Some(refusal) if !existing.is_some_and(|req| matches_saved_start_args(opts, req)) => {
            return Err(refusal);
        }
        other => other,
    };

    check_hold(&ctx.common, &ctl_state)?;
    if let Some(req_id) = &opts.request_id
        && let Some(run) = terminal_start_request(&ctx.common, &ctl_state, req_id)?
    {
        drop(ctl_lock);
        return Ok(PreparedRequest::AlreadyCommitted(run));
    }
    if let Some(req) = existing {
        // Preserve recorded origin on retry; reject explicit mismatch (#83 #11, #85 #9).
        if let Some(ref caller_origin) = opts.origin
            && caller_origin != &req.origin
        {
            return Err(refuse(
                "conflict_state",
                format!(
                    "retry of request {} specified --origin {caller_origin:?}, expected {:?}",
                    req.request_id, req.origin
                ),
            ));
        }
        opts.origin = (!req.origin.is_empty()).then(|| req.origin.clone());
        if unanchored_args.is_some() && unanchored_args == req.start_args.as_deref() {
            return Err(Refusal {
                rc: 3,
                code: "busy",
                message: "the start request was recorded while resolving inputs; retry it".into(),
                extra: Map::new(),
            });
        }
        if let Some(checkout) = recorded_reuse_checkout(opts.reuse, req)? {
            pin_reuse_checkout(ctx, checkout)?;
        }
    }

    // Step 4: origin conflict check (single pending request / single non-terminal run per origin).
    if let Some(origin) = &opts.origin {
        pm_cancelled_origin_needs_human(
            &ctx.common,
            &ctl_state,
            origin,
            opts.request_id.as_deref(),
            None,
        )?;
        if let Some(latest) = ctl_state.latest_request_for_origin(origin)
            && opts.request_id.as_deref() != Some(latest.request_id.as_str())
        {
            let has_genesis = crate::control::ledger_exists(&ctx.common, &latest.run);
            let is_tombstoned = ctl_state.cancellation(&latest.request_id).is_some();
            if !has_genesis && !is_tombstoned {
                return Err(refuse(
                    "conflict_state",
                    format!(
                        "origin {origin} already has an in-flight start request {}",
                        latest.request_id
                    ),
                ));
            }
            if has_genesis && !crate::seams::disabled("origin_single_run") {
                let d = crate::control::run_desired(&ctx.common, &latest.run);
                if d != "aborted" && d != "done" {
                    return Err(refuse(
                        "conflict_state",
                        format!(
                            "origin {origin} already has a non-terminal run {} ({d})",
                            latest.run
                        ),
                    ));
                }
            }
        }
        if !crate::seams::disabled("origin_single_run") {
            let exclude = existing.map(|r| r.run.as_str());
            if crate::control::has_live_run_for_origin(&ctx.common, &ctl_state, origin, exclude) {
                return Err(refuse(
                    "conflict_state",
                    format!("origin {origin} already has a non-terminal run"),
                ));
            }
        }
    }

    if let (Some(refusal), Some(req)) = (missing_input, existing) {
        verify_opened_checkout(ctx)?;
        append_refusal_tombstone(
            &ctx.common,
            &ctl_lock,
            ctx.principal.kind(),
            &req.request_id,
            refusal.code,
        )?;
        return Err(refusal);
    }

    let (root, request_delegated) = start_scope(&ctx.common, state, existing)?;
    let scope_root = root
        .as_ref()
        .map(|root| root.path().to_string_lossy().into_owned());
    let caller_in_scope = classify(scope_root.as_deref())?;
    let Some(req_id) = opts.request_id.as_deref() else {
        return Ok(PreparedRequest::Proceed {
            run_id: None,
            scope_root,
            scope_delegated: request_delegated,
            caller_in_scope,
        });
    };

    if !caller_in_scope
        && !crate::seams::disabled("start_scope")
        && crate::scope::needs_systemd_reexec(request_delegated)
    {
        drop(ctl_lock);
        let (message, rc) = crate::scope::reexec_via_systemd(&ctx.common);
        return Err(Refusal {
            rc,
            code: "io",
            message,
            extra: Map::new(),
        });
    }

    // Step 5: allocate or reuse run_id, append `start.requested`, release control.lock, flush requested line.
    let (run_id, origin_str) = match existing {
        Some(req) => (req.run.clone(), req.origin.clone()),
        None => {
            let run = uuidv7().map_err(|e| fail("io", format!("random: {e}")))?;
            let origin_str = opts.origin.clone().unwrap_or_default();
            let mut payload = json!({
                "request_id": req_id,
                "origin": origin_str,
                "run": run,
                "by": ctx.principal.kind(),
            });
            if let Some(title) = &opts.title {
                payload["title"] = json!(title);
            }
            if let Some(provider) = &opts.provider {
                payload["provider"] = json!(provider);
            }
            if let Some(host) = &opts.host {
                payload["host"] = json!(host);
            }
            if !opts.start_args.is_empty() {
                payload["start_args"] = json!(opts.start_args);
            }
            if opts.reuse {
                let checkout = capture_reuse_checkout(ctx)?;
                payload["reuse_checkout"] = json!(checkout);
                pin_reuse_checkout(ctx, checkout)?;
            }
            if let Some(sr) = &scope_root {
                crate::control::pin_start_scope(
                    &ctx.common,
                    &ctl_lock,
                    req_id,
                    &run,
                    sr,
                    request_delegated,
                )
                .map_err(|e| fail("io", format!("start scope pin: {e}")))?;
                payload["scope_root"] = json!(sr);
            }
            if !opts.exec_args.is_empty() {
                payload["exec_args"] = json!(opts.exec_args);
            }
            crate::control::append_under_lock(&ctx.common, &ctl_lock, "start.requested", payload)
                .map_err(|e| fail("io", format!("{e}")))?;
            (run, origin_str)
        }
    };
    drop(ctl_lock);

    let req_line = crate::line(&json!({
        "requested": req_id,
        "origin": origin_str,
        "run": run_id,
    }));
    {
        let mut out = io::stdout().lock();
        let _ = out.write_all(req_line.as_bytes());
        let _ = out.flush();
    }
    seam_fault("start.requested")?;

    // Step 5a: join start scope `start-<request_id>` (CONTRACTS.md §4.6, Design Change #62).
    // Fail closed with §11 `no_scope` if scope check or active root validation fails (#113 #1/#10, #125 B2).
    if !crate::seams::disabled("start_scope")
        && let Some(root) = root
        && !caller_in_scope
        && !classify(scope_root.as_deref())?
    {
        let join_lock = crate::control::TimedLock::acquire(
            &crate::control::control_lock_path(&ctx.common),
            "start-scope-join",
            std::time::Duration::from_secs(crate::control::DEFAULT_LOCK_SECS),
            ctl_policy,
        )
        .map_err(|e| match e {
            crate::control::LockError::Busy(m) => Refusal {
                rc: 3,
                code: "busy",
                message: m,
                extra: Map::new(),
            },
            crate::control::LockError::Io(ioe) => fail("io", format!("control.lock: {ioe}")),
        })?;
        let ctl_state = crate::control::read(&ctx.common)
            .map_err(|e| fail("io", format!("{e}")))?
            .unwrap_or_default();
        check_hold(&ctx.common, &ctl_state)?;
        if ctl_state.cancellation(req_id).is_some() {
            return Err(refuse(
                "start_cancelled",
                format!("start request {req_id} was cancelled"),
            ));
        }
        match crate::control::run_ledger_state(&ctx.common, &run_id) {
            crate::control::LedgerState::Valid(_, _) => {
                return Ok(PreparedRequest::AlreadyCommitted(run_id));
            }
            crate::control::LedgerState::Corrupt(why) => return Err(fail("io", why)),
            crate::control::LedgerState::Absent => {}
        }
        let start_leaf = root
            .start_scope_with_prefix(req_id, crate::control::use_legacy_start_scope_prefix())
            .map_err(|e| fail("io", format!("start scope: {e}")))?;
        let populated = start_leaf
            .populated()
            .map_err(|e| fail("io", format!("start scope populated: {e}")))?;
        if populated {
            if crate::control::start_scope_has_live_starter(&ctx.common, &start_leaf) {
                return Err(Refusal {
                    rc: 3,
                    code: "busy",
                    message: format!(
                        "start request {req_id} already has a live starter in its start scope"
                    ),
                    extra: Map::new(),
                });
            }
            let emptied = start_leaf
                .kill(std::time::Instant::now() + std::time::Duration::from_secs(5))
                .map_err(|e| fail("io", format!("start scope orphan kill: {e}")))?;
            let still_populated = start_leaf
                .populated()
                .map_err(|e| fail("io", format!("start scope populated after kill: {e}")))?;
            if !emptied || still_populated {
                return Err(fail(
                    "io",
                    format!(
                        "failed to prove start scope for request {req_id} empty before joining"
                    ),
                ));
            }
        }
        join_lock
            .verify_lock_inode()
            .map_err(|e| fail("io", format!("control.lock: {e}")))?;
        start_leaf
            .join_self()
            .map_err(|e| fail("io", format!("start scope join: {e}")))?;
        drop(join_lock);
        seam_fault("start.scope_joined")?;
    }

    seam_fault("start.before_create_lock")?;

    Ok(PreparedRequest::Proceed {
        run_id: Some(run_id),
        scope_root,
        scope_delegated: request_delegated,
        caller_in_scope,
    })
}

/// Build the idempotent rc 0 start report from an already-committed run ledger
/// (CONTRACTS.md §3.4 step 3: always returns exit 0 with the committed run, #83 #12).
fn existing_run_report(ctx: &Ctx, run: &str) -> R<(String, u8)> {
    let (_genesis, read) = match crate::control::run_ledger_state(&ctx.common, run) {
        crate::control::LedgerState::Valid(bytes, read) => (bytes, read),
        crate::control::LedgerState::Absent => {
            return Err(fail(
                "io",
                format!("ledger for committed run {run} is missing"),
            ));
        }
        crate::control::LedgerState::Corrupt(why) => return Err(fail("io", why)),
    };
    let decision = af_core::decide_read(&read);
    let ws_alloc = read.ledger.records.iter().find_map(|r| match &r.payload {
        af_core::record::Payload::WsAllocated(w) => Some(w),
        _ => None,
    });
    let ws_name = ws_alloc
        .map(|w| w.ws.clone())
        .unwrap_or_else(|| format!("int-{run}"));
    let ws_json = match ws_alloc {
        Some(w) => json!({
            "name": w.ws,
            "path": w.path,
            "branch": w.branch,
            "base_oid": w.base_oid,
        }),
        None => json!({"name": ws_name}),
    };
    let report = json!({
        "run": run,
        "ws": ws_json,
        "decision": serde_json::to_value(&decision).expect("serialises"),
        "idempotent": true,
        "self": crate::control::self_info_json(),
    });
    let status = project::status_json(run, &ws_name, &read.ledger.records, &decision, None);
    let mut out = crate::line(&report);
    out.push_str(&project::v1_lines(&status));
    Ok((out, 0))
}

/// The write phase: under the creation lock (caller-held), interrupted starts are undone,
/// the adoption is re-checked, and every effect is journaled before it is
/// taken. Returns the setup report and the sealed genesis ledger.
fn write_with_lock(
    ctx: &Ctx,
    plan: &Plan,
    _create_lock: &crate::control::TimedLock,
    caller_in_scope: bool,
) -> R<WriteOutcome> {
    let io_fail = |what: &str, e: io::Error| fail("io", format!("{what}: {e}"));
    if fault("delay_before_write") {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    // Interrupted starts of other processes are only reported (§6 3차 리뷰):
    // `af abort --run <id>` undoes them.
    recheck_adoption(ctx, plan)?;
    // The repository id this start planned with is still the repository's
    // (최종 리뷰 개정, Codex 2).
    if af_install::repoid::read(&ctx.common).ok().as_deref() != Some(plan.repo_id.as_str()) {
        return Err(fail(
            "repo_id",
            "the repository id changed while this start was planning — nothing was written; run it again",
        ));
    }
    let mut j = Journal {
        run: plan.run.clone(),
        ws_name: plan.ws_name.clone(),
        ws: plan.ws_path.to_string_lossy().into_owned(),
        branch: plan.branch.clone(),
        base: plan.base.clone(),
        reuse: plan.reuse,
        reuse_checkout: ctx.reuse_checkout.clone(),
        ..Journal::default()
    };
    j.save(&ctx.common)
        .map_err(|e| io_fail("start journal", e))?;
    let mut held = None;
    let mut result = write_journaled(ctx, plan, &mut j, &mut held, caller_in_scope);
    match &result {
        Err(refusal) if refusal.code == "start_cancelled" => {
            // CONTRACTS.md §3.4 step 7: tombstoned starter MUST NOT self-rollback
            // (it cannot confirm start_scope is empty; out-of-scope abort/sweep cleans up).
            drop(held);
        }
        Err(_) => {
            // S5 (#114 #2, #125 B1): on ANY post-Step-5 error for a request_id, acquire
            // `control.lock` (strict lock order `worktree-create.lock` -> `control.lock`)
            // and HOLD it across `j.undo()` so no concurrent `abort --request` can write a
            // tombstone between the check and rollback!
            let mut skip_self_rollback = false;
            let mut held_ctl_lock = None;
            if let Some(ref req_id) = plan.request_id {
                match crate::control::TimedLock::acquire(
                    &crate::control::control_lock_path(&ctx.common),
                    "start-err-check",
                    std::time::Duration::from_secs(5),
                    crate::control::HolderKillPolicy::Never,
                ) {
                    Ok(ctl_lock) => match crate::control::read(&ctx.common) {
                        Ok(Some(st)) if st.cancellation(req_id).is_some() => {
                            skip_self_rollback = true;
                            result = Err(refuse(
                                "start_cancelled",
                                format!("start request {req_id} was cancelled"),
                            ));
                        }
                        Ok(_) => {
                            if !crate::seams::disabled("start_scope")
                                && !matches!(
                                    crate::control::start_scope_has_foreign_members(
                                        Some(&plan.state),
                                        plan.scope_root.as_deref(),
                                        req_id,
                                    ),
                                    Ok(false)
                                )
                            {
                                skip_self_rollback = true;
                            } else {
                                held_ctl_lock = Some(ctl_lock);
                            }
                        }
                        Err(_) => {
                            skip_self_rollback = true;
                        }
                    },
                    Err(_) => {
                        skip_self_rollback = true;
                    }
                }
            }
            if skip_self_rollback {
                drop(held_ctl_lock);
                drop(held);
            } else {
                if fault("fail_before_claim_slow") {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                }
                let undo_mode = if (plan.request_id.is_some() || plan.origin.is_some())
                    && crate::control::ledger_exists(&ctx.common, &plan.run)
                {
                    journal::Mode::Abort
                } else {
                    journal::Mode::InProcess
                };
                let done = j.undo(&ctx.ctl, &ctx.leader, &ctx.common, undo_mode);
                if done.committed || done.left.is_empty() {
                    let _ = j.finish(&ctx.common);
                } else {
                    j.last_error = Some(done.left.join("; "));
                    let _ = j.save(&ctx.common);
                }
                drop(held_ctl_lock);
                drop(held);
            }
        }
        Ok(WriteOutcome::AlreadyCommitted(_)) => {
            drop(held);
            let _ = j.finish(&ctx.common);
        }
        Ok(WriteOutcome::Committed(_, _)) => {
            drop(held);
            j.finish(&ctx.common)
                .map_err(|e| io_fail("start journal", e))?;
        }
    }
    result
}

fn write_journaled(
    ctx: &Ctx,
    plan: &Plan,
    j: &mut Journal,
    held: &mut Option<crate::store::RunLock>,
    caller_in_scope: bool,
) -> R<WriteOutcome> {
    let io_fail = |what: &str, e: io::Error| fail("io", format!("{what}: {e}"));
    let common = &ctx.common;
    if !plan.reuse {
        // The state root's ancestors are the user's (`~/.local/state`), made like XDG does.
        if let Some(parent) = plan.state.parent() {
            fs::create_dir_all(parent).map_err(|e| io_fail("state root", e))?;
        }
        for d in [
            plan.state.clone(),
            plan.state.join("worktrees"),
            plan.state.join("worktrees").join(&plan.repo_id),
        ] {
            make_dir(&d, j, common).map_err(|e| io_fail("state root", e))?;
        }
        check_state_root(&plan.state, Some(&plan.repo_id))?;
        if fs::symlink_metadata(&plan.ws_path).is_ok() {
            return Err(fail(
                "io",
                format!("{} already exists", plan.ws_path.display()),
            ));
        }
        // `git worktree add -b` makes the branch and the checkout (#142);
        // both intents are journaled first, so the undo deletes the branch
        // whether or not a checkout got registered (B5).
        let path = plan.ws_path.to_string_lossy().into_owned();
        j.branch_created = true;
        j.worktree_added = true;
        j.save(common).map_err(|e| io_fail("start journal", e))?;
        ctx.ctl
            .mutate(
                &ctx.leader,
                &[
                    "worktree",
                    "add",
                    "-b",
                    &plan.ws_name,
                    "--no-track",
                    &path,
                    &plan.base,
                ],
            )
            .map_err(|e| fail("git_unavailable", format!("git worktree add: {e}")))?;
        if fault("fail_after_branch") {
            return Err(injected("fail_after_branch"));
        }
        if fault("kill_after_worktree") {
            std::process::abort();
        }
    }
    seam_fault("start.worktree")?;
    let registration = if let Some(checkout) = &ctx.reuse_checkout {
        verify_opened_checkout(ctx)?;
        checkout.registration.clone()
    } else {
        af_boundary::repo::registration(common, &plan.ws_path).ok_or_else(|| {
            fail(
                "io",
                format!("{} is not a registered worktree", plan.ws_path.display()),
            )
        })?
    };
    let mut setup = if plan.reuse {
        json!({"copied": [], "skipped": []})
    } else {
        carry(&ctx.leader, &plan.ws_path, &plan.carry)
    };
    // §32.x feat/1b-multi 2: `cwd`-scope host registrations follow into the
    // new int ws (an adopted checkout is the user's: nothing is written).
    let host_registrations = if plan.reuse {
        Value::Null
    } else {
        carry_registrations(&ctx.record, &ctx.leader, &plan.ws_path, &mut setup)
    };
    let skill_exports = if plan.reuse {
        Vec::new()
    } else {
        carry_skill_exports(&host_registrations, &ctx.leader, &plan.ws_path, &mut setup)
    };
    // The genesis ledger, with the checkout identity `ws.allocated` records
    // (v2.10.10 §5: the claim projects it).
    let mut records = plan.records.clone();
    for r in &mut records {
        if r.get("type") == Some(&json!("ws.allocated")) {
            let mut identity = json!({
                "entry": registration.entry, "dev": registration.dev, "ino": registration.ino,
            });
            if let Some(btime) = registration.btime_ns {
                identity["btime_ns"] = json!(btime);
            }
            r["payload"]["identity"] = identity;
            r["payload"]["host_registrations"] = host_registrations.clone();
            if !skill_exports.is_empty() {
                r["payload"]["skill_exports"] = json!(skill_exports);
            }
        }
    }
    let genesis = seal_all(&plan.run, records).map_err(|why| {
        fail(
            "internal",
            format!("the genesis ledger does not seal: {why}"),
        )
    })?;
    // The carried files are start's own (not work) for a later undo.
    j.carried = setup["copied"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    j.carried_digests = af_core::sort::btree_map(j.carried.iter().filter_map(|rel| {
        af_install::fsutil::read_regular(&plan.ws_path.join(rel))
            .ok()
            .flatten()
            .map(|b| (rel.clone(), af_core::ledger::sha256_hex(&b)))
    }));
    j.save(common).map_err(|e| io_fail("start journal", e))?;
    if fault("fail_after_carry") {
        return Err(injected("fail_after_carry"));
    }
    if let Some(spec) = &plan.spec {
        write_spec(&plan.ws_path, spec, j, ctx)?;
    }
    if fault("delay_before_genesis") {
        std::thread::sleep(std::time::Duration::from_millis(2000));
    }
    // The run directory: lock, secret, bundle copy, ledger.
    j.run_dir = true;
    j.save(common).map_err(|e| io_fail("start journal", e))?;
    let dir = RunDir::create(common, &plan.run).map_err(|e| io_fail("run directory", e))?;
    if fault("kill_after_run_dir") {
        std::process::abort();
    }
    // The run lock is held by the caller until the write phase (or its
    // undo) is over.
    let run_lock = &*held.insert(
        dir.lock_timeout_with_stale_or_frozen(crate::seams::lock_deadline(
            std::time::Duration::from_secs(60),
        ))
        .map_err(|e| {
            if e.kind() == io::ErrorKind::TimedOut {
                Refusal {
                    rc: 3,
                    code: "busy",
                    message: format!("run lock: {e}"),
                    extra: Map::new(),
                }
            } else {
                io_fail("run lock", e)
            }
        })?,
    );
    dir.write_sidecar(run_lock, "secret", plan.secret.as_bytes())
        .map_err(|e| io_fail("run secret", e))?;
    dir.write_in(run_lock, "bundle", "composition.yaml", &plan.composition)
        .map_err(|e| io_fail("bundle copy", e))?;
    for (i, input) in plan.selected_inputs.iter().enumerate() {
        dir.write_reference(
            run_lock,
            crate::selected_inputs::DIR,
            &format!("{i}.json"),
            &input.bytes,
        )
        .map_err(|e| io_fail("selected input", e))?;
    }
    for (reference, bytes) in &plan.prompt_copies {
        let (sub, name) = reference.rsplit_once('/').unwrap_or(("", reference));
        let subdir = if sub.is_empty() {
            "bundle".to_owned()
        } else {
            format!("bundle/{sub}")
        };
        dir.ensure_dir(run_lock, &subdir)
            .map_err(|e| io_fail("bundle copy", e))?;
        dir.write_in(run_lock, &subdir, name, bytes)
            .map_err(|e| io_fail("bundle copy", e))?;
    }
    for (name, bytes) in plan.skill_copies.iter().chain(&plan.profile_copies) {
        // `skills/<name>/<path>` keeps the skill directory's layout (§32.x
        // `feat/1b-skill-index`).
        let (sub, file) = match name.rsplit_once('/') {
            Some((sub, file)) => (format!("bundle/{sub}"), file),
            None => ("bundle".to_owned(), name.as_str()),
        };
        dir.ensure_dir(run_lock, &sub)
            .map_err(|e| io_fail("bundle copy", e))?;
        dir.write_in(run_lock, &sub, file, bytes)
            .map_err(|e| io_fail("bundle copy", e))?;
    }
    // Step 7 (CONTRACTS.md §3.4): re-acquire control.lock before genesis, re-check
    // tombstone / idempotent genesis / origin conflict, then write genesis.
    // Note: run `<run_dir>/scope.json` is owned by Track A K3 (not written by K7, #85 #6).
    let ctl_policy = if caller_in_scope {
        crate::control::HolderKillPolicy::Never
    } else {
        crate::control::HolderKillPolicy::AfterOwnerAge
    };
    let mut ctl_lock = Some(
        crate::control::TimedLock::acquire(
            &crate::control::control_lock_path(common),
            "start-genesis",
            std::time::Duration::from_secs(crate::control::DEFAULT_LOCK_SECS),
            ctl_policy,
        )
        .map_err(|e| match e {
            crate::control::LockError::Busy(m) => Refusal {
                rc: 3,
                code: "busy",
                message: m,
                extra: Map::new(),
            },
            crate::control::LockError::Io(ioe) => io_fail("control.lock", ioe),
        })?,
    );
    verify_registration(ctx)?;
    ensure_current_kit(ctx)?;
    let ctl_state = crate::control::read(common)
        .map_err(|e| fail("io", format!("{e}")))?
        .unwrap_or_default();
    if let Some(req_id) = &plan.request_id
        && ctl_state.cancellation(req_id).is_some()
    {
        return Err(refuse(
            "start_cancelled",
            format!("start request {req_id} was cancelled before genesis"),
        ));
    }
    let has_ctl = plan.request_id.is_some() || plan.origin.is_some();
    if has_ctl || !crate::seams::disabled("start_common_checks") {
        check_hold(common, &ctl_state)?;
    }
    match crate::control::run_ledger_state(common, &plan.run) {
        crate::control::LedgerState::Valid(_, _) => {
            return Ok(WriteOutcome::AlreadyCommitted(plan.run.clone()));
        }
        crate::control::LedgerState::Corrupt(why) => return Err(fail("io", why)),
        crate::control::LedgerState::Absent => {}
    }
    if let Some(origin) = &plan.origin {
        pm_cancelled_origin_needs_human(common, &ctl_state, origin, None, Some(&plan.run))?;
        if !crate::seams::disabled("origin_single_run")
            && crate::control::has_live_run_for_origin(common, &ctl_state, origin, Some(&plan.run))
        {
            return Err(refuse(
                "conflict_state",
                format!("origin {origin} already has a non-terminal run"),
            ));
        }
    }
    if has_ctl || !crate::seams::disabled("start_common_checks") {
        check_capacity_locked(&ctx.leader, common, &ctl_state, Some(&plan.run))?;
    }
    if crate::seams::fault_fail("start.at_capacity") {
        return Err(refuse("at_capacity", "the repository is at capacity"));
    }
    if crate::seams::disabled("final_check_lock") {
        ctl_lock.take();
    }
    crate::scope::pin_run_scope(
        common,
        &plan.run,
        run_lock,
        plan.scope_root.as_deref(),
        plan.scope_delegated,
    )
    .map_err(|e| io_fail("scope pin", e))?;
    let mut refusal = None;
    dir.write_genesis(run_lock, &genesis, || {
        let checked = seam_fault("start.final_checked").and_then(|()| verify_opened_checkout(ctx));
        checked.map_err(|cause| {
            refusal = Some(cause);
            io::Error::other("start publication check failed")
        })
    })
    .map_err(|e| refusal.unwrap_or_else(|| io_fail("ledger", e)))?;
    drop(ctl_lock);
    // The commit point (§6 v2.10.11): from here the run exists.
    if fault("kill_after_genesis") {
        std::process::abort();
    }
    seam_fault("start.genesis")?;
    j.genesis_digest = Some(af_core::ledger::sha256_hex(&genesis));
    j.save(common).map_err(|e| io_fail("start journal", e))?;
    if fault("fail_before_claim") || fault("fail_before_claim_slow") {
        return Err(injected("fail_before_claim"));
    }
    let seq = af_core::read(&genesis, &plan.run)
        .ledger
        .records
        .iter()
        .find(|r| r.kind == "ws.allocated")
        .map_or(0, |r| r.seq);
    let bytes = claim::body(&plan.run, &plan.ws_name, &plan.ws_path, &registration, seq);
    j.claim = true;
    j.save(common).map_err(|e| io_fail("start journal", e))?;
    claim::publish(&ctx.leader, &plan.run, &bytes).map_err(|e| io_fail("claim", e))?;
    Ok(WriteOutcome::Committed(setup, genesis))
}

fn tombstone_refused_request(ctx: &Ctx, req_id: &str, code: &str) -> R<()> {
    let common = &ctx.common;
    let ctl_lock = crate::control::TimedLock::acquire(
        &crate::control::control_lock_path(common),
        "start-refusal-tombstone",
        std::time::Duration::from_secs(crate::control::DEFAULT_LOCK_SECS),
        crate::control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        crate::control::LockError::Busy(m) => Refusal {
            rc: 3,
            code: "busy",
            message: m,
            extra: Map::new(),
        },
        crate::control::LockError::Io(ioe) => fail("io", format!("control.lock: {ioe}")),
    })?;
    let ctl = crate::control::read(common)
        .map_err(|e| fail("io", format!("{e}")))?
        .unwrap_or_default();
    if let Some(r) = ctl.requests_by_id.get(req_id)
        && !ctl.cancelled_by_id.contains_key(req_id)
    {
        match crate::control::run_ledger_state(common, &r.run) {
            crate::control::LedgerState::Corrupt(why) => return Err(fail("io", why)),
            crate::control::LedgerState::Valid(_, _) => {}
            crate::control::LedgerState::Absent => {
                if r.reuse_checkout.as_deref() != ctx.reuse_checkout.as_ref() {
                    return Err(unverified_reuse_checkout());
                }
                verify_opened_checkout(ctx)?;
                append_refusal_tombstone(common, &ctl_lock, ctx.principal.kind(), req_id, code)?;
            }
        }
    }
    Ok(())
}

fn append_refusal_tombstone(
    common: &Path,
    lock: &crate::control::TimedLock,
    principal_kind: &str,
    req_id: &str,
    code: &str,
) -> R<()> {
    crate::control::append_under_lock(
        common,
        lock,
        "start.cancelled",
        json!({
            "request_id": req_id,
            "cause": format!("refused:{code}"),
            "by": principal_kind,
        }),
    )
    .map_err(|e| fail("io", format!("append start.cancelled: {e}")))?;
    Ok(())
}

fn resolve_replay_paths(opts: &mut Options, cwd: &Path, leader: &Path) -> R<()> {
    let c0_spec = leader.join(C0_SPEC);
    let mut args = opts.start_args.iter_mut();
    while let Some(flag) = args.next() {
        if !crate::flag_takes_val(flag) {
            continue;
        }
        let Some(value) = args.next() else { break };
        if !matches!(flag.as_str(), "--spec" | "--route" | "--selected-input") {
            continue;
        }
        let path = Path::new(value);
        let guarded_spec = flag == "--spec" && !opts.allow_dirty;
        let absolute = cwd.join(path);
        let resolved = if flag == "--selected-input" {
            absolute
        } else if guarded_spec && is_lexical_c0_spec(leader, cwd, value) {
            c0_spec.clone()
        } else {
            let canonical = canonical(&absolute);
            if guarded_spec && canonical == c0_spec {
                lexical(&absolute)
                    .filter(|path| {
                        fs::canonicalize(path)
                            .as_ref()
                            .is_ok_and(|p| p == &canonical)
                    })
                    .unwrap_or(absolute)
            } else if path.is_absolute()
                && !absolute.starts_with(leader)
                && !canonical.starts_with(leader)
            {
                absolute
            } else {
                canonical
            }
        };
        let text = resolved.to_str().ok_or_else(|| {
            refuse(
                "invalid_args",
                format!("{flag} must resolve to a UTF-8 path"),
            )
        })?;
        if std::iter::once(text)
            .chain(resolved.iter().filter_map(|component| component.to_str()))
            .any(|part| af_core::secret::secret_shaped(part).is_some())
        {
            return Err(refuse(
                "secret_shaped",
                format!("{flag} is secret-shaped — nothing was recorded"),
            ));
        }
        let relative = resolved
            .strip_prefix(leader)
            .ok()
            .filter(|path| {
                !path.as_os_str().is_empty()
                    && path
                        .components()
                        .all(|part| matches!(part, std::path::Component::Normal(_)))
            })
            .map(|path| path.components().collect::<PathBuf>());
        *value = relative
            .as_deref()
            .and_then(Path::to_str)
            .unwrap_or(text)
            .to_owned();
    }
    if !start_args_fit(&opts.start_args) {
        return Err(refuse(
            "invalid_args",
            "start: start_args exceeds 64 KiB cap",
        ));
    }
    Ok(())
}

fn start_args_fit(args: &[String]) -> bool {
    args.iter().map(|arg| arg.len() + 1).sum::<usize>() <= 64 * 1024
}

fn validate_task(opts: &Options, last_arg: Option<&OsStr>) -> R<()> {
    let Some(task) = opts.task.as_deref() else {
        return Ok(());
    };
    if last_arg.and_then(OsStr::to_str) != Some(task) {
        return Err(refuse("invalid_args", "<task> must be UTF-8"));
    }
    if task.trim().is_empty() {
        return Err(refuse("invalid_args", "<task> must be non-empty"));
    }
    if af_core::secret::secret_shaped(task).is_some() {
        return Err(refuse(
            "secret_shaped",
            "<task> is secret-shaped — nothing was recorded",
        ));
    }
    if opts.request_id.is_none() {
        return Err(refuse("invalid_args", "<task> requires --request-id"));
    }
    Ok(())
}

fn parse_error(args: &[String], error: &str) -> (String, u8) {
    let prefix =
        if crate::has_cli_flag(args, "--request-id") || crate::has_cli_flag(args, "--origin") {
            "invalid_args"
        } else {
            "start"
        };
    (format!("{prefix}: {error}\n{USAGE}"), 2)
}

pub fn validate_before_install(
    args: &[String],
    cwd: &Path,
    leader: &Path,
    common: &Path,
    read_catalog: Option<impl FnMut(&[&str]) -> io::Result<std::process::Output>>,
) -> Result<Option<InstalledStartCatalog>, (String, u8)> {
    let (mut opts, start_args) = parse_start_args(args)?;
    opts.start_args = start_args;
    let k7_mode = opts.request_id.is_some() || opts.origin.is_some();
    let outcome = (|| {
        validate_start_args(&mut opts)?;
        load_selected_inputs(&opts)?;
        if saved_start_replay(&opts, common)?.is_some() {
            return Ok(None);
        }
        let Some(read_catalog) = read_catalog else {
            validate_prestart(&opts, cwd, leader, common, true)?;
            return Ok(None);
        };
        let catalog = InstalledStartCatalog::read(read_catalog)?;
        validate_prestart_with_catalog(
            &opts,
            cwd,
            leader,
            common,
            StartCatalog::Installed(&catalog),
        )?;
        Ok(Some(catalog))
    })();
    report_outcome(outcome, k7_mode)
}

pub fn validate_installed_start(
    args: &[String],
    cwd: &Path,
    leader: &Path,
    common: &Path,
    catalog: &InstalledStartCatalog,
) -> Result<(), (String, u8)> {
    let (opts, _) = parse_start_args(args)?;
    report_outcome(
        validate_prestart_with_catalog(
            &opts,
            cwd,
            leader,
            common,
            StartCatalog::Installed(catalog),
        ),
        opts.request_id.is_some() || opts.origin.is_some(),
    )
}

pub fn validate_machine_composition(
    args: &[String],
    cwd: &Path,
    leader: &Path,
    common: &Path,
) -> Result<(), (String, u8)> {
    let (mut opts, start_args) = parse_start_args(args)?;
    opts.start_args = start_args;
    let k7_mode = opts.request_id.is_some() || opts.origin.is_some();
    let outcome = (|| {
        validate_start_args(&mut opts)?;
        if saved_start_replay(&opts, common)?.is_some() {
            return Ok(());
        }
        validate_prestart(&opts, cwd, leader, common, false)
    })();
    report_outcome(outcome, k7_mode)
}

pub fn rewrite_legacy_c0_spec(
    raw_args: &[std::ffi::OsString],
    cwd: &Path,
    leader: &Path,
) -> Vec<std::ffi::OsString> {
    let mut out = raw_args.to_vec();
    let mut i = 1;
    while i < out.len() {
        let token = out[i].to_string_lossy().into_owned();
        if token == "--spec" && i + 1 < out.len() {
            let spec_val = out[i + 1].to_string_lossy().into_owned();
            if is_lexical_c0_spec(leader, cwd, &spec_val) {
                out[i + 1] = if lexical(cwd) == lexical(leader) {
                    std::ffi::OsString::from(C0_SPEC)
                } else {
                    leader.join(C0_SPEC).into_os_string()
                };
            }
            i += 2;
        } else if takes_value(&token) && i + 1 < out.len() {
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn is_coding_worker_start(opts: &Options) -> bool {
    let mut pins = opts
        .models
        .iter()
        .filter_map(|model| model.strip_prefix("worker="))
        .peekable();
    opts.managed
        && (pins.peek().is_none()
            || pins
                .filter_map(|pin| pin.split_once(':'))
                .any(|(_, model)| {
                    !model.contains('-') || !model.bytes().any(|b| b.is_ascii_digit())
                }))
}

pub fn needs_coding_workers(opts: &Options, common: Option<&Path>) -> bool {
    let has_run = |common: &Path| {
        let id = crate::control::canonicalize_uuid(opts.request_id.as_deref()?)?;
        let control = crate::control::read(common).ok()??;
        crate::control::ledger_exists(common, &control.request(&id)?.run).then_some(())
    };
    is_coding_worker_start(opts) && common.and_then(has_run).is_none()
}

pub fn start_kit_requirements(
    args: &[String],
    cwd: &Path,
    common: &Path,
) -> Result<Vec<&'static str>, (String, u8)> {
    let (opts, _) = parse_start_args(args)?;
    let is_custom = is_custom_composition_start(cwd, &opts);
    let is_custom_report = is_custom && is_custom_report_composition_start(cwd, &opts);
    let needed = [
        ("afdesk/1", true),
        (
            af_install::kitjson::SELECTED_INPUT,
            !opts.selected_paths.is_empty(),
        ),
        ("afdesk/2", opts.host.is_some()),
        ("afdesk/3", !opts.exec_args.is_empty()),
        ("afdesk/5", is_custom),
        (
            af_install::kitjson::CUSTOM_REPORT_WORKFLOWS,
            is_custom_report,
        ),
        (
            af_install::kitjson::CODING_WORKERS,
            needs_coding_workers(&opts, Some(common)),
        ),
    ];
    Ok(needed
        .into_iter()
        .filter_map(|(capability, needed)| needed.then_some(capability))
        .collect())
}

fn parse_start_args(args: &[String]) -> Result<(Options, Vec<String>), (String, u8)> {
    let (opts, start_args) =
        parse_with_start_args(args).map_err(|error| parse_error(args, &error))?;
    if !start_args_fit(&start_args) {
        return Err(("start: start_args exceeds 64 KiB cap".to_owned(), 2));
    }
    Ok((opts, start_args))
}

pub(crate) fn validate_relay_task(
    args: &[String],
    last_arg: Option<&OsStr>,
) -> Result<(), (String, u8)> {
    match parse(args) {
        Ok(opts) => validate_task(&opts, last_arg)
            .map_err(|r| report_refusal(r, opts.request_id.is_some() || opts.origin.is_some())),
        Err(error)
            if args
                .iter()
                .any(|arg| af_core::secret::secret_shaped(arg).is_some()) =>
        {
            Err(parse_error(args, &error))
        }
        Err(_) => Ok(()),
    }
}

fn load_selected_inputs(opts: &Options) -> R<Vec<crate::selected_inputs::Snapshot>> {
    crate::selected_inputs::load(&opts.selected_paths)
        .map_err(|why| refuse("selected_inputs_invalid", why))
}

pub fn run(args: &[String], last_arg: Option<&OsStr>) -> Result<(String, u8), (String, u8)> {
    let diag_start = crate::diag::monotonic_ns();
    let mut opts = parse(args).map_err(|error| parse_error(args, &error))?;
    let mut start_args: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--request-id" || arg == "--origin" || arg == "--host" {
            let _ = it.next();
            continue;
        }
        if arg.starts_with("--request-id=")
            || arg.starts_with("--origin=")
            || arg.starts_with("--host=")
        {
            continue;
        }
        start_args.push(arg.clone());
        if crate::flag_takes_val(arg)
            && let Some(val) = it.next()
        {
            start_args.push(val.clone());
        }
    }
    if !start_args_fit(&start_args) {
        return Err(("start: start_args exceeds 64 KiB cap".to_owned(), 2));
    }
    opts.start_args = start_args;
    let k7_mode = opts.request_id.is_some() || opts.origin.is_some();
    let outcome = (|| -> R<(String, u8)> {
        validate_task(&opts, last_arg)?;
        opts.selected_inputs = load_selected_inputs(&opts)?;
        let mut ctx = context(&opts)?;
        crate::registry::check_state_root_pin(&ctx.common, "start", &[])
            .map_err(registration_refusal)?;
        if let Some(req_id) = opts.request_id.as_deref() {
            opts.request_id = Some(crate::control::canonicalize_uuid(req_id).ok_or_else(|| {
                refuse(
                    "invalid_request_id",
                    format!(
                        "--request-id {req_id:?} is not a valid RFC 9562 36-char UUID — nothing was recorded"
                    ),
                )
            })?);
        }
        let saved = saved_start_replay(&opts, &ctx.common)?;
        let replay = saved.is_some();
        if replay {
            ctx.cwd.clone_from(&ctx.leader);
        }
        if let Some((saved, false)) = saved
            && let Some(checkout) = saved.reuse_checkout
            && matches!(
                crate::control::run_ledger_state(&ctx.common, &saved.run),
                crate::control::LedgerState::Absent
            )
        {
            pin_reuse_checkout(&mut ctx, *checkout)?;
        }
        let unanchored_args = (!replay
            && opts.request_id.is_some()
            && ctx.cwd != ctx.leader
            && [opts.spec.as_deref(), opts.route.as_deref()]
                .into_iter()
                .flatten()
                .any(|path| Path::new(path).is_relative()))
        .then(|| opts.start_args.clone());
        let (custom_snapshot, missing_input) = match validate_step0(&opts, &ctx, replay) {
            Ok(snapshot) => (snapshot, None),
            Err(StartInputError::Missing(refusal)) if replay => (None, Some(refusal)),
            Err(error) => return Err(error.into()),
        };
        if let Some(req_id) = &opts.request_id
            && let Some(ctl_state) =
                crate::control::read(&ctx.common).map_err(|e| fail("io", format!("{e}")))?
            && !is_repo_or_global_held(&ctx.common, &ctl_state)?
            && let Some(run) = terminal_start_request(&ctx.common, &ctl_state, req_id)?
        {
            return existing_run_report(&ctx, &run);
        }
        if opts.request_id.is_some() && !replay {
            resolve_replay_paths(&mut opts, &ctx.cwd, &ctx.leader)?;
        }
        let state = state_root()?;
        if let Some(why) = unsafe_dir(&state) {
            return Err(refuse("state_root", why));
        }
        let repo_id = match af_install::repoid::read(&ctx.common) {
            Ok(id) => Some(id),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                None
            }
            Err(e) => return Err(fail("repo_id", format!("the repository id: {e}"))),
        };
        check_state_root(&state, repo_id.as_deref())?;
        ctx.registration = crate::registry::auto_register(&ctx.common, ctx.principal)
            .map_err(registration_refusal)?;
        crate::reconcile::sweep_repo_until_with_request(
            &ctx.leader,
            &ctx.common,
            None,
            opts.request_id.as_deref(),
            std::time::Instant::now() + std::time::Duration::from_secs(2),
        );
        // Steps 1-5 & 5a: request registration, origin conflict check, start scope.
        let (pre_run, scope_root, scope_delegated, caller_in_scope) = match prepare_request(
            &mut opts,
            &mut ctx,
            &state,
            missing_input,
            unanchored_args.as_deref(),
        )? {
            PreparedRequest::AlreadyCommitted(run_id) => {
                return existing_run_report(&ctx, &run_id);
            }
            PreparedRequest::Proceed {
                run_id,
                scope_root,
                scope_delegated,
                caller_in_scope,
            } => (run_id, scope_root, scope_delegated, caller_in_scope),
        };
        let create_policy = if caller_in_scope {
            crate::control::HolderKillPolicy::Never
        } else {
            crate::control::HolderKillPolicy::AfterOwnerAge
        };
        let acquire_create_lock = || {
            crate::control::TimedLock::acquire(
                &journal::lock_path(&ctx.common),
                "start",
                std::time::Duration::from_secs(crate::control::DEFAULT_LOCK_SECS),
                create_policy,
            )
            .map_err(|e| match e {
                crate::control::LockError::Busy(m) => Refusal {
                    rc: 3,
                    code: "busy",
                    message: m,
                    extra: Map::new(),
                },
                crate::control::LockError::Io(ioe) => {
                    fail("io", format!("worktree-create.lock: {ioe}"))
                }
            })
        };

        // Pre-plan fast check for retried requests: avoid planning if already committed/cancelled,
        // and clean any leftover journal from a dead starter before planning. Do NOT hold
        // `worktree-create.lock` across `plan()` (which calls `repoid::resolve`, #85 #13).
        if let Some(ref req_id) = opts.request_id {
            let ctl_state = crate::control::read(&ctx.common)
                .map_err(|e| fail("io", format!("{e}")))?
                .unwrap_or_default();
            check_hold(&ctx.common, &ctl_state)?;
            if ctl_state.cancellation(req_id).is_some() {
                return Err(refuse(
                    "start_cancelled",
                    format!("start request {req_id} was cancelled"),
                ));
            }
            if let Some(ref rid) = pre_run {
                match crate::control::run_ledger_state(&ctx.common, rid) {
                    crate::control::LedgerState::Valid(_, _) => {
                        return existing_run_report(&ctx, rid);
                    }
                    crate::control::LedgerState::Corrupt(why) => return Err(fail("io", why)),
                    crate::control::LedgerState::Absent => {}
                }
                if journal::exists(&ctx.common, rid) {
                    let rb_lock = acquire_create_lock()?;
                    ensure_current_kit(&ctx)?;
                    // S5 (#125 B1): hold `control.lock` under `worktree-create.lock` while verifying
                    // absence of tombstone and executing `rollback_request()`.
                    let rb_ctl_lock = crate::control::TimedLock::acquire(
                        &crate::control::control_lock_path(&ctx.common),
                        "start-pre-rollback",
                        std::time::Duration::from_secs(5),
                        crate::control::HolderKillPolicy::Never,
                    )
                    .map_err(|e| match e {
                        crate::control::LockError::Busy(m) => Refusal {
                            rc: 3,
                            code: "busy",
                            message: m,
                            extra: Map::new(),
                        },
                        crate::control::LockError::Io(ioe) => {
                            fail("io", format!("control.lock: {ioe}"))
                        }
                    })?;
                    let fresh_ctl = crate::control::read(&ctx.common)
                        .map_err(|e| fail("io", format!("{e}")))?
                        .unwrap_or_default();
                    if let Err(err) = check_hold(&ctx.common, &fresh_ctl) {
                        drop(rb_ctl_lock);
                        drop(rb_lock);
                        return Err(err);
                    }
                    if fresh_ctl.cancellation(req_id).is_some() {
                        drop(rb_ctl_lock);
                        drop(rb_lock);
                        return Err(refuse(
                            "start_cancelled",
                            format!("start request {req_id} was cancelled"),
                        ));
                    }
                    match crate::control::run_ledger_state(&ctx.common, rid) {
                        crate::control::LedgerState::Valid(_, _) => {
                            drop(rb_ctl_lock);
                            drop(rb_lock);
                            return existing_run_report(&ctx, rid);
                        }
                        crate::control::LedgerState::Corrupt(why) => {
                            drop(rb_ctl_lock);
                            drop(rb_lock);
                            return Err(fail("io", why));
                        }
                        crate::control::LedgerState::Absent => {}
                    }
                    if !crate::seams::disabled("start_scope") {
                        match crate::control::start_scope_has_foreign_members(
                            Some(&state),
                            scope_root.as_deref(),
                            req_id,
                        ) {
                            Ok(false) => {}
                            Ok(true) => {
                                drop(rb_ctl_lock);
                                drop(rb_lock);
                                return Err(Refusal {
                                    rc: 3,
                                    code: "busy",
                                    message: format!(
                                        "start scope for request {req_id} still has foreign members; refusing rollback"
                                    ),
                                    extra: Map::new(),
                                });
                            }
                            Err(why) => {
                                drop(rb_ctl_lock);
                                drop(rb_lock);
                                return Err(fail("io", why));
                            }
                        }
                    }
                    if journal::exists(&ctx.common, rid) {
                        verify_opened_checkout(&ctx)?;
                        let rb_deadline =
                            crate::control::deadline_from_secs(crate::control::DEFAULT_LOCK_SECS);
                        let undone = journal::rollback_request(
                            &ctx.ctl,
                            &ctx.leader,
                            &ctx.common,
                            rid,
                            rb_deadline,
                        )
                        .map_err(|e| fail("io", format!("start journal rollback: {e}")))?;
                        if undone.committed {
                            drop(rb_ctl_lock);
                            drop(rb_lock);
                            return existing_run_report(&ctx, rid);
                        }
                        if !undone.left.is_empty() {
                            drop(rb_ctl_lock);
                            drop(rb_lock);
                            return Err(fail(
                                "io",
                                format!(
                                    "incomplete rollback of previous start journal for {rid}: {}",
                                    undone.left.join("; ")
                                ),
                            ));
                        }
                    }
                    drop(rb_ctl_lock);
                    drop(rb_lock);
                }
            }
        }

        // Plan outside `worktree-create.lock` (avoids self-deadlock with `repoid::resolve`
        // and minimizes lock hold duration, #85 #13).
        let plan = match plan(
            &opts,
            &ctx,
            pre_run.clone(),
            scope_root,
            scope_delegated,
            custom_snapshot,
        ) {
            Ok(p) => p,
            Err(refusal) => {
                maybe_tombstone_refusal(
                    &ctx,
                    opts.request_id.as_deref(),
                    pre_run.as_deref(),
                    &refusal,
                )?;
                return Err(refusal);
            }
        };

        match check_capacity_pre_worktree(&ctx, &plan, caller_in_scope) {
            Ok(Some(committed_run)) => return existing_run_report(&ctx, &committed_run),
            Ok(None) => {}
            Err(refusal) => {
                maybe_tombstone_refusal(
                    &ctx,
                    opts.request_id.as_deref(),
                    pre_run.as_deref(),
                    &refusal,
                )?;
                return Err(refusal);
            }
        }

        let create_lock = acquire_create_lock()?;
        {
            // S5 (#125 B1): hold `control.lock` under `worktree-create.lock` across tombstone check
            // and any Step-6 `rollback_request()` so cancellation cannot interleave!
            let s6_ctl_lock = crate::control::TimedLock::acquire(
                &crate::control::control_lock_path(&ctx.common),
                "start-step6-check",
                std::time::Duration::from_secs(5),
                crate::control::HolderKillPolicy::Never,
            )
            .map_err(|e| match e {
                crate::control::LockError::Busy(m) => Refusal {
                    rc: 3,
                    code: "busy",
                    message: m,
                    extra: Map::new(),
                },
                crate::control::LockError::Io(ioe) => fail("io", format!("control.lock: {ioe}")),
            })?;
            verify_registration(&ctx)?;
            let ctl_state = crate::control::read(&ctx.common)
                .map_err(|e| fail("io", format!("{e}")))?
                .unwrap_or_default();
            if opts.request_id.is_some()
                || opts.origin.is_some()
                || !crate::seams::disabled("start_common_checks")
            {
                check_hold(&ctx.common, &ctl_state)?;
            }
            if let Some(req_id) = &opts.request_id
                && ctl_state.cancellation(req_id).is_some()
            {
                drop(s6_ctl_lock);
                drop(create_lock);
                return Err(refuse(
                    "start_cancelled",
                    format!("start request {req_id} was cancelled"),
                ));
            }
            if let (Some(req_id), Some(rid)) = (&opts.request_id, &pre_run) {
                match crate::control::run_ledger_state(&ctx.common, rid) {
                    crate::control::LedgerState::Valid(_, _) => {
                        drop(s6_ctl_lock);
                        drop(create_lock);
                        return existing_run_report(&ctx, rid);
                    }
                    crate::control::LedgerState::Corrupt(why) => {
                        drop(s6_ctl_lock);
                        drop(create_lock);
                        return Err(fail("io", why));
                    }
                    crate::control::LedgerState::Absent => {}
                }
                if journal::exists(&ctx.common, rid) {
                    if !crate::seams::disabled("start_scope") {
                        match crate::control::start_scope_has_foreign_members(
                            Some(&state),
                            plan.scope_root.as_deref(),
                            req_id,
                        ) {
                            Ok(false) => {}
                            Ok(true) => {
                                drop(s6_ctl_lock);
                                drop(create_lock);
                                return Err(Refusal {
                                    rc: 3,
                                    code: "busy",
                                    message: format!(
                                        "start scope for request {req_id} still has foreign members; refusing rollback"
                                    ),
                                    extra: Map::new(),
                                });
                            }
                            Err(why) => {
                                drop(s6_ctl_lock);
                                drop(create_lock);
                                return Err(fail("io", why));
                            }
                        }
                    }
                    verify_opened_checkout(&ctx)?;
                    let rb_deadline =
                        crate::control::deadline_from_secs(crate::control::DEFAULT_LOCK_SECS);
                    let undone = journal::rollback_request(
                        &ctx.ctl,
                        &ctx.leader,
                        &ctx.common,
                        rid,
                        rb_deadline,
                    )
                    .map_err(|e| fail("io", format!("start journal rollback: {e}")))?;
                    if undone.committed {
                        drop(s6_ctl_lock);
                        drop(create_lock);
                        return existing_run_report(&ctx, rid);
                    }
                    if !undone.left.is_empty() {
                        drop(s6_ctl_lock);
                        drop(create_lock);
                        return Err(fail(
                            "io",
                            format!(
                                "incomplete rollback of previous start journal for {rid}: {}",
                                undone.left.join("; ")
                            ),
                        ));
                    }
                }
            }
            drop(s6_ctl_lock);
        }
        let write_outcome = match write_with_lock(&ctx, &plan, &create_lock, caller_in_scope) {
            Ok(w) => w,
            Err(refusal) => {
                drop(create_lock);
                maybe_tombstone_refusal(
                    &ctx,
                    opts.request_id.as_deref(),
                    pre_run.as_deref(),
                    &refusal,
                )?;
                return Err(refusal);
            }
        };
        drop(create_lock);
        let (setup, genesis) = match write_outcome {
            WriteOutcome::AlreadyCommitted(run_id) => {
                return existing_run_report(&ctx, &run_id);
            }
            WriteOutcome::Committed(setup, genesis) => (setup, genesis),
        };
        for note in setup["host_notes"].as_array().into_iter().flatten() {
            if let Some(note) = note.as_str() {
                eprintln!("start: {note}");
            }
        }
        let mut report = plan.report.clone();
        report["setup"] = setup;
        report["self"] = crate::control::self_info_json();
        let read = af_core::read(&genesis, &plan.run);
        let decision = af_core::decide_read(&read);
        let kit = match af_install::self_installation() {
            Some(af_install::kitjson::Installed::Present(k)) => Some(k),
            _ => None,
        };
        let state_diag = crate::diag_state::diagnose_run_state(
            &ctx.common,
            &plan.run,
            Some(&genesis),
            Some(&decision),
            None,
            false,
        );
        crate::diag::emit_state_diagnosis(
            &ctx.common,
            kit.as_ref(),
            &plan.run,
            state_diag,
            crate::diag::monotonic_ns().saturating_sub(diag_start),
        );
        report["decision"] = serde_json::to_value(&decision).expect("serialises");
        let status = project::status_json(
            &plan.run,
            &plan.ws_name,
            &read.ledger.records,
            &decision,
            None,
        );
        let mut out = crate::line(&report);
        out.push_str(&project::v1_lines(&status));
        Ok((out, crate::exit_code(&decision)))
    })();
    match outcome {
        Ok(out) => Ok(out),
        Err(r) => Err(report_refusal(r, k7_mode)),
    }
}

fn report_outcome<T>(outcome: R<T>, k7_mode: bool) -> Result<T, (String, u8)> {
    outcome.map_err(|r| report_refusal(r, k7_mode))
}

fn report_refusal(mut r: Refusal, k7_mode: bool) -> (String, u8) {
    scrub_report(&mut r);
    let mut body = Map::new();
    body.insert("refused".into(), json!(r.code));
    body.insert("message".into(), json!(r.message));
    for (k, v) in r.extra {
        body.insert(k, v);
    }
    let _ = std::io::Write::write_all(
        &mut std::io::stdout().lock(),
        crate::line(&Value::Object(body)).as_bytes(),
    );
    let is_k7_code = k7_mode
        || (r.code == "kit_too_old" && r.rc == 78)
        || matches!(
            r.code,
            "start_cancelled"
                | "conflict_state"
                | "busy"
                | "on_hold"
                | "at_capacity"
                | "state_root_mismatch"
                | "project_moved"
                | "project_registration_changed"
                | "no_scope"
                | "invalid_request_id"
                | "invalid_origin"
                | "invalid_provider"
                | "provider_model_mismatch"
                | "composition_invalid"
                | "kit_upgrade_blocked"
        );
    if is_k7_code {
        let prefix = format!("{}: ", r.code);
        if r.message.starts_with(&prefix) {
            (r.message, r.rc)
        } else {
            (format!("{}: {}", r.code, r.message), r.rc)
        }
    } else {
        (format!("start: {}", r.message), r.rc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn legacy_keeper_request_checks_the_recorded_root() {
        let common = std::env::temp_dir().join(nonce().unwrap());
        let state = common.join("state");
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        fs::create_dir(&state).unwrap();
        let root = common.join("afdesk-root.service/afdesk");
        let mut request: crate::control::StartRequested = serde_json::from_value(json!({
            "request_id": "0196f3a0-1111-7222-8333-444444444443",
            "origin": "",
            "run": "0196f3a0-1111-7222-8333-999999999991",
            "scope_root": root,
            "by": "human"
        }))
        .unwrap();
        let config = |path| json!({"schema": 1, "grade": "A", "root": path, "delegated": true});
        let template = state.join("scope.json");
        fs::write(&template, config(common.join("unrelated")).to_string()).unwrap();
        let err = start_scope(&common, &state, Some(&request)).unwrap_err();
        assert_eq!(err.rc, 78);
        assert!(err.message.contains("no matching scope configuration"));
        fs::write(&template, config(root).to_string()).unwrap();
        let err = start_scope(&common, &state, Some(&request)).unwrap_err();
        assert_eq!(err.rc, 78);
        assert!(err.message.contains("keeper is not ready"));
        fs::write(&template, b"malformed").unwrap();
        request.scope_delegated = Some(true);
        let err = start_scope(&common, &state, Some(&request)).unwrap_err();
        assert_eq!(err.rc, 78);
        assert!(err.message.contains("keeper is not ready"));
        request.scope_delegated = Some(false);
        let err = start_scope(&common, &state, Some(&request)).unwrap_err();
        assert_eq!(err.rc, 78);
        assert!(err.message.starts_with("start scope root"));
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn hook_warning_classifies_the_measured_attach_sets() {
        // (#12 L) start estimate → actual scope: 9,508 suffix, 8,201 suffix,
        // 16,474 pointer warn; 6,808 full, 5,172 full do not.
        let floor = |b| af_core::render::Floor {
            sections: vec![("all", b)],
            headroom_needed: 0,
        };
        for warned in [9508, 8201, 16474] {
            assert!(
                hook_warning("work", &floor(warned), 1).is_some(),
                "{warned}"
            );
        }
        for quiet in [6808, 5172] {
            assert!(hook_warning("work", &floor(quiet), 1).is_none(), "{quiet}");
        }
        // No skills attached: no measured gap, the plain floor decides.
        assert!(hook_warning("plan", &floor(9508), 0).is_none());
    }

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    #[test]
    fn saved_start_inputs_use_the_leader_and_fresh_inputs_use_the_caller() {
        use crate::control::{HolderKillPolicy, TimedLock, append_under_lock, control_lock_path};

        let fixture = std::env::temp_dir().join(format!("af-start-inputs-{}", std::process::id()));
        let repo = fixture.join("repo");
        let common = repo.join(".git");
        fs::create_dir_all(&common).unwrap();
        fs::create_dir_all(repo.join("nested/nested")).unwrap();
        fs::write(repo.join("nested/spec.md"), b"recorded input").unwrap();
        fs::write(repo.join("nested/nested/spec.md"), b"caller input").unwrap();
        let request_id = "7be6d03a-00ed-4834-a196-31e2b8295f5a";
        let mut opts = Options {
            request_id: Some(request_id.to_owned()),
            origin: Some("card:replay".to_owned()),
            spec: Some("nested/spec.md".to_owned()),
            start_args: args(&["--spec", "nested/spec.md"]),
            ..Options::default()
        };
        let lock = TimedLock::acquire(
            &control_lock_path(&common),
            "start-inputs-test",
            std::time::Duration::from_secs(1),
            HolderKillPolicy::Never,
        )
        .unwrap();
        append_under_lock(
            &common,
            &lock,
            "start.requested",
            json!({
                "request_id": request_id,
                "origin": "card:replay",
                "run": "0192f3a4-5b6c-7001-8000-000000000042",
                "start_args": opts.start_args,
                "by": "human",
            }),
        )
        .unwrap();
        drop(lock);
        let moved = fixture.join("moved");
        for leader in [&repo, &moved] {
            if leader == &moved {
                fs::rename(&repo, &moved).unwrap();
            }
            let caller = leader.join("nested");
            let common = leader.join(".git");
            let spec = opts.spec.as_deref().unwrap();
            assert!(saved_start_replay(&opts, &common).unwrap().is_some());
            assert_eq!(
                read_step0_spec(leader, leader, spec, false, None)
                    .unwrap()
                    .1,
                b"recorded input"
            );
            opts.request_id = Some("8be6d03a-00ed-4834-a196-31e2b8295f5a".to_owned());
            assert!(saved_start_replay(&opts, &common).unwrap().is_none());
            assert_eq!(
                read_step0_spec(leader, &caller, spec, false, None)
                    .unwrap()
                    .1,
                b"caller input"
            );
            opts.request_id = Some(request_id.to_owned());
        }
        fs::remove_file(moved.join("nested/spec.md")).unwrap();
        let common = moved.join(".git");
        assert!(saved_start_replay(&opts, &common).unwrap().is_some());
        assert!(matches!(
            read_step0_spec(&moved, &moved, "nested/spec.md", false, None),
            Err(StartInputError::Missing(_))
        ));
        fs::remove_dir_all(fixture).unwrap();
    }

    #[test]
    fn legacy_reuse_request_without_checkout_proof_is_refused() {
        let request: crate::control::StartRequested = serde_json::from_value(json!({
            "request_id": "7be6d03a-00ed-4834-a196-31e2b8295f5a",
            "origin": "card:reuse",
            "run": "0192f3a4-5b6c-7001-8000-000000000042",
            "start_args": ["--reuse-existing-worktree", "--composition", "core-stage1"],
            "by": "human",
        }))
        .unwrap();
        for reuse in [true, false] {
            let refusal = recorded_reuse_checkout(reuse, &request).unwrap_err();
            assert_eq!((refusal.code, refusal.rc), ("reuse_checkout_unverified", 2));
        }
    }

    #[test]
    fn legacy_start_checks_the_installed_catalog_before_registration() {
        use std::os::unix::process::ExitStatusExt as _;

        let root = scratch("legacy-catalog");
        let leader = root.join("leader");
        let common = leader.join(".git");
        fs::create_dir_all(&common).unwrap();
        let catalog = |args: &[&str]| {
            let bytes: &[u8] = match args {
                ["composition", "list", "--routing"] => {
                    b"schema: 1\nentries:\n  - {id: legacy@1, ends_in: pr}\n"
                }
                ["kit", "assets", "--list"] => b"compositions/legacy/1.yaml\n",
                _ => panic!("unexpected catalog request: {args:?}"),
            };
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: bytes.to_vec(),
                stderr: Vec::new(),
            })
        };
        for name in ["legacy", "legacy@1"] {
            validate_before_install(
                &args(&["--composition", name]),
                &leader,
                &leader,
                &common,
                Some(catalog),
            )
            .unwrap();
        }
        for name in ["legacy@2", "core-stage1@1"] {
            let (message, code) = validate_before_install(
                &args(&["--composition", name]),
                &leader,
                &leader,
                &common,
                Some(catalog),
            )
            .unwrap_err();
            assert_eq!(code, 2);
            assert!(message.contains("no composition"));
        }
    }

    #[test]
    fn replay_paths_anchor_nested_inputs_without_changing_c0_spec_handling() {
        let fixture = std::env::temp_dir().join(format!("af-replay-paths-{}", std::process::id()));
        let cwd = fixture.join("nested");
        fs::create_dir_all(&cwd).unwrap();
        let leader = fs::canonicalize(&fixture).unwrap();
        let cwd = leader.join("nested");
        let c0_spec = leader.join(C0_SPEC);
        fs::create_dir_all(c0_spec.parent().unwrap()).unwrap();
        fs::write(&c0_spec, "").unwrap();
        let spec_alias = cwd.join("alias.md");
        std::os::unix::fs::symlink(&c0_spec, &spec_alias).unwrap();
        let route = leader.join("route.json");
        fs::write(&route, "{}").unwrap();
        let mut options = Options {
            start_args: args(&[
                "--title",
                "--spec",
                "--spec",
                "alias.md",
                "--route",
                "../route.json",
            ]),
            ..Options::default()
        };
        resolve_replay_paths(&mut options, &cwd, &leader).unwrap();
        assert_eq!(
            options.start_args,
            args(&[
                "--title",
                "--spec",
                "--spec",
                "nested/alias.md",
                "--route",
                "route.json"
            ])
        );
        options.start_args = args(&["--spec", "../.agent-flow/spec.md"]);
        resolve_replay_paths(&mut options, &cwd, &leader).unwrap();
        assert_eq!(options.start_args, args(&["--spec", C0_SPEC]));
        options.start_args = args(&["--route", route.to_str().unwrap()]);
        resolve_replay_paths(&mut options, &cwd, &leader).unwrap();
        assert_eq!(options.start_args, args(&["--route", "route.json"]));

        let synthetic = "APP_TOKEN=synthetic-fixture-only";
        let secret_route = leader.join(synthetic);
        fs::write(&secret_route, "{}").unwrap();
        let route_alias = cwd.join("alias.json");
        std::os::unix::fs::symlink(&secret_route, &route_alias).unwrap();
        options.start_args = args(&["--route", "alias.json"]);
        let refusal = resolve_replay_paths(&mut options, &cwd, &leader).unwrap_err();
        assert_eq!(refusal.code, "secret_shaped");
        assert!(!refusal.message.contains(synthetic));
        fs::remove_dir_all(fixture).unwrap();
    }

    #[test]
    fn replay_paths_preserve_external_inputs_and_follow_symlinks_before_normalizing() {
        let fixture =
            std::env::temp_dir().join(format!("af-replay-external-{}", std::process::id()));
        fs::create_dir_all(fixture.join("external/child")).unwrap();
        fs::create_dir(fixture.join("leader")).unwrap();
        let fixture = fs::canonicalize(fixture).unwrap();
        let leader = fixture.join("leader");
        let external = fixture.join("external");
        let spec = external.join("spec.md");
        let route = external.join("child/../route.json");
        fs::write(&spec, "").unwrap();
        fs::write(&route, "{}").unwrap();
        std::os::unix::fs::symlink(external.join("child"), leader.join("alias")).unwrap();
        let mut options = Options {
            start_args: args(&[
                "--spec",
                "alias/../spec.md",
                "--route",
                route.to_str().unwrap(),
            ]),
            ..Options::default()
        };
        resolve_replay_paths(&mut options, &leader, &leader).unwrap();
        assert_eq!(
            options.start_args,
            args(&[
                "--spec",
                spec.to_str().unwrap(),
                "--route",
                route.to_str().unwrap()
            ])
        );
        fs::remove_dir_all(fixture).unwrap();
    }

    #[test]
    fn a_builtin_selector_with_version_zero_is_not_the_latest_version() {
        let kit = kit_compositions();
        assert!(is_builtin_selector("bugfix@1", &kit, OPT_IN));
        assert!(!is_builtin_selector("bugfix@0", &kit, OPT_IN));
    }

    #[test]
    fn flow_replaces_composition_and_route_and_needs_a_reason() {
        let ok = parse(&args(&["--flow", "bugfix@1", "--reason", "why"])).unwrap();
        assert_eq!(ok.composition.as_deref(), Some("bugfix@1"));
        assert!(ok.route.is_none());
        for bad in [
            &["--flow", "bugfix@1"][..],
            &["--reason", "why"],
            &[
                "--flow",
                "bugfix@1",
                "--reason",
                "w",
                "--composition",
                "bugfix@1",
            ],
            &["--flow", "bugfix@1", "--reason", "w", "--route", "r.json"],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
    }

    fn pinned(label: &str, routable: bool) -> Refusal {
        let mut r = refuse("route_conflicts_team_pin", "m");
        r.extra.insert(
            "team_pin".into(),
            json!({"label": label, "routable": routable}),
        );
        r
    }

    #[test]
    fn the_retry_is_rebuilt_from_the_parsed_options() {
        let opts = parse(&args(&[
            "--no-approval",
            "--flow",
            "bugfix@1",
            "--reason",
            "--flow",
            "--budget",
            "3",
            "--model",
            "worker=codex:a",
            "--spec",
            "my spec.md",
            "--profile",
            "python:web",
            "--managed",
        ]))
        .unwrap();
        let want = json!([
            "af",
            "start",
            "--flow",
            "core-stage1@1",
            "--reason",
            "--flow",
            "--spec",
            "my spec.md",
            "--profile",
            "python:web",
            "--model",
            "worker=codex:a",
            "--budget",
            "3",
            "--no-approval",
            "--managed"
        ]);
        assert_eq!(
            json!(start_command(&opts, Some(json!("core-stage1@1"))).unwrap()),
            want
        );
        // A --composition start is rebuilt as itself (the stack ask's second command).
        let plain = parse(&args(&[
            "--composition",
            "bugfix@1",
            "--route",
            "r.json",
            "--spec",
            "s.md",
        ]))
        .unwrap();
        assert_eq!(
            json!(start_command(&plain, None).unwrap()),
            json!([
                "af",
                "start",
                "--composition",
                "bugfix@1",
                "--route",
                "r.json",
                "--spec",
                "s.md"
            ])
        );
        // A reason that looks like a placeholder is still a plain string.
        let odd = parse(&args(&["--flow", "bugfix@1", "--reason", "{c1}"])).unwrap();
        assert_eq!(
            json!(start_command(&odd, Some(json!({"answer_of": "c1"}))).unwrap()),
            json!(["af", "start", "--flow", {"answer_of": "c1"}, "--reason", "{c1}"])
        );
    }

    #[test]
    fn start_guidance_keeps_task_and_request_arguments() {
        let words = args(&[
            "--flow",
            "bugfix@1",
            "--reason",
            "initial",
            "--request-id",
            "7be6d03a-00ed-4834-a196-31e2b8295f5a",
            "--origin",
            "card:guidance",
            "--host",
            "desk-fixture",
            "--title",
            "--all",
            "--provider",
            "codex",
            "Update the docs\nKeep the examples",
        ]);
        let mut opts = parse(&words).unwrap();
        let expected = ["af", "start"]
            .into_iter()
            .chain(words.iter().map(String::as_str))
            .map(|word| json!(word))
            .collect();
        assert_eq!(start_command(&opts, None), Some(expected));
        opts.task = Some("Update token=fixture-only".to_owned());
        assert!(start_command(&opts, None).is_none());
    }

    #[test]
    fn a_secret_shaped_word_leaves_out_the_command_the_retry_and_the_ask() {
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        for words in [
            vec!["--flow", "bugfix@1", "--reason", &secret],
            vec!["--flow", "bugfix@1", "--reason", "r", "--model", &secret],
            vec!["--flow", "bugfix@1", "--reason", "r", "--spec", &secret],
            vec!["--flow", "bugfix@1", "--reason", "r", "--exec-arg", &secret],
            vec!["--composition", &secret],
        ] {
            let opts = parse(&args(&words)).unwrap();
            assert_eq!(start_command(&opts, None), None, "{words:?}");
            for pin in ["core-stage1@1", "figure-out@1"] {
                let mut r = pinned(pin, true);
                pin_guidance(&mut r, &opts);
                assert!(!r.extra.contains_key("retry") && !r.extra.contains_key("ask"));
            }
        }
    }

    #[test]
    fn a_secret_shaped_report_loses_its_details_and_keeps_its_code() {
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        let mut r = refuse(
            "ambiguous_stacks",
            format!("stack detection is ambiguous ({secret}:x)"),
        );
        r.extra
            .insert("candidates".into(), json!([{"root": secret}]));
        r.extra
            .insert("select_options".into(), json!([format!("python:{secret}")]));
        r.extra
            .insert("ask".into(), json!({"choices": [{"label": secret}]}));
        scrub_report(&mut r);
        assert_eq!(r.code, "ambiguous_stacks");
        assert_eq!(r.rc, 2);
        assert!(r.extra.is_empty(), "{:?}", r.extra);
        assert!(r.message.contains("withheld") && !r.message.contains("ghp_"));
        // A secret only in a nested string of `team_pin` drops it too; clean reports are untouched.
        let mut r = pinned(&secret, true);
        r.extra.insert("retry".into(), json!(["af"]));
        scrub_report(&mut r);
        assert!(r.extra.is_empty());
        let mut clean = pinned("core-stage1@1", true);
        clean.extra.insert("retry".into(), json!(["af", "start"]));
        scrub_report(&mut clean);
        assert!(clean.extra.contains_key("retry") && clean.extra.contains_key("team_pin"));
        // Other refusals are not touched.
        let mut other = refuse("dirty_leader", secret.clone());
        scrub_report(&mut other);
        assert_eq!(other.message, secret);
    }

    #[test]
    fn a_team_pin_is_a_retry_between_code_flows_and_a_question_across_result_kinds() {
        let code = parse(&args(&["--flow", "bugfix@1", "--reason", "r"])).unwrap();
        let mut r = pinned("core-stage1@1", true);
        pin_guidance(&mut r, &code);
        assert_eq!(
            r.extra["retry"],
            json!(["af", "start", "--flow", "core-stage1@1", "--reason", "r"])
        );
        assert!(!r.extra.contains_key("ask"));
        // report -> code: a question, `stop` recommended, `then` is one command
        // (the pin's start) whose flow is the answer marker.
        let report = parse(&args(&["--flow", "figure-out@1", "--reason", "r"])).unwrap();
        let mut r = pinned("core-stage1@1", true);
        pin_guidance(&mut r, &report);
        assert!(!r.extra.contains_key("retry"));
        assert_eq!(
            r.extra["ask"]["choices"],
            json!([{"key": "c1", "label": "flow", "options": ["core-stage1@1", "stop"], "recommended": "stop"}])
        );
        assert_eq!(
            r.extra["ask"]["then"],
            json!([["af", "start", "--flow", {"answer_of": "c1"}, "--reason", "r"]])
        );
        // code -> report is the same question.
        let mut r = pinned("figure-out@1", true);
        pin_guidance(&mut r, &code);
        assert!(r.extra.contains_key("ask") && !r.extra.contains_key("retry"));
        // An unroutable pin, or a start without --flow: no guidance.
        let mut r = pinned("the graph at x.yaml", false);
        pin_guidance(&mut r, &code);
        assert!(!r.extra.contains_key("retry") && !r.extra.contains_key("ask"));
        let plain = parse(&args(&["--composition", "bugfix@1"])).unwrap();
        let mut r = pinned("core-stage1@1", true);
        pin_guidance(&mut r, &plain);
        assert!(!r.extra.contains_key("retry") && !r.extra.contains_key("ask"));
    }

    #[test]
    fn the_stack_ask_gets_the_original_start_as_its_last_command() {
        let opts = parse(&args(&[
            "--flow", "bugfix@1", "--reason", "r", "--spec", "s.md",
        ]))
        .unwrap();
        let mut r = refuse("ambiguous_stacks", "m");
        r.extra.insert(
            "ask".into(),
            json!({"question": "q", "choices": [], "then": [["af", "stack", "confirm"]]}),
        );
        finish_stack_ask(&mut r, &opts);
        assert_eq!(
            r.extra["ask"]["then"],
            json!([
                ["af", "stack", "confirm"],
                [
                    "af", "start", "--flow", "bugfix@1", "--reason", "r", "--spec", "s.md"
                ]
            ])
        );
        // A start that cannot be rebuilt safely drops the ask.
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        let leaky = parse(&args(&["--flow", "bugfix@1", "--reason", &secret])).unwrap();
        let mut r = refuse("ambiguous_stacks", "m");
        r.extra.insert("ask".into(), json!({"then": [["af"]]}));
        finish_stack_ask(&mut r, &leaky);
        assert!(!r.extra.contains_key("ask"));
    }

    fn scratch(name: &str) -> PathBuf {
        let base = std::env::temp_dir();
        let base = fs::canonicalize(&base).unwrap_or(base);
        let dir = base.join(format!("af-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn install_test_kit_binary(layout: &af_install::kitjson::Layout) -> (PathBuf, String, bool) {
        let exe = std::env::current_exe().unwrap();
        let digest = af_core::ledger::sha256_hex(&fs::read(&exe).unwrap());
        let bin = layout.binary();
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        let linked = fs::hard_link(&exe, &bin).is_ok();
        if !linked {
            fs::copy(&exe, &bin).unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        }
        (bin, digest, linked)
    }

    #[test]
    fn relay_checks_the_same_stack_override_as_start() {
        let root = scratch("start-relay-profile");
        let common = root.join(".git");
        fs::create_dir_all(common.join("objects")).unwrap();
        fs::write(common.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let profiles = root.join(".agent-flow").join("profiles");
        fs::create_dir_all(&profiles).unwrap();
        fs::write(
            profiles.join("python@default.local.yaml"),
            "gates:\n  - id: observe\n    command: [python3, -c, pass]\n    mode: observe\n",
        )
        .unwrap();
        let layout = af_install::kitjson::Layout::new(&root, &common);
        let (binary, digest, linked) = install_test_kit_binary(&layout);
        let record = json!({
            "schema": af_install::kitjson::SCHEMA, "generation": 1,
            "kit": {"version": "test", "target": "test", "artifact_digest": digest,
                    "capabilities": ["afdesk/1"]},
            "root": {"leader": root, "common_dir": common},
            "binary": {"path": binary, "sha256": digest},
            "hooks": {}, "managed_hooks": {}, "host_registrations": {}
        });
        let kit_json = layout.kit_json();
        fs::create_dir_all(kit_json.parent().unwrap()).unwrap();
        fs::write(kit_json, record.to_string()).unwrap();
        let args = args(&["start", "--profile", "python"]);
        let capability = crate::required_relay_cap(&root, &args);
        assert_eq!(capability, Some("afdesk/4"));
        assert!(matches!(
            af_install::relay_with_cap(&root, capability),
            af_install::Relay::KitTooOld { required, .. } if required == "afdesk/4"
        ));
        let old = af_install::kitjson::KitRecord::parse(record.to_string().as_bytes()).unwrap();
        assert_eq!(decl::require_afdesk4_for_record(&old).unwrap_err().1, 78);

        let decls = declarations_at(&root, &common).unwrap();
        assert!(selected_profile_uses_gate_mode(
            &root,
            &root,
            Some("generic"),
            &decls,
            Some("python"),
            || panic!("environment selection must not invoke detection"),
        ));
        fs::write(
            root.join(".agent-flow/team.yaml"),
            "schema: 1\nprofile: python\n",
        )
        .unwrap();
        let stack_commands = [
            vec!["stack", "check"],
            vec!["stack", "list"],
            vec!["stack", "list", "--json"],
            vec!["decl", "stacks"],
            vec!["doctor"],
        ];
        for command in &stack_commands {
            let words = command.iter().map(ToString::to_string).collect::<Vec<_>>();
            let capability = crate::required_relay_cap(&root, &words);
            assert_eq!(capability, Some("afdesk/4"), "{command:?}");
            assert!(matches!(
                af_install::relay_with_cap(&root, capability),
                af_install::Relay::KitTooOld { required, .. } if required == "afdesk/4"
            ));
        }
        let pinned_list = [
            "stack",
            "list",
            "--json",
            "--run",
            "0192f3a4-5b6c-7000-8000-000000000001",
        ]
        .map(str::to_owned);
        assert_eq!(
            crate::required_relay_cap(&root, &pinned_list),
            Some("afdesk/1")
        );

        fs::write(
            root.join(".agent-flow/team.yaml"),
            "schema: 1\nstacks:\n  - {id: missing, profile: nonexistent-profile, root: .}\n  - {id: default, profile: python, root: .}\n",
        )
        .unwrap();
        for command in &stack_commands {
            let words = command.iter().map(ToString::to_string).collect::<Vec<_>>();
            assert_eq!(
                crate::required_relay_cap(&root, &words),
                Some("afdesk/4"),
                "{command:?}"
            );
        }

        fs::write(
            root.join(".agent-flow/team.yaml"),
            "schema: 1\nprofile: generic\n",
        )
        .unwrap();
        for command in &stack_commands {
            let words = command.iter().map(ToString::to_string).collect::<Vec<_>>();
            assert_eq!(
                crate::required_relay_cap(&root, &words),
                Some("afdesk/1"),
                "{command:?}"
            );
        }
        let capability = crate::required_relay_cap(&root, &args);
        assert_eq!(capability, Some("afdesk/1"));
        let relayed = af_install::relay_with_cap(&root, capability);
        if linked {
            assert!(matches!(relayed, af_install::Relay::Here));
        } else {
            assert!(matches!(relayed, af_install::Relay::Exec { .. }));
        }
        let decls = declarations_at(&root, &common).unwrap();
        assert!(!selected_profile_uses_gate_mode(
            &root,
            &root,
            None,
            &decls,
            Some("python"),
            || panic!("team selection must not invoke detection"),
        ));
        fs::write(
            root.join(".agent-flow/team.yaml"),
            "schema: 1\nprofile: python\npolicy_envelope:\n  stacks:\n    allow_override: [local]\n",
        )
        .unwrap();
        fs::write(
            root.join(".agent-flow/stacks.local.yaml"),
            "remove: [default]\n",
        )
        .unwrap();
        let decl_stacks = ["decl".to_owned(), "stacks".to_owned()];
        assert_eq!(
            crate::required_relay_cap(&root, &decl_stacks),
            Some("afdesk/1")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn relay_detects_mode_when_overridden_or_git_digest_changes() {
        let root = scratch("start-relay-mode-gaps");
        let common = root.join(".git");
        fs::create_dir_all(common.join("objects")).unwrap();
        fs::write(common.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let profiles = root.join(".agent-flow").join("profiles");
        fs::create_dir_all(&profiles).unwrap();
        fs::write(
            profiles.join("python.yaml"),
            "id: python\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: obs\n    command: [python3, -c, pass]\n    mode: observe\n",
        )
        .unwrap();
        fs::write(
            profiles.join("python@default.local.yaml"),
            "gates:\n  - id: unit\n    command: [pytest]\n",
        )
        .unwrap();
        let layout = af_install::kitjson::Layout::new(&root, &common);
        let (binary, digest, _) = install_test_kit_binary(&layout);
        let record = json!({
            "schema": af_install::kitjson::SCHEMA, "generation": 1,
            "kit": {"version": "test", "target": "test", "artifact_digest": digest,
                    "capabilities": ["afdesk/1"]},
            "root": {"leader": root, "common_dir": common},
            "binary": {"path": binary, "sha256": digest},
            "hooks": {}, "managed_hooks": {}, "host_registrations": {}
        });
        let kit_json = layout.kit_json();
        fs::create_dir_all(kit_json.parent().unwrap()).unwrap();
        fs::write(&kit_json, record.to_string()).unwrap();

        let decls = declarations_at(&root, &common).unwrap();
        assert!(selected_profile_uses_gate_mode(
            &root,
            &root,
            Some("python"),
            &decls,
            None,
            || panic!("explicit profile must not invoke detection"),
        ));
        assert_eq!(
            crate::required_relay_cap(&root, &args(&["start", "--profile", "python"])),
            Some("afdesk/4")
        );
        assert!(matches!(
            af_install::relay_with_cap(&root, Some("afdesk/4")),
            af_install::Relay::KitTooOld { required, .. } if required == "afdesk/4"
        ));
        fs::remove_dir_all(&root).unwrap();

        let sys_git = [
            "/usr/bin/git",
            "/usr/local/bin/git",
            "/opt/homebrew/bin/git",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .and_then(|p| fs::canonicalize(p).ok())
        .expect("system git binary");

        let auto_root = scratch("start-relay-git-digest");
        let run_git = |git_args: &[&str]| {
            let out = std::process::Command::new(&sys_git)
                .args(git_args)
                .current_dir(&auto_root)
                .output()
                .unwrap();
            assert!(out.status.success(), "{:?}: {:?}", git_args, out);
        };
        run_git(&["init", "-q", "-b", "main"]);
        fs::write(
            auto_root.join("pyproject.toml"),
            "[project]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let auto_profiles = auto_root.join(".agent-flow").join("profiles");
        fs::create_dir_all(&auto_profiles).unwrap();
        fs::write(
            auto_profiles.join("python.yaml"),
            "id: python\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: obs\n    command: [python3, -c, pass]\n    mode: observe\n",
        )
        .unwrap();
        run_git(&["add", "pyproject.toml"]);
        run_git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@e",
            "commit",
            "-q",
            "-m",
            "init",
        ]);
        let auto_common = auto_root.join(".git");
        let auto_layout = af_install::kitjson::Layout::new(&auto_root, &auto_common);
        let (auto_binary, auto_digest, _) = install_test_kit_binary(&auto_layout);
        let auto_kit = auto_layout.kit_json();
        fs::create_dir_all(auto_kit.parent().unwrap()).unwrap();
        let write_kit_with_git = |git_path: &Path| {
            let rec = json!({
                "schema": af_install::kitjson::SCHEMA, "generation": 1,
                "kit": {"version": "test", "target": "test", "artifact_digest": auto_digest,
                        "capabilities": ["afdesk/1"]},
                "root": {"leader": auto_root, "common_dir": auto_common},
                "binary": {"path": auto_binary, "sha256": auto_digest},
                "toolchain": {"git": {"path": git_path, "sha256": "0".repeat(64)}},
                "hooks": {}, "managed_hooks": {}, "host_registrations": {}
            });
            fs::write(&auto_kit, rec.to_string()).unwrap();
        };

        write_kit_with_git(&sys_git);
        assert_eq!(
            crate::required_relay_cap(&auto_root, &args(&["start"])),
            Some("afdesk/4")
        );
        assert!(matches!(
            af_install::relay_with_cap(&auto_root, Some("afdesk/4")),
            af_install::Relay::KitTooOld { required, .. } if required == "afdesk/4"
        ));

        let in_leader = auto_root.join("fake-git");
        fs::write(&in_leader, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&in_leader, fs::Permissions::from_mode(0o755)).unwrap();
        write_kit_with_git(&in_leader);
        assert_eq!(
            crate::required_relay_cap(&auto_root, &args(&["start"])),
            Some("afdesk/1")
        );

        let extra_dir = scratch("start-relay-bad-git");
        let symlink_git = extra_dir.join("git-link");
        std::os::unix::fs::symlink(&sys_git, &symlink_git).unwrap();
        write_kit_with_git(&symlink_git);
        assert_eq!(
            crate::required_relay_cap(&auto_root, &args(&["start"])),
            Some("afdesk/1")
        );

        let writable_git = extra_dir.join("git-writable");
        fs::write(&writable_git, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&writable_git, fs::Permissions::from_mode(0o777)).unwrap();
        write_kit_with_git(&writable_git);
        assert_eq!(
            crate::required_relay_cap(&auto_root, &args(&["start"])),
            Some("afdesk/1")
        );

        fs::remove_dir_all(extra_dir).unwrap();
        fs::remove_dir_all(auto_root).unwrap();
    }

    #[test]
    fn paths_resolve_by_words_without_the_filesystem() {
        let l = |p: &str| lexical(Path::new(p)).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(l("/a/b/./c/../d").as_deref(), Some("/a/b/d"));
        assert_eq!(l("/a/../../b"), None);
        assert_eq!(l("/a/nowhere/../x").as_deref(), Some("/a/x"));
    }

    #[test]
    fn only_the_fixed_c0_path_as_the_one_raw_entry_is_exempt() {
        let leader = Path::new("/work/leader");
        let one = [C0_SPEC.to_owned()];
        let exempt = |cwd: &str, given: Option<&str>, paths: &[String], raw: usize, bad: bool| {
            spec_dirty_exemption(leader, Path::new(cwd), given, paths, raw, bad)
        };
        let here = "/work/leader";
        assert!(exempt(here, Some(".agent-flow/spec.md"), &one, 1, false));
        assert!(exempt(
            here,
            Some("./x/../.agent-flow/spec.md"),
            &one,
            1,
            false
        ));
        assert!(exempt(
            "/",
            Some("/work/leader/.agent-flow/spec.md"),
            &one,
            1,
            false
        ));
        assert!(exempt(
            "/work/leader/.agent-flow",
            Some("spec.md"),
            &one,
            1,
            false
        ));
        // Raw facts: two raw entries behind one lossy key, or a non-UTF-8 path, are not one path.
        assert!(!exempt(here, Some(".agent-flow/spec.md"), &one, 2, false));
        assert!(!exempt(here, Some(".agent-flow/spec.md"), &one, 1, true));
        assert!(!exempt(here, Some(".agent-flow/spec.md"), &one, 0, false));
        // Only that path: not another tracked file, not a second dirty path, not an outside path, not no --spec.
        let other = ["README.md".to_owned()];
        assert!(!exempt(here, Some("README.md"), &other, 1, false));
        let skill = [".agent-flow/project-skills/x/SKILL.md".to_owned()];
        assert!(!exempt(
            here,
            Some(".agent-flow/project-skills/x/SKILL.md"),
            &skill,
            1,
            false
        ));
        assert!(!exempt(
            here,
            Some(".agent-flow/spec.md"),
            &[C0_SPEC.to_owned(), "a".into()],
            1,
            false
        ));
        assert!(!exempt(here, Some(".agent-flow/spec.md"), &[], 1, false));
        assert!(!exempt(
            here,
            Some("/elsewhere/.agent-flow/spec.md"),
            &one,
            1,
            false
        ));
        assert!(!exempt(
            here,
            Some("../.agent-flow/spec.md"),
            &one,
            1,
            false
        ));
        assert!(!exempt(here, None, &one, 1, false));
    }

    #[test]
    fn the_exempt_spec_is_read_once_without_following_a_symlink() {
        let root = scratch("spec-nofollow");
        let leader = root.join("leader");
        fs::create_dir_all(leader.join(".agent-flow")).unwrap();
        fs::write(leader.join(C0_SPEC), "the spec").unwrap();
        assert_eq!(
            read_nofollow(&leader, C0_SPEC, SPEC_EXEMPT_MAX).unwrap(),
            b"the spec"
        );
        // The final component is a symlink.
        fs::remove_file(leader.join(C0_SPEC)).unwrap();
        fs::write(root.join("outside.md"), "elsewhere").unwrap();
        std::os::unix::fs::symlink(root.join("outside.md"), leader.join(C0_SPEC)).unwrap();
        assert!(read_nofollow(&leader, C0_SPEC, SPEC_EXEMPT_MAX).is_err());
        // A directory component is a symlink to a real directory holding a spec.
        fs::remove_file(leader.join(C0_SPEC)).unwrap();
        fs::remove_dir(leader.join(".agent-flow")).unwrap();
        fs::create_dir_all(root.join("real")).unwrap();
        fs::write(root.join("real/spec.md"), "elsewhere").unwrap();
        std::os::unix::fs::symlink(root.join("real"), leader.join(".agent-flow")).unwrap();
        assert!(read_nofollow(&leader, C0_SPEC, SPEC_EXEMPT_MAX).is_err());
        // Larger than the limit: refused by size, before and while reading.
        fs::remove_file(leader.join(".agent-flow")).ok();
        let _ = fs::remove_dir_all(leader.join(".agent-flow"));
        fs::create_dir_all(leader.join(".agent-flow")).unwrap();
        fs::write(leader.join(C0_SPEC), vec![b'x'; 11]).unwrap();
        assert_eq!(read_nofollow(&leader, C0_SPEC, 11).unwrap().len(), 11);
        assert!(read_nofollow(&leader, C0_SPEC, 10).is_err());
        let _ = fs::remove_dir_all(leader.join(".agent-flow"));
        fs::create_dir_all(leader.join(".agent-flow")).unwrap();
        let at_limit = vec![b'y'; SPEC_EXEMPT_MAX as usize];
        fs::write(leader.join(C0_SPEC), &at_limit).unwrap();
        assert_eq!(
            read_exempt_spec(
                &leader,
                Some(&format!("??:{}", af_core::ledger::sha256_hex(&at_limit)))
            )
            .unwrap()
            .len() as u64,
            SPEC_EXEMPT_MAX
        );
        fs::write(
            leader.join(C0_SPEC),
            vec![b'y'; SPEC_EXEMPT_MAX as usize + 1],
        )
        .unwrap();
        assert!(read_nofollow(&leader, C0_SPEC, SPEC_EXEMPT_MAX).is_err());
        assert_eq!(
            read_exempt_spec(&leader, Some("??:x")),
            Err("unreadable"),
            "an oversize spec is unreadable for the exemption, not merely changed"
        );
        // Not a regular file (a directory in its place), and a missing file.
        fs::remove_file(leader.join(C0_SPEC)).unwrap();
        fs::create_dir_all(leader.join(C0_SPEC)).unwrap();
        assert!(read_nofollow(&leader, C0_SPEC, SPEC_EXEMPT_MAX).is_err());
        fs::remove_dir_all(leader.join(".agent-flow")).unwrap();
        assert!(read_nofollow(&leader, C0_SPEC, SPEC_EXEMPT_MAX).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_exempt_spec_must_hash_to_what_the_snapshot_recorded() {
        let root = scratch("spec-hash");
        let leader = root.join("leader");
        fs::create_dir_all(leader.join(".agent-flow")).unwrap();
        fs::write(leader.join(C0_SPEC), "the spec").unwrap();
        let sha = af_core::ledger::sha256_hex(b"the spec");
        assert_eq!(
            read_exempt_spec(&leader, Some(&format!("??:{sha}"))).unwrap(),
            b"the spec"
        );
        // The content was swapped after the snapshot: refused, whatever the other bytes are.
        fs::write(leader.join(C0_SPEC), "a swapped spec").unwrap();
        assert_eq!(
            read_exempt_spec(&leader, Some(&format!("??:{sha}"))),
            Err("changed")
        );
        // No recorded digest, or an unreadable file, is no exemption either.
        assert_eq!(read_exempt_spec(&leader, None), Err("changed"));
        assert_eq!(
            read_exempt_spec(&leader, Some("??:unreadable")),
            Err("changed")
        );
        fs::remove_file(leader.join(C0_SPEC)).unwrap();
        assert_eq!(
            read_exempt_spec(&leader, Some(&format!("??:{sha}"))),
            Err("unreadable")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn step0_spec_reads_lexical_c0_path_without_following_symlinks() {
        let root = scratch("spec-step0");
        let leader_dir = root.join("leader");
        fs::create_dir_all(leader_dir.join(".agent-flow")).unwrap();
        fs::create_dir_all(leader_dir.join("docs")).unwrap();
        let leader_spec = b"- S1: leader spec (verify: manual)\n";
        let real_spec = b"- S2: real spec (verify: manual)\n";
        fs::write(leader_dir.join(C0_SPEC), leader_spec).unwrap();
        fs::write(leader_dir.join("docs/real.md"), real_spec).unwrap();
        std::os::unix::fs::symlink("docs/real.md", leader_dir.join("spec-alias.md")).unwrap();
        let elsewhere = root.join("elsewhere");
        fs::create_dir_all(elsewhere.join(".agent-flow")).unwrap();
        fs::create_dir_all(elsewhere.join("sub")).unwrap();
        fs::write(
            elsewhere.join(".agent-flow/spec.md"),
            b"- S9: other spec (verify: manual)\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(elsewhere.join("sub"), leader_dir.join(".agent-flow/x"))
            .unwrap();
        let leader = canonical(&leader_dir);

        assert_eq!(
            read_step0_spec(&leader, &leader, "./x/../.agent-flow/spec.md", false, None).unwrap(),
            (leader.join(C0_SPEC), leader_spec.to_vec())
        );
        let abs = leader.join(C0_SPEC).to_string_lossy().into_owned();
        assert_eq!(
            read_step0_spec(&leader, &leader, &abs, false, None)
                .unwrap()
                .1,
            leader_spec
        );
        assert_eq!(
            read_step0_spec(&leader, &leader, ".agent-flow/x/../spec.md", false, None)
                .unwrap()
                .1,
            leader_spec
        );
        assert_eq!(
            read_step0_spec(&leader, &leader, "./x/../.agent-flow/spec.md", true, None).unwrap(),
            (leader.join(C0_SPEC), leader_spec.to_vec())
        );
        assert_eq!(
            read_step0_spec(&leader, &leader, "./x/../docs/real.md", false, None)
                .map_err(Refusal::from)
                .unwrap_err()
                .code,
            "spec_invalid"
        );
        assert_eq!(
            read_step0_spec(&leader, &leader, "spec-alias.md", false, None)
                .unwrap()
                .1,
            real_spec
        );

        let oversize = vec![b'z'; SPEC_EXEMPT_MAX as usize + 64];
        fs::write(leader.join(C0_SPEC), &oversize).unwrap();
        assert_eq!(
            read_step0_spec(&leader, &leader, "./x/../.agent-flow/spec.md", false, None)
                .unwrap()
                .1
                .len(),
            oversize.len()
        );

        fs::remove_file(leader.join(C0_SPEC)).unwrap();
        assert!(matches!(
            read_step0_spec(&leader, &leader, "./x/../.agent-flow/spec.md", false, None),
            Err(StartInputError::Missing(Refusal {
                code: "spec_invalid",
                ..
            }))
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn spec_items_are_strict() {
        let items =
            parse_spec("# x\n- S1: a b (verify: test t)\n- S2: c (verify: manual)\n").unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["verifier"], json!({"kind": "test", "target": "t"}));
        for bad in [
            "- S1: no verifier\n",
            "- S1: a (verify: manual x)\n",
            "- S1: a (verify: test)\n",
            "- S1: a (verify: oracle x)\n",
            "- S1: a (verify: manual)\n- S1: b (verify: manual)\n",
            "",
            "prose\n- S1: a (verify: manual)\n",
            "- S1: a (verify: manual)\n  - S2: b (verify: manual)\n",
        ] {
            assert!(parse_spec(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_c0_trace_is_parsed_beside_the_items() {
        let doc = parse_spec_doc(
            "- S1: a (verify: manual)\n## Assumptions\n- A1: b (source: doc x.md)\n## Decision Sources\n- chat\n",
        )
        .unwrap();
        assert_eq!(doc.items.len(), 1);
        assert_eq!(
            doc.assumptions[0],
            json!({"id": "A1", "text": "b", "source": "doc x.md"})
        );
        assert_eq!(doc.decision_sources, ["chat"]);
        assert!(
            parse_spec("## Assumptions\n- A1: b (source: agent)\n").is_err(),
            "no item"
        );
    }

    #[test]
    fn uuidv7_is_well_formed() {
        let id = uuidv7().unwrap();
        assert!(crate::runsel::is_uuidv7(&id), "{id}");
    }

    #[test]
    fn globs_match_one_component() {
        assert!(matches_glob("*.properties", "local.properties"));
        assert!(!matches_glob("*.properties", "local.cfg"));
        assert!(matches_glob("a?c", "abc"));
    }

    fn check_plain_start_hold_step6(common: &Path) -> R<()> {
        if crate::seams::disabled("start_common_checks") {
            return Ok(());
        }
        let ctl_state = crate::control::read(common)
            .map_err(|e| fail("io", format!("{e}")))?
            .unwrap_or_default();
        check_hold(common, &ctl_state)
    }

    #[test]
    fn plain_start_step6_propagates_control_ledger_errors() {
        let common =
            std::env::temp_dir().join(format!("af-start-step6-control-err-{}", std::process::id()));
        let _ = fs::remove_dir_all(&common);
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        fs::write(
            common.join("agent-flow").join("control.jsonl"),
            b"not-json\n",
        )
        .unwrap();

        let corrupt_err = check_plain_start_hold_step6(&common).unwrap_err();
        assert_eq!(corrupt_err.rc, 1);
        assert_eq!(corrupt_err.code, "io");

        fs::remove_file(common.join("agent-flow").join("control.jsonl")).unwrap();
        let lock = crate::control::TimedLock::acquire(
            &crate::control::control_lock_path(&common),
            "start-step6-test",
            std::time::Duration::from_secs(1),
            crate::control::HolderKillPolicy::Never,
        )
        .unwrap();
        crate::control::append_under_lock(
            &common,
            &lock,
            "hold.set",
            json!({"gen": 1, "mode": "pause", "by": "human"}),
        )
        .unwrap();
        let held_err = check_plain_start_hold_step6(&common).unwrap_err();
        assert_eq!(held_err.rc, 2);
        assert_eq!(held_err.code, "on_hold");

        crate::control::append_under_lock(&common, &lock, "hold.cleared", json!({"gen": 1}))
            .unwrap();
        assert!(check_plain_start_hold_step6(&common).is_ok());

        drop(lock);
        fs::remove_dir_all(&common).unwrap();
    }

    #[test]
    fn observe_gates_do_not_count_as_required_gates() {
        let obs_only = json!({
            "gates": [
                {"id": "e2e", "command": ["playwright"], "required": true, "mode": "observe"},
                {"id": "opt", "command": ["pytest"], "required": false}
            ]
        });
        assert_eq!(required_gate_count(&obs_only), 0);
        let mixed = json!({
            "gates": [
                {"id": "unit", "command": ["pytest"], "required": true},
                {"id": "e2e", "command": ["playwright"], "required": true, "mode": "observe"}
            ]
        });
        assert_eq!(required_gate_count(&mixed), 1);
    }

    #[test]
    fn providers_rejects_reviewer_role_and_pins_worker_models() {
        for bad in [
            "reviewer=",
            "reviewer=opus",
            "reviewer=claude-opus-5-5",
            "reviewer=opux",
            "other=opus",
        ] {
            let opts = parse(&args(&["--model", bad])).unwrap();
            let err = providers(&opts).unwrap_err();
            assert_eq!(err.rc, 2, "{bad}");
            assert_eq!(err.code, "unknown_model", "{bad}");
            if bad.starts_with("reviewer=") {
                assert!(err.message.contains("execution.reviewers"), "{err:?}");
            }
        }
        let managed_rev = parse(&args(&[
            "--managed",
            "--model",
            "reviewer=codex:gpt-6.1-sol",
        ]))
        .unwrap();
        let managed_err = providers(&managed_rev).unwrap_err();
        assert_eq!(managed_err.rc, 2);
        assert_eq!(managed_err.code, "unknown_model");
        assert!(managed_err.message.contains("execution.reviewers"));

        let alias = parse(&args(&["--model", "worker=opus"])).unwrap();
        let alias_out = providers(&alias).unwrap();
        assert_eq!(alias_out.len(), 1);
        assert_eq!(alias_out[0]["role"], "worker");
        assert!(
            alias_out[0]["model"]
                .as_str()
                .unwrap()
                .starts_with("claude-opus-")
        );

        let full = parse(&args(&["--model", "worker=claude-sonnet-5-5"])).unwrap();
        assert_eq!(
            providers(&full).unwrap(),
            vec![json!({"role": "worker", "model": "claude-sonnet-5-5"})]
        );

        let with_effort = parse(&args(&[
            "--model",
            "worker=claude-sonnet-5-5",
            "--effort",
            "worker=high",
        ]))
        .unwrap();
        assert_eq!(
            providers(&with_effort).unwrap(),
            vec![json!({"role": "worker", "model": "claude-sonnet-5-5", "effort": "high"})]
        );

        for bad_effort in [
            vec!["--effort", "worker=high"],
            vec![
                "--model",
                "worker=claude-sonnet-5-5",
                "--effort",
                "reviewer=high",
            ],
            vec![
                "--model",
                "worker=claude-sonnet-5-5",
                "--effort",
                "other=high",
            ],
            vec![
                "--model",
                "worker=claude-sonnet-5-5",
                "--effort",
                "worker=max",
            ],
            vec!["--model", "worker=claude-sonnet-5-5", "--effort", "high"],
            vec![
                "--model",
                "worker=claude-sonnet-5-5",
                "--effort",
                "worker=high",
                "--effort",
                "worker=low",
            ],
        ] {
            let parsed = parse(&args(&bad_effort)).unwrap();
            let err = providers(&parsed).unwrap_err();
            assert_eq!(err.rc, 2, "{bad_effort:?}");
            assert_eq!(err.code, "unknown_effort", "{bad_effort:?}");
            if bad_effort.contains(&"reviewer=high") {
                assert!(err.message.contains("execution.reviewers"), "{err:?}");
            }
        }

        let empty_profile = json!({});
        assert_eq!(declared_execution_models(&[], &empty_profile), None);

        let decls = Decls {
            team: None,
            team_bytes: None,
            local: None,
            staging: Vec::new(),
            skills_local: None,
            skills_local_bytes: None,
            skills_staging: Vec::new(),
            user_root: None,
            user_unavailable: None,
            user_view: None,
            user_lock: None,
            team_trees: BTreeMap::new(),
            ignore_env: false,
            cx: Cx::new(),
        };
        let empty_map = Map::new();
        let base_t = treatment_digest("src", &empty_map, &empty_map, &decls, None, None);
        let worker_low = declared_execution_models(
            &[json!({"role": "worker", "model": "claude-sonnet-5-5", "effort": "low"})],
            &empty_profile,
        );
        let worker_high = declared_execution_models(
            &[json!({"role": "worker", "model": "claude-sonnet-5-5", "effort": "high"})],
            &empty_profile,
        );
        let t_low = treatment_digest(
            "src",
            &empty_map,
            &empty_map,
            &decls,
            None,
            worker_low.as_ref(),
        );
        let t_high = treatment_digest(
            "src",
            &empty_map,
            &empty_map,
            &decls,
            None,
            worker_high.as_ref(),
        );
        assert_ne!(base_t, t_low);
        assert_ne!(t_low, t_high);

        let rev_low_profile = json!({
            "execution": {"reviewers": [{"match": {"angle": "correctness"}, "candidates": [{"provider": "claude", "effort": "low"}]}]}
        });
        let rev_high_profile = json!({
            "execution": {"reviewers": [{"match": {"angle": "correctness"}, "candidates": [{"provider": "claude", "effort": "high"}]}]}
        });
        let rev_low = declared_execution_models(&[], &rev_low_profile);
        let rev_high = declared_execution_models(&[], &rev_high_profile);
        assert_ne!(
            treatment_digest(
                "src",
                &empty_map,
                &empty_map,
                &decls,
                None,
                rev_low.as_ref()
            ),
            treatment_digest(
                "src",
                &empty_map,
                &empty_map,
                &decls,
                None,
                rev_high.as_ref()
            ),
        );
    }

    #[test]
    fn exec_args_parse_rebuild_and_step0_secret_refusal() {
        let parsed = parse(&args(&[
            "--flow",
            "bugfix@1",
            "--reason",
            "r",
            "--exec-arg",
            "--model",
            "--exec-arg=claude-opus-4-5",
            "--exec-arg",
            "--effort",
            "--exec-arg",
            "high",
        ]))
        .unwrap();
        assert_eq!(
            parsed.exec_args,
            args(&["--model", "claude-opus-4-5", "--effort", "high"])
        );
        assert_eq!(
            json!(start_command(&parsed, None).unwrap()),
            json!([
                "af",
                "start",
                "--flow",
                "bugfix@1",
                "--reason",
                "r",
                "--exec-arg",
                "--model",
                "--exec-arg",
                "claude-opus-4-5",
                "--exec-arg",
                "--effort",
                "--exec-arg",
                "high"
            ])
        );
        assert!(validate_text_args_step0(&parsed).is_ok());

        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        let bad = parse(&args(&[
            "--composition",
            "bugfix@1",
            "--exec-arg",
            &format!("--token={secret}"),
        ]))
        .unwrap();
        let err = validate_text_args_step0(&bad).unwrap_err();
        assert_eq!(err.code, "secret_shaped");
        assert_eq!(err.rc, 2);
        assert!(!err.message.contains(&secret));
    }

    #[test]
    fn tombstone_refused_request_records_valid_start_cancelled() {
        let root = scratch("tombstone-refused");
        let common = root.join("git-common");
        fs::create_dir_all(&common).unwrap();
        let req_id = "0192f3a4-5b6c-7000-8000-000000000001";
        let run_id = uuidv7().unwrap();
        {
            let lock = crate::control::TimedLock::acquire(
                &crate::control::control_lock_path(&common),
                "test-setup",
                std::time::Duration::from_secs(5),
                crate::control::HolderKillPolicy::Never,
            )
            .unwrap();
            crate::control::append_under_lock(
                &common,
                &lock,
                "start.requested",
                json!({
                    "request_id": req_id,
                    "origin": "card:refused",
                    "run": run_id,
                    "by": "human",
                }),
            )
            .unwrap();
        }
        let record = KitRecord::parse(
            json!({
                "schema": af_install::kitjson::SCHEMA,
                "generation": 1,
                "kit": {"version": "test", "target": "test", "artifact_digest": "0".repeat(64)},
                "root": {"leader": &root, "common_dir": &common},
                "binary": {"path": "/usr/bin/true", "sha256": "0".repeat(64)},
                "toolchain": {"git": {"path": "/usr/bin/git", "sha256": "0".repeat(64)}},
                "hooks": {},
                "managed_hooks": {},
                "host_registrations": {},
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let ctl = Ctl::from_record(&record, &common).unwrap();
        let ctx = Ctx {
            cwd: root.clone(),
            top: root.clone(),
            linked: false,
            leader: root.clone(),
            common: common.clone(),
            record,
            ctl,
            principal: Principal::Human,
            registration: crate::registry::StartRegistration::default(),
            reuse_checkout: None,
            opened_checkout: None,
        };
        tombstone_refused_request(&ctx, req_id, "dirty_leader").unwrap();
        let ctl = crate::control::read(&common).unwrap().unwrap();
        let cancelled = ctl.cancellation(req_id).unwrap();
        assert_eq!(cancelled.request_id, req_id);
        assert_eq!(cancelled.cause, "refused:dirty_leader");
        assert_eq!(cancelled.by.as_deref(), Some("human"));
        let count_after_first = ctl.records.len();

        tombstone_refused_request(&ctx, req_id, "dirty_leader").unwrap();
        let ctl2 = crate::control::read(&common).unwrap().unwrap();
        assert_eq!(ctl2.records.len(), count_after_first);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn step0_validates_spec_and_secrets_before_composition_required() {
        let root = scratch("step0-order");
        let leader = root.join("leader");
        let common = leader.join(".git");
        fs::create_dir_all(&common).unwrap();
        let secret = format!("ghp_{}", "x".repeat(36));

        let (mut opts, _) = parse_start_args(&args(&["--spec", "missing.md"])).unwrap();
        validate_start_args(&mut opts).unwrap();
        let err = validate_prestart(&opts, &leader, &leader, &common, true).unwrap_err();
        assert_eq!(err.code, "spec_invalid");
        assert!(err.message.contains("missing.md"), "{}", err.message);

        let (mut opts, _) = parse_start_args(&args(&["--title", &secret])).unwrap();
        let err = validate_start_args(&mut opts).unwrap_err();
        assert_eq!(err.code, "secret_shaped");
        assert!(!err.message.contains(&secret));

        let (mut opts, _) = parse_start_args(&args(&["--spec", &secret])).unwrap();
        let err = validate_start_args(&mut opts).unwrap_err();
        assert_eq!(err.code, "secret_shaped");
        assert!(!err.message.contains(&secret));

        let huge = "x".repeat(65537);
        let (msg, code) = parse_start_args(&args(&["--title", &huge])).unwrap_err();
        assert_eq!(code, 2);
        assert!(msg.contains("64 KiB cap"), "{msg}");

        let (mut opts, _) =
            parse_start_args(&args(&["--flow", "bugfix@1", "--reason", &secret])).unwrap();
        validate_start_args(&mut opts).unwrap();
        let err = validate_prestart(&opts, &leader, &leader, &common, true).unwrap_err();
        assert_eq!(err.code, "secret_shaped");
        assert!(err.message.contains("secret-shaped"), "{}", err.message);
        assert!(!err.message.contains(&secret));

        let (mut opts, _) =
            parse_start_args(&args(&["--flow", "missing-flow@99", "--reason", "test"])).unwrap();
        validate_start_args(&mut opts).unwrap();
        let err = validate_prestart(&opts, &leader, &leader, &common, true).unwrap_err();
        assert_eq!(err.code, "route_not_in_table");
        assert!(
            err.message.contains("not in the kit routing table"),
            "{}",
            err.message
        );

        let spec_path = root.join("spec.md");
        fs::write(&spec_path, "- S1: ok (verify: manual)\n").unwrap();
        let spec_str = spec_path.to_str().unwrap();
        let (mut opts, _) =
            parse_start_args(&args(&["--composition", "core-stage1", "--spec", spec_str])).unwrap();
        validate_start_args(&mut opts).unwrap();
        validate_prestart(&opts, &leader, &leader, &common, true).unwrap();

        fs::create_dir_all(leader.join(".agent-flow")).unwrap();
        fs::write(leader.join(C0_SPEC), "- S1: ok (verify: manual)\n").unwrap();
        let (mut opts, _) = parse_start_args(&args(&[
            "--flow",
            "bugfix@1",
            "--reason",
            "why",
            "--spec",
            "./x/../.agent-flow/spec.md",
        ]))
        .unwrap();
        validate_start_args(&mut opts).unwrap();
        validate_prestart(&opts, &leader, &leader, &common, true).unwrap();

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn step0_checks_flow_and_route_against_installed_catalog() {
        use std::os::unix::process::ExitStatusExt;

        let root = scratch("step0-installed-catalog");
        let common = root.join(".git");
        fs::create_dir_all(&common).unwrap();
        let route = root.join("route.json");
        fs::write(
            &route,
            json!({
            "schema": 1, "choice": "parallel@7", "considered": ["legacy-other@1"],
                "reason": "why", "supersedes": null,
            })
            .to_string(),
        )
        .unwrap();
        let read_catalog = |args: &[&str]| {
            let bytes: &[u8] = match args {
                ["composition", "list", "--routing"] => b"schema: 1\nentries:\n  - {id: legacy-only@7, ends_in: pr}\n  - {id: legacy-other@1, ends_in: report}\n  - {id: parallel@7, ends_in: pr}\n",
                ["kit", "assets", "--list"] => b"compositions/core-stage1/2.yaml\ncompositions/legacy-only/7.yaml\ncompositions/parallel/7.yaml\n",
                _ => panic!("unexpected catalog request: {args:?}"),
            };
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: bytes.to_vec(),
                stderr: Vec::new(),
            })
        };
        for argv in [
            args(&["--flow", "legacy-only@7", "--reason", "why"]),
            args(&[
                "--composition",
                "parallel",
                "--route",
                route.to_str().unwrap(),
            ]),
        ] {
            let (opts, _) = parse_start_args(&argv).unwrap();
            assert_eq!(
                validate_prestart(&opts, &root, &root, &common, true)
                    .unwrap_err()
                    .code,
                "route_not_in_table"
            );
            validate_before_install(&argv, &root, &root, &common, Some(read_catalog)).unwrap();
        }
        let (message, code) = validate_before_install(
            &args(&["--flow", "bugfix@1", "--reason", "why"]),
            &root,
            &root,
            &common,
            Some(read_catalog),
        )
        .unwrap_err();
        assert_eq!(code, 2);
        assert!(
            message.contains("not in the kit routing table"),
            "{message}"
        );
        fs::create_dir(root.join(".agent-flow")).unwrap();
        fs::write(
            root.join(".agent-flow/team.yaml"),
            "schema: 1\ncomposition: {id: core-stage1, version: 2}\n",
        )
        .unwrap();
        let argv = args(&["--composition", "core-stage1"]);
        let (opts, _) = parse_start_args(&argv).unwrap();
        assert_eq!(
            validate_prestart(&opts, &root, &root, &common, true)
                .unwrap_err()
                .code,
            "composition_conflicts_team_pin"
        );
        validate_before_install(&argv, &root, &root, &common, Some(read_catalog)).unwrap();
        assert!(!common.join("agent-flow").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn step0_preserves_team_pin_conflict_priority_for_legacy_starts() {
        let root = scratch("step0-team-pin");
        let leader = root.join("leader");
        let common = leader.join(".git");
        fs::create_dir_all(&common).unwrap();
        fs::create_dir_all(leader.join(".agent-flow")).unwrap();
        fs::write(
            leader.join(".agent-flow/team.yaml"),
            "schema: 1\ncomposition: {id: core-stage1, version: 1}\n",
        )
        .unwrap();
        fs::write(leader.join(C0_SPEC), "- S1: ok (verify: manual)\n").unwrap();
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));

        let reason_with_secret = format!("token {secret}");
        let (mut opts, _) = parse_start_args(&args(&[
            "--flow",
            "bugfix@1",
            "--reason",
            &reason_with_secret,
            "--spec",
            C0_SPEC,
        ]))
        .unwrap();
        validate_start_args(&mut opts).unwrap();
        let err = validate_prestart(&opts, &leader, &leader, &common, true).unwrap_err();
        assert_eq!(err.code, "route_conflicts_team_pin");
        assert!(!err.extra.contains_key("retry") && !err.extra.contains_key("ask"));
        assert!(!err.message.contains(&secret));

        let model_with_secret = format!("worker=codex:{secret}");
        let (mut opts, _) = parse_start_args(&args(&[
            "--flow",
            "bugfix@1",
            "--reason",
            "why",
            "--spec",
            C0_SPEC,
            "--model",
            &model_with_secret,
        ]))
        .unwrap();
        validate_start_args(&mut opts).unwrap();
        let err = validate_prestart(&opts, &leader, &leader, &common, true).unwrap_err();
        assert_eq!(err.code, "route_conflicts_team_pin");
        assert!(!err.extra.contains_key("retry") && !err.extra.contains_key("ask"));

        let (opts, _) = parse_start_args(&args(&[
            "--flow",
            "bugfix@1",
            "--reason",
            "why",
            "--spec",
            "missing.md",
        ]))
        .unwrap();
        for before_install in [true, false] {
            let err =
                validate_prestart(&opts, &leader, &leader, &common, before_install).unwrap_err();
            assert_eq!(err.code, "route_conflicts_team_pin");
        }

        let (opts, _) = parse_start_args(&args(&["--spec", "missing.md"])).unwrap();
        let err = validate_prestart(&opts, &leader, &leader, &common, true).unwrap_err();
        assert_eq!(err.code, "spec_invalid");

        let (mut opts, _) = parse_start_args(&args(&[
            "--request-id",
            "0192f3a4-5b6c-7000-8000-000000000001",
            "--origin",
            "card:x",
            "--flow",
            "bugfix@1",
            "--reason",
            &reason_with_secret,
            "--spec",
            C0_SPEC,
        ]))
        .unwrap();
        let err = validate_start_args(&mut opts).unwrap_err();
        assert_eq!(err.code, "secret_shaped");
        assert!(!err.message.contains(&secret));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rewrite_legacy_c0_spec_canonicalizes_exempt_path_only() {
        let root = scratch("rewrite-c0-spec");
        let leader = root.join("leader");
        let sub = leader.join("nested");
        fs::create_dir_all(&sub).unwrap();

        let to_os = |items: &[&str]| -> Vec<std::ffi::OsString> {
            items.iter().map(std::ffi::OsString::from).collect()
        };

        assert_eq!(
            rewrite_legacy_c0_spec(
                &to_os(&[
                    "start",
                    "--allow-dirty",
                    "--spec",
                    "./x/../.agent-flow/spec.md"
                ]),
                &leader,
                &leader,
            ),
            to_os(&["start", "--allow-dirty", "--spec", C0_SPEC])
        );
        assert_eq!(
            rewrite_legacy_c0_spec(
                &to_os(&[
                    "start",
                    "--spec",
                    "../x/../.agent-flow/spec.md",
                    "--composition",
                    "core-stage1"
                ]),
                &sub,
                &leader,
            ),
            vec![
                std::ffi::OsString::from("start"),
                std::ffi::OsString::from("--spec"),
                leader.join(C0_SPEC).into_os_string(),
                std::ffi::OsString::from("--composition"),
                std::ffi::OsString::from("core-stage1"),
            ]
        );
        assert_eq!(
            rewrite_legacy_c0_spec(
                &to_os(&[
                    "start",
                    "--reason",
                    "--spec",
                    "--spec",
                    "./x/../.agent-flow/spec.md"
                ]),
                &leader,
                &leader,
            ),
            to_os(&["start", "--reason", "--spec", "--spec", C0_SPEC])
        );
        assert_eq!(
            rewrite_legacy_c0_spec(&to_os(&["start", "--spec", "other.md"]), &leader, &leader,),
            to_os(&["start", "--spec", "other.md"])
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn step0_validates_profile_syntax_and_defers_unknown_composition_before_relay() {
        let root = scratch("step0-profile-comp");
        let leader = root.join("leader");
        let common = leader.join(".git");
        fs::create_dir_all(&common).unwrap();

        for extra in [
            vec![],
            vec![
                "--request-id",
                "0192f3a4-5b6c-7000-8000-000000000001",
                "--origin",
                "card:prof",
            ],
        ] {
            let mut argv = vec!["--composition", "core-stage1", "--profile", ":bad"];
            argv.extend(extra);
            let (mut opts, _) = parse_start_args(&args(&argv)).unwrap();
            validate_start_args(&mut opts).unwrap();
            for before_install in [true, false] {
                let err = validate_prestart(&opts, &leader, &leader, &common, before_install)
                    .unwrap_err();
                assert_eq!(err.code, "unknown_profile", "{argv:?} {before_install}");
            }
        }

        let (mut opts, _) = parse_start_args(&args(&["--composition", "kit-only@1"])).unwrap();
        validate_start_args(&mut opts).unwrap();
        validate_prestart(&opts, &leader, &leader, &common, true).unwrap();
        let err = validate_prestart(&opts, &leader, &leader, &common, false).unwrap_err();
        assert_eq!(err.code, "unknown_composition");

        let (mut opts, _) = parse_start_args(&args(&["--profile", ":bad"])).unwrap();
        validate_start_args(&mut opts).unwrap();
        let err = validate_prestart(&opts, &leader, &leader, &common, true).unwrap_err();
        assert_eq!(err.code, "composition_required");

        fs::create_dir_all(leader.join(".agent-flow")).unwrap();
        fs::write(
            leader.join(".agent-flow/team.yaml"),
            "schema: 1\ncomposition: {id: core-stage1, version: 1}\n",
        )
        .unwrap();
        let (mut opts, _) = parse_start_args(&args(&[
            "--composition",
            "bugfix@1",
            "--spec",
            "missing.md",
            "--profile",
            ":bad",
        ]))
        .unwrap();
        validate_start_args(&mut opts).unwrap();
        let err = validate_prestart(&opts, &leader, &leader, &common, true).unwrap_err();
        assert_eq!(err.code, "composition_conflicts_team_pin");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn latest_origin_cancelled_or_aborted_sees_untracked_aborted_runs_and_tombstones() {
        let tmp = std::env::temp_dir().join(format!("af-k21-origin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let r1 = "0194b8c0-0001-7000-8000-000000000001";
        let r2 = "0194b8c0-0002-7000-8000-000000000002";
        let run1_dir = tmp.join("agent-flow").join("runs").join(r1);
        fs::create_dir_all(&run1_dir).expect("mkdir run1");
        let mk_genesis = |run: &str| {
            serde_json::json!({
                "schema": 1,
                "run": run,
                "ts": "2026-01-01T00:00:00Z",
                "actor": {"kind": "human"},
                "type": "run.created",
                "payload": {
                    "kit_version": "2.0.0-alpha.0",
                    "render_format": "1",
                    "pricing_digest": "0".repeat(64),
                    "prompt_protocol_digest": "0".repeat(64),
                    "providers": [],
                    "host_compat": {"host": "claude", "registered": false, "roles": []},
                    "enforcement": "none",
                    "integration_base_oid": "0".repeat(40),
                    "cost": {"coverage": "controller_spawned_only"},
                    "origin": "orig-abort"
                }
            })
        };
        let gen1 = af_core::ledger::seal_genesis(
            r1,
            mk_genesis(r1).as_object().expect("genesis1").clone(),
        )
        .expect("seal r1");
        let abort_rec = serde_json::json!({
            "schema": 1,
            "run": r1,
            "ts": "2026-01-01T00:00:01Z",
            "actor": {"kind": "human"},
            "type": "run.aborted",
            "payload": {
                "cause": "user",
                "authorized_by": {"kind": "human", "channel": "chat"},
                "recorded_by": {"kind": "controller"}
            }
        });
        let rec1 =
            af_core::ledger::seal_next(&gen1, r1, abort_rec.as_object().expect("abort").clone())
                .expect("seal abort");
        let mut ledger1 = gen1;
        ledger1.extend_from_slice(&rec1);
        fs::write(run1_dir.join("ledger.jsonl"), ledger1).expect("write ledger1");

        let ctl_empty = crate::control::ControlState::default();
        assert_eq!(
            latest_origin_cancelled_or_aborted(&tmp, &ctl_empty, "orig-abort", None, None),
            Some((r1.to_owned(), true))
        );

        let run2_dir = tmp.join("agent-flow").join("runs").join(r2);
        fs::create_dir_all(&run2_dir).expect("mkdir run2");
        let gen2 = af_core::ledger::seal_genesis(
            r2,
            mk_genesis(r2).as_object().expect("genesis2").clone(),
        )
        .expect("seal r2");
        fs::write(run2_dir.join("ledger.jsonl"), gen2).expect("write ledger2");
        assert_eq!(
            latest_origin_cancelled_or_aborted(&tmp, &ctl_empty, "orig-abort", None, None),
            Some((r2.to_owned(), false))
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn pre_worktree_capacity_check_refuses_at_capacity_while_worktree_lock_held() {
        let base = std::env::temp_dir().join(format!(
            "af-start-pre-cap-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let leader = base.join("repo");
        let common = leader.join(".git");
        let state_root = base.join("state");
        fs::create_dir_all(common.join("agent-flow/runs")).unwrap();
        fs::create_dir_all(&state_root).unwrap();
        let pid = crate::capacity::project_id_for_common(&common).unwrap();
        fs::write(
            common.join("agent-flow/project.json"),
            serde_json::json!({
                "schema": 1,
                "id": pid,
                "state_root": state_root.to_string_lossy()
            })
            .to_string(),
        )
        .unwrap();
        crate::capacity::write_project_max_live_runs(&state_root, &pid, 1).unwrap();

        let live_run = "0192f3a4-5b6c-7001-8000-0000000000a1";
        let next_run = "0192f3a4-5b6c-7001-8000-0000000000a2";
        let live_dir = common.join("agent-flow/runs").join(live_run);
        fs::create_dir_all(&live_dir).unwrap();
        let genesis = af_core::ledger::seal_genesis(
            live_run,
            serde_json::json!({
                "schema": 1,
                "run": live_run,
                "ts": "2026-11-24T00:00:00Z",
                "actor": {"kind": "controller"},
                "type": "run.created",
                "payload": {
                    "kit_version": crate::VERSION,
                    "render_format": "1",
                    "pricing_digest": "d".repeat(64),
                    "prompt_protocol_digest": "d".repeat(64),
                    "providers": [],
                    "host_compat": {"host": "claude", "registered": true, "roles": ["worker"]},
                    "enforcement": "none",
                    "integration_base_oid": "a".repeat(40),
                    "cost": {"coverage": "none"},
                    "origin": "card:live-origin"
                }
            })
            .as_object()
            .unwrap()
            .clone(),
        )
        .unwrap();
        fs::write(live_dir.join("ledger.jsonl"), genesis).unwrap();

        let _wt_lock = crate::control::TimedLock::acquire(
            &journal::lock_path(&common),
            "test-holder",
            std::time::Duration::from_secs(2),
            crate::control::HolderKillPolicy::Never,
        )
        .unwrap();

        let denied = check_capacity_pre_worktree_in(&leader, &common, next_run, None, None, true);
        let err = denied.expect_err("expected at_capacity refusal");
        assert_eq!(err.code, "at_capacity", "{}", err.message);
        assert_eq!(err.rc, 2);
        assert!(!journal::exists(&common, next_run));

        let origin_conflict = check_capacity_pre_worktree_in(
            &leader,
            &common,
            next_run,
            None,
            Some("card:live-origin"),
            true,
        )
        .expect_err("expected conflict_state before at_capacity");
        assert_eq!(
            origin_conflict.code, "conflict_state",
            "{}",
            origin_conflict.message
        );
        assert_eq!(origin_conflict.rc, 2);
        assert!(should_tombstone_refusal(&origin_conflict));
        assert!(!should_tombstone_refusal(&err));
        assert!(!should_tombstone_refusal(&refuse("start_cancelled", "x")));
        assert!(!should_tombstone_refusal(&refuse("on_hold", "x")));
        assert!(should_tombstone_refusal(&refuse("needs_human", "x")));

        let committed =
            check_capacity_pre_worktree_in(&leader, &common, live_run, None, None, true).unwrap();
        assert_eq!(committed.as_deref(), Some(live_run));

        let req_cancelled = "0192f3a4-5b6c-7001-8000-0000000000f1";
        let ctl_lock = crate::control::TimedLock::acquire(
            &crate::control::control_lock_path(&common),
            "test-cancel",
            std::time::Duration::from_secs(2),
            crate::control::HolderKillPolicy::Never,
        )
        .unwrap();
        crate::control::append_under_lock(
            &common,
            &ctl_lock,
            "start.cancelled",
            serde_json::json!({
                "request_id": req_cancelled,
                "cause": "user",
                "by": "human",
            }),
        )
        .unwrap();
        drop(ctl_lock);
        let cancel_err = check_capacity_pre_worktree_in(
            &leader,
            &common,
            next_run,
            Some(req_cancelled),
            None,
            true,
        )
        .expect_err("expected start_cancelled refusal");
        assert_eq!(cancel_err.code, "start_cancelled");
        assert_eq!(cancel_err.rc, 2);

        crate::capacity::write_project_max_live_runs(&state_root, &pid, 2).unwrap();
        assert_eq!(
            check_capacity_pre_worktree_in(&leader, &common, next_run, None, None, true).unwrap(),
            None
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn start_holds_user_skills_shared_lock_across_overlay_and_companions() {
        let base = std::env::temp_dir().join(format!("af-start-user-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let leader = base.join("leader");
        let common = leader.join(".git");
        let state = base.join("state");
        fs::create_dir_all(&common).unwrap();
        fs::create_dir_all(&state).unwrap();
        let held_writer =
            af_install::user_skills::lock_exclusive(&state, std::time::Duration::from_millis(50))
                .unwrap();
        drop(held_writer);
        let mut decls = declarations_at(&leader, &common).unwrap();
        decls.user_root = Some(state.clone());
        decls.user_view = Some(af_install::user_skills::View::load(&state));
        decls.user_lock = af_install::user_skills::lock_shared_if_present(
            &state,
            af_install::user_skills::READ_WAIT,
        )
        .unwrap();
        assert!(decls.user_lock.is_some());
        assert!(matches!(
            af_install::user_skills::lock_exclusive(&state, std::time::Duration::from_millis(20)),
            Err(af_install::user_skills::Failure::Busy)
        ));
        let set = crate::skillset::overlay_with_context(
            &leader,
            &decls,
            &decls.skills_staging,
            "core-stage1@1",
            None,
        );
        for s in set.skills.values() {
            let _ = set.companions_in(s);
        }
        assert!(matches!(
            af_install::user_skills::lock_exclusive(&state, std::time::Duration::from_millis(20)),
            Err(af_install::user_skills::Failure::Busy)
        ));
        drop(decls);
        assert!(
            af_install::user_skills::lock_exclusive(&state, std::time::Duration::from_millis(20))
                .is_ok()
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn listed_model_id_without_digit_is_accepted() {
        let start = |pin: &str| {
            let opts = parse(&args(&["--managed", "--model", &format!("worker={pin}")])).unwrap();
            providers(&opts)
        };
        for pin in [
            "codex:lumen",
            "codex:gpt-sol",
            "claude:claude-next",
            "codex:gpt-6.1-sol",
        ] {
            assert_eq!(
                start(pin).unwrap(),
                vec![json!({"role": "worker", "model": pin})]
            );
        }
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        let long = "m".repeat(129);
        for refused in [
            "codex:default",
            "claude:default",
            "claude:Default",
            "claude:best",
            "claude:haiku",
            "claude:Haiku",
            "claude:opusplan",
            "claude:opus",
            "claude:OPUS",
            "codex:sonnet",
            "codex:lu",
            "codex:-lumen",
            "codex:lum en",
            "codex:lumen/x",
            "codex:",
            "agy:lumen",
            "nova:lumen",
            &format!("codex:{secret}"),
            &format!("codex:{long}"),
        ] {
            assert_eq!(
                start(refused).unwrap_err().code,
                "unknown_model",
                "{refused}"
            );
        }
    }

    #[test]
    fn a_managed_start_that_earlier_kits_cannot_run_needs_the_coding_worker_capability() {
        let fixture = std::env::temp_dir().join(format!("af-start-caps-{}", std::process::id()));
        let common = fixture.join(".git");
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        let required =
            |words: &[&str]| start_kit_requirements(&args(words), &fixture, &common).unwrap();
        let base = ["afdesk/1"];
        let workers = ["afdesk/1", "afdesk/10"];
        assert_eq!(required(&["--managed"]), workers);
        for pin in ["codex:lumen", "claude:claude-next", "codex:gpt5"] {
            let model = format!("worker={pin}");
            assert_eq!(
                required(&["--managed", "--model", &model]),
                workers,
                "{pin}"
            );
        }
        for pin in ["codex:gpt-6.1-sol", "claude:claude-opus-5-5", "opus"] {
            let model = format!("worker={pin}");
            assert_eq!(required(&["--managed", "--model", &model]), base, "{pin}");
        }
        assert_eq!(required(&[]), base);
        assert_eq!(required(&["--host", "desk"]), ["afdesk/1", "afdesk/2"]);
        assert_eq!(
            required(&["--managed", "--host", "desk", "--exec-arg", "-v"]),
            ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/10"]
        );

        let run = "0192f3a4-5b6c-7001-8000-000000000053";
        let request = "7be6d03a-00ed-4834-a196-31e2b8295f53";
        let lock = crate::control::TimedLock::acquire(
            &crate::control::control_lock_path(&common),
            "start-caps-test",
            std::time::Duration::from_secs(1),
            crate::control::HolderKillPolicy::Never,
        )
        .unwrap();
        crate::control::append_under_lock(
            &common,
            &lock,
            "start.requested",
            json!({"request_id": request, "origin": "card:x", "run": run, "by": "human"}),
        )
        .unwrap();
        drop(lock);
        let retry = ["--managed", "--request-id", request];
        assert_eq!(required(&retry), workers);
        let dir = common.join("agent-flow/runs").join(run);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ledger.jsonl"), b"{}").unwrap();
        assert_eq!(required(&retry), base);
        let other = "7be6d03a-00ed-4834-a196-31e2b8295f54";
        assert_eq!(required(&["--managed", "--request-id", other]), workers);
        fs::remove_dir_all(fixture).unwrap();
    }

    #[test]
    fn custom_composition_requires_afdesk5_and_validates_at_step0() {
        let root = scratch("start-custom-afdesk5");
        let common = root.join(".git");
        fs::create_dir_all(common.join("objects")).unwrap();
        fs::write(common.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let comp_dir = root.join(".agent-flow").join("compositions");
        fs::create_dir_all(&comp_dir).unwrap();

        let valid_yaml = r#"id: two-phase
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  design:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: design}
  design:     {exited: work}
  work:       {exited: verify}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
"#;
        let cycle_yaml = valid_yaml
            .replace("id: two-phase", "id: bad-cycle")
            .replace(
                "review:     {approve: spec_check, request-changes: work}",
                "review:     {approve: work, request-changes: work}",
            );
        let ci_yaml = valid_yaml.replace("id: two-phase", "id: bad-ci").replace(
            "  spec_check: {kind: spec_check, phase: verifying}\n",
            "  spec_check: {kind: spec_check, phase: verifying}\n  watch:      {kind: ci_watch, phase: verifying}\n",
        );
        fs::write(comp_dir.join("two-phase.yaml"), valid_yaml).unwrap();
        fs::write(comp_dir.join("bad-cycle.yaml"), cycle_yaml).unwrap();
        fs::write(comp_dir.join("bad-ci.yaml"), ci_yaml).unwrap();

        let layout = af_install::kitjson::Layout::new(&root, &common);
        let (binary, digest, _) = install_test_kit_binary(&layout);
        let old_record = json!({
            "schema": af_install::kitjson::SCHEMA, "generation": 1,
            "kit": {"version": "test", "target": "test", "artifact_digest": digest,
                    "capabilities": ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"]},
            "root": {"leader": root, "common_dir": common},
            "binary": {"path": binary, "sha256": digest},
            "hooks": {}, "managed_hooks": {}, "host_registrations": {}
        });
        let kit_json = layout.kit_json();
        fs::create_dir_all(kit_json.parent().unwrap()).unwrap();
        fs::write(&kit_json, old_record.to_string()).unwrap();

        for builtin_name in [
            "core-stage1",
            "bugfix@1",
            "refactor@1",
            "figure-out@1",
            "doc-stage1@1",
            "parallel@1",
            "orchestrate@1",
        ] {
            let cmd = args(&["start", "--composition", builtin_name]);
            let caps = crate::required_relay_caps(&root, &cmd);
            assert!(!caps.contains(&"afdesk/5"), "{builtin_name}: {caps:?}");
            assert_eq!(
                start_kit_requirements(&cmd[1..], &root, &common).unwrap(),
                ["afdesk/1"]
            );
        }

        for custom_arg in [
            "two-phase",
            "two-phase@1",
            ".agent-flow/compositions/two-phase.yaml",
            "./.agent-flow/compositions/two-phase.yaml",
        ] {
            let cmd = args(&["start", "--composition", custom_arg]);
            let caps = crate::required_relay_caps(&root, &cmd);
            assert!(caps.contains(&"afdesk/5"), "{custom_arg}: {caps:?}");
            assert_eq!(
                start_kit_requirements(&cmd[1..], &root, &common).unwrap(),
                ["afdesk/1", "afdesk/5"]
            );
            assert!(matches!(
                af_install::relay_with_caps(&root, &caps),
                af_install::Relay::KitTooOld { required, .. } if required == "afdesk/5"
            ));
        }

        for malformed in [
            "../escape.yaml",
            "/etc/passwd.yaml",
            "-flag-injection",
            ".agent-flow/./compositions/two-phase.yaml",
            "~/two-phase.yaml",
            "C:two-phase.yaml",
        ] {
            let cmd = args(&["start", "--composition", malformed]);
            let caps = crate::required_relay_caps(&root, &cmd);
            assert!(
                !caps.contains(&"afdesk/5"),
                "malformed selector {malformed} must not trigger afdesk/5 before Step 0: {caps:?}"
            );
            assert_eq!(
                start_kit_requirements(&cmd[1..], &root, &common).unwrap(),
                ["afdesk/1"],
                "{malformed}"
            );
            let opts = parse(&cmd[1..]).unwrap();
            let err = validate_prestart(&opts, &root, &root, &common, false)
                .expect_err("malformed selector must fail at Step 0");
            assert_eq!(err.rc, 2, "{malformed}: {err:?}");
            assert_eq!(err.code, "composition_invalid", "{malformed}: {err:?}");
        }

        for bad_arg in ["bad-cycle", "bad-ci"] {
            let opts = parse(&args(&["--composition", bad_arg])).unwrap();
            let err = validate_prestart(&opts, &root, &root, &common, false)
                .expect_err("invalid custom composition must fail at Step 0");
            assert_eq!(err.rc, 2, "{bad_arg}: {err:?}");
            assert_eq!(err.code, "composition_invalid", "{bad_arg}: {err:?}");
        }

        let spoof_yaml = valid_yaml.replace("id: two-phase", "id: core-stage1");
        fs::write(comp_dir.join("spoof.yaml"), spoof_yaml).unwrap();
        let spoof_opts = parse(&args(&[
            "--composition",
            ".agent-flow/compositions/spoof.yaml",
        ]))
        .unwrap();
        let spoof_err = validate_prestart(&spoof_opts, &root, &root, &common, false)
            .expect_err("built-in ID spoof must fail at Step 0");
        assert_eq!(spoof_err.rc, 2);
        assert_eq!(spoof_err.code, "composition_invalid");

        let oversized = vec![b'a'; crate::compose::MAX_CUSTOM_COMPOSITION_BYTES + 16];
        fs::write(comp_dir.join("huge.yaml"), oversized).unwrap();
        let huge_opts = parse(&args(&[
            "--composition",
            ".agent-flow/compositions/huge.yaml",
        ]))
        .unwrap();
        let huge_err = validate_prestart(&huge_opts, &root, &root, &common, false)
            .expect_err("oversized YAML must fail before parsing");
        assert_eq!(huge_err.rc, 2);
        assert_eq!(huge_err.code, "composition_invalid");

        assert!(!common.join("agent-flow").join("control.jsonl").exists());
        assert!(!common.join("agent-flow").join("runs").exists());

        for ok_arg in ["two-phase", "./.agent-flow/compositions/two-phase.yaml"] {
            let ok_opts = parse(&args(&["--composition", ok_arg])).unwrap();
            validate_prestart(&ok_opts, &root, &root, &common, false).unwrap();
        }

        let team_yaml = root.join(".agent-flow").join("team.yaml");
        fs::write(
            &team_yaml,
            "schema: 1\ncomposition: {id: core-stage1, version: 1}\n",
        )
        .unwrap();
        let pin_opts = parse(&args(&["--composition", "two-phase"])).unwrap();
        let pin_err = validate_prestart(&pin_opts, &root, &root, &common, false)
            .expect_err("custom composition must conflict with team pin");
        assert_eq!(pin_err.rc, 2);
        assert_eq!(pin_err.code, "composition_conflicts_team_pin");
        let _ = fs::remove_file(&team_yaml);

        let custom_run = "01950000-0000-7000-8000-0000000000aa";
        let builtin_run = "01950000-0000-7000-8000-0000000000bb";
        let write_run_ledger = |run_id: &str, custom: bool| {
            let run_dir = common.join("agent-flow/runs").join(run_id);
            fs::create_dir_all(&run_dir).unwrap();
            let mut graph_obj = json!({
                "id": if custom { "two-phase" } else { "core-stage1" },
                "version": 1,
                "digest_source": "s",
                "digest_expanded": "e",
                "treatment_digest": "t",
                "subgraphs": {},
                "node_types": {},
                "prompts": {},
                "loader_format": "1",
                "source": null,
                "eval_status": "candidate",
                "selected_by": "explicit"
            });
            if custom {
                graph_obj["definition"] = json!({"id": "two-phase", "version": 1});
            }
            let recs = vec![
                record(
                    "run.created",
                    json!({
                        "kit_version": crate::VERSION, "render_format": "1",
                        "pricing_digest": "d", "prompt_protocol_digest": "d",
                        "providers": [], "host_compat": {"host": "claude", "registered": true, "roles": []},
                        "enforcement": "none", "integration_base_oid": "a".repeat(40),
                        "cost": {"coverage": "none"}, "security_digest": "S"
                    }),
                    controller_actor(),
                    None,
                    None,
                ),
                record(
                    "bundle.pinned",
                    json!({
                        "graph": graph_obj,
                        "team": null, "skills": {}, "skills_placements": {},
                        "profile": {
                            "stacks": [{"id": "default", "profile": "generic", "root": ".",
                                        "provision_root": ".", "depends_on": [],
                                        "gates_always": false, "selected_by": "explicit",
                                        "overrides_team": false, "digest": "p",
                                        "ignored_overrides": [], "signals": []}],
                            "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                            "detect_rules_digest": "d",
                            "stacks_declaration_digest": "d",
                            "effective_digest": "d"
                        }
                    }),
                    controller_actor(),
                    None,
                    None,
                ),
            ];
            let sealed = seal_all(run_id, recs).unwrap();
            fs::write(run_dir.join("ledger.jsonl"), sealed).unwrap();
        };
        write_run_ledger(custom_run, true);
        write_run_ledger(builtin_run, false);

        for relay_cmd in [
            args(&["replay", custom_run]),
            args(&["continue", "--run", custom_run]),
            args(&["status", "--run", custom_run]),
            args(&["plan", "submit", "--run", custom_run]),
            args(&["spec", "confirm", "--run", custom_run]),
            args(&["review", "show", "--run", custom_run]),
            args(&["export", "--run", custom_run]),
            args(&["cost", "--run", custom_run]),
            args(&["status"]),
            args(&["status", "--board"]),
        ] {
            let caps = crate::required_relay_caps(&root, &relay_cmd);
            assert!(
                caps.contains(&"afdesk/5"),
                "relay command {relay_cmd:?} must require afdesk/5: {caps:?}"
            );
        }
        for builtin_cmd in [
            args(&["replay", builtin_run]),
            args(&["continue", "--run", builtin_run]),
            args(&["status", "--run", builtin_run]),
        ] {
            let caps = crate::required_relay_caps(&root, &builtin_cmd);
            assert!(
                !caps.contains(&"afdesk/5"),
                "built-in run command {builtin_cmd:?} must not require afdesk/5: {caps:?}"
            );
        }
        let needs_afdesk5 =
            |words: &[&str]| crate::required_relay_caps(&root, &args(words)).contains(&"afdesk/5");
        let without_run: [&[&str]; 6] = [
            &["decl", "stacks"],
            &["decl", "profile", "python"],
            &["composition", "list", "--routing"],
            &["kit", "assets", "--list"],
            &["plan", "schema"],
            &["continue", "--command-schema"],
        ];
        let implicit_run: [&[&str]; 6] = [
            &["skill", "list"],
            &["stack", "list"],
            &["hold"],
            &["hook", "stop-gate"],
            &["continue"],
            &["merge"],
        ];
        for words in without_run {
            assert!(!needs_afdesk5(words), "{words:?} reads no run");
        }
        for words in implicit_run {
            assert!(needs_afdesk5(words), "{words:?} may reach the live run");
        }

        let marker = common
            .join("agent-flow/runs")
            .join(custom_run)
            .join("aborted.json");
        fs::write(&marker, "{}\n").unwrap();
        for words in without_run.into_iter().chain(implicit_run) {
            assert!(!needs_afdesk5(words), "{words:?}: the custom run has ended");
        }
        let targeting: [&[&str]; 6] = [
            &["status"],
            &["status", "--board"],
            &["cost"],
            &["status", "--run", custom_run],
            &["replay", "--run", custom_run],
            &["skill", "list", "--run", custom_run],
        ];
        for words in targeting {
            assert!(needs_afdesk5(words), "{words:?} reads the ended custom run");
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_refused_custom_file_stays_on_disk_and_other_compositions_still_load() {
        let root = scratch("start-custom-refused");
        let comp_dir = root.join(".agent-flow").join("compositions");
        fs::create_dir_all(&comp_dir).unwrap();
        let good = r#"id: good
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: work}
  work:       {exited: verify}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
"#;
        let planless = good
            .replace("id: good", "id: planless")
            .replace(
                "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}\n",
                "",
            )
            .replace("  plan:       {validated: work}\n", "")
            .replace("{baselined: plan}", "{baselined: work}")
            .replace("unmet: plan", "unmet: work");
        fs::write(comp_dir.join("good.yaml"), good).unwrap();
        fs::write(comp_dir.join("planless.yaml"), &planless).unwrap();

        let limits = af_decl::policy::kit_defaults();
        let resolve = |id| resolve_custom_composition(id, &root, Some(&limits));
        assert_eq!(
            resolve("planless").err().map(|r| r.code),
            Some("composition_invalid")
        );
        assert!(resolve("good").unwrap().is_some());
        assert_eq!(
            fs::read_to_string(comp_dir.join("planless.yaml")).unwrap(),
            planless
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_composition_step0_snapshot_ignores_post_step0_disk_mutation() {
        let root = scratch("start-custom-toctou");
        let common = root.join(".git");
        let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("git"))
            .find(|p| p.is_file())
            .expect("git on PATH");
        assert!(
            std::process::Command::new(&git)
                .args(["init", "-q", "-b", "main"])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new(&git)
                .args(["config", "user.email", "test@example.com"])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new(&git)
                .args(["config", "user.name", "Test"])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
        let comp_dir = root.join(".agent-flow").join("compositions");
        fs::create_dir_all(comp_dir.join("prompts")).unwrap();
        let original_prompt = b"# Original Step 0 Design Prompt\n";
        let original_yaml = r#"id: two-phase
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  design:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/design.md}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: design}
  design:     {exited: work}
  work:       {exited: verify}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
"#;
        let yaml_path = comp_dir.join("two-phase.yaml");
        let prompt_path = comp_dir.join("prompts/design.md");
        fs::write(&yaml_path, original_yaml).unwrap();
        fs::write(&prompt_path, original_prompt).unwrap();
        fs::write(root.join("README.md"), "hello\n").unwrap();
        assert!(
            std::process::Command::new(&git)
                .args(["add", "."])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new(&git)
                .args(["commit", "-q", "-m", "init"])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );

        let layout = af_install::kitjson::Layout::new(&root, &common);
        let (binary, digest, _) = install_test_kit_binary(&layout);
        let record_val = json!({
            "schema": af_install::kitjson::SCHEMA, "generation": 1,
            "kit": {"version": crate::VERSION, "target": "test", "artifact_digest": digest,
                    "capabilities": af_install::kitjson::CURRENT_CAPABILITIES},
            "root": {"leader": root, "common_dir": common},
            "binary": {"path": binary, "sha256": digest},
            "toolchain": {"git": {"path": git}},
            "hooks": {}, "managed_hooks": {}, "host_registrations": {}
        });
        let record = af_install::kitjson::KitRecord::parse(record_val.to_string().as_bytes())
            .expect("kit record");
        let ctl = Ctl::from_record(&record, &common).expect("ctl");
        let canon_root = canonical(&root);
        let ctx = Ctx {
            cwd: canon_root.clone(),
            top: canon_root.clone(),
            linked: false,
            leader: canon_root.clone(),
            common: canonical(&common),
            record,
            ctl,
            principal: Principal::Human,
            registration: crate::registry::StartRegistration::default(),
            reuse_checkout: None,
            opened_checkout: None,
        };
        let opts = parse(&args(&["--composition", "two-phase", "--allow-dirty"])).unwrap();
        let snapshot = validate_step0(&opts, &ctx, false)
            .expect("Step 0 passes")
            .expect("custom snapshot captured");

        fs::write(&yaml_path, "id: two-phase\ncorrupt: [yaml\n").unwrap();
        fs::write(&prompt_path, b"MUTATED PROMPT AFTER STEP 0\n").unwrap();

        let planned = plan(&opts, &ctx, None, None, false, Some(snapshot))
            .expect("plan uses Step 0 snapshot without re-reading disk");
        assert_eq!(planned.composition, original_yaml.as_bytes());
        assert!(
            planned
                .prompt_copies
                .iter()
                .any(|(r, b)| r == "prompts/design.md" && b == original_prompt)
        );
        let bundle = planned
            .records
            .iter()
            .find(|r| r["type"] == "bundle.pinned")
            .expect("bundle.pinned");
        assert_eq!(
            bundle["payload"]["graph"]["digest_source"],
            json!(af_core::ledger::sha256_hex(original_yaml.as_bytes()))
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_report_composition_requires_afdesk12_while_pr_uses_afdesk5() {
        let root = scratch("start-custom-afdesk12");
        let common = root.join(".git");
        fs::create_dir_all(common.join("objects")).unwrap();
        fs::write(common.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let comp_dir = root.join(".agent-flow").join("compositions");
        fs::create_dir_all(&comp_dir).unwrap();

        let report_yaml = r#"id: my-report
version: 1
kind: graph
entry: spec
nodes:
  spec:     {kind: spec, phase: spec_pending}
  explore:  {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}
  findings: {kind: findings, phase: verifying, doc_gates: true}
  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}
  done:     {kind: done, disposition: report}
routes:
  spec:     {baselined: explore}
  explore:  {exited: findings}
  findings: {bound: decide, unbound: explore}
  decide:   {approve: done, reject: explore, skipped: '@blocked'}
"#;
        let pr_yaml = r#"id: my-pr
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: work}
  work:       {exited: verify}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
"#;
        let invalid_report_yaml = report_yaml
            .replace("id: my-report", "id: bad-report")
            .replace(
                "  explore:  {exited: findings}\n",
                "  explore:  {exited: decide}\n",
            );
        fs::write(comp_dir.join("my-report.yaml"), report_yaml).unwrap();
        fs::write(comp_dir.join("my-pr.yaml"), pr_yaml).unwrap();
        fs::write(comp_dir.join("bad-report.yaml"), invalid_report_yaml).unwrap();

        let layout = af_install::kitjson::Layout::new(&root, &common);
        let (binary, digest, _) = install_test_kit_binary(&layout);
        let afdesk5_record_val = json!({
            "schema": af_install::kitjson::SCHEMA, "generation": 1,
            "kit": {"version": "test", "target": "test", "artifact_digest": digest,
                    "capabilities": ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"]},
            "root": {"leader": root, "common_dir": common},
            "binary": {"path": binary, "sha256": digest},
            "hooks": {}, "managed_hooks": {}, "host_registrations": {}
        });
        let kit_json = layout.kit_json();
        fs::create_dir_all(kit_json.parent().unwrap()).unwrap();
        fs::write(&kit_json, afdesk5_record_val.to_string()).unwrap();
        let afdesk5_record =
            af_install::kitjson::KitRecord::parse(afdesk5_record_val.to_string().as_bytes())
                .unwrap();

        let report_cmd = args(&["start", "--composition", "my-report"]);
        assert_eq!(
            start_kit_requirements(&report_cmd[1..], &root, &common).unwrap(),
            ["afdesk/1", "afdesk/5", "afdesk/12"]
        );
        let report_caps = crate::required_relay_caps(&root, &report_cmd);
        assert!(report_caps.contains(&"afdesk/12"), "{report_caps:?}");
        assert!(matches!(
            af_install::relay_with_caps(&root, &report_caps),
            af_install::Relay::KitTooOld { required, .. } if required == "afdesk/12"
        ));
        let report_comp = resolve_custom_composition("my-report", &root, None)
            .unwrap()
            .unwrap();
        assert!(is_report_composition(&report_comp));
        let kit_err = validate_custom_composition_kit(&afdesk5_record, &report_comp).unwrap_err();
        assert_eq!(kit_err.rc, 78);
        assert_eq!(kit_err.code, "kit_too_old");
        assert!(kit_err.message.contains("afdesk/12"), "{}", kit_err.message);

        let pr_cmd = args(&["start", "--composition", "my-pr"]);
        assert_eq!(
            start_kit_requirements(&pr_cmd[1..], &root, &common).unwrap(),
            ["afdesk/1", "afdesk/5"]
        );
        let pr_caps = crate::required_relay_caps(&root, &pr_cmd);
        assert!(!pr_caps.contains(&"afdesk/12"), "{pr_caps:?}");
        let pr_comp = resolve_custom_composition("my-pr", &root, None)
            .unwrap()
            .unwrap();
        assert!(!is_report_composition(&pr_comp));
        validate_custom_composition_kit(&afdesk5_record, &pr_comp).unwrap();

        let invalid_cmd = args(&["start", "--composition", "bad-report"]);
        assert_eq!(
            start_kit_requirements(&invalid_cmd[1..], &root, &common).unwrap(),
            ["afdesk/1", "afdesk/5"]
        );

        let builtin_report = Composition {
            id: "doc-stage1".into(),
            version: 1,
            bytes: Vec::new(),
            selected_by: "explicit",
            is_custom: false,
            source_label: "doc-stage1".into(),
            dir_rel: PathBuf::new(),
            expanded: None,
        };
        assert!(is_report_composition(&builtin_report));
        let builtin_pr = Composition {
            id: "core-stage1".into(),
            version: 1,
            bytes: Vec::new(),
            selected_by: "explicit",
            is_custom: false,
            source_label: "core-stage1".into(),
            dir_rel: PathBuf::new(),
            expanded: None,
        };
        assert!(!is_report_composition(&builtin_pr));

        let _ = fs::remove_dir_all(&root);
    }
}
