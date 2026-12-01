use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use af_skill_bundle::store::keys::{VerifyingKey, to_hex};
use af_skill_bundle::tree::sha256_lower_hex;
use serde_json::Value;

use crate::support::{
    CHANNEL, TestDir, activate, channel_set, cli, path_str, publish, stderr_text, stdout_json,
};

struct KeyFiles {
    private: PathBuf,
    public: PathBuf,
    id: String,
}

fn generate_key(dir: &TestDir, label: &str) -> KeyFiles {
    let private = dir.path().join(format!("{label}.key"));
    let public = dir.path().join(format!("{label}.pub"));
    let out = cli(&[
        "key",
        "generate",
        "--out-private",
        path_str(&private),
        "--out-public",
        path_str(&public),
    ]);
    let printed = stdout_json(&out);
    KeyFiles {
        private,
        public,
        id: printed["keyId"].as_str().expect("keyId").to_string(),
    }
}

fn failure_code(out: &Output) -> Option<i32> {
    out.status.code()
}

fn sign_release(dir: &TestDir, key: &KeyFiles, skill: &str, version: &str) -> Output {
    cli(&[
        "release",
        "sign",
        "--store",
        path_str(&dir.store()),
        "--skill",
        skill,
        "--version",
        version,
        "--key",
        path_str(&key.private),
    ])
}

fn signed_set(dir: &TestDir, key: &KeyFiles, specs: &[&str], expect: u64) -> Output {
    let store = dir.store();
    let expect = expect.to_string();
    let mut args = vec!["channel", "set", "--store", path_str(&store)];
    args.extend(["--channel", CHANNEL, "--expect-revision", &expect]);
    args.extend(["--key", path_str(&key.private)]);
    for spec in specs {
        args.extend(["--set", spec]);
    }
    cli(&args)
}

fn revoke(dir: &TestDir, release: &str, expect: u64, extra: &[&str]) -> Output {
    let store = dir.store();
    let expect = expect.to_string();
    let mut args = vec!["channel", "revoke", "--store", path_str(&store)];
    args.extend(["--channel", CHANNEL, "--release", release]);
    args.extend(["--reason", "leaked-prompt", "--expect-revision", &expect]);
    args.extend(extra);
    cli(&args)
}

fn channel_json(dir: &TestDir) -> Value {
    let out = cli(&[
        "channel",
        "show",
        "--store",
        path_str(&dir.store()),
        "--channel",
        CHANNEL,
    ]);
    stdout_json(&out)
}

fn channel_bytes(dir: &TestDir) -> Vec<u8> {
    fs::read(dir.store().join("channels/stable.json")).expect("channel file")
}

#[test]
fn key_generate_writes_private_and_public_files_and_never_prints_the_private_key() {
    let dir = TestDir::new("keygen");
    let (private, public) = (dir.path().join("a.key"), dir.path().join("a.pub"));
    let out = cli(&[
        "key",
        "generate",
        "--out-private",
        path_str(&private),
        "--out-public",
        path_str(&public),
    ]);
    let printed = stdout_json(&out);
    let private_text = fs::read_to_string(&private).expect("private key");
    let seed_hex = private_text
        .strip_prefix("af-skill-signing-key/1 ed25519 ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .expect("private key format");
    assert_eq!(seed_hex.len(), 64);
    assert!(
        seed_hex
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    );
    let everything_printed = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        stderr_text(&out)
    );
    assert!(
        !everything_printed.contains(seed_hex),
        "the seed must never be printed"
    );

    let public_text = fs::read_to_string(&public).expect("public key");
    let key = VerifyingKey::parse(&public_text).expect("public key format");
    assert_eq!(
        public_text,
        format!("af-skill-key/1 ed25519 {}\n", to_hex(key.as_bytes()))
    );
    assert_eq!(printed["keyId"], key.id());
    assert_eq!(key.id(), sha256_lower_hex(key.as_bytes())[..16]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&private).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let id = cli(&["key", "id", "--public", path_str(&public)]);
    assert!(id.status.success(), "{}", stderr_text(&id));
    assert_eq!(String::from_utf8_lossy(&id.stdout).trim(), key.id());
}

#[test]
fn key_generate_refuses_to_overwrite_either_file_and_leaves_them_untouched() {
    let dir = TestDir::new("keygen-twice");
    let first = generate_key(&dir, "a");
    let private_before = fs::read(&first.private).expect("private");
    let public_before = fs::read(&first.public).expect("public");
    let other = dir.path().join("b");
    for (out_private, out_public) in [
        (
            path_str(&first.private),
            path_str(&other.with_extension("pub")),
        ),
        (
            path_str(&other.with_extension("key")),
            path_str(&first.public),
        ),
        (path_str(&first.private), path_str(&first.public)),
    ] {
        let out = cli(&[
            "key",
            "generate",
            "--out-private",
            out_private,
            "--out-public",
            out_public,
        ]);
        assert_eq!(failure_code(&out), Some(1), "{}", stderr_text(&out));
        assert!(stderr_text(&out).contains("refusing to overwrite"));
    }
    assert_eq!(fs::read(&first.private).expect("private"), private_before);
    assert_eq!(fs::read(&first.public).expect("public"), public_before);
    assert!(!other.with_extension("key").exists());
    assert!(!other.with_extension("pub").exists());
    let again = generate_key(&dir, "c");
    assert_ne!(again.id, first.id, "keys come from fresh randomness");
}

#[test]
fn key_id_rejects_a_malformed_public_key_file() {
    let dir = TestDir::new("keyid-bad");
    let bad = dir.path().join("bad.pub");
    fs::write(&bad, "af-skill-key/1 ed25519 xyz\n").expect("write");
    let out = cli(&["key", "id", "--public", path_str(&bad)]);
    assert_eq!(failure_code(&out), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn release_sign_writes_a_verifiable_read_only_envelope_and_is_write_once() {
    let dir = TestDir::new("sign-cli");
    publish(
        &dir,
        "alpha",
        "1.0.0",
        "body",
        &[("references/a.md", b"a\n")],
    );
    let key = generate_key(&dir, "dev");
    let out = sign_release(&dir, &key, "alpha", "1.0.0");
    let printed = stdout_json(&out);
    assert_eq!(printed["status"], "signed");
    assert_eq!(printed["signer"], key.id);

    let sig_path = dir.store().join("releases/alpha/1.0.0/release.sig.json");
    let envelope: Value = serde_json::from_slice(&fs::read(&sig_path).expect("sig")).expect("json");
    assert_eq!(envelope["schema"], 1);
    assert_eq!(envelope["signer"], key.id);
    assert_eq!(envelope["manifest"]["name"], "alpha");
    assert_eq!(
        envelope["manifest"]["files"]
            .as_array()
            .expect("files")
            .len(),
        2
    );
    let keys: Vec<&str> = envelope
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["manifest", "schema", "sig", "signer"]);
    assert!(
        fs::metadata(&sig_path)
            .expect("meta")
            .permissions()
            .readonly()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&sig_path).expect("meta").permissions().mode() & 0o777,
            0o444
        );
    }
    let before = fs::read(&sig_path).expect("sig");

    let verify = |public: &Path| {
        cli(&[
            "release",
            "verify",
            "--store",
            path_str(&dir.store()),
            "--skill",
            "alpha",
            "--version",
            "1.0.0",
            "--public",
            path_str(public),
        ])
    };
    assert_eq!(stdout_json(&verify(&key.public))["status"], "verified");
    let stranger = generate_key(&dir, "stranger");
    let rejected = verify(&stranger.public);
    assert_eq!(failure_code(&rejected), Some(1));
    assert!(stderr_text(&rejected).contains("unknown_signer"));

    let again = stdout_json(&sign_release(&dir, &key, "alpha", "1.0.0"));
    assert_eq!(again["status"], "already_signed");
    let conflict = sign_release(&dir, &stranger, "alpha", "1.0.0");
    assert_eq!(failure_code(&conflict), Some(1));
    assert!(stderr_text(&conflict).contains("signature_conflict"));
    assert_eq!(fs::read(&sig_path).expect("sig"), before);
}

#[test]
fn release_sign_refuses_missing_releases_bad_keys_and_loose_key_permissions() {
    let dir = TestDir::new("sign-refusals");
    publish(&dir, "alpha", "1.0.0", "body", &[]);
    let key = generate_key(&dir, "dev");
    let missing = sign_release(&dir, &key, "alpha", "9.9.9");
    assert_eq!(failure_code(&missing), Some(1));
    assert!(stderr_text(&missing).contains("unknown_release"));

    let garbage = dir.path().join("garbage.key");
    fs::write(&garbage, "not a key\n").expect("write");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&garbage, fs::Permissions::from_mode(0o600)).expect("chmod");
    }
    let bad = KeyFiles {
        private: garbage,
        public: key.public.clone(),
        id: key.id.clone(),
    };
    let out = sign_release(&dir, &bad, "alpha", "1.0.0");
    assert_eq!(failure_code(&out), Some(1));
    assert!(stderr_text(&out).contains("invalid_key"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&key.private, fs::Permissions::from_mode(0o644)).expect("chmod");
        let loose = sign_release(&dir, &key, "alpha", "1.0.0");
        assert_eq!(failure_code(&loose), Some(1));
        assert!(stderr_text(&loose).contains("accessible by group or others"));
    }
    assert!(
        !dir.store()
            .join("releases/alpha/1.0.0/release.sig.json")
            .exists()
    );
}

#[test]
fn channel_set_with_a_key_writes_a_signature_that_verifies_for_that_revision() {
    let dir = TestDir::new("chan-signed");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    let key = generate_key(&dir, "dev");
    let out = signed_set(&dir, &key, &["alpha@1.0.0"], 0);
    assert_eq!(stdout_json(&out)["revision"], 1);

    let envelope: Value = serde_json::from_slice(
        &fs::read(dir.store().join("channels/stable.sig.json")).expect("sig"),
    )
    .expect("json");
    assert_eq!(envelope["channel"]["revision"], 1);
    assert_eq!(envelope["channel"]["name"], "stable");
    assert_eq!(envelope["channel"]["active"]["alpha"], "1.0.0");
    assert_eq!(envelope["signer"], key.id);

    let verify = |public: &Path| {
        cli(&[
            "channel",
            "verify",
            "--store",
            path_str(&dir.store()),
            "--channel",
            CHANNEL,
            "--public",
            path_str(public),
        ])
    };
    let verified = stdout_json(&verify(&key.public));
    assert_eq!(verified["revision"], 1);
    let stranger = generate_key(&dir, "stranger");
    assert_eq!(failure_code(&verify(&stranger.public)), Some(1));

    publish(&dir, "alpha", "1.1.0", "b", &[]);
    let unsigned = channel_set(&dir.store(), "alpha", "1.1.0", 1);
    assert!(unsigned.status.success(), "{}", stderr_text(&unsigned));
    let stale = verify(&key.public);
    assert_eq!(failure_code(&stale), Some(1));
    assert!(stderr_text(&stale).contains("signature_mismatch"));
}

#[test]
fn channel_set_with_repeated_set_flags_is_one_revision_for_all_skills() {
    let dir = TestDir::new("chan-multi");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    publish(&dir, "beta", "2.0.0", "b", &[]);
    publish(&dir, "gamma", "3.0.0", "c", &[]);
    let key = generate_key(&dir, "dev");
    let out = signed_set(&dir, &key, &["alpha@1.0.0", "beta@2.0.0", "gamma@3.0.0"], 0);
    let state = stdout_json(&out);
    assert_eq!(state["revision"], 1);
    assert_eq!(state["active"].as_object().expect("active").len(), 3);
    assert_eq!(state["retained"].as_array().expect("retained").len(), 3);
    let envelope: Value = serde_json::from_slice(
        &fs::read(dir.store().join("channels/stable.sig.json")).expect("sig"),
    )
    .expect("json");
    assert_eq!(envelope["channel"]["revision"], 1);
    assert_eq!(
        envelope["channel"]["active"]
            .as_object()
            .expect("active")
            .len(),
        3
    );
}

#[test]
fn a_failing_member_of_a_multi_set_leaves_the_channel_untouched() {
    let dir = TestDir::new("chan-multi-atomic");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    publish(&dir, "beta", "2.0.0", "b", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    let key = generate_key(&dir, "dev");
    let before = channel_bytes(&dir);
    let tree_before = crate::support::tree_snapshot(&dir.store().join("channels"));

    let missing = signed_set(&dir, &key, &["beta@2.0.0", "alpha@9.9.9"], 1);
    assert_eq!(failure_code(&missing), Some(1));
    assert!(stderr_text(&missing).contains("unknown_release"));
    let bad_spec = signed_set(&dir, &key, &["beta@2.0.0", "not-a-spec"], 1);
    assert_eq!(failure_code(&bad_spec), Some(1));
    let duplicate = signed_set(&dir, &key, &["beta@2.0.0", "beta@2.0.0"], 1);
    assert_eq!(failure_code(&duplicate), Some(1));
    assert!(stderr_text(&duplicate).contains("duplicate_skill"));
    let stale = signed_set(&dir, &key, &["beta@2.0.0"], 0);
    assert_eq!(failure_code(&stale), Some(1));
    assert!(stderr_text(&stale).contains("stale_revision"));

    assert_eq!(channel_bytes(&dir), before);
    assert_eq!(
        crate::support::tree_snapshot(&dir.store().join("channels")),
        tree_before,
        "no signature, temp or channel file was written"
    );
}

#[test]
fn the_single_skill_flags_keep_working_and_combine_with_set() {
    let dir = TestDir::new("chan-compat");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    publish(&dir, "beta", "2.0.0", "b", &[]);
    let store = dir.store();
    let combined = cli(&[
        "channel",
        "set",
        "--store",
        path_str(&store),
        "--channel",
        CHANNEL,
        "--skill",
        "alpha",
        "--version",
        "1.0.0",
        "--set",
        "beta@2.0.0",
        "--expect-revision",
        "0",
    ]);
    let state = stdout_json(&combined);
    assert_eq!(state["revision"], 1);
    assert_eq!(state["active"].as_object().expect("active").len(), 2);

    for args in [
        vec!["--skill", "alpha"],
        vec!["--version", "1.0.0"],
        vec![],
        vec!["--set"],
    ] {
        let mut full = vec![
            "channel",
            "set",
            "--store",
            path_str(&store),
            "--channel",
            CHANNEL,
            "--expect-revision",
            "1",
        ];
        full.extend(args);
        let out = cli(&full);
        assert_eq!(
            failure_code(&out),
            Some(2),
            "{full:?}: {}",
            stderr_text(&out)
        );
    }
    assert_eq!(channel_json(&dir)["revision"], 1);
}

#[test]
fn channel_revoke_is_a_compare_and_swap_and_records_the_reason() {
    let dir = TestDir::new("revoke-cli");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    publish(&dir, "alpha", "1.1.0", "b", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    activate(&dir, "alpha", "1.1.0", 1);
    let before = channel_bytes(&dir);

    let stale = revoke(&dir, "alpha@1.0.0", 1, &[]);
    assert_eq!(failure_code(&stale), Some(1));
    assert!(stderr_text(&stale).contains("stale_revision"));
    assert_eq!(channel_bytes(&dir), before);

    let state = stdout_json(&revoke(&dir, "alpha@1.0.0", 2, &[]));
    assert_eq!(state["revision"], 3);
    assert_eq!(state["revoked"][0]["release"], "alpha@1.0.0");
    assert_eq!(state["revoked"][0]["reason"], "leaked-prompt");
    assert_eq!(state["active"]["alpha"], "1.1.0");

    let again = revoke(&dir, "alpha@1.0.0", 3, &[]);
    assert_eq!(failure_code(&again), Some(1));
    assert!(stderr_text(&again).contains("already_revoked"));

    let bad_reason = cli(&[
        "channel",
        "revoke",
        "--store",
        path_str(&dir.store()),
        "--channel",
        CHANNEL,
        "--release",
        "alpha@1.1.0",
        "--reason",
        "Not Valid",
        "--expect-revision",
        "3",
    ]);
    assert_eq!(failure_code(&bad_reason), Some(1));
    assert!(stderr_text(&bad_reason).contains("invalid_reason"));
    let no_reason = cli(&[
        "channel",
        "revoke",
        "--store",
        path_str(&dir.store()),
        "--channel",
        CHANNEL,
        "--release",
        "alpha@1.1.0",
        "--expect-revision",
        "3",
    ]);
    assert_eq!(failure_code(&no_reason), Some(2));
}

#[test]
fn revoking_the_active_release_either_deactivates_the_skill_or_swaps_in_the_replacement() {
    let dir = TestDir::new("revoke-active-cli");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    publish(&dir, "alpha", "1.1.0", "b", &[]);
    publish(&dir, "beta", "1.0.0", "c", &[]);
    let key = generate_key(&dir, "dev");
    assert!(
        signed_set(&dir, &key, &["alpha@1.0.0", "beta@1.0.0"], 0)
            .status
            .success()
    );

    let swapped = stdout_json(&revoke(
        &dir,
        "alpha@1.0.0",
        1,
        &[
            "--replace-with",
            "alpha@1.1.0",
            "--key",
            path_str(&key.private),
        ],
    ));
    assert_eq!(
        swapped["revision"], 2,
        "revoke and replace are one revision"
    );
    assert_eq!(swapped["active"]["alpha"], "1.1.0");
    assert_eq!(swapped["active"]["beta"], "1.0.0");
    let verified = cli(&[
        "channel",
        "verify",
        "--store",
        path_str(&dir.store()),
        "--channel",
        CHANNEL,
        "--public",
        path_str(&key.public),
    ]);
    assert_eq!(stdout_json(&verified)["revision"], 2);

    let inactive = stdout_json(&revoke(&dir, "beta@1.0.0", 2, &[]));
    assert!(inactive["active"].get("beta").is_none());
    assert_eq!(inactive["active"]["alpha"], "1.1.0");

    let wrong_skill = revoke(&dir, "alpha@1.1.0", 3, &["--replace-with", "beta@1.0.0"]);
    assert_eq!(failure_code(&wrong_skill), Some(1));
    assert!(stderr_text(&wrong_skill).contains("invalid_replacement"));
    assert_eq!(channel_json(&dir)["revision"], 3);
}

#[test]
fn channel_show_reports_the_signature_state() {
    let dir = TestDir::new("show-signature");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    publish(&dir, "alpha", "1.1.0", "b", &[]);
    let key = generate_key(&dir, "dev");
    assert_eq!(channel_json(&dir)["signature"], "unsigned");
    assert!(signed_set(&dir, &key, &["alpha@1.0.0"], 0).status.success());
    let signed = channel_json(&dir);
    assert_eq!(signed["signature"], "signed");
    assert!(signed.get("signatureProblem").is_none());
    activate(&dir, "alpha", "1.1.0", 1);
    let stale = channel_json(&dir);
    assert_eq!(stale["signature"], "mismatch");
    assert!(
        stale["signatureProblem"]
            .as_str()
            .expect("problem")
            .contains("revision 1")
    );
}

#[test]
fn channel_prune_drops_old_retained_releases_with_a_compare_and_swap() {
    let dir = TestDir::new("prune-cli");
    let key = generate_key(&dir, "dev");
    for (index, version) in ["1.0.0", "1.1.0", "1.2.0", "1.3.0"].into_iter().enumerate() {
        publish(&dir, "alpha", version, version, &[]);
        activate(&dir, "alpha", version, index as u64);
    }
    let store = dir.store();
    let prune = |keep: &str, expect: &str, extra: &[&str]| {
        let mut args = vec![
            "channel",
            "prune",
            "--store",
            path_str(&store),
            "--channel",
            CHANNEL,
            "--keep-latest",
            keep,
            "--expect-revision",
            expect,
        ];
        args.extend(extra);
        cli(&args)
    };
    let stale = prune("2", "3", &[]);
    assert_eq!(failure_code(&stale), Some(1));
    assert!(stderr_text(&stale).contains("stale_revision"));
    assert_eq!(failure_code(&prune("0", "4", &[])), Some(1));
    assert_eq!(failure_code(&prune("many", "4", &[])), Some(2));

    let state = stdout_json(&prune("2", "4", &["--key", path_str(&key.private)]));
    assert_eq!(state["revision"], 5);
    let kept: Vec<&str> = state["retained"]
        .as_array()
        .expect("retained")
        .iter()
        .map(|r| r["release"].as_str().expect("release"))
        .collect();
    assert_eq!(kept, ["alpha@1.2.0", "alpha@1.3.0"]);
    assert_eq!(state["active"]["alpha"], "1.3.0");
    let verified = cli(&[
        "channel",
        "verify",
        "--store",
        path_str(&store),
        "--channel",
        CHANNEL,
        "--public",
        path_str(&key.public),
    ]);
    assert_eq!(stdout_json(&verified)["revision"], 5);
    let nothing = prune("2", "5", &[]);
    assert_eq!(failure_code(&nothing), Some(1));
    assert!(stderr_text(&nothing).contains("nothing_to_prune"));
}

#[test]
fn the_usage_text_documents_prune_and_what_it_does_to_served_releases() {
    let out = cli(&["channel"]);
    assert_eq!(failure_code(&out), Some(2));
    let usage = stderr_text(&out);
    assert!(usage.contains("channel prune"));
    assert!(usage.contains("no longer served by URI"));
    assert!(usage.contains("activation order"));
    assert!(usage.contains("cached or pinned"));
    assert!(usage.contains("envelope_too_large"));
}
