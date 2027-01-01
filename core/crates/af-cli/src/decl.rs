//! `af decl check|profile|stacks` — read-only views of the declaration
//! files (design §6 G-P15, §7.1, §16; R14 V28, R15 V29). They write nothing,
//! read no ledger and are not lifecycle-exempt; a refused declaration is one
//! `<file>:<line>: <message>` line on stderr and exit 2.
//!
//! - `check <kind> <path>`: one file through the strict loader and its schema
//!   (`profile`, `profile-local`, `team`, `skills-local`, `stacks-local`,
//!   `skills-staging`, `stacks-staging`, `conformance` (the shipped host
//!   conformance record, §32.x), `composition` — the graph loader
//!   and the stage-1 validator, §10.5 — or `yaml` for structure only).
//! - `profile <id> [--stack <id>]`: the checkout's `.agent-flow/profiles/<id>.yaml`
//!   (`project`) or else the embedded catalog (`catalog`), with its
//!   `.local.yaml` overrides merged (§32.7).
//! - `stacks`: the checkout's stack declaration (team ∪ `stacks.local.yaml`)
//!   checked as a set, with the staging entry count and the declaration digest.

use std::io::{self, Read};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Component, Path, PathBuf};

use af_decl::profile::{self, Resolved, Source};
use af_decl::schema::{Cx, is_name};
use af_decl::stacks::{self, LocalStacks, Stack};
use af_decl::staging::{self, Kind};
use af_decl::{DeclError, team, yaml};
use serde_json::{Value as J, json};

type Outcome = Result<(String, u8), (String, u8)>;

const KINDS: &[&str] = &[
    "profile",
    "profile-local",
    "team",
    "skills-local",
    "stacks-local",
    "skills-staging",
    "stacks-staging",
    "composition",
    "conformance",
    "yaml",
];

pub enum DeclCommand {
    Check { kind: &'static str, path: String },
    Profile { id: String, stack: Option<String> },
    Stacks,
}

pub fn parse(rest: &[&str]) -> Option<DeclCommand> {
    match rest {
        ["check", kind, path] => KINDS
            .iter()
            .find(|k| *k == kind)
            .map(|kind| DeclCommand::Check {
                kind,
                path: (*path).to_owned(),
            }),
        ["profile", id] => Some(DeclCommand::Profile {
            id: (*id).to_owned(),
            stack: None,
        }),
        ["profile", id, "--stack", stack] => Some(DeclCommand::Profile {
            id: (*id).to_owned(),
            stack: Some((*stack).to_owned()),
        }),
        ["stacks"] => Some(DeclCommand::Stacks),
        _ => None,
    }
}

fn refused(e: DeclError) -> (String, u8) {
    (e.to_string(), 2)
}

fn installed_kit_record() -> Option<af_install::kitjson::KitRecord> {
    if let Some(af_install::kitjson::Installed::Present(record)) = af_install::self_installation() {
        return Some(record);
    }
    let dir = std::env::current_dir().ok()?;
    let common = af_git::common_dir(&dir).ok()?;
    let leader = af_install::target::leader_of(&common)?;
    match af_install::kitjson::read(&af_install::kitjson::Layout::new(&leader, &common)) {
        af_install::kitjson::Installed::Present(record) => Some(record),
        _ => None,
    }
}

pub(crate) fn require_afdesk4_for_record(
    record: &af_install::kitjson::KitRecord,
) -> Result<(), (String, u8)> {
    if !crate::seams::disabled("relay_capability") && !record.has_capability("afdesk/4") {
        return Err((
            format!(
                "kit_too_old: profile uses gate `mode` which requires kit capability \"afdesk/4\" (installed: {:?}) — run `af install` to upgrade",
                record.capabilities()
            ),
            78,
        ));
    }
    Ok(())
}

fn require_afdesk4_if_used(uses_mode: bool) -> Result<(), (String, u8)> {
    if crate::seams::disabled("relay_capability") || !uses_mode {
        return Ok(());
    }
    if let Some(record) = installed_kit_record() {
        require_afdesk4_for_record(&record)?;
    }
    Ok(())
}

fn require_afdesk4_if_mode(value: &J) -> Result<(), (String, u8)> {
    require_afdesk4_if_used(af_decl::profile::uses_gate_mode(value))
}

pub(crate) fn file_uses_gate_mode(kind: &str, path: &Path) -> bool {
    let Ok(Some(source)) = read_optional(path) else {
        return false;
    };
    let mut cx = Cx::new();
    let src = cx.add(source.label);
    let Ok(node) = yaml::load(&source.bytes, path.to_str().unwrap_or(""), src) else {
        return false;
    };
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let pid = profile::id_from_file_name(file_name);
    let validated = match kind {
        "profile" => profile::validate(&cx, &node, Some(pid)),
        "profile-local" => profile::validate_override(&cx, &node, pid),
        _ => return false,
    };
    validated.is_ok_and(|value| profile::uses_gate_mode(&value))
}

pub(crate) fn profile_arg_uses_gate_mode(cwd: &Path, id: &str, stack: Option<&str>) -> bool {
    let Ok(root) = checkout_root(cwd) else {
        return false;
    };
    resolve_profile(&root, id, stack).is_ok_and(|resolved| resolved.uses_gate_mode)
}

pub(crate) fn start_uses_gate_mode(cwd: &Path, opts: &crate::start::Options) -> bool {
    relay_profile_uses_gate_mode(cwd, Some(opts), None)
}

pub(crate) fn stack_uses_gate_mode(cwd: &Path, verb: &crate::stack_staging::Verb) -> bool {
    relay_profile_uses_gate_mode(cwd, None, Some(verb))
}

pub(crate) fn stack_preview_uses_gate_mode(cwd: &Path) -> bool {
    stack_uses_gate_mode(cwd, &crate::stack_staging::Verb::Check)
}

fn legacy_relay(
    cwd: &Path,
) -> Option<(
    af_git::Location,
    af_install::kitjson::Layout,
    af_install::kitjson::KitRecord,
)> {
    use af_install::kitjson::{self, Installed, Layout};
    let location = af_git::locate(cwd).ok()?;
    let leader = af_install::target::leader_of(&location.common)?;
    let layout = Layout::new(&leader, &location.common);
    let Installed::Present(record) = kitjson::read(&layout) else {
        return None;
    };
    (record.has_capability("afdesk/1") && !record.has_capability("afdesk/4"))
        .then_some((location, layout, record))
}

fn relay_profile_uses_gate_mode(
    cwd: &Path,
    start: Option<&crate::start::Options>,
    stack: Option<&crate::stack_staging::Verb>,
) -> bool {
    use crate::stack_staging::Verb;
    let Some((location, layout, record)) = legacy_relay(cwd) else {
        return false;
    };
    let leader = &layout.leader;
    if let Some(Verb::List { run, .. }) = stack
        && let Some(needs_mode) =
            crate::stack_staging::listed_run_uses_gate_mode(&location, leader, run.as_deref())
    {
        return needs_mode;
    }
    if let Some(Verb::Set { stack, .. }) = stack
        && let (Some(id), Some(profile)) = (stack["id"].as_str(), stack["profile"].as_str())
        && resolve_profile(leader, profile, Some(id)).is_ok_and(|resolved| resolved.uses_gate_mode)
    {
        return true;
    }
    let Ok(decls) = crate::start::declarations_at(leader, &location.common) else {
        return false;
    };
    let top = if start.is_some() {
        &location.top
    } else {
        leader
    };
    if matches!(
        stack,
        Some(
            Verb::Check
                | Verb::Apply { .. }
                | Verb::Confirm { .. }
                | Verb::Set { .. }
                | Verb::Remove { .. }
        )
    ) && crate::start::staged_profile_uses_gate_mode(top, leader, &decls)
    {
        return true;
    }
    let git = std::cell::OnceCell::new();
    let git = || {
        git.get_or_init(|| relay_git(&layout, &record, top))
            .as_ref()
    };
    if let Some(Verb::Confirm {
        select, each_root, ..
    }) = stack
        && let Some(tool) = git()
    {
        let h = crate::stack_staging::Here {
            top: location.top.clone(),
            linked: location.linked,
            leader: leader.clone(),
            common: location.common.clone(),
            tool: tool.clone(),
        };
        if crate::stack_staging::confirm_uses_gate_mode(&h, &decls, select, *each_root) {
            return true;
        }
    }
    let env_profile = std::env::var("AGENT_FLOW_PROFILE").ok();
    crate::start::selected_profile_uses_gate_mode(
        top,
        leader,
        start.and_then(|opts| opts.profile.as_deref()),
        &decls,
        env_profile.as_deref(),
        || crate::start::detect_stacks(top, leader, git()?, &decls).ok(),
    )
}

fn relay_git(
    layout: &af_install::kitjson::Layout,
    record: &af_install::kitjson::KitRecord,
    top: &Path,
) -> Option<PathBuf> {
    if record.moved_from(layout).is_some() {
        return None;
    }
    af_install::launcher::verify_binary(record).ok()?;
    let pinned_git = record.toolchain_path("git")?;
    if std::fs::symlink_metadata(&pinned_git)
        .ok()?
        .file_type()
        .is_symlink()
    {
        return None;
    }
    let git = pinned_git.canonicalize().ok()?;
    let mut roots = af_install::toolchain::registered_worktrees(&layout.common);
    for path in [layout.leader.as_path(), top, &layout.common] {
        roots.push(path.to_path_buf());
        if let Ok(canon) = path.canonicalize() {
            roots.push(canon);
        }
    }
    let excluded = af_install::toolchain::Excluded { roots };
    if excluded.contains(&pinned_git).is_some() || excluded.contains(&git).is_some() {
        return None;
    }
    let meta = std::fs::symlink_metadata(&git).ok()?;
    if !meta.is_file()
        || meta.mode() & 0o111 == 0
        || meta.mode() & 0o022 != 0
        || (!matches!(meta.uid(), 0) && meta.uid() != rustix::process::geteuid().as_raw())
    {
        return None;
    }
    Some(git)
}

pub(crate) fn run_uses_gate_mode(cwd: &Path, select: &crate::lifecycle::Select) -> bool {
    use crate::lifecycle::{Where, refuse_foreign, resolve};
    let check = || {
        let (location, layout, _) = legacy_relay(cwd)?;
        let af_install::kitjson::Layout { leader, common } = layout;
        let leader = leader.canonicalize().unwrap_or(leader);
        let w = Where {
            location,
            leader,
            common,
        };
        let views = crate::runsel::all_quiet(&w.leader, &w.common);
        let run = resolve(&w, &views, select, false).ok()??;
        refuse_foreign(&w, &views, &run).ok()?;
        let records = views.iter().find(|v| v.run == run)?.records.as_deref()?;
        Some(crate::verify::bundle_uses_gate_mode(
            &w.common, &run, records,
        ))
    };
    check().unwrap_or(false)
}

fn records_use_custom_graph(records: &[af_core::ledger::Record]) -> bool {
    records.iter().any(|r| {
        matches!(
            &r.payload,
            af_core::record::Payload::BundlePinned(b) if b.graph.definition.is_some()
        )
    })
}

fn records_use_custom_report_graph(records: &[af_core::ledger::Record]) -> bool {
    records.iter().any(|r| {
        matches!(
            &r.payload,
            af_core::record::Payload::BundlePinned(b)
                if b.graph.definition.as_ref().is_some_and(|def| {
                    af_core::graph::from_value(def).is_ok_and(|g| {
                        af_core::graph::is_report_graph(&af_core::graph::expand(&g))
                    })
                })
        )
    })
}

fn explicit_relay_select(args: &[String]) -> Option<crate::lifecycle::Select> {
    let mut select = crate::lifecycle::Select::default();
    let verb = args.first().map(String::as_str).unwrap_or("");
    if verb == "replay"
        && let Some(run) = args.get(1)
        && !run.starts_with('-')
    {
        select.run = Some(run.clone());
        return Some(select);
    }
    let mut i = 1;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            break;
        }
        if arg == "--run"
            && let Some(v) = args.get(i + 1)
        {
            select.run = Some(v.clone());
            i += 2;
            continue;
        }
        if let Some(v) = arg.strip_prefix("--run=") {
            select.run = Some(v.to_owned());
            i += 1;
            continue;
        }
        if arg == "--worktree"
            && let Some(v) = args.get(i + 1)
        {
            select.worktree = Some(v.clone());
            i += 2;
            continue;
        }
        if let Some(v) = arg.strip_prefix("--worktree=") {
            select.worktree = Some(v.to_owned());
            i += 1;
            continue;
        }
        i += if crate::flag_takes_val(arg) { 2 } else { 1 };
    }
    (select.run.is_some() || select.worktree.is_some()).then_some(select)
}

fn reads_no_run(args: &[String]) -> bool {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    matches!(
        words.as_slice(),
        ["decl" | "composition" | "kit", ..]
            | ["plan" | "handoff", "schema"]
            | ["continue", "--command-schema"]
    )
}

pub(crate) fn relay_needs_afdesk5(cwd: &Path, args: &[String]) -> bool {
    relay_needs_custom_cap(
        cwd,
        args,
        "afdesk/5",
        crate::start::is_custom_composition_start,
        records_use_custom_graph,
    )
}

pub(crate) fn relay_needs_afdesk12(cwd: &Path, args: &[String]) -> bool {
    relay_needs_custom_cap(
        cwd,
        args,
        af_install::kitjson::CUSTOM_REPORT_WORKFLOWS,
        crate::start::is_custom_report_composition_start,
        records_use_custom_report_graph,
    )
}

fn relay_needs_custom_cap(
    cwd: &Path,
    args: &[String],
    cap: &str,
    match_start: fn(&Path, &crate::start::Options) -> bool,
    match_records: fn(&[af_core::ledger::Record]) -> bool,
) -> bool {
    use crate::lifecycle::{Where, refuse_foreign, resolve};
    use af_install::kitjson::{self, Installed, Layout};
    if args.first().map(String::as_str) == Some("start") {
        return crate::start::parse(&args[1..]).is_ok_and(|o| match_start(cwd, &o));
    }
    if reads_no_run(args) {
        return false;
    }
    let check = || {
        let location = af_git::locate(cwd).ok()?;
        let leader = af_install::target::leader_of(&location.common)?;
        let layout = Layout::new(&leader, &location.common);
        let Installed::Present(record) = kitjson::read(&layout) else {
            return None;
        };
        if !record.has_capability("afdesk/1") || record.has_capability(cap) {
            return Some(false);
        }
        let leader = leader.canonicalize().unwrap_or(leader);
        let w = Where {
            location,
            leader,
            common: layout.common,
        };
        let views = crate::runsel::all_quiet(&w.leader, &w.common);
        let select = explicit_relay_select(args).unwrap_or_default();
        let multi_run_verb = matches!(
            args.first().map(String::as_str),
            Some("status" | "doctor" | "gc" | "fsck" | "cost" | "retro")
        ) && select.run.is_none()
            && select.worktree.is_none();
        if !multi_run_verb
            && let Ok(Some(run)) = resolve(&w, &views, &select, false)
            && refuse_foreign(&w, &views, &run).is_ok()
            && let Some(records) = views
                .iter()
                .find(|v| v.run == run)
                .and_then(|v| v.records.as_deref())
        {
            return Some(match_records(records));
        }
        Some(
            views
                .iter()
                .filter(|v| multi_run_verb || v.active)
                .filter_map(|v| v.records.as_deref())
                .any(match_records),
        )
    };
    check().unwrap_or(false)
}

pub(crate) fn stacks_use_gate_mode(cwd: &Path) -> bool {
    let mut uses_mode = false;
    let _ = stacks_at(cwd, &mut uses_mode);
    uses_mode
}

fn line(value: &J) -> String {
    let mut text = serde_json::to_string(value).expect("output serialises");
    text.push('\n');
    text
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, DeclError> {
    match read_optional(path)? {
        Some(source) => Ok(source.bytes),
        None => Err(DeclError::file(&path.display().to_string(), "no such file")),
    }
}

fn reject_symlink_component(cur: &Path) -> Result<Option<std::fs::Metadata>, DeclError> {
    match std::fs::symlink_metadata(cur) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if std::fs::metadata(cur).is_err() {
                Err(DeclError::file(
                    &cur.display().to_string(),
                    "dangling symlink (its target does not exist)",
                ))
            } else {
                Err(DeclError::file(
                    &cur.display().to_string(),
                    "is a symbolic link (not followed)",
                ))
            }
        }
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(DeclError::file(
            &cur.display().to_string(),
            format_args!("cannot inspect: {e}"),
        )),
    }
}

fn read_nofollow_file(path: &Path, label: &str) -> Result<Source, DeclError> {
    use rustix::fs::{Mode, OFlags};

    let fd = match rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::LOOP) => {
            return Err(DeclError::file(label, "is a symbolic link (not followed)"));
        }
        Err(e) => return Err(DeclError::file(label, format_args!("cannot read: {e}"))),
    };
    let mut file = std::fs::File::from(fd);
    let meta = file
        .metadata()
        .map_err(|e| DeclError::file(label, format_args!("cannot read: {e}")))?;
    if !meta.is_file() {
        return Err(DeclError::file(label, "not a regular file"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| DeclError::file(label, format_args!("cannot read: {e}")))?;
    Ok(Source {
        label: label.to_owned(),
        bytes,
    })
}

pub(crate) fn read_optional_under_capped(
    anchor: &Path,
    rel: &Path,
    max_bytes: usize,
) -> Result<Option<Source>, DeclError> {
    use rustix::fs::{FileType, Mode, OFlags, fstat, open, openat};
    let label = anchor.join(rel).display().to_string();
    let comps: Vec<&std::ffi::OsStr> = rel
        .components()
        .map(|comp| match comp {
            Component::Normal(part) => Ok(part),
            _ => Err(DeclError::file(&label, "invalid relative declaration path")),
        })
        .collect::<Result<_, _>>()?;
    let Some((leaf, dirs)) = comps.split_last() else {
        return Ok(None);
    };
    let mut dir = match open(
        anchor,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => {
            return Err(DeclError::file(
                &label,
                format_args!("cannot open anchor: {e}"),
            ));
        }
    };
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    for part in dirs {
        match openat(&dir, *part, dir_flags, Mode::empty()) {
            Ok(next) => dir = next,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR) => {
                return Err(DeclError::file(
                    &label,
                    "path component is a symbolic link or not a directory (not followed)",
                ));
            }
            Err(e) => return Err(DeclError::file(&label, format_args!("cannot read: {e}"))),
        }
    }
    let fd = match openat(
        &dir,
        *leaf,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(rustix::io::Errno::LOOP) => {
            return Err(DeclError::file(&label, "is a symbolic link (not followed)"));
        }
        Err(e) => return Err(DeclError::file(&label, format_args!("cannot read: {e}"))),
    };
    let stat = fstat(&fd).map_err(|e| DeclError::file(&label, format_args!("cannot read: {e}")))?;
    if !FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err(DeclError::file(&label, "not a regular file"));
    }
    if u64::try_from(stat.st_size).is_ok_and(|sz| sz > max_bytes as u64) {
        return Err(DeclError::file(
            &label,
            format_args!("exceeds maximum size of {max_bytes} bytes"),
        ));
    }
    let file = std::fs::File::from(fd);
    let mut bytes = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| DeclError::file(&label, format_args!("cannot read: {e}")))?;
    if bytes.len() > max_bytes {
        return Err(DeclError::file(
            &label,
            format_args!("exceeds maximum size of {max_bytes} bytes"),
        ));
    }
    Ok(Some(Source { label, bytes }))
}

pub(crate) fn read_optional_under(anchor: &Path, rel: &Path) -> Result<Option<Source>, DeclError> {
    let label = anchor.join(rel).display().to_string();
    let comps: Vec<Component<'_>> = rel.components().collect();
    let mut cur = anchor.to_path_buf();
    for (idx, comp) in comps.iter().enumerate() {
        let Component::Normal(part) = comp else {
            return Err(DeclError::file(&label, "invalid relative declaration path"));
        };
        cur.push(part);
        let Some(meta) = reject_symlink_component(&cur)? else {
            return Ok(None);
        };
        let last = idx + 1 == comps.len();
        if last {
            if !meta.is_file() {
                return Err(DeclError::file(&label, "not a regular file"));
            }
            return read_nofollow_file(&cur, &label).map(Some);
        }
        if !meta.is_dir() {
            return Err(DeclError::file(
                &cur.display().to_string(),
                "cannot read: not a directory",
            ));
        }
    }
    Ok(None)
}

pub(crate) fn read_optional(path: &Path) -> Result<Option<Source>, DeclError> {
    let label = path.display().to_string();
    if path.is_relative() {
        return read_optional_under(Path::new("."), path);
    }
    match reject_symlink_component(path)? {
        Some(meta) if !meta.is_file() => Err(DeclError::file(&label, "not a regular file")),
        Some(_) => read_nofollow_file(path, &label).map(Some),
        None => {
            for ancestor in path.ancestors() {
                let link =
                    std::fs::symlink_metadata(ancestor).is_ok_and(|m| m.file_type().is_symlink());
                if link && std::fs::metadata(ancestor).is_err() {
                    return Err(DeclError::file(
                        &ancestor.display().to_string(),
                        "dangling symlink (its target does not exist)",
                    ));
                }
            }
            Ok(None)
        }
    }
}

fn check(kind: &str, path: &str) -> Outcome {
    let file = Path::new(path);
    let bytes = read_bytes(file).map_err(refused)?;
    if kind == "composition" {
        // §10.5 error format on stdout; rc 2 when there is any finding.
        let limits = af_decl::policy::kit_defaults();
        let (exp, findings) =
            crate::compose::check_declared(&bytes, path, Some(&limits)).map_err(|e| (e, 2))?;
        let mut out = json!({"kind": kind, "path": path, "digest": af_decl::sha256_hex(&bytes)});
        let report = crate::compose::report(&exp, &findings, Some(&limits));
        for (k, v) in report.as_object().into_iter().flatten() {
            out[k] = v.clone();
        }
        return Ok((line(&out), if findings.is_empty() { 0 } else { 2 }));
    }
    let mut cx = Cx::new();
    let src = cx.add(path);
    let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let mut out = json!({"kind": kind, "path": path, "digest": af_decl::sha256_hex(&bytes)});
    let mut value = match kind {
        "conformance" => {
            af_decl::conformance::parse(&bytes, path)
                .map_err(refused)?
                .json
        }
        "skills-staging" | "stacks-staging" => {
            let which = if kind == "skills-staging" {
                Kind::Skills
            } else {
                Kind::Stacks
            };
            let staging = staging::parse(which, &bytes, path).map_err(refused)?;
            J::Array(staging.entries)
        }
        _ => {
            let node = yaml::load(&bytes, path, src).map_err(refused)?;
            match kind {
                "profile" => {
                    profile::validate(&cx, &node, Some(profile::id_from_file_name(file_name)))
                        .map_err(refused)?
                }
                "profile-local" => {
                    profile::validate_override(&cx, &node, profile::id_from_file_name(file_name))
                        .map_err(refused)?
                }
                "team" => {
                    let t = team::validate(&cx, &node).map_err(refused)?;
                    out["normalized"] = team::report(&t);
                    t.json
                }
                "skills-local" => af_decl::skills::local(&cx, &node).map_err(refused)?,
                "stacks-local" => {
                    let local = stacks::local(&cx, &node).map_err(refused)?;
                    out["normalized"] = local.to_json();
                    node.to_json()
                }
                _ => node.to_json(),
            }
        }
    };
    if matches!(kind, "profile" | "profile-local") {
        require_afdesk4_if_mode(&value)?;
        redact_profile_observe_ids(&mut value);
    }
    if matches!(kind, "skills-staging" | "stacks-staging") {
        out["value"] = json!({"schema": 1, "entries": value});
    } else {
        out["value"] = value;
    }
    let warnings = cx.warnings();
    if !warnings.is_empty() {
        for w in &warnings {
            eprintln!("af: warning: {w}");
        }
        out["warnings"] = json!(warnings);
    }
    Ok((line(&out), 0))
}

fn redact_profile_observe_ids(profile: &mut J) {
    redact_observe_ids(profile);
    for variant in profile
        .get_mut("gate_variants")
        .and_then(J::as_array_mut)
        .into_iter()
        .flatten()
    {
        redact_observe_ids(variant);
    }
}

fn redact_observe_ids(profile: &mut J) {
    for gate in profile
        .get_mut("gates")
        .and_then(J::as_array_mut)
        .into_iter()
        .flatten()
    {
        if gate["mode"] == "observe"
            && let Some(id) = gate["id"].as_str()
        {
            let display = profile::gate_display_id(id, true);
            if display != id {
                gate["id"] = J::from(display);
            }
        }
    }
}

/// The checkout that holds the working directory: the nearest ancestor with
/// a `.git` entry.
fn checkout_root(cwd: &Path) -> Result<PathBuf, (String, u8)> {
    cwd.ancestors()
        .find(|dir| std::fs::symlink_metadata(dir.join(".git")).is_ok())
        .map(Path::to_path_buf)
        .ok_or_else(|| ("not inside a git checkout".to_owned(), 2))
}

fn cwd() -> Result<PathBuf, (String, u8)> {
    std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))
}

/// The files profile `id` resolves from: `(catalog, project, local,
/// stack_local)` (design §32.7).
pub(crate) type ProfileSources = (
    Option<Source>,
    Option<Source>,
    Option<Source>,
    Option<Source>,
);

pub(crate) fn profile_sources(
    root: &Path,
    id: &str,
    stack: Option<&str>,
) -> Result<ProfileSources, DeclError> {
    if !is_name(id) {
        return Err(DeclError::bare(profile::no_such_profile(id)));
    }
    let catalog = af_install::asset_bytes(&format!("profiles/{id}.yaml")).map(|bytes| Source {
        label: format!("kit:profiles/{id}.yaml"),
        bytes: bytes.to_vec(),
    });
    let project = read_optional_under(
        root,
        &PathBuf::from(format!(".agent-flow/profiles/{id}.yaml")),
    )?;
    let local = read_optional_under(
        root,
        &PathBuf::from(format!(".agent-flow/profiles/{id}.local.yaml")),
    )?;
    let stack_local = match stack {
        Some(s) if is_name(s) => read_optional_under(
            root,
            &PathBuf::from(format!(".agent-flow/profiles/{id}@{s}.local.yaml")),
        )?,
        Some(s) => return Err(DeclError::bare(format_args!("'{s}' is not a stack id"))),
        None => None,
    };
    Ok((catalog, project, local, stack_local))
}

pub(crate) fn resolve_profile(
    root: &Path,
    id: &str,
    stack: Option<&str>,
) -> Result<Resolved, DeclError> {
    let (catalog, project, local, stack_local) = profile_sources(root, id, stack)?;
    profile::resolve(id, catalog, project, local, stack_local)
}

fn source_json(source: Option<&Source>) -> J {
    source.map_or(
        J::Null,
        |s| json!({"label": s.label, "text": String::from_utf8_lossy(&s.bytes)}),
    )
}

fn source_of(value: &J) -> Option<Source> {
    Some(Source {
        label: value.get("label")?.as_str()?.to_owned(),
        bytes: value.get("text")?.as_str()?.as_bytes().to_vec(),
    })
}

/// The run's bundle copy of a pinned profile (design §9 "pin된 profile의
/// gate"): the exact bytes `start` resolved, so `continue` re-resolves the
/// same profile without reading the leader again.
pub(crate) fn profile_copy(sources: &ProfileSources) -> J {
    let (catalog, project, local, stack_local) = sources;
    json!({
        "base": source_json(project.as_ref().or(catalog.as_ref())),
        "local": source_json(local.as_ref()),
        "stack_local": source_json(stack_local.as_ref()),
    })
}

/// Re-resolve a bundle copy written by [`profile_copy`].
pub(crate) fn resolve_copy(id: &str, copy: &J) -> Result<Resolved, DeclError> {
    let base = source_of(&copy["base"]);
    profile::resolve(
        id,
        None,
        base,
        source_of(&copy["local"]),
        source_of(&copy["stack_local"]),
    )
}

fn profile_view(id: &str, stack: Option<&str>) -> Outcome {
    let root = checkout_root(&cwd()?)?;
    let mut r = resolve_profile(&root, id, stack).map_err(refused)?;
    require_afdesk4_if_used(r.uses_gate_mode)?;
    redact_profile_observe_ids(&mut r.profile);
    let out = json!({
        "id": r.id,
        "source": r.source,
        "path": r.path,
        "digest": r.digest,
        "overrides": r.overrides,
        "local_override_digest": r.local_override_digest,
        "profile": r.profile,
    });
    Ok((line(&out), 0))
}

/// One stack checked against the checkout: profile exists, no symlink
/// component in `root`/`provision_root`. Returns its profile resolution.
fn lookup(cx: &Cx, root: &Path, s: &Stack) -> Result<Resolved, DeclError> {
    for key in ["root", "provision_root"] {
        let value = if key == "root" {
            &s.root
        } else {
            &s.provision_root
        };
        for prefix in stacks::prefixes(value) {
            match std::fs::symlink_metadata(root.join(prefix)) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    let (node, path) = s.field(key);
                    return Err(cx.err(
                        node,
                        &path,
                        format_args!("'{value}' has a symlink component '{prefix}'"),
                    ));
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => {
                    let (node, path) = s.field(key);
                    return Err(cx.err(
                        node,
                        &path,
                        format_args!("'{value}': cannot inspect '{prefix}': {e}"),
                    ));
                }
            }
        }
    }
    resolve_profile(root, &s.profile, Some(&s.id)).map_err(|e| {
        if e.file.is_empty() {
            let (node, path) = s.field("profile");
            cx.err(node, &path, e.message)
        } else {
            e
        }
    })
}

fn stacks_view() -> Outcome {
    let mut uses_mode = false;
    let out = stacks_at(&cwd()?, &mut uses_mode);
    require_afdesk4_if_used(uses_mode)?;
    Ok((line(&out?), 0))
}

fn stacks_at(cwd: &Path, uses_mode: &mut bool) -> Result<J, (String, u8)> {
    let root = checkout_root(cwd)?;
    let common = af_git::common_dir(cwd).map_err(|e| (e.to_string(), 2))?;
    let mut cx = Cx::new();
    let load = |cx: &mut Cx, rel: &str| -> Result<Option<yaml::Node>, DeclError> {
        let Some(source) = read_optional_under(&root, Path::new(rel))? else {
            return Ok(None);
        };
        let src = cx.add(source.label.clone());
        yaml::load(&source.bytes, &source.label, src).map(Some)
    };
    let team_node = load(&mut cx, ".agent-flow/team.yaml").map_err(refused)?;
    let local_node = load(&mut cx, ".agent-flow/stacks.local.yaml").map_err(refused)?;
    let team = match &team_node {
        Some(n) => Some(team::validate(&cx, n).map_err(refused)?),
        None => None,
    };
    let local: Option<LocalStacks> = match &local_node {
        Some(n) => Some(stacks::local(&cx, n).map_err(refused)?),
        None => None,
    };
    let staging = staging::read(&common, Kind::Stacks).map_err(refused)?;

    let declared = team.as_ref().and_then(|t| t.stacks.clone());
    let allow: Vec<String> = team
        .as_ref()
        .map(|t| t.envelope.allow_override.clone())
        .unwrap_or_default();
    let (final_stacks, local_applied, ignored) = match (&declared, &local) {
        (Some(base), Some(l)) if allow.iter().any(|a| a == "local") => {
            (stacks::merge(&cx, base, l).map_err(refused)?, true, vec![])
        }
        (Some(base), Some(_)) => (base.clone(), false, vec!["local"]),
        (Some(base), None) => (base.clone(), false, vec![]),
        (None, Some(l)) => (stacks::merge(&cx, &[], l).map_err(refused)?, true, vec![]),
        (None, None) => (Vec::new(), false, vec![]),
    };
    // One resolution per stack: what was checked is what is reported.
    let mut resolved = Vec::new();
    let mut lookup_error = None;
    stacks::check_set(&cx, &final_stacks, &mut |s| {
        let r = match lookup(&cx, &root, s) {
            Ok(r) => r,
            Err(e) => {
                lookup_error.get_or_insert(e);
                return Ok(());
            }
        };
        *uses_mode |= r.uses_gate_mode;
        let mut entry = s.to_json();
        entry["digest"] = J::from(r.digest);
        entry["local_override_digest"] = json!(r.local_override_digest);
        resolved.push(entry);
        Ok(())
    })
    .map_err(refused)?;
    if let Some(error) = lookup_error {
        return Err(refused(error));
    }
    let digest = stacks::declaration_digest(
        declared.as_deref().map(|d| (d, allow.as_slice())),
        local.as_ref(),
        &staging.entries,
    );
    let out = json!({
        "team": declared.as_ref().map(|d| d.iter().map(Stack::to_json).collect::<Vec<_>>()),
        "local": local.as_ref().map(LocalStacks::to_json),
        "local_applied": local_applied,
        "ignored_overrides": ignored,
        "stacks": resolved,
        "staging_entries": staging.entries.len(),
        "declaration_digest": digest,
    });
    Ok(out)
}

pub fn run(command: &DeclCommand) -> Outcome {
    match command {
        DeclCommand::Check { kind, path } => check(kind, path),
        DeclCommand::Profile { id, stack } => profile_view(id, stack.as_deref()),
        DeclCommand::Stacks => stacks_view(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_afdesk4_rejects_kit_without_capability() {
        let value: serde_json::Map<String, J> =
            serde_json::from_value(json!({"kit": {"capabilities": ["afdesk/1"]}})).unwrap();
        let old_record = af_install::kitjson::KitRecord { value };
        let err = require_afdesk4_for_record(&old_record).unwrap_err();
        assert_eq!(err.1, 78);
        assert!(err.0.contains("kit_too_old"));

        let new_value: serde_json::Map<String, J> =
            serde_json::from_value(json!({"kit": {"capabilities": ["afdesk/1", "afdesk/4"]}}))
                .unwrap();
        let new_record = af_install::kitjson::KitRecord { value: new_value };
        assert!(require_afdesk4_for_record(&new_record).is_ok());
    }

    #[test]
    fn overridden_base_mode_is_still_detected_by_decl_prechecks() {
        let root = std::env::temp_dir().join(format!("af-decl-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let common = root.join(".git");
        std::fs::create_dir_all(common.join("objects")).unwrap();
        std::fs::write(common.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let profiles = root.join(".agent-flow").join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        std::fs::write(
            profiles.join("python.yaml"),
            "id: python\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: obs\n    command: [python3, -c, pass]\n    mode: observe\n",
        )
        .unwrap();
        std::fs::write(
            profiles.join("python@default.local.yaml"),
            "gates:\n  - id: unit\n    command: [pytest]\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".agent-flow").join("team.yaml"),
            "schema: 1\nprofile: python\n",
        )
        .unwrap();

        assert!(profile_arg_uses_gate_mode(&root, "python", Some("default")));
        assert!(stacks_use_gate_mode(&root));

        std::fs::write(
            root.join(".agent-flow").join("team.yaml"),
            "schema: 1\nprofile: python\npolicy_envelope:\n  stacks:\n    allow_override: [local]\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".agent-flow").join("stacks.local.yaml"),
            "remove: [default]\n",
        )
        .unwrap();
        assert!(!stacks_use_gate_mode(&root));

        std::fs::write(
            root.join(".agent-flow").join("team.yaml"),
            "schema: 1\nstacks:\n  - {id: default, profile: python, root: .}\n",
        )
        .unwrap();
        assert!(stacks_use_gate_mode(&root));

        std::fs::remove_dir_all(&root).unwrap();
    }
}
