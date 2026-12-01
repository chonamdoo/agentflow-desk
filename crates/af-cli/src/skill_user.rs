//! `af skill user put|remove|trust-key` (design §32.x
//! `feat/178-managed-user-skills` 2·4·5·6·7): the machine-grade verbs that
//! put signed releases into the user tier below the state root. They need
//! no repository, no installation and no lease; they write only below the
//! state root and print one JSON line.

use std::io::Read;
use std::path::{Path, PathBuf};

use af_install::skill_release::{self as release, Envelope};
use af_install::skill_source::{self as source, Tree};
use af_install::user_skills as store;
use serde_json::{Value, json};

use crate::principal::{self, Principal};
use crate::skillset::{self, ReleaseProblem};

type Outcome = Result<(String, u8), (String, u8)>;

#[derive(Debug, PartialEq, Eq)]
pub enum Verb {
    Put {
        name: String,
        from: String,
        signature: String,
    },
    Remove {
        name: String,
    },
    TrustAdd {
        file: String,
    },
    TrustRemove {
        id: String,
    },
    TrustList {
        json: bool,
    },
}

fn skill_name(value: &str) -> Result<String, String> {
    if af_decl::schema::is_name(value) {
        Ok(value.to_owned())
    } else {
        Err(format!(
            "a skill name must match [a-z0-9-]{{1,64}}, got {value:?}"
        ))
    }
}

pub fn parse(args: &[String]) -> Result<Verb, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["put", name, rest @ ..] => {
            let (mut from, mut signature) = (None, None);
            let mut it = rest.iter();
            while let Some(flag) = it.next() {
                let slot = match *flag {
                    "--from" => &mut from,
                    "--signature" => &mut signature,
                    other => return Err(format!("unexpected argument {other:?}")),
                };
                let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
                if slot.replace((*value).to_owned()).is_some() {
                    return Err(format!("{flag} given twice"));
                }
            }
            Ok(Verb::Put {
                name: skill_name(name)?,
                from: from.ok_or("put needs --from <dir>")?,
                signature: signature.ok_or("put needs --signature <file>")?,
            })
        }
        ["remove", name] => Ok(Verb::Remove {
            name: skill_name(name)?,
        }),
        ["trust-key", "add", file] => Ok(Verb::TrustAdd {
            file: (*file).to_owned(),
        }),
        ["trust-key", "remove", id] => Ok(Verb::TrustRemove {
            id: (*id).to_owned(),
        }),
        ["trust-key", "list"] => Ok(Verb::TrustList { json: false }),
        ["trust-key", "list", "--json"] => Ok(Verb::TrustList { json: true }),
        _ => Err("unknown `skill user` command".to_owned()),
    }
}

fn line(value: &Value) -> String {
    crate::skill_cmd::line(value)
}

fn refused(verb: &str, name: Option<&str>, code: &str, message: &str) -> Outcome {
    eprintln!("af: skill user {verb}: {message}; nothing was written");
    let out = json!({
        "change": "skill_user", "verb": verb, "name": name, "status": "refused",
        "release": null, "digest": null, "signer": null, "previous": null,
        "warnings": [], "errors": [{"code": code, "message": message}],
    });
    Ok((line(&out), 2))
}

fn state_root() -> Result<PathBuf, String> {
    let root = af_install::state_root::state_root(&af_install::state_root::Env::from_process())?;
    match crate::start::unsafe_dir(&root) {
        Some(why) => Err(format!("the state root is not safe: {why}")),
        None => Ok(root),
    }
}

fn read_capped(path: &str, max: u64) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{path}: {e}"))?;
    if bytes.len() as u64 > max {
        return Err(format!("{path}: over {max} bytes"));
    }
    Ok(bytes)
}

fn read_release_dir(from: &str) -> Result<Tree, String> {
    let path = Path::new(from);
    let (Some(parent), Some(leaf)) = (path.parent(), path.file_name()) else {
        return Err(format!("--from {from:?} does not name a directory"));
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let base = std::fs::canonicalize(parent).map_err(|e| format!("{from}: {e}"))?;
    let leaf = leaf.to_str().ok_or_else(|| format!("{from}: not UTF-8"))?;
    match source::dir_entries(&base, leaf)? {
        None => Err(format!("{from}: no such directory")),
        Some(entries) => source::safe_tree(entries),
    }
}

fn failure(verb: &str, name: Option<&str>, failure: store::Failure) -> Outcome {
    match failure {
        store::Failure::Refused(message) => refused(verb, name, "refused", &message),
        store::Failure::Busy => refused(
            verb,
            name,
            "busy",
            "busy: another af call holds the user skills lock — retry",
        ),
        store::Failure::Io(message) => refused(verb, name, "io", &message),
    }
}

fn previous_json(previous: Option<&store::Previous>) -> Value {
    match previous {
        None => Value::Null,
        Some(p) => json!({"release": p.release, "digest": p.digest, "origin": p.origin}),
    }
}

fn verify_envelope(
    name: &str,
    envelope: &Envelope,
    view: &store::View,
) -> Result<(), (&'static str, String)> {
    if envelope.manifest.name != name {
        return Err((
            "envelope",
            format!(
                "the envelope is for {:?}, not {name:?}",
                envelope.manifest.name
            ),
        ));
    }
    let trusted = match &view.trust {
        store::Loaded::Ok(trust) => trust.find(&envelope.signer),
        store::Loaded::Absent => None,
        store::Loaded::Unreadable(why) => {
            return Err((
                "signer",
                format!(
                    "the trust file is unreadable ({why}) — no key is trusted until a person runs `af skill user trust-key add`"
                ),
            ));
        }
    };
    let Some(public) = trusted else {
        return Err((
            "signer",
            format!(
                "signer {} is not a trusted key (`af skill user trust-key add <file>`)",
                envelope.signer
            ),
        ));
    };
    envelope
        .verify_with(&public)
        .map_err(|why| ("signature", why))
}

fn put(name: &str, from: &str, signature: &str) -> Outcome {
    const VERB: &str = "put";
    let state = match state_root() {
        Ok(state) => state,
        Err(why) => return refused(VERB, Some(name), "state_root", &why),
    };
    if let Err((why, _)) = principal::check_user_skill_principal("skill user put") {
        return refused(VERB, Some(name), "principal", &why);
    }
    let envelope = match read_capped(signature, release::ENVELOPE_MAX as u64)
        .and_then(|bytes| release::parse_envelope(&bytes).map(|e| (bytes, e)))
    {
        Ok(read) => read,
        Err(why) => return refused(VERB, Some(name), "envelope", &why),
    };
    let (raw, envelope) = envelope;
    let view = store::View::load(&state);
    if let Err((code, why)) = verify_envelope(name, &envelope, &view) {
        return refused(VERB, Some(name), code, &why);
    }
    if let Err(why) = envelope.manifest.check() {
        return refused(VERB, Some(name), "manifest", &why);
    }
    let tree = match read_release_dir(from) {
        Ok(tree) => tree,
        Err(why) => return refused(VERB, Some(name), "unsafe_tree", &why),
    };
    if let Err(why) = store::manifest_matches(&envelope.manifest, &tree) {
        return refused(VERB, Some(name), "manifest_mismatch", &why);
    }
    match skillset::release_problem(name, &tree) {
        Ok(()) => {}
        Err(ReleaseProblem::Format(why)) => return refused(VERB, Some(name), "format", &why),
        Err(ReleaseProblem::Budget(why)) => return refused(VERB, Some(name), "budget", &why),
    }
    let incoming = store::Release {
        release: envelope.manifest.release(),
        digest: source::tree_digest(&tree),
        signer: envelope.signer.clone(),
        envelope: String::from_utf8_lossy(&raw).into_owned(),
    };
    if let Err(why) = store::precheck_target(&view, &state, name, &incoming.digest) {
        return failure(VERB, Some(name), why);
    }
    let request = store::PutRequest {
        name,
        release: incoming,
        tree: &tree,
    };
    let done = match store::put(&state, &request, store::WRITE_WAIT, &store::no_hook) {
        Ok(done) => done,
        Err(why) => return failure(VERB, Some(name), why),
    };
    let out = json!({
        "change": "skill_user", "verb": VERB, "name": name, "status": done.status,
        "release": done.release, "digest": done.digest, "signer": done.signer,
        "previous": previous_json(done.previous.as_ref()),
        "warnings": [], "errors": [],
    });
    Ok((line(&out), 0))
}

fn remove(name: &str) -> Outcome {
    const VERB: &str = "remove";
    let state = match state_root() {
        Ok(state) => state,
        Err(why) => return refused(VERB, Some(name), "state_root", &why),
    };
    let principal = match principal::check_user_skill_principal("skill user remove") {
        Ok(p) => p,
        Err((why, _)) => return refused(VERB, Some(name), "principal", &why),
    };
    let done = if state.exists() {
        match store::remove(
            &state,
            name,
            principal == Principal::Human,
            store::WRITE_WAIT,
            &store::no_hook,
        ) {
            Ok(done) => done,
            Err(why) => return failure(VERB, Some(name), why),
        }
    } else {
        store::RemoveStatus::Absent
    };
    let (status, previous) = match &done {
        store::RemoveStatus::Removed { previous } => ("removed", previous.as_ref()),
        store::RemoveStatus::Absent => ("absent", None),
    };
    let out = json!({
        "change": "skill_user", "verb": VERB, "name": name, "status": status,
        "release": previous.and_then(|p| p.release.clone()),
        "digest": previous.map(|p| p.digest.clone()),
        "signer": null,
        "previous": previous_json(previous),
        "warnings": [], "errors": [],
    });
    Ok((line(&out), 0))
}

fn trust_add(file: &str) -> Outcome {
    const VERB: &str = "trust-key add";
    let state = match state_root() {
        Ok(state) => state,
        Err(why) => return refused(VERB, None, "state_root", &why),
    };
    if let Err((why, _)) = principal::check_apply_principal("skill user trust-key") {
        return refused(VERB, None, "principal", &why);
    }
    let public = match read_capped(file, 4096).and_then(|bytes| release::parse_key_file(&bytes)) {
        Ok(public) => public,
        Err(why) => return refused(VERB, None, "key_file", &why),
    };
    let (id, added) = match store::trust_add(&state, public, store::WRITE_WAIT) {
        Ok(done) => done,
        Err(why) => return failure(VERB, None, why),
    };
    let out = json!({
        "change": "skill_user", "verb": VERB, "status": if added { "added" } else { "same" },
        "id": id, "ed25519": release::hex_encode(&public),
        "warnings": [], "errors": [],
    });
    Ok((line(&out), 0))
}

fn trust_remove(id: &str) -> Outcome {
    const VERB: &str = "trust-key remove";
    let state = match state_root() {
        Ok(state) => state,
        Err(why) => return refused(VERB, None, "state_root", &why),
    };
    if let Err((why, _)) = principal::check_apply_principal("skill user trust-key") {
        return refused(VERB, None, "principal", &why);
    }
    if id.len() != 16
        || !id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return refused(
            VERB,
            None,
            "key_id",
            "a key id is 16 lowercase hex characters",
        );
    }
    let affected = if state.exists() {
        match store::trust_remove(&state, id, store::WRITE_WAIT) {
            Ok(done) => done,
            Err(why) => return failure(VERB, None, why),
        }
    } else {
        None
    };
    let out = json!({
        "change": "skill_user", "verb": VERB, "id": id,
        "status": if affected.is_some() { "removed" } else { "absent" },
        "affected": affected.unwrap_or_default().iter()
            .map(|a| json!({"name": a.name, "release": a.release})).collect::<Vec<_>>(),
        "warnings": [], "errors": [],
    });
    Ok((line(&out), 0))
}

fn trust_list(as_json: bool) -> Outcome {
    const VERB: &str = "trust-key list";
    let state = match state_root() {
        Ok(state) => state,
        Err(why) => return refused(VERB, None, "state_root", &why),
    };
    let mut _lock = crate::start::lock_user_skills().map_err(|message| (message, 2))?;
    let mut loaded = store::load_trust(&state);
    if _lock.is_none()
        && let Some(new_lock) = crate::start::lock_user_skills().map_err(|message| (message, 2))?
    {
        _lock = Some(new_lock);
        loaded = store::load_trust(&state);
    }
    let keys = match loaded {
        store::Loaded::Ok(trust) => trust.keys,
        store::Loaded::Absent => Vec::new(),
        store::Loaded::Unreadable(why) => {
            return refused(
                VERB,
                None,
                "trust_unreadable",
                &format!("the trust file is unreadable ({why}) — it is never read as empty"),
            );
        }
    };
    if as_json {
        let rows: Vec<Value> = keys
            .iter()
            .map(|k| json!({"id": k.id, "ed25519": k.ed25519}))
            .collect();
        let out = json!({
            "change": "skill_user", "verb": VERB, "keys": rows, "warnings": [], "errors": [],
        });
        return Ok((line(&out), 0));
    }
    let mut text = String::new();
    for key in &keys {
        text.push_str(&format!("{} ed25519 {}\n", key.id, key.ed25519));
    }
    if keys.is_empty() {
        text.push_str("no trusted keys (af skill user trust-key add <file>)\n");
    }
    Ok((text, 0))
}

pub fn run(verb: &Verb) -> Outcome {
    match verb {
        Verb::Put {
            name,
            from,
            signature,
        } => put(name, from, signature),
        Verb::Remove { name } => remove(name),
        Verb::TrustAdd { file } => trust_add(file),
        Verb::TrustRemove { id } => trust_remove(id),
        Verb::TrustList { json } => trust_list(*json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_verbs_take_exact_arguments() {
        assert_eq!(
            parse(&words(&["put", "qa", "--signature", "s", "--from", "d"])),
            Ok(Verb::Put {
                name: "qa".into(),
                from: "d".into(),
                signature: "s".into()
            })
        );
        assert_eq!(
            parse(&words(&["remove", "qa"])),
            Ok(Verb::Remove { name: "qa".into() })
        );
        assert_eq!(
            parse(&words(&["trust-key", "list", "--json"])),
            Ok(Verb::TrustList { json: true })
        );
        for bad in [
            &["put", "qa", "--from", "d"][..],
            &["put", "qa", "--signature", "s"],
            &["put", "Qa", "--from", "d", "--signature", "s"],
            &[
                "put",
                "qa",
                "--from",
                "d",
                "--from",
                "e",
                "--signature",
                "s",
            ],
            &["put", "qa", "--from", "d", "--signature", "s", "--force"],
            &["remove"],
            &["remove", "qa", "extra"],
            &["trust-key"],
            &["trust-key", "add"],
            &["trust-key", "list", "--yaml"],
            &[],
        ] {
            assert!(parse(&words(bad)).is_err(), "{bad:?}");
        }
    }
}
