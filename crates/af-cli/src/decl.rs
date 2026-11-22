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

use std::io;
use std::path::{Path, PathBuf};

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

/// A declaration file that may be absent. Absent means no entry at the path
/// and no dangling symlink on the way to it: a symlink whose target is gone
/// is damage, reported with its path, never read as "not declared" (which
/// would silently fall back to the catalog or drop the declaration).
pub(crate) fn read_optional(path: &Path) -> Result<Option<Source>, DeclError> {
    let label = path.display().to_string();
    match std::fs::metadata(path) {
        Ok(meta) if !meta.is_file() => {
            return Err(DeclError::file(&label, "not a regular file"));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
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
            return Ok(None);
        }
        Err(e) => return Err(DeclError::file(&label, format_args!("cannot read: {e}"))),
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(Source { label, bytes })),
        Err(e) => Err(DeclError::file(&label, format_args!("cannot read: {e}"))),
    }
}

fn check(kind: &str, path: &str) -> Outcome {
    let file = Path::new(path);
    let bytes = read_bytes(file).map_err(refused)?;
    if kind == "composition" {
        // §10.5 error format on stdout; rc 2 when there is any finding.
        let limits = af_decl::policy::kit_defaults();
        let (exp, findings) =
            crate::compose::check(&bytes, path, Some(&limits)).map_err(|e| (e, 2))?;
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
    let value = match kind {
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
    let dir = root.join(".agent-flow").join("profiles");
    let project = read_optional(&dir.join(format!("{id}.yaml")))?;
    let local = read_optional(&dir.join(format!("{id}.local.yaml")))?;
    let stack_local = match stack {
        Some(s) if is_name(s) => read_optional(&dir.join(format!("{id}@{s}.local.yaml")))?,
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
    let r = resolve_profile(&root, id, stack).map_err(refused)?;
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
    let cwd = cwd()?;
    let root = checkout_root(&cwd)?;
    let common = af_git::common_dir(&cwd).map_err(|e| (e.to_string(), 2))?;
    let mut cx = Cx::new();
    let dir = root.join(".agent-flow");
    let load = |cx: &mut Cx, path: PathBuf| -> Result<Option<yaml::Node>, DeclError> {
        let Some(source) = read_optional(&path)? else {
            return Ok(None);
        };
        let src = cx.add(source.label.clone());
        yaml::load(&source.bytes, &source.label, src).map(Some)
    };
    let team_node = load(&mut cx, dir.join("team.yaml")).map_err(refused)?;
    let local_node = load(&mut cx, dir.join("stacks.local.yaml")).map_err(refused)?;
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
    stacks::check_set(&cx, &final_stacks, &mut |s| {
        let r = lookup(&cx, &root, s)?;
        let mut entry = s.to_json();
        entry["digest"] = J::from(r.digest);
        entry["local_override_digest"] = json!(r.local_override_digest);
        resolved.push(entry);
        Ok(())
    })
    .map_err(refused)?;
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
    Ok((line(&out), 0))
}

pub fn run(command: &DeclCommand) -> Outcome {
    match command {
        DeclCommand::Check { kind, path } => check(kind, path),
        DeclCommand::Profile { id, stack } => profile_view(id, stack.as_deref()),
        DeclCommand::Stacks => stacks_view(),
    }
}
