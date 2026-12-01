use std::collections::BTreeMap;
use std::path::PathBuf;

use af_skill_bundle::store::SkillStore;
use serde_json::json;

const USAGE: &str = "Usage:\n  desk-skills release add --store <dir> --from <skill-dir> --version <MAJOR.MINOR.PATCH> [--provenance key=value]...\n  desk-skills channel set --store <dir> --channel <name> --skill <name> --version <MAJOR.MINOR.PATCH> --expect-revision <n>\n  desk-skills channel show --store <dir> --channel <name>";

/// Failure of an administration command, separating usage mistakes from runtime refusals.
#[derive(Debug, PartialEq, Eq)]
pub enum AdminError {
    Usage(String),
    Failed(String),
}

type Flags = BTreeMap<String, Vec<String>>;

/// Returns true when the first argument selects an administration command rather than the server.
pub fn is_admin_command(args: &[String]) -> bool {
    matches!(
        args.first().map(String::as_str),
        Some("release" | "channel")
    )
}

/// Runs `release add`, `channel set`, or `channel show` and returns the JSON to print.
pub fn run_admin(args: &[String]) -> Result<String, AdminError> {
    let (group, action) = (args.first(), args.get(1));
    let rest = args.get(2..).unwrap_or_default();
    match (group.map(String::as_str), action.map(String::as_str)) {
        (Some("release"), Some("add")) => release_add(rest),
        (Some("channel"), Some("set")) => channel_set(rest),
        (Some("channel"), Some("show")) => channel_show(rest),
        _ => Err(AdminError::Usage(USAGE.to_string())),
    }
}

fn parse_flags(
    args: &[String],
    allowed: &[&str],
    repeatable: &[&str],
) -> Result<Flags, AdminError> {
    let usage = |message: String| AdminError::Usage(format!("{message}\n{USAGE}"));
    let mut flags = Flags::new();
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        let name = flag.strip_prefix("--").filter(|n| allowed.contains(n));
        let Some(name) = name else {
            return Err(usage(format!("Unsupported argument '{flag}'")));
        };
        let value = iter
            .next()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| usage(format!("Flag '{flag}' requires a value")))?;
        let values = flags.entry(name.to_string()).or_default();
        if !values.is_empty() && !repeatable.contains(&name) {
            return Err(usage(format!("Duplicate '{flag}' flag")));
        }
        values.push(value.clone());
    }
    Ok(flags)
}

fn required<'a>(flags: &'a Flags, name: &str) -> Result<&'a str, AdminError> {
    flags
        .get(name)
        .and_then(|values| values.first())
        .map(String::as_str)
        .ok_or_else(|| AdminError::Usage(format!("Missing required flag '--{name}'\n{USAGE}")))
}

fn failed(err: impl std::fmt::Display) -> AdminError {
    AdminError::Failed(err.to_string())
}

fn parse_provenance(values: &[String]) -> Result<BTreeMap<String, String>, AdminError> {
    let mut out = BTreeMap::new();
    for pair in values {
        let (key, value) = pair
            .split_once('=')
            .filter(|(key, _)| !key.is_empty())
            .ok_or_else(|| {
                AdminError::Usage(format!("--provenance expects key=value, got '{pair}'"))
            })?;
        if out.insert(key.to_string(), value.to_string()).is_some() {
            return Err(AdminError::Usage(format!(
                "Duplicate provenance key '{key}'"
            )));
        }
    }
    Ok(out)
}

fn release_add(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(
        args,
        &["store", "from", "version", "provenance"],
        &["provenance"],
    )?;
    let root = PathBuf::from(required(&flags, "store")?);
    let from = PathBuf::from(required(&flags, "from")?);
    let version = required(&flags, "version")?;
    let provenance = parse_provenance(flags.get("provenance").map_or(&[][..], Vec::as_slice))?;
    let outcome = SkillStore::new(root)
        .add_release(&from, version, provenance)
        .map_err(failed)?;
    let status = match outcome {
        af_skill_bundle::store::intake::AddOutcome::Created(_) => "created",
        af_skill_bundle::store::intake::AddOutcome::AlreadyPresent(_) => "already_present",
    };
    render(&json!({ "status": status, "release": outcome.manifest() }))
}

fn channel_set(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(
        args,
        &["store", "channel", "skill", "version", "expect-revision"],
        &[],
    )?;
    let expected = required(&flags, "expect-revision")?;
    let expected = expected.parse::<u64>().map_err(|_| {
        AdminError::Usage(format!(
            "--expect-revision must be a non-negative integer, got '{expected}'"
        ))
    })?;
    let store = SkillStore::open(PathBuf::from(required(&flags, "store")?)).map_err(failed)?;
    let state = store
        .set_channel(
            required(&flags, "channel")?,
            required(&flags, "skill")?,
            required(&flags, "version")?,
            expected,
        )
        .map_err(failed)?;
    render(&state)
}

fn channel_show(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(args, &["store", "channel"], &[])?;
    let store = SkillStore::open(PathBuf::from(required(&flags, "store")?)).map_err(failed)?;
    let state = store
        .read_channel(required(&flags, "channel")?)
        .map_err(failed)?;
    render(&state)
}

fn render(value: &impl serde::Serialize) -> Result<String, AdminError> {
    serde_json::to_string_pretty(value).map_err(failed)
}
