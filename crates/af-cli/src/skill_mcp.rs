use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};

use af_core::ledger::sha256_hex;
use af_core::record::Payload;
use rustix::fs::{FileType, Mode, OFlags, fstat, open, openat};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::store::RunDir;
use crate::{VERSION, lifecycle, principal, runsel};

const MANIFEST_MAX_BYTES: usize = 1024 * 1024;
const SKILL_TOTAL_MAX_BYTES: usize = 16 * 1024 * 1024;
const SKILL_MAX_FILES: usize = 512;
const URI_MAX_BYTES: usize = 2048;
const PROTOCOL_2026: &str = "2026-07-28";
const PROTOCOL_FALLBACK: &str = "2025-03-26";
const TTL_MS: u64 = 300_000;
const INSTRUCTIONS_NUDGE: &str = "Pinned session skills are available on demand. Call skills_list (or SEP-2640 skills/list) to inspect skill descriptions and skills_get (or resources/read) only when a task matches a skill.";
const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const FILE_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);

#[derive(Debug, PartialEq, Eq)]
pub enum SourceMode {
    Run(String),
    Worktree(String),
    PinManifest(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Opts {
    pub source: SourceMode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinManifest {
    schema: u64,
    skills: Vec<PinManifestSkill>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinManifestSkill {
    name: String,
    #[serde(default)]
    description: String,
    sha256: String,
    path: String,
    #[serde(default)]
    mandatory: bool,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    frontmatter: Option<Map<String, Value>>,
    #[serde(default)]
    files: Vec<PinManifestFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinManifestFile {
    rel: String,
    path: String,
    sha256: String,
    #[serde(default)]
    bytes: Option<u64>,
}

#[derive(Clone, Debug)]
enum EntrySource {
    RunBundle {
        subdir: String,
        filename: String,
    },
    ManifestPath {
        skill_root: Option<PathBuf>,
        rel_from_root: Option<PathBuf>,
        abs_path: PathBuf,
    },
}

#[derive(Clone, Debug)]
struct PinnedEntry {
    rel: String,
    sha256: String,
    expected_bytes: Option<u64>,
    source: EntrySource,
}

#[derive(Clone, Debug)]
struct PinnedSkill {
    name: String,
    description: String,
    mandatory: bool,
    sha256: String,
    bytes: Option<u64>,
    frontmatter: Map<String, Value>,
    files: BTreeMap<String, PinnedEntry>,
}

struct Catalog {
    run_dir: Option<RunDir>,
    skills: BTreeMap<String, PinnedSkill>,
}

struct SessionState {
    protocol_version: String,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            protocol_version: PROTOCOL_FALLBACK.to_owned(),
        }
    }
}

impl SessionState {
    fn is_sep_2026(&self) -> bool {
        self.protocol_version.as_str() >= PROTOCOL_2026
    }
}

#[derive(Debug)]
struct RpcErr {
    code: i64,
    message: String,
}

impl RpcErr {
    fn new(code: i64, msg: impl Into<String>) -> Self {
        Self {
            code,
            message: sanitize_error_text(&msg.into()),
        }
    }

    fn invalid_request(msg: impl Into<String>) -> Self {
        Self::new(-32600, msg)
    }

    fn method_not_found(method: &str) -> Self {
        Self::new(-32601, format!("method not found: {method}"))
    }

    fn invalid_params(msg: impl Into<String>) -> Self {
        Self::new(-32602, msg)
    }

    fn resource_error(msg: impl Into<String>) -> Self {
        Self::new(-32002, msg)
    }
}

fn err2(msg: impl Into<String>) -> (String, u8) {
    (msg.into(), 2)
}

fn sha_err(skill_name: &str, rel: &str) -> RpcErr {
    RpcErr::resource_error(format!(
        "sha256 mismatch or unreadable pinned file for {skill_name}/{rel}"
    ))
}

fn sanitize_error_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .collect()
}

pub fn parse(args: &[String]) -> Result<Opts, String> {
    let mut source: Option<SourceMode> = None;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let next = match flag.as_str() {
            "--run" => {
                let id = it.next().ok_or_else(|| "--run needs a UUIDv7".to_owned())?;
                if !runsel::is_uuidv7(id) {
                    return Err(format!("--run takes a full UUIDv7, got {id:?}"));
                }
                SourceMode::Run(id.clone())
            }
            "--worktree" => {
                let ws = it
                    .next()
                    .ok_or_else(|| "--worktree needs a worktree name or path".to_owned())?;
                if ws.is_empty() {
                    return Err("--worktree cannot be empty".to_owned());
                }
                SourceMode::Worktree(ws.clone())
            }
            "--pin-manifest" => {
                let path = it
                    .next()
                    .ok_or_else(|| "--pin-manifest needs a file path".to_owned())?;
                if path.is_empty() {
                    return Err("--pin-manifest cannot be empty".to_owned());
                }
                SourceMode::PinManifest(path.clone())
            }
            other => return Err(format!("unexpected argument {other:?}")),
        };
        if source.replace(next).is_some() {
            return Err("specify only one of --run, --worktree, or --pin-manifest".to_owned());
        }
    }
    let source = source.ok_or_else(|| {
        "mcp needs --run <uuidv7>, --worktree <int-<run>|path>, or --pin-manifest <path>".to_owned()
    })?;
    Ok(Opts { source })
}

fn is_kebab_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_hex_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validate_rel_path(rel: &str) -> Result<(), String> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
        || rel
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!("unsafe relative skill file path {rel:?}"));
    }
    Ok(())
}

fn validate_abs_file_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty()
        || !raw.starts_with('/')
        || raw.contains('\\')
        || raw.contains('\0')
        || raw
            .split('/')
            .skip(1)
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!("manifest path must be safe absolute file: {raw:?}"));
    }
    let path = PathBuf::from(raw);
    if !path.is_absolute()
        || path.file_name().is_none()
        || path.parent().is_none()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(format!("manifest path is invalid: {raw:?}"));
    }
    Ok(path)
}

fn scope_refusal(
    cls: principal::ScopeClass,
    detail: Option<&str>,
    verb: &str,
    run: Option<&str>,
) -> (String, u8) {
    let msg = match cls {
        principal::ScopeClass::RoleScope => {
            format!("forbidden_role: `{verb}` is forbidden inside a role scope (CONTRACTS.md §5.3)")
        }
        principal::ScopeClass::StartScope => {
            format!(
                "forbidden_in_leaf: `{verb}` is forbidden inside a start scope (CONTRACTS.md §5.3)"
            )
        }
        principal::ScopeClass::Error => {
            let reason =
                detail.unwrap_or("missing/corrupt scope.json or unreadable /proc/self/cgroup");
            format!(
                "forbidden_in_leaf: scope classification failed ({reason}) — failing closed for `{verb}` (CONTRACTS.md §5.3)"
            )
        }
        principal::ScopeClass::WorkerLeaf | principal::ScopeClass::ControlOrTaskLeaf => match run {
            Some(r) => format!(
                "forbidden_in_leaf: `{verb}` cannot target foreign or unowned run {r} (CONTRACTS.md §5.3)"
            ),
            None => format!(
                "forbidden_in_leaf: `{verb}` is allowed only outside af scopes (CONTRACTS.md §5.3)"
            ),
        },
        principal::ScopeClass::Outside => {
            format!("forbidden_in_leaf: `{verb}` unowned scope (CONTRACTS.md §5.3)")
        }
    };
    err2(msg)
}

fn check_run_scope(common: &Path, run: &str) -> Result<(), (String, u8)> {
    let (cls, owner, detail) = principal::classify_scope_with_owner(Some(common), Some(run));
    match cls {
        principal::ScopeClass::Outside => Ok(()),
        principal::ScopeClass::WorkerLeaf | principal::ScopeClass::ControlOrTaskLeaf if matches!(&owner, principal::CallerScope::Run(r) if r == run) => {
            Ok(())
        }
        _ => Err(scope_refusal(
            cls,
            detail.as_deref(),
            "skill mcp",
            Some(run),
        )),
    }
}

fn check_pin_manifest_scope() -> Result<(), (String, u8)> {
    let common = std::env::current_dir()
        .ok()
        .and_then(|d| af_git::common_dir(&d).ok());
    let (cls, owner, detail) = principal::classify_scope_with_owner(common.as_deref(), None);
    if cls == principal::ScopeClass::Outside && owner == principal::CallerScope::Outside {
        Ok(())
    } else {
        Err(scope_refusal(
            cls,
            detail.as_deref(),
            "skill mcp --pin-manifest",
            None,
        ))
    }
}

fn normalize_one_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_yaml_fence(text: &str) -> Option<String> {
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = trimmed.lines();
    if lines.next()?.trim_end_matches('\r') != "---" {
        return None;
    }
    let mut block = Vec::new();
    for line in lines {
        let clean = line.trim_end_matches('\r');
        if clean == "---" || clean == "..." {
            return Some(block.join("\n"));
        }
        block.push(clean);
    }
    None
}

fn parse_verbatim_frontmatter(
    text: &str,
    expected_name: &str,
    fallback_desc: &str,
) -> Result<(Map<String, Value>, String), String> {
    let mut map = if let Some(yaml_body) = extract_yaml_fence(text)
        && !yaml_body.trim().is_empty()
        && let Ok(node) = af_decl::yaml::load(yaml_body.as_bytes(), "SKILL.md", 0)
        && let Value::Object(m) = node.to_json()
    {
        m
    } else if let Ok(Some(fm)) = af_install::frontmatter::parse_frontmatter(text) {
        let mut m = Map::new();
        for key in fm.keys() {
            if let Some(list) = fm.list(key) {
                m.insert(
                    key.to_owned(),
                    Value::Array(list.into_iter().map(Value::String).collect()),
                );
            } else if let Some(val) = fm.get(key) {
                m.insert(key.to_owned(), Value::String(val.to_owned()));
            }
        }
        m
    } else {
        Map::new()
    };

    if let Some(fm_name) = map.get("name").and_then(Value::as_str)
        && fm_name != expected_name
    {
        return Err(format!(
            "frontmatter name {fm_name:?} does not match pinned skill name {expected_name:?}"
        ));
    }
    map.entry("name".to_owned())
        .or_insert_with(|| Value::String(expected_name.to_owned()));
    let desc = map
        .get("description")
        .and_then(Value::as_str)
        .map(normalize_one_line)
        .unwrap_or_else(|| normalize_one_line(fallback_desc));
    Ok((map, desc))
}

fn fallback_frontmatter(name: &str, desc: &str) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("name".to_owned(), Value::String(name.to_owned()));
    map.insert("description".to_owned(), Value::String(desc.to_owned()));
    map
}

fn enforce_skill_caps(
    files: &BTreeMap<String, PinnedEntry>,
    skill_name: &str,
) -> Result<(), (String, u8)> {
    if files.len() > SKILL_MAX_FILES {
        return Err(err2(format!(
            "skill {skill_name:?} exceeds {SKILL_MAX_FILES} pinned files"
        )));
    }
    let total: u64 = files
        .values()
        .filter_map(|e| e.expected_bytes)
        .fold(0u64, u64::saturating_add);
    if total > SKILL_TOTAL_MAX_BYTES as u64 {
        return Err(err2(format!(
            "skill {skill_name:?} exceeds {SKILL_TOTAL_MAX_BYTES} bytes total"
        )));
    }
    Ok(())
}

fn load_run_catalog(
    run_arg: Option<&str>,
    worktree_arg: Option<&str>,
) -> Result<Catalog, (String, u8)> {
    let w = lifecycle::here()?;
    let views = runsel::all_quiet(&w.leader, &w.common);
    let sel = lifecycle::Select {
        run: run_arg.map(str::to_owned),
        worktree: worktree_arg.map(str::to_owned),
    };
    let run =
        lifecycle::resolve(&w, &views, &sel, true)?.ok_or_else(|| err2("missing run selector"))?;
    check_run_scope(&w.common, &run)?;
    lifecycle::refuse_foreign(&w, &views, &run)?;
    let dir = lifecycle::open_run(&w.common, &run)?;
    let bytes = dir
        .read_ledger_quiet()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let read = af_core::read(&bytes, &run);
    if let Some(err) = &read.error {
        return Err(err2(format!("run {run}: ledger unreadable ({err:?})")));
    }
    let bundle = read
        .ledger
        .records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::BundlePinned(b) => Some(b),
            _ => None,
        })
        .ok_or_else(|| err2(format!("run {run} pinned no bundle")))?;

    let mut skills = BTreeMap::new();
    for (name, pin) in &bundle.skills {
        if !is_kebab_skill_name(name) || !is_hex_sha256(&pin.sha256) {
            return Err(err2(format!("run {run}: invalid pinned skill {name:?}")));
        }
        let skill_filename = format!("skill-{name}.md");
        let (frontmatter, description) = match dir.read_in("bundle", &skill_filename) {
            Ok(Some(raw)) if raw.len() as u64 == pin.bytes && sha256_hex(&raw) == pin.sha256 => {
                match String::from_utf8(raw) {
                    Ok(text) => parse_verbatim_frontmatter(&text, name, "")
                        .map_err(|e| err2(format!("run {run}: skill {name}: {e}")))?,
                    Err(_) => (fallback_frontmatter(name, ""), String::new()),
                }
            }
            _ => (fallback_frontmatter(name, ""), String::new()),
        };
        let mut files = BTreeMap::new();
        files.insert(
            "SKILL.md".to_owned(),
            PinnedEntry {
                rel: "SKILL.md".to_owned(),
                sha256: pin.sha256.clone(),
                expected_bytes: Some(pin.bytes),
                source: EntrySource::RunBundle {
                    subdir: "bundle".to_owned(),
                    filename: skill_filename,
                },
            },
        );
        for (k, inj) in pin.inject.iter().enumerate() {
            if validate_rel_path(&inj.path).is_err() || !is_hex_sha256(&inj.sha256) {
                return Err(err2(format!(
                    "run {run}: invalid pinned inject {:?} for {name:?}",
                    inj.path
                )));
            }
            files.insert(
                inj.path.clone(),
                PinnedEntry {
                    rel: inj.path.clone(),
                    sha256: inj.sha256.clone(),
                    expected_bytes: Some(inj.bytes),
                    source: EntrySource::RunBundle {
                        subdir: "bundle".to_owned(),
                        filename: crate::interp::inject_copy(name, k),
                    },
                },
            );
        }
        for file in &pin.files {
            if validate_rel_path(&file.path).is_err() || !is_hex_sha256(&file.sha256) {
                return Err(err2(format!(
                    "run {run}: invalid companion {:?} for {name:?}",
                    file.path
                )));
            }
            if !files.contains_key(&file.path) {
                let base = format!("bundle/skills/{name}");
                let (subdir, filename) = match file.path.rsplit_once('/') {
                    Some((d, f)) => (format!("{base}/{d}"), f.to_owned()),
                    None => (base, file.path.clone()),
                };
                files.insert(
                    file.path.clone(),
                    PinnedEntry {
                        rel: file.path.clone(),
                        sha256: file.sha256.clone(),
                        expected_bytes: Some(file.bytes),
                        source: EntrySource::RunBundle { subdir, filename },
                    },
                );
            }
        }
        enforce_skill_caps(&files, name)?;
        skills.insert(
            name.clone(),
            PinnedSkill {
                name: name.clone(),
                description,
                mandatory: pin.required_read || pin.locked,
                sha256: pin.sha256.clone(),
                bytes: Some(pin.bytes),
                frontmatter,
                files,
            },
        );
    }
    Ok(Catalog {
        run_dir: Some(dir),
        skills,
    })
}

fn read_fd_bounded(fd: OwnedFd, max_bytes: usize, label: &str) -> io::Result<Vec<u8>> {
    let st = fstat(&fd)?;
    if !FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{label} is not a regular file"),
        ));
    }
    if u64::try_from(st.st_size).unwrap_or(u64::MAX) > max_bytes as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{label} exceeds {max_bytes} bytes"),
        ));
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{label} exceeds {max_bytes} bytes"),
        ));
    }
    Ok(bytes)
}

fn open_dir_nofollow(path: &Path) -> io::Result<OwnedFd> {
    open(path, DIR_FLAGS, Mode::empty()).map_err(|e| match e {
        rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR => io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is a symlink or not a directory", path.display()),
        ),
        other => other.into(),
    })
}

fn walk_rel_parent(root: &Path, rel: &Path) -> io::Result<(OwnedFd, String)> {
    let mut dir = open_dir_nofollow(root)?;
    let mut comps = rel.components().peekable();
    while let Some(comp) = comps.next() {
        let Component::Normal(part) = comp else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsafe path component",
            ));
        };
        let part_str = part
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "non-UTF-8 path"))?;
        if comps.peek().is_none() {
            return Ok((dir, part_str.to_owned()));
        }
        dir = openat(&dir, part, DIR_FLAGS, Mode::empty()).map_err(|e| match e {
            rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR => io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{part_str} is a symlink or not a directory"),
            ),
            other => other.into(),
        })?;
    }
    Err(io::Error::new(io::ErrorKind::InvalidInput, "empty path"))
}

fn check_startup_path_safety(
    abs_path: &Path,
    skill_root: Option<&Path>,
    rel_from_root: Option<&Path>,
) -> Result<(), String> {
    let parent = abs_path
        .parent()
        .ok_or_else(|| format!("missing parent for {}", abs_path.display()))?;
    match open_dir_nofollow(parent) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", abs_path.display())),
    }
    if let (Some(root), Some(rel)) = (skill_root, rel_from_root) {
        match walk_rel_parent(root, rel) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", abs_path.display())),
        }
    }
    match std::fs::symlink_metadata(abs_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(format!("{} is a symlink", abs_path.display()))
        }
        Ok(meta) if !meta.is_file() => Err(format!("{} is not a regular file", abs_path.display())),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", abs_path.display())),
    }
}

fn read_manifest_path_nofollow(
    abs_path: &Path,
    skill_root: Option<&Path>,
    rel_from_root: Option<&Path>,
) -> io::Result<Vec<u8>> {
    let (parent_fd, leaf_name) = if let (Some(root), Some(rel)) = (skill_root, rel_from_root) {
        walk_rel_parent(root, rel)?
    } else {
        let parent = abs_path
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing parent"))?;
        let leaf = abs_path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid file name"))?;
        (open_dir_nofollow(parent)?, leaf.to_owned())
    };
    let fd =
        openat(&parent_fd, leaf_name.as_str(), FILE_FLAGS, Mode::empty()).map_err(|e| match e {
            rustix::io::Errno::LOOP => {
                io::Error::new(io::ErrorKind::InvalidData, "file is a symlink")
            }
            other => other.into(),
        })?;
    read_fd_bounded(fd, SKILL_TOTAL_MAX_BYTES, &leaf_name)
}

fn load_pin_manifest(manifest_path_str: &str) -> Result<Catalog, (String, u8)> {
    check_pin_manifest_scope()?;
    if manifest_path_str.is_empty()
        || manifest_path_str.contains('\0')
        || manifest_path_str.split('/').any(|seg| seg == "..")
        || Path::new(manifest_path_str)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(err2(format!(
            "unsafe --pin-manifest path {manifest_path_str:?}"
        )));
    }
    let fd = open(Path::new(manifest_path_str), FILE_FLAGS, Mode::empty()).map_err(|e| {
        err2(format!(
            "cannot open pin manifest {manifest_path_str:?}: {e}"
        ))
    })?;
    let bytes = read_fd_bounded(fd, MANIFEST_MAX_BYTES, manifest_path_str)
        .map_err(|e| err2(format!("pin manifest {manifest_path_str:?}: {e}")))?;
    let manifest: PinManifest = serde_json::from_slice(&bytes).map_err(|e| {
        err2(format!(
            "invalid pin manifest JSON {manifest_path_str:?}: {e}"
        ))
    })?;
    if manifest.schema != 1 {
        return Err(err2(format!(
            "unsupported pin manifest schema {} (expected 1)",
            manifest.schema
        )));
    }
    let mut skills = BTreeMap::new();
    for skill in manifest.skills {
        if !is_kebab_skill_name(&skill.name) || skills.contains_key(&skill.name) {
            return Err(err2(format!(
                "invalid or duplicate skill {:?} in pin manifest",
                skill.name
            )));
        }
        if !is_hex_sha256(&skill.sha256) {
            return Err(err2(format!("invalid sha256 for skill {:?}", skill.name)));
        }
        let main_path = validate_abs_file_path(&skill.path).map_err(err2)?;
        let skill_root = main_path.parent().map(Path::to_path_buf);
        let main_rel = main_path.file_name().map(PathBuf::from);
        check_startup_path_safety(&main_path, skill_root.as_deref(), main_rel.as_deref())
            .map_err(err2)?;

        let (frontmatter, desc) = if let Some(mut fm) = skill.frontmatter {
            if let Some(fm_name) = fm.get("name").and_then(Value::as_str)
                && fm_name != skill.name
            {
                return Err(err2(format!(
                    "frontmatter name {fm_name:?} does not match {:?}",
                    skill.name
                )));
            }
            fm.entry("name".to_owned())
                .or_insert_with(|| Value::String(skill.name.clone()));
            let d = fm
                .get("description")
                .and_then(Value::as_str)
                .map(normalize_one_line)
                .unwrap_or_else(|| normalize_one_line(&skill.description));
            (fm, d)
        } else if let Ok(raw) =
            read_manifest_path_nofollow(&main_path, skill_root.as_deref(), main_rel.as_deref())
            && skill.bytes.is_none_or(|b| raw.len() as u64 == b)
            && sha256_hex(&raw) == skill.sha256
            && let Ok(text) = String::from_utf8(raw)
        {
            parse_verbatim_frontmatter(&text, &skill.name, &skill.description).map_err(err2)?
        } else {
            let d = normalize_one_line(&skill.description);
            (fallback_frontmatter(&skill.name, &d), d)
        };

        let mut files = BTreeMap::new();
        files.insert(
            "SKILL.md".to_owned(),
            PinnedEntry {
                rel: "SKILL.md".to_owned(),
                sha256: skill.sha256.clone(),
                expected_bytes: skill.bytes,
                source: EntrySource::ManifestPath {
                    skill_root: skill_root.clone(),
                    rel_from_root: main_rel,
                    abs_path: main_path,
                },
            },
        );
        let mut seen_rels = BTreeSet::new();
        for f in skill.files {
            validate_rel_path(&f.rel).map_err(err2)?;
            if f.rel == "SKILL.md" || !seen_rels.insert(f.rel.clone()) || !is_hex_sha256(&f.sha256)
            {
                return Err(err2(format!(
                    "invalid companion {:?} for skill {:?}",
                    f.rel, skill.name
                )));
            }
            let file_abs = validate_abs_file_path(&f.path).map_err(err2)?;
            let rel_from_root = skill_root
                .as_ref()
                .and_then(|root| file_abs.strip_prefix(root).ok())
                .filter(|stripped| *stripped == Path::new(&f.rel))
                .map(Path::to_path_buf);
            check_startup_path_safety(
                &file_abs,
                rel_from_root.as_ref().and(skill_root.as_deref()),
                rel_from_root.as_deref(),
            )
            .map_err(err2)?;
            files.insert(
                f.rel.clone(),
                PinnedEntry {
                    rel: f.rel.clone(),
                    sha256: f.sha256,
                    expected_bytes: f.bytes,
                    source: EntrySource::ManifestPath {
                        skill_root: rel_from_root.as_ref().and_then(|_| skill_root.clone()),
                        rel_from_root,
                        abs_path: file_abs,
                    },
                },
            );
        }
        enforce_skill_caps(&files, &skill.name)?;
        skills.insert(
            skill.name.clone(),
            PinnedSkill {
                name: skill.name,
                description: desc,
                mandatory: skill.mandatory,
                sha256: skill.sha256,
                bytes: skill.bytes,
                frontmatter,
                files,
            },
        );
    }
    Ok(Catalog {
        run_dir: None,
        skills,
    })
}

impl Catalog {
    fn read_verified_text(
        &self,
        skill_name: &str,
        rel: &str,
    ) -> Result<(&PinnedSkill, &PinnedEntry, String), RpcErr> {
        let skill = self
            .skills
            .get(skill_name)
            .ok_or_else(|| RpcErr::invalid_params(format!("unknown pinned skill: {skill_name}")))?;
        let entry = skill.files.get(rel).ok_or_else(|| {
            RpcErr::invalid_params(format!("unknown pinned file {rel} for skill {skill_name}"))
        })?;
        let bytes = match &entry.source {
            EntrySource::RunBundle { subdir, filename } => {
                let dir = self
                    .run_dir
                    .as_ref()
                    .ok_or_else(|| RpcErr::resource_error("run directory unavailable"))?;
                match dir.read_in(subdir, filename) {
                    Ok(Some(b)) => b,
                    _ => return Err(sha_err(skill_name, rel)),
                }
            }
            EntrySource::ManifestPath {
                skill_root,
                rel_from_root,
                abs_path,
            } => read_manifest_path_nofollow(
                abs_path,
                skill_root.as_deref(),
                rel_from_root.as_deref(),
            )
            .map_err(|_| sha_err(skill_name, rel))?,
        };
        if bytes.len() > SKILL_TOTAL_MAX_BYTES
            || entry
                .expected_bytes
                .is_some_and(|exp| bytes.len() as u64 != exp)
            || sha256_hex(&bytes) != entry.sha256
        {
            return Err(sha_err(skill_name, rel));
        }
        let text = String::from_utf8(bytes).map_err(|_| sha_err(skill_name, rel))?;
        Ok((skill, entry, text))
    }
}

fn skill_uri(name: &str, rel: &str) -> String {
    format!("skill://run/{name}/{rel}")
}

fn mime_for_rel(rel: &str) -> &'static str {
    if rel.ends_with(".md") {
        "text/markdown"
    } else {
        "text/plain"
    }
}

fn parse_skill_uri(uri: &str) -> Result<(String, String), RpcErr> {
    if uri.len() > URI_MAX_BYTES {
        return Err(RpcErr::invalid_params("skill URI exceeds maximum length"));
    }
    let rest = uri
        .strip_prefix("skill://run/")
        .ok_or_else(|| RpcErr::invalid_params(format!("invalid skill URI: {uri}")))?;
    if rest.is_empty() || rest.contains('\\') || rest.contains('\0') {
        return Err(RpcErr::invalid_params(format!("invalid skill URI: {uri}")));
    }
    let (name, rel) = match rest.split_once('/') {
        Some((n, r)) => (n, r),
        None => (rest, "SKILL.md"),
    };
    if !is_kebab_skill_name(name) {
        return Err(RpcErr::invalid_params(format!(
            "invalid skill name in URI: {uri}"
        )));
    }
    validate_rel_path(rel).map_err(RpcErr::invalid_params)?;
    Ok((name.to_owned(), rel.to_owned()))
}

fn resource_summaries(skill: &PinnedSkill) -> Vec<Value> {
    skill
        .files
        .values()
        .map(|entry| {
            let mut obj = json!({
                "uri": skill_uri(&skill.name, &entry.rel),
                "digest": format!("sha256:{}", entry.sha256),
            });
            if let Some(sz) = entry.expected_bytes {
                obj["size"] = json!(sz);
            }
            obj
        })
        .collect()
}

fn skill_index_entry(skill: &PinnedSkill) -> Value {
    let companions: Vec<Value> = skill
        .files
        .values()
        .filter(|e| e.rel != "SKILL.md")
        .map(|e| {
            let mut obj = json!({
                "rel": e.rel,
                "sha256": e.sha256,
                "uri": skill_uri(&skill.name, &e.rel),
            });
            if let Some(sz) = e.expected_bytes {
                obj["bytes"] = json!(sz);
            }
            obj
        })
        .collect();
    let mut obj = json!({
        "name": skill.name,
        "description": skill.description,
        "sha256": skill.sha256,
        "mandatory": skill.mandatory,
        "uri": skill_uri(&skill.name, "SKILL.md"),
        "files": companions,
        "resources": resource_summaries(skill),
    });
    if let Some(bytes) = skill.bytes {
        obj["bytes"] = json!(bytes);
    }
    obj
}

fn shape_sep_result(mut obj: Value, is_sep_2026: bool) -> Value {
    if is_sep_2026 && let Some(map) = obj.as_object_mut() {
        map.insert("resultType".to_owned(), json!("complete"));
        map.insert("ttlMs".to_owned(), json!(TTL_MS));
        map.insert("cacheScope".to_owned(), json!("private"));
    }
    obj
}

fn server_capabilities() -> Value {
    json!({
        "tools": {},
        "resources": {},
        "extensions": { "io.modelcontextprotocol/skills": {} }
    })
}

fn handle_initialize(session: &mut SessionState, params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .or_else(|| {
            params
                .get("_meta")
                .and_then(|m| m.get("io.modelcontextprotocol/protocolVersion"))
                .and_then(Value::as_str)
        });
    let protocol_version = match requested {
        Some(v) if v >= PROTOCOL_2026 => PROTOCOL_2026,
        Some(v) if matches!(v, "2025-11-25" | "2025-06-18" | "2025-03-26" | "2024-11-05") => v,
        _ => PROTOCOL_FALLBACK,
    };
    session.protocol_version = protocol_version.to_owned();
    json!({
        "protocolVersion": protocol_version,
        "capabilities": server_capabilities(),
        "serverInfo": { "name": "af-skill-mcp", "version": VERSION },
        "instructions": INSTRUCTIONS_NUDGE
    })
}

fn handle_server_discover() -> Value {
    shape_sep_result(
        json!({
            "supportedVersions": [PROTOCOL_2026],
            "capabilities": server_capabilities(),
        }),
        true,
    )
}

fn handle_tools_list() -> Value {
    let annotations = json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    });
    json!({
        "tools": [
            {
                "name": "skills_list",
                "description": "List pinned skills available in this session (name, description, sha256, mandatory, companion files).",
                "inputSchema": {
                    "type": "object",
                    "properties": { "cursor": { "type": "string" } },
                    "additionalProperties": false
                },
                "annotations": annotations
            },
            {
                "name": "skills_get",
                "description": "Read the SHA-256-verified body of a pinned skill (SKILL.md or a pinned companion/inject file).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string" },
                        "id": { "type": "string" },
                        "uri": { "type": "string" },
                        "file": { "type": "string" },
                        "expectedDigest": { "type": "string" }
                    },
                    "additionalProperties": false
                },
                "annotations": annotations
            }
        ]
    })
}

fn call_skills_list(catalog: &Catalog, args: &Value) -> Result<Value, RpcErr> {
    if !args.is_null() && !args.is_object() {
        return Err(RpcErr::invalid_params("arguments must be an object"));
    }
    let list: Vec<Value> = catalog.skills.values().map(skill_index_entry).collect();
    let payload = json!({ "skills": list });
    let text = serde_json::to_string(&payload)
        .map_err(|e| RpcErr::resource_error(format!("serialize error: {e}")))?;
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": false
    }))
}

fn call_skills_get(catalog: &Catalog, args: &Value) -> Result<Value, RpcErr> {
    let obj = args
        .as_object()
        .ok_or_else(|| RpcErr::invalid_params("arguments must be an object"))?;
    let name_arg = obj.get("name").and_then(Value::as_str);
    let id_arg = obj.get("id").and_then(Value::as_str);
    let uri_arg = obj.get("uri").and_then(Value::as_str);
    let file_arg = obj.get("file").and_then(Value::as_str);
    let expected_digest = obj.get("expectedDigest").and_then(Value::as_str);

    if let (Some(n), Some(i)) = (name_arg, id_arg)
        && n != i
    {
        return Err(RpcErr::invalid_params("conflicting name and id arguments"));
    }
    let explicit_name = name_arg.or(id_arg);
    let (skill_name, rel_path) = if let Some(uri) = uri_arg {
        let (u_name, u_rel) = parse_skill_uri(uri)?;
        if explicit_name.is_some_and(|n| n != u_name) {
            return Err(RpcErr::invalid_params("name/id does not match uri"));
        }
        if file_arg.is_some_and(|f| f != u_rel) {
            return Err(RpcErr::invalid_params("file does not match uri"));
        }
        (u_name, u_rel)
    } else {
        let n = explicit_name
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcErr::invalid_params("missing name, id, or uri"))?;
        if !is_kebab_skill_name(n) {
            return Err(RpcErr::invalid_params(format!("invalid skill name: {n}")));
        }
        let rel = file_arg.unwrap_or("SKILL.md");
        validate_rel_path(rel).map_err(RpcErr::invalid_params)?;
        (n.to_owned(), rel.to_owned())
    };

    if let Some(expected) = expected_digest {
        let normalized = expected.strip_prefix("sha256:").unwrap_or(expected);
        let entry = catalog
            .skills
            .get(&skill_name)
            .and_then(|s| s.files.get(&rel_path))
            .ok_or_else(|| {
                RpcErr::invalid_params(format!("unknown pinned file {rel_path} for {skill_name}"))
            })?;
        if normalized != entry.sha256 {
            return Err(RpcErr::invalid_params(format!(
                "expectedDigest mismatch for {skill_name}/{rel_path}"
            )));
        }
    }

    let (_, entry, text) = catalog.read_verified_text(&skill_name, &rel_path)?;
    let byte_len = text.len();
    let uri = skill_uri(&skill_name, &rel_path);
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": {
            "name": skill_name,
            "file": rel_path,
            "uri": uri,
            "sha256": entry.sha256,
            "digest": format!("sha256:{}", entry.sha256),
            "bytes": byte_len,
            "text": text
        },
        "isError": false
    }))
}

fn handle_tools_call(catalog: &Catalog, params: &Value) -> Result<Value, RpcErr> {
    let tool = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcErr::invalid_params("tools/call requires string name"))?;
    let args = params.get("arguments").unwrap_or(&Value::Null);
    match tool {
        "skills_list" => call_skills_list(catalog, args),
        "skills_get" => call_skills_get(catalog, args),
        other => Err(RpcErr::invalid_params(format!("unknown tool: {other}"))),
    }
}

fn parse_cursor(params: &Value, len: usize) -> Result<usize, RpcErr> {
    let Some(cursor_val) = params.get("cursor") else {
        return Ok(0);
    };
    if cursor_val.is_null() {
        return Ok(0);
    }
    let s = cursor_val
        .as_str()
        .ok_or_else(|| RpcErr::invalid_params("cursor must be a string"))?;
    s.parse::<usize>()
        .ok()
        .filter(|&i| i <= len)
        .ok_or_else(|| RpcErr::invalid_params(format!("invalid cursor: {s}")))
}

fn handle_skills_list(
    catalog: &Catalog,
    params: &Value,
    is_sep_2026: bool,
) -> Result<Value, RpcErr> {
    let offset = parse_cursor(params, catalog.skills.len())?;
    let skills: Vec<Value> = catalog
        .skills
        .values()
        .skip(offset)
        .map(|s| {
            json!({
                "uri": skill_uri(&s.name, "SKILL.md"),
                "frontmatter": s.frontmatter,
                "mandatory": s.mandatory,
                "resources": resource_summaries(s)
            })
        })
        .collect();
    Ok(shape_sep_result(json!({ "skills": skills }), is_sep_2026))
}

fn handle_skills_get(
    catalog: &Catalog,
    params: &Value,
    is_sep_2026: bool,
) -> Result<Value, RpcErr> {
    let (name, rel) = if let Some(uri) = params.get("uri").and_then(Value::as_str) {
        parse_skill_uri(uri)?
    } else if let Some(name) = params.get("name").and_then(Value::as_str) {
        if !is_kebab_skill_name(name) {
            return Err(RpcErr::invalid_params(format!(
                "invalid skill name: {name}"
            )));
        }
        (name.to_owned(), "SKILL.md".to_owned())
    } else {
        return Err(RpcErr::invalid_params("skills/get requires uri"));
    };
    if rel != "SKILL.md" {
        return Err(RpcErr::invalid_params(
            "skills/get requires SKILL.md skill URI",
        ));
    }
    let (skill, entry, text) = catalog.read_verified_text(&name, "SKILL.md")?;
    let size = text.len();
    let (frontmatter, _) = parse_verbatim_frontmatter(&text, &skill.name, &skill.description)
        .map_err(RpcErr::resource_error)?;
    Ok(shape_sep_result(
        json!({
            "skill": {
                "uri": skill_uri(&skill.name, "SKILL.md"),
                "frontmatter": frontmatter,
                "mandatory": skill.mandatory,
                "digest": format!("sha256:{}", entry.sha256),
                "size": size,
                "text": text,
                "resources": resource_summaries(skill)
            }
        }),
        is_sep_2026,
    ))
}

fn handle_resources_list(catalog: &Catalog, is_sep_2026: bool) -> Value {
    let mut resources = Vec::new();
    for skill in catalog.skills.values() {
        for entry in skill.files.values() {
            let mut item = json!({
                "uri": skill_uri(&skill.name, &entry.rel),
                "name": format!("{}/{}", skill.name, entry.rel),
                "mimeType": mime_for_rel(&entry.rel),
                "digest": format!("sha256:{}", entry.sha256),
            });
            if let Some(sz) = entry.expected_bytes {
                item["size"] = json!(sz);
            }
            if entry.rel == "SKILL.md" && !skill.description.is_empty() {
                item["description"] = json!(skill.description);
            }
            resources.push(item);
        }
    }
    shape_sep_result(json!({ "resources": resources }), is_sep_2026)
}

fn handle_resources_read(
    catalog: &Catalog,
    params: &Value,
    is_sep_2026: bool,
) -> Result<Value, RpcErr> {
    let uri_str = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcErr::invalid_params("resources/read requires string uri"))?;
    let (name, rel) = parse_skill_uri(uri_str)?;
    let (_, _, text) = catalog.read_verified_text(&name, &rel)?;
    Ok(shape_sep_result(
        json!({
            "contents": [{
                "uri": skill_uri(&name, &rel),
                "mimeType": mime_for_rel(&rel),
                "text": text
            }]
        }),
        is_sep_2026,
    ))
}

fn rpc_error_response(id: Value, err: RpcErr) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": err.code, "message": err.message }
    })
}

fn handle_line(catalog: &Catalog, session: &mut SessionState, raw_line: &str) -> Option<Value> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let req: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(e) => {
            return Some(rpc_error_response(
                Value::Null,
                RpcErr::new(-32700, format!("parse error: {e}")),
            ));
        }
    };
    let Some(obj) = req.as_object() else {
        return Some(rpc_error_response(
            Value::Null,
            RpcErr::invalid_request("request must be a JSON object"),
        ));
    };
    let id_opt = obj.get("id").cloned();
    let method = match obj.get("method").and_then(Value::as_str) {
        Some(m) => m,
        None => {
            return id_opt
                .map(|id| rpc_error_response(id, RpcErr::invalid_request("missing method")));
        }
    };
    let is_notification = match &id_opt {
        None => true,
        Some(Value::Null) if method.starts_with("notifications/") => true,
        Some(_) => false,
    };
    if is_notification {
        return None;
    }
    let id = id_opt.unwrap_or(Value::Null);
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(rpc_error_response(
            id,
            RpcErr::invalid_request("jsonrpc must be \"2.0\""),
        ));
    }
    let params = obj.get("params").unwrap_or(&Value::Null);
    let is_sep_2026 = session.is_sep_2026();
    let outcome = match method {
        "initialize" => Ok(handle_initialize(session, params)),
        "ping" => Ok(json!({})),
        "server/discover" => Ok(handle_server_discover()),
        "tools/list" => Ok(handle_tools_list()),
        "tools/call" => handle_tools_call(catalog, params),
        "skills/list" => handle_skills_list(catalog, params, is_sep_2026),
        "skills/get" => handle_skills_get(catalog, params, is_sep_2026),
        "resources/list" => Ok(handle_resources_list(catalog, is_sep_2026)),
        "resources/read" => handle_resources_read(catalog, params, is_sep_2026),
        other => Err(RpcErr::method_not_found(other)),
    };
    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(err) => rpc_error_response(id, err),
    })
}

fn serve(catalog: &Catalog, reader: impl BufRead, mut writer: impl Write) -> io::Result<()> {
    let mut session = SessionState::default();
    for line in reader.lines() {
        let line = line?;
        if let Some(resp) = handle_line(catalog, &mut session, &line) {
            serde_json::to_writer(&mut writer, &resp)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
    Ok(())
}

pub fn run(opts: &Opts) -> Result<(String, u8), (String, u8)> {
    let catalog = match &opts.source {
        SourceMode::Run(id) => load_run_catalog(Some(id), None)?,
        SourceMode::Worktree(ws) => load_run_catalog(None, Some(ws))?,
        SourceMode::PinManifest(path) => load_pin_manifest(path)?,
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve(&catalog, stdin.lock(), stdout.lock())
        .map_err(|e| (format!("skill mcp stdio error: {e}"), 1))?;
    Ok((String::new(), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parse_requires_exactly_one_valid_source() {
        assert_eq!(
            parse(&words(&["--run", "0192f3a4-5b6c-7000-8000-000000000001"])),
            Ok(Opts {
                source: SourceMode::Run("0192f3a4-5b6c-7000-8000-000000000001".to_owned())
            })
        );
        assert_eq!(
            parse(&words(&["--worktree", "int-0192f3a4"])),
            Ok(Opts {
                source: SourceMode::Worktree("int-0192f3a4".to_owned())
            })
        );
        assert_eq!(
            parse(&words(&["--pin-manifest", "/tmp/pin.json"])),
            Ok(Opts {
                source: SourceMode::PinManifest("/tmp/pin.json".to_owned())
            })
        );
        for bad in [
            &[][..],
            &["--run", "not-uuid"],
            &["--run"],
            &["--worktree", ""],
            &["--pin-manifest", ""],
            &[
                "--run",
                "0192f3a4-5b6c-7000-8000-000000000001",
                "--pin-manifest",
                "/tmp/pin.json",
            ],
            &[
                "--run",
                "0192f3a4-5b6c-7000-8000-000000000001",
                "--worktree",
                "int-1",
            ],
            &["--unknown"],
        ] {
            assert!(parse(&words(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parse_skill_uri_rejects_traversal_and_bad_schemes() {
        assert_eq!(
            parse_skill_uri("skill://run/my-skill/SKILL.md").unwrap(),
            ("my-skill".to_owned(), "SKILL.md".to_owned())
        );
        assert_eq!(
            parse_skill_uri("skill://run/my-skill/references/a.md").unwrap(),
            ("my-skill".to_owned(), "references/a.md".to_owned())
        );
        assert_eq!(
            parse_skill_uri("skill://run/my-skill").unwrap(),
            ("my-skill".to_owned(), "SKILL.md".to_owned())
        );
        for bad in [
            "file:///etc/passwd",
            "skill://other/my-skill/SKILL.md",
            "skill://run/../secret",
            "skill://run/My_Skill/SKILL.md",
            "skill://run/-bad/SKILL.md",
            "skill://run/a--b/SKILL.md",
            "skill://run/my-skill/../secret",
            "skill://run/my-skill/./SKILL.md",
            "skill://run/my-skill//SKILL.md",
            "skill://run/my-skill\\SKILL.md",
            "skill://run/",
        ] {
            assert!(parse_skill_uri(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn protocol_version_shaping_gates_sep_2026_fields() {
        let catalog = Catalog {
            run_dir: None,
            skills: BTreeMap::new(),
        };
        let mut session = SessionState::default();
        let init_2025 = handle_line(
            &catalog,
            &mut session,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
        )
        .unwrap();
        assert_eq!(init_2025["result"]["protocolVersion"], "2025-11-25");
        assert!(init_2025["result"]["instructions"].as_str().is_some());

        let list_2025 = handle_line(
            &catalog,
            &mut session,
            r#"{"jsonrpc":"2.0","id":2,"method":"skills/list"}"#,
        )
        .unwrap();
        assert!(list_2025["result"].get("resultType").is_none());
        assert!(list_2025["result"].get("ttlMs").is_none());
        assert!(list_2025["result"].get("cacheScope").is_none());

        let init_2026 = handle_line(
            &catalog,
            &mut session,
            r#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersion":"2026-07-28"}}"#,
        )
        .unwrap();
        assert_eq!(init_2026["result"]["protocolVersion"], "2026-07-28");

        let list_2026 = handle_line(
            &catalog,
            &mut session,
            r#"{"jsonrpc":"2.0","id":4,"method":"skills/list"}"#,
        )
        .unwrap();
        assert_eq!(list_2026["result"]["resultType"], "complete");
        assert_eq!(list_2026["result"]["ttlMs"], TTL_MS);
        assert_eq!(list_2026["result"]["cacheScope"], "private");
    }

    #[test]
    fn parse_verbatim_frontmatter_keeps_nested_fields_and_checks_name() {
        let raw = "---\r\nname: demo-skill\r\ndescription: Short summary\r\nlicense: MIT\r\nmetadata:\r\n  author: af\r\n  rev: 2\r\n---\r\nBody\r\n";
        let (fm, desc) = parse_verbatim_frontmatter(raw, "demo-skill", "").unwrap();
        assert_eq!(fm.get("name"), Some(&json!("demo-skill")));
        assert_eq!(fm.get("license"), Some(&json!("MIT")));
        assert_eq!(fm.get("metadata"), Some(&json!({"author": "af", "rev": 2})));
        assert_eq!(desc, "Short summary");

        assert!(parse_verbatim_frontmatter(raw, "other-skill", "").is_err());
    }
}
