use std::collections::BTreeMap;
use std::path::PathBuf;

use af_skill_bundle::store::SkillStore;
use af_skill_bundle::store::channel::{ChannelSignature, ReleaseRef, Revocation};
use af_skill_bundle::store::keys::{SigningKey, VerifyingKey, write_key_pair};
use af_skill_bundle::store::release_sig::SignOutcome;
use serde_json::json;

const USAGE: &str = "Usage:
  desk-skills key generate --out-private <file> --out-public <file>
  desk-skills key id --public <file>
  desk-skills release add --store <dir> --from <skill-dir> --version <MAJOR.MINOR.PATCH> [--provenance key=value]...
  desk-skills release sign --store <dir> --skill <name> --version <MAJOR.MINOR.PATCH> --key <signing-key-file>
  desk-skills release verify --store <dir> --skill <name> --version <MAJOR.MINOR.PATCH> --public <file>
  desk-skills channel set --store <dir> --channel <name> (--skill <name> --version <MAJOR.MINOR.PATCH> | --set <name@version>...) --expect-revision <n> [--key <signing-key-file>]
  desk-skills channel revoke --store <dir> --channel <name> --release <name@version> --reason <code> --expect-revision <n> [--replace-with <name@version>] [--key <signing-key-file>]
  desk-skills channel prune --store <dir> --channel <name> --keep-latest <k> --expect-revision <n> [--key <signing-key-file>]
  desk-skills channel show --store <dir> --channel <name>
  desk-skills channel verify --store <dir> --channel <name> --public <file>

channel prune keeps the newest <k> retained releases of every skill plus the active and revoked ones and drops the rest;
'newest' is activation order (the order releases were first activated on the channel), not version order.
A dropped release is no longer served by URI, so URIs that clients or bots cached or pinned stop resolving (-32602);
check what is pinned before pruning. A signed update fails with envelope_too_large when the retained list outgrows
64 KiB; prune first. channel show reports the signature as signed, unsigned or mismatch (pairing only; use channel verify).";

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
        Some("key" | "release" | "channel")
    )
}

/// Runs a `key`, `release`, or `channel` command and returns the text to print.
pub fn run_admin(args: &[String]) -> Result<String, AdminError> {
    let (group, action) = (args.first(), args.get(1));
    let rest = args.get(2..).unwrap_or_default();
    match (group.map(String::as_str), action.map(String::as_str)) {
        (Some("key"), Some("generate")) => key_generate(rest),
        (Some("key"), Some("id")) => key_id(rest),
        (Some("release"), Some("add")) => release_add(rest),
        (Some("release"), Some("sign")) => release_sign(rest),
        (Some("release"), Some("verify")) => release_verify(rest),
        (Some("channel"), Some("set")) => channel_set(rest),
        (Some("channel"), Some("revoke")) => channel_revoke(rest),
        (Some("channel"), Some("prune")) => channel_prune(rest),
        (Some("channel"), Some("show")) => channel_show(rest),
        (Some("channel"), Some("verify")) => channel_verify(rest),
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

fn parse_expected_revision(flags: &Flags) -> Result<u64, AdminError> {
    let expected = required(flags, "expect-revision")?;
    expected.parse::<u64>().map_err(|_| {
        AdminError::Usage(format!(
            "--expect-revision must be a non-negative integer, got '{expected}'"
        ))
    })
}

fn optional_signing_key(flags: &Flags) -> Result<Option<SigningKey>, AdminError> {
    flags
        .get("key")
        .and_then(|values| values.first())
        .map(|path| SigningKey::read(&PathBuf::from(path)).map_err(failed))
        .transpose()
}

fn release_refs(flags: &Flags) -> Result<Vec<ReleaseRef>, AdminError> {
    let mut refs = Vec::new();
    for spec in flags.get("set").map_or(&[][..], Vec::as_slice) {
        refs.push(ReleaseRef::parse(spec).map_err(failed)?);
    }
    match (flags.get("skill"), flags.get("version")) {
        (None, None) => {}
        (Some(skill), Some(version)) => refs.push(ReleaseRef {
            name: skill[0].clone(),
            version: version[0].clone(),
        }),
        _ => {
            return Err(AdminError::Usage(format!(
                "--skill and --version must be given together\n{USAGE}"
            )));
        }
    }
    if refs.is_empty() {
        return Err(AdminError::Usage(format!(
            "Name at least one release with --set <name@version> or --skill and --version\n{USAGE}"
        )));
    }
    Ok(refs)
}

fn channel_set(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(
        args,
        &[
            "store",
            "channel",
            "skill",
            "version",
            "set",
            "expect-revision",
            "key",
        ],
        &["set"],
    )?;
    let expected = parse_expected_revision(&flags)?;
    let refs = release_refs(&flags)?;
    let signer = optional_signing_key(&flags)?;
    let store = SkillStore::open(PathBuf::from(required(&flags, "store")?)).map_err(failed)?;
    let state = store
        .set_channel_releases(
            required(&flags, "channel")?,
            &refs,
            expected,
            signer.as_ref(),
        )
        .map_err(failed)?;
    render(&state)
}

fn channel_revoke(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(
        args,
        &[
            "store",
            "channel",
            "release",
            "reason",
            "replace-with",
            "expect-revision",
            "key",
        ],
        &[],
    )?;
    let expected = parse_expected_revision(&flags)?;
    let revocation = Revocation {
        release: ReleaseRef::parse(required(&flags, "release")?).map_err(failed)?,
        reason: required(&flags, "reason")?.to_string(),
        replace_with: flags
            .get("replace-with")
            .map(|values| ReleaseRef::parse(&values[0]))
            .transpose()
            .map_err(failed)?,
    };
    let signer = optional_signing_key(&flags)?;
    let store = SkillStore::open(PathBuf::from(required(&flags, "store")?)).map_err(failed)?;
    let state = store
        .revoke_release(
            required(&flags, "channel")?,
            &revocation,
            expected,
            signer.as_ref(),
        )
        .map_err(failed)?;
    render(&state)
}

fn key_generate(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(args, &["out-private", "out-public"], &[])?;
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed)
        .map_err(|err| failed(format!("no operating-system randomness: {err}")))?;
    let key = SigningKey::from_seed(seed).map_err(failed)?;
    let private_path = PathBuf::from(required(&flags, "out-private")?);
    let public_path = PathBuf::from(required(&flags, "out-public")?);
    write_key_pair(&key, &private_path, &public_path).map_err(failed)?;
    let public = key.verifying_key();
    render(&json!({
        "keyId": public.id(),
        "publicKeyFile": public_path,
        "signingKeyFile": private_path
    }))
}

fn read_public_key(flags: &Flags) -> Result<VerifyingKey, AdminError> {
    VerifyingKey::read(&PathBuf::from(required(flags, "public")?)).map_err(failed)
}

fn key_id(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(args, &["public"], &[])?;
    Ok(read_public_key(&flags)?.id())
}

fn release_sign(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(args, &["store", "skill", "version", "key"], &[])?;
    let key = SigningKey::read(&PathBuf::from(required(&flags, "key")?)).map_err(failed)?;
    let store = SkillStore::open(PathBuf::from(required(&flags, "store")?)).map_err(failed)?;
    let (skill, version) = (required(&flags, "skill")?, required(&flags, "version")?);
    let outcome = store.sign_release(skill, version, &key).map_err(failed)?;
    let status = match outcome {
        SignOutcome::Created(_) => "signed",
        SignOutcome::AlreadySigned(_) => "already_signed",
    };
    render(&json!({
        "status": status,
        "release": format!("{skill}@{version}"),
        "signer": outcome.envelope().signer
    }))
}

fn release_verify(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(args, &["store", "skill", "version", "public"], &[])?;
    let key = read_public_key(&flags)?;
    let store = SkillStore::open(PathBuf::from(required(&flags, "store")?)).map_err(failed)?;
    let (skill, version) = (required(&flags, "skill")?, required(&flags, "version")?);
    store.verify_release(skill, version).map_err(failed)?;
    let envelope = store
        .verify_release_signature(skill, version, &[key])
        .map_err(failed)?;
    render(&json!({
        "status": "verified",
        "release": format!("{skill}@{version}"),
        "signer": envelope.signer
    }))
}

fn channel_verify(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(args, &["store", "channel", "public"], &[])?;
    let key = read_public_key(&flags)?;
    let store = SkillStore::open(PathBuf::from(required(&flags, "store")?)).map_err(failed)?;
    let channel = required(&flags, "channel")?;
    let envelope = store
        .verify_channel_signature(channel, &[key])
        .map_err(failed)?;
    render(&json!({
        "status": "verified",
        "channel": channel,
        "revision": envelope.channel.revision,
        "signer": envelope.signer
    }))
}

fn channel_prune(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(
        args,
        &["store", "channel", "keep-latest", "expect-revision", "key"],
        &[],
    )?;
    let expected = parse_expected_revision(&flags)?;
    let keep = required(&flags, "keep-latest")?;
    let keep = keep.parse::<usize>().map_err(|_| {
        AdminError::Usage(format!(
            "--keep-latest must be a positive integer, got '{keep}'\n{USAGE}"
        ))
    })?;
    let signer = optional_signing_key(&flags)?;
    let store = SkillStore::open(PathBuf::from(required(&flags, "store")?)).map_err(failed)?;
    let state = store
        .prune_channel(
            required(&flags, "channel")?,
            keep,
            expected,
            signer.as_ref(),
        )
        .map_err(failed)?;
    render(&state)
}

fn channel_show(args: &[String]) -> Result<String, AdminError> {
    let flags = parse_flags(args, &["store", "channel"], &[])?;
    let store = SkillStore::open(PathBuf::from(required(&flags, "store")?)).map_err(failed)?;
    let view = store
        .read_channel_view(required(&flags, "channel")?)
        .map_err(failed)?;
    let mut shown = serde_json::to_value(&view.state).map_err(failed)?;
    shown["signature"] = json!(view.signature.status());
    if let ChannelSignature::Mismatch(reason) = &view.signature {
        shown["signatureProblem"] = json!(reason);
    }
    render(&shown)
}

fn render(value: &impl serde::Serialize) -> Result<String, AdminError> {
    serde_json::to_string_pretty(value).map_err(failed)
}
