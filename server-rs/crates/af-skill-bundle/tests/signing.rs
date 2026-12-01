use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use af_skill_bundle::SkillBundleError;
use af_skill_bundle::store::channel::{ChannelSignature, ReleaseRef, Revocation};
use af_skill_bundle::store::keys::{SigningKey, VerifyingKey, key_id, to_hex, write_key_pair};
use af_skill_bundle::store::release_sig::SignOutcome;
use af_skill_bundle::store::signing::{
    ChannelEnvelope, ReleaseEnvelope, SignedChannel, release_message,
};
use af_skill_bundle::store::{
    ChannelState, ReleaseFileEntry, RetainedRelease, RevokedRelease, SkillStore,
};
use af_skill_bundle::tree::sha256_lower_hex;
use serde_json::{Value, json};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("signing-{label}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn store(&self) -> SkillStore {
        SkillStore::new(self.0.join("store"))
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn make_writable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))
}

#[cfg(not(unix))]
fn make_writable(path: &Path) -> std::io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions)
}

fn skill_md(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: Test skill {name}\n---\n{body}\n")
}

fn write_skill(parent: &Path, name: &str, body: &str, extra: &[(&str, &[u8])]) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir_all(&dir).expect("skill dir");
    fs::write(dir.join("SKILL.md"), skill_md(name, body)).expect("SKILL.md");
    for (rel, bytes) in extra {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, bytes).expect("write extra");
    }
    dir
}

fn publish(dir: &TestDir, name: &str, version: &str) -> SkillStore {
    let store = dir.store();
    let source = write_skill(&dir.path().join("src"), name, "body", &[]);
    store
        .add_release(&source, version, Default::default())
        .expect("add release");
    store
}

fn publish_more(dir: &TestDir, name: &str, version: &str) {
    let source = write_skill(
        &dir.path().join("src"),
        name,
        &format!("body {version}"),
        &[],
    );
    dir.store()
        .add_release(&source, version, Default::default())
        .expect("add release");
}

fn key(byte: u8) -> SigningKey {
    SigningKey::from_seed([byte; 32]).expect("key")
}

fn release_ref(name: &str, version: &str) -> ReleaseRef {
    ReleaseRef {
        name: name.to_string(),
        version: version.to_string(),
    }
}

fn code_of<T: std::fmt::Debug>(result: Result<T, SkillBundleError>) -> &'static str {
    result.expect_err("should be rejected").code()
}

fn files() -> Vec<ReleaseFileEntry> {
    vec![
        ReleaseFileEntry {
            path: "SKILL.md".into(),
            sha256: sha256_lower_hex(b"hello\n"),
            size: 6,
        },
        ReleaseFileEntry {
            path: "references/a.md".into(),
            sha256: sha256_lower_hex(b"a\n"),
            size: 2,
        },
    ]
}

fn sample_state() -> ChannelState {
    let mut state = ChannelState::empty();
    state.revision = 3;
    state.active.insert("qa-summary".into(), "1.0.0".into());
    state.retained = vec![
        RetainedRelease {
            release: "qa-summary@1.0.0".into(),
            manifest_sha256: sha256_lower_hex(b"one"),
        },
        RetainedRelease {
            release: "a-b@2.0.0".into(),
            manifest_sha256: sha256_lower_hex(b"two"),
        },
    ];
    state.revoked = vec![RevokedRelease {
        release: "a-b@2.0.0".into(),
        reason: "key-compromise_1".into(),
    }];
    state
}

fn vector() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors/af-skill-release-1.json");
    serde_json::from_slice(&fs::read(path).expect("vector file")).expect("vector json")
}

fn vector_key(vector: &Value) -> SigningKey {
    let seed = af_skill_bundle::store::keys::from_hex(vector["seed_hex"].as_str().expect("seed"))
        .expect("seed hex");
    SigningKey::from_seed(seed.try_into().expect("32 bytes")).expect("seed")
}

#[test]
fn key_files_have_the_exact_formats_and_the_key_id_is_a_hash_prefix() {
    let signing = key(1);
    let public = signing.verifying_key();
    assert_eq!(
        signing.file_contents(),
        format!("af-skill-signing-key/1 ed25519 {}\n", "01".repeat(32))
    );
    assert_eq!(
        public.file_contents(),
        format!("af-skill-key/1 ed25519 {}\n", to_hex(public.as_bytes()))
    );
    assert_eq!(public.id(), key_id(public.as_bytes()));
    assert_eq!(public.id(), sha256_lower_hex(public.as_bytes())[..16]);
    assert_eq!(public.id().len(), 16);
    assert_eq!(
        VerifyingKey::parse(&public.file_contents()).expect("parse"),
        public
    );
    assert_eq!(
        SigningKey::parse(&signing.file_contents())
            .expect("parse")
            .verifying_key(),
        public
    );
}

#[test]
fn malformed_key_files_are_refused() {
    let public = key(1).verifying_key();
    let hex = to_hex(public.as_bytes());
    for text in [
        format!("af-skill-key/1 ed25519 {hex}"),
        format!("af-skill-key/1 ed25519 {hex}\r\n"),
        format!("af-skill-key/1 ed25519 {hex}\n\n"),
        format!("af-skill-key/1 ed25519 {}\n", hex.to_uppercase()),
        format!("af-skill-key/2 ed25519 {hex}\n"),
        format!("af-skill-key/1 ed25519  {hex}\n"),
        format!("af-skill-key/1 ed25519 {}\n", &hex[..62]),
        format!("af-skill-signing-key/1 ed25519 {hex}\n"),
    ] {
        assert_eq!(
            code_of(VerifyingKey::parse(&text)),
            "invalid_key",
            "{text:?}"
        );
    }
    for text in [
        format!("af-skill-signing-key/1 ed25519 {}", "01".repeat(32)),
        format!("af-skill-signing-key/1 ed25519 {}\n", "0A".repeat(32)),
        format!("af-skill-signing-key/1 ed25519 {}\n", "00".repeat(32)),
        format!("af-skill-key/1 ed25519 {hex}\n"),
    ] {
        assert_eq!(code_of(SigningKey::parse(&text)), "invalid_key", "{text:?}");
    }
}

#[test]
fn generated_key_files_are_private_and_never_overwritten() {
    let dir = TestDir::new("keyfiles");
    let (private, public) = (dir.path().join("k.key"), dir.path().join("k.pub"));
    write_key_pair(&key(7), &private, &public).expect("write");
    assert_eq!(
        fs::read_to_string(&private).expect("private"),
        key(7).file_contents()
    );
    assert_eq!(
        fs::read_to_string(&public).expect("public"),
        key(7).verifying_key().file_contents()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&private).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(
        code_of(write_key_pair(&key(8), &private, &dir.path().join("o.pub"))),
        "invalid_key"
    );
    assert!(!dir.path().join("o.pub").exists());
    assert_eq!(
        fs::read_to_string(&private).expect("private"),
        key(7).file_contents()
    );
    let (fresh_private, taken_public) = (dir.path().join("f.key"), public.clone());
    assert_eq!(
        code_of(write_key_pair(&key(9), &fresh_private, &taken_public)),
        "invalid_key"
    );
    assert!(!fresh_private.exists(), "no orphan private key is left");
    assert_eq!(
        SigningKey::read(&private).expect("read").verifying_key(),
        key(7).verifying_key()
    );
}

#[cfg(unix)]
#[test]
fn a_signing_key_file_that_group_or_others_can_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TestDir::new("keymode");
    let (private, public) = (dir.path().join("k.key"), dir.path().join("k.pub"));
    write_key_pair(&key(7), &private, &public).expect("write");
    for mode in [0o640, 0o604, 0o644] {
        fs::set_permissions(&private, fs::Permissions::from_mode(mode)).expect("chmod");
        assert_eq!(
            code_of(SigningKey::read(&private)),
            "invalid_key",
            "{mode:o}"
        );
    }
    fs::set_permissions(&private, fs::Permissions::from_mode(0o400)).expect("chmod");
    SigningKey::read(&private).expect("owner read-only is fine");
}

#[test]
fn the_shared_vectors_are_reproduced_byte_for_byte() {
    let vector = vector();
    let signing = vector_key(&vector);
    let public = signing.verifying_key();
    assert_eq!(vector["public_hex"], to_hex(public.as_bytes()));
    assert_eq!(vector["key_id"], public.id());

    let release = &vector["release"];
    let entries = files();
    assert_eq!(entries[0].sha256, sha256_lower_hex(b"hello\n"));
    let message = release_message("qa-summary", "1.0.0", &entries).expect("message");
    assert_eq!(release["message_hex"], to_hex(&message));
    assert_eq!(
        release["message_utf8"].as_str().expect("utf8").as_bytes(),
        message
    );
    let envelope = ReleaseEnvelope::sign(&signing, "qa-summary", "1.0.0", &entries).expect("sign");
    assert_eq!(release["sig_hex"], envelope.sig);
    assert_eq!(
        release["envelope"],
        serde_json::to_value(&envelope).expect("json")
    );
    let stored = ReleaseEnvelope::parse(&serde_json::to_vec(&release["envelope"]).expect("bytes"))
        .expect("stored envelope parses");
    stored
        .verify(std::slice::from_ref(&public))
        .expect("vector verifies");

    let channel = &vector["channel"];
    let release_json = channel["release_json_utf8"].as_str().expect("release json");
    assert_eq!(
        channel["manifest_sha256"],
        sha256_lower_hex(release_json.as_bytes())
    );
    let mut state = ChannelState::empty();
    state.revision = 3;
    state.active.insert("qa-summary".into(), "1.0.0".into());
    state.retained.push(RetainedRelease {
        release: "qa-summary@1.0.0".into(),
        manifest_sha256: sha256_lower_hex(release_json.as_bytes()),
    });
    let signed = ChannelEnvelope::sign(&signing, "stable", &state).expect("sign channel");
    let channel_message = signed.channel.message().expect("message");
    assert_eq!(channel["message_hex"], to_hex(&channel_message));
    assert_eq!(
        channel["message_utf8"].as_str().expect("utf8").as_bytes(),
        channel_message
    );
    assert_eq!(channel["sig_hex"], signed.sig);
    assert_eq!(
        channel["envelope"],
        serde_json::to_value(&signed).expect("json")
    );
    ChannelEnvelope::parse(&serde_json::to_vec(&channel["envelope"]).expect("bytes"))
        .expect("stored channel envelope parses")
        .verify(&[public])
        .expect("channel vector verifies");
}

#[test]
fn the_release_message_is_the_documented_literal() {
    let message = release_message("qa-summary", "1.0.0", &files()).expect("message");
    let expected = concat!(
        "af-skill-release/1\n",
        "[\"qa-summary\",\"1.0.0\",[",
        "[\"SKILL.md\",\"5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03\",6],",
        "[\"references/a.md\",\"87428fc522803d31065e7bce3cf03fe475096631e5e07bbd7a0fde60c4cf25c7\",2]",
        "]]"
    );
    assert_eq!(String::from_utf8(message).expect("utf8"), expected);
}

#[test]
fn the_channel_message_is_the_documented_literal_with_lists_sorted_bytewise() {
    let state = sample_state();
    let message = SignedChannel::from_state("stable", &state)
        .message()
        .expect("message");
    let one = sha256_lower_hex(b"one");
    let two = sha256_lower_hex(b"two");
    let expected = format!(
        "af-skill-channel/1\n[\"stable\",3,[[\"qa-summary\",\"1.0.0\"]],[[\"a-b@2.0.0\",\"{two}\"],[\"qa-summary@1.0.0\",\"{one}\"]],[[\"a-b@2.0.0\",\"key-compromise_1\"]]]"
    );
    assert_eq!(String::from_utf8(message).expect("utf8"), expected);
}

#[test]
fn a_signed_release_verifies_and_every_tampering_is_rejected() {
    let signing = key(1);
    let trusted = [signing.verifying_key()];
    let envelope = ReleaseEnvelope::sign(&signing, "qa-summary", "1.0.0", &files()).expect("sign");
    envelope.verify(&trusted).expect("pristine verifies");

    type Mutation = Box<dyn Fn(&mut ReleaseEnvelope)>;
    let mutations: Vec<(&str, Mutation)> = vec![
        ("name", Box::new(|e| e.manifest.name = "qa-other".into())),
        ("version", Box::new(|e| e.manifest.version = "1.0.1".into())),
        ("size", Box::new(|e| e.manifest.files[0].size += 1)),
        (
            "sha256",
            Box::new(|e| e.manifest.files[0].sha256 = sha256_lower_hex(b"x")),
        ),
        (
            "path",
            Box::new(|e| e.manifest.files[1].path = "references/b.md".into()),
        ),
        ("dropped file", Box::new(|e| drop(e.manifest.files.pop()))),
        (
            "extra file",
            Box::new(|e| {
                e.manifest.files.push(ReleaseFileEntry {
                    path: "scripts/x.sh".into(),
                    sha256: sha256_lower_hex(b"x"),
                    size: 1,
                });
            }),
        ),
        (
            "signature byte",
            Box::new(|e| {
                let flipped = if e.sig.starts_with('0') { "1" } else { "0" };
                e.sig.replace_range(0..1, flipped);
            }),
        ),
    ];
    for (label, mutate) in mutations {
        let mut tampered = envelope.clone();
        mutate(&mut tampered);
        assert!(
            tampered.verify(&trusted).is_err(),
            "{label} must be rejected"
        );
    }
}

#[test]
fn the_wrong_key_or_an_unknown_signer_is_rejected() {
    let envelope = ReleaseEnvelope::sign(&key(1), "qa-summary", "1.0.0", &files()).expect("sign");
    let other = key(2).verifying_key();
    assert_eq!(
        code_of(envelope.verify(std::slice::from_ref(&other))),
        "unknown_signer"
    );
    let mut relabelled = envelope.clone();
    relabelled.signer = other.id();
    assert_eq!(code_of(relabelled.verify(&[other])), "bad_signature");
    assert_eq!(code_of(envelope.verify(&[])), "unknown_signer");
}

const GROUP_ORDER_LE: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
];

fn add_group_order(scalar: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32);
    let mut carry = 0u16;
    for (byte, order) in scalar.iter().zip(GROUP_ORDER_LE) {
        let sum = u16::from(*byte) + u16::from(order) + carry;
        out.push((sum & 0xff) as u8);
        carry = sum >> 8;
    }
    assert_eq!(carry, 0, "S + L must still fit in 32 bytes");
    out
}

#[test]
fn a_non_canonical_s_is_rejected_even_though_it_is_arithmetically_equivalent() {
    let signing = key(1);
    let trusted = [signing.verifying_key()];
    let envelope = ReleaseEnvelope::sign(&signing, "qa-summary", "1.0.0", &files()).expect("sign");
    envelope.verify(&trusted).expect("control verifies");
    let sig = af_skill_bundle::store::keys::from_hex(&envelope.sig).expect("hex");
    let mut malleated = envelope.clone();
    malleated.sig = to_hex(&[&sig[..32], &add_group_order(&sig[32..])].concat());
    assert_ne!(malleated.sig, envelope.sig);
    assert_eq!(code_of(malleated.verify(&trusted)), "bad_signature");
}

#[test]
fn weak_or_non_canonical_public_keys_are_refused() {
    let mut identity = [0u8; 32];
    identity[0] = 1;
    let mut order_two = [0xffu8; 32];
    order_two[0] = 0xec;
    order_two[31] = 0x7f;
    let mut non_canonical_identity = [0xffu8; 32];
    non_canonical_identity[0] = 0xee;
    non_canonical_identity[31] = 0x7f;
    for bytes in [identity, order_two, non_canonical_identity, [0u8; 32]] {
        assert_eq!(
            code_of(VerifyingKey::from_bytes(bytes)),
            "invalid_key",
            "{bytes:?}"
        );
        let text = format!("af-skill-key/1 ed25519 {}\n", to_hex(&bytes));
        assert_eq!(code_of(VerifyingKey::parse(&text)), "invalid_key");
    }
}

#[test]
fn envelope_parsing_accepts_only_the_exact_keys() {
    let envelope = ReleaseEnvelope::sign(&key(1), "qa-summary", "1.0.0", &files()).expect("sign");
    let good = envelope.to_bytes().expect("bytes");
    ReleaseEnvelope::parse(&good).expect("good");

    let base = serde_json::to_value(&envelope).expect("value");
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut value = base.clone();
        edit(&mut value);
        serde_json::to_vec(&value).expect("bytes")
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("extra top key", with(&|v| v["extra"] = json!(1))),
        (
            "extra manifest key",
            with(&|v| v["manifest"]["extra"] = json!(1)),
        ),
        (
            "extra file key",
            with(&|v| v["manifest"]["files"][0]["extra"] = json!(1)),
        ),
        (
            "missing signer",
            with(&|v| drop(v.as_object_mut().expect("o").remove("signer"))),
        ),
        ("schema 2", with(&|v| v["schema"] = json!(2))),
        (
            "uppercase sig",
            with(&|v| {
                let sig = v["sig"].as_str().expect("sig").to_uppercase();
                v["sig"] = json!(sig);
            }),
        ),
        ("short signer", with(&|v| v["signer"] = json!("abc"))),
        (
            "string size",
            with(&|v| v["manifest"]["files"][0]["size"] = json!("6")),
        ),
        (
            "negative size",
            with(&|v| v["manifest"]["files"][0]["size"] = json!(-6)),
        ),
        (
            "float size",
            with(&|v| v["manifest"]["files"][0]["size"] = json!(6.5)),
        ),
        (
            "duplicate key",
            String::from_utf8(good.clone())
                .expect("utf8")
                .replacen("\"schema\":1", "\"schema\":1,\"schema\":1", 1)
                .into_bytes(),
        ),
        ("trailing garbage", [good.clone(), b" x".to_vec()].concat()),
        ("not json", b"[]".to_vec()),
    ];
    for (label, bytes) in cases {
        assert!(
            ReleaseEnvelope::parse(&bytes).is_err(),
            "{label} must be rejected"
        );
    }
    assert_eq!(
        code_of(ReleaseEnvelope::parse(&vec![b' '; 64 * 1024 + 1])),
        "envelope_too_large"
    );
}

#[test]
fn signed_fields_outside_the_grammar_are_refused() {
    let entry = |path: &str, sha: String, size| ReleaseFileEntry {
        path: path.into(),
        sha256: sha,
        size,
    };
    let sha = sha256_lower_hex(b"x");
    for name in ["QA", "a_b", "", "é", &"a".repeat(65)] {
        assert_eq!(
            code_of(release_message(name, "1.0.0", &files())),
            "invalid_signed_field",
            "{name}"
        );
    }
    for version in ["1.0", "01.0.0", "1.0.0-rc1", "1.0.0.0", "a.b.c", ""] {
        assert_eq!(
            code_of(release_message("qa", version, &files())),
            "invalid_signed_field",
            "{version}"
        );
    }
    for path in ["a b", "a\"b", "é.md", "a\\b", "a\nb", "a+b", ""] {
        assert_eq!(
            code_of(release_message(
                "qa",
                "1.0.0",
                &[entry(path, sha.clone(), 1)]
            )),
            "invalid_signed_field",
            "{path:?}"
        );
    }
    assert_eq!(
        code_of(release_message(
            "qa",
            "1.0.0",
            &[entry("a", sha.to_uppercase(), 1)]
        )),
        "invalid_signed_field"
    );
    assert_eq!(
        code_of(release_message(
            "qa",
            "1.0.0",
            &[entry("a", sha[..63].into(), 1)]
        )),
        "invalid_signed_field"
    );
    let unsorted = [entry("b", sha.clone(), 1), entry("a", sha.clone(), 1)];
    assert_eq!(
        code_of(release_message("qa", "1.0.0", &unsorted)),
        "envelope_not_canonical"
    );
    let duplicate = [entry("a", sha.clone(), 1), entry("a", sha.clone(), 1)];
    assert_eq!(
        code_of(release_message("qa", "1.0.0", &duplicate)),
        "envelope_not_canonical"
    );
    let upper_before_lower = [entry("B", sha.clone(), 1), entry("a", sha, 1)];
    release_message("qa", "1.0.0", &upper_before_lower).expect("bytewise: B < a");
}

#[test]
fn release_sign_writes_a_read_only_write_once_envelope() {
    let dir = TestDir::new("sign");
    let store = publish(&dir, "qa-summary", "1.0.0");
    let signing = key(1);
    let created = store
        .sign_release("qa-summary", "1.0.0", &signing)
        .expect("sign");
    assert!(matches!(created, SignOutcome::Created(_)));
    let path = store.release_signature_path("qa-summary", "1.0.0");
    let first = fs::read(&path).expect("sig file");
    assert_eq!(first, created.envelope().to_bytes().expect("bytes"));
    assert!(fs::metadata(&path).expect("meta").permissions().readonly());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).expect("meta").permissions().mode() & 0o777,
            0o444
        );
    }

    let again = store
        .sign_release("qa-summary", "1.0.0", &signing)
        .expect("re-sign");
    assert!(matches!(again, SignOutcome::AlreadySigned(_)));
    assert_eq!(fs::read(&path).expect("sig file"), first);

    assert_eq!(
        code_of(store.sign_release("qa-summary", "1.0.0", &key(2))),
        "signature_conflict"
    );
    assert_eq!(fs::read(&path).expect("sig file"), first);
    let leftovers: Vec<_> = fs::read_dir(store.release_path("qa-summary", "1.0.0"))
        .expect("dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(
        leftovers.len(),
        3,
        "files/, release.json and release.sig.json only: {leftovers:?}"
    );

    store
        .verify_release_signature("qa-summary", "1.0.0", &[signing.verifying_key()])
        .expect("verifies");
    assert_eq!(
        code_of(store.verify_release_signature("qa-summary", "1.0.0", &[key(2).verifying_key()])),
        "unknown_signer"
    );
}

#[test]
fn the_signed_manifest_is_rebuilt_from_the_files_not_taken_from_release_json_bytes() {
    let first = TestDir::new("rebuild-a");
    let second = TestDir::new("rebuild-b");
    let source = write_skill(&first.path().join("src"), "qa-summary", "body", &[]);
    let one = first.store();
    let two = second.store();
    one.add_release(&source, "1.0.0", Default::default())
        .expect("add");
    two.add_release(
        &source,
        "1.0.0",
        [("source".to_string(), "elsewhere".to_string())].into(),
    )
    .expect("add with provenance");
    assert_ne!(
        fs::read(one.release_path("qa-summary", "1.0.0").join("release.json")).expect("a"),
        fs::read(two.release_path("qa-summary", "1.0.0").join("release.json")).expect("b"),
    );
    let signing = key(1);
    let a = one
        .sign_release("qa-summary", "1.0.0", &signing)
        .expect("sign a");
    let b = two
        .sign_release("qa-summary", "1.0.0", &signing)
        .expect("sign b");
    assert_eq!(a.envelope(), b.envelope());
    let value = serde_json::to_value(a.envelope()).expect("json");
    assert!(value["manifest"].get("provenance").is_none());
    assert!(value["manifest"].get("schema").is_none());
}

#[test]
fn signing_a_release_whose_bytes_changed_is_refused_and_leaves_no_signature() {
    let dir = TestDir::new("sign-corrupt");
    let store = publish(&dir, "qa-summary", "1.0.0");
    let skill_md_path = store
        .release_path("qa-summary", "1.0.0")
        .join("files/SKILL.md");
    make_writable(&skill_md_path).expect("chmod");
    fs::write(&skill_md_path, "tampered").expect("tamper");
    assert_eq!(
        code_of(store.sign_release("qa-summary", "1.0.0", &key(1))),
        "integrity_mismatch"
    );
    assert!(!store.release_signature_path("qa-summary", "1.0.0").exists());
}

#[test]
fn a_signature_that_covers_other_bytes_is_reported_as_a_mismatch() {
    let dir = TestDir::new("sig-mismatch");
    let store = publish(&dir, "qa-summary", "1.0.0");
    publish_more(&dir, "qa-summary", "1.1.0");
    store
        .sign_release("qa-summary", "1.1.0", &key(1))
        .expect("sign");
    fs::copy(
        store.release_signature_path("qa-summary", "1.1.0"),
        store.release_signature_path("qa-summary", "1.0.0"),
    )
    .expect("copy");
    let manifest = store.manifest("qa-summary", "1.0.0").expect("manifest");
    assert_eq!(
        code_of(store.read_release_signature(&manifest)),
        "signature_mismatch"
    );
    fs::remove_file(store.release_signature_path("qa-summary", "1.0.0")).expect("rm");
    assert!(
        store
            .read_release_signature(&manifest)
            .expect("read")
            .is_none()
    );
    fs::write(
        store.release_signature_path("qa-summary", "1.0.0"),
        b"{not json",
    )
    .expect("write");
    assert_eq!(
        code_of(store.read_release_signature(&manifest)),
        "invalid_signature_file"
    );
}

#[test]
fn a_signed_channel_update_stores_a_signature_for_exactly_its_revision() {
    let dir = TestDir::new("chan-sign");
    let store = publish(&dir, "qa-summary", "1.0.0");
    let signing = key(1);
    let state = store
        .set_channel_releases(
            "stable",
            &[release_ref("qa-summary", "1.0.0")],
            0,
            Some(&signing),
        )
        .expect("set");
    assert_eq!(state.revision, 1);
    let view = store.read_channel_view("stable").expect("view");
    let ChannelSignature::Signed(envelope) = &view.signature else {
        panic!("expected a signed channel, got {:?}", view.signature);
    };
    assert_eq!(envelope.channel.revision, state.revision);
    assert_eq!(envelope.channel.name, "stable");
    assert!(envelope.describes("stable", &state));
    let verified = store
        .verify_channel_signature("stable", &[signing.verifying_key()])
        .expect("verifies");
    assert_eq!(verified.signer, signing.verifying_key().id());
    assert_eq!(
        code_of(store.verify_channel_signature("stable", &[key(2).verifying_key()])),
        "unknown_signer"
    );
    let on_disk = fs::read(dir.path().join("store/channels/stable.sig.json")).expect("sig file");
    assert_eq!(on_disk, envelope.to_bytes().expect("bytes"));
}

#[test]
fn a_channel_signature_with_a_damaged_signature_pairs_with_the_channel_but_never_verifies() {
    let dir = TestDir::new("chan-damaged-sig");
    let store = publish(&dir, "qa-summary", "1.0.0");
    let signing = key(1);
    store
        .set_channel_releases(
            "stable",
            &[release_ref("qa-summary", "1.0.0")],
            0,
            Some(&signing),
        )
        .expect("signed");
    let sig_path = dir.path().join("store/channels/stable.sig.json");
    let mut envelope: Value =
        serde_json::from_slice(&fs::read(&sig_path).expect("sig")).expect("json");
    let sig = envelope["sig"].as_str().expect("sig").to_string();
    let flipped = if sig.starts_with('0') { "1" } else { "0" };
    envelope["sig"] = json!(format!("{flipped}{}", &sig[1..]));
    fs::write(&sig_path, serde_json::to_vec(&envelope).expect("bytes")).expect("damage");
    assert_eq!(
        store
            .read_channel_view("stable")
            .expect("view")
            .signature
            .status(),
        "signed"
    );
    assert_eq!(
        code_of(store.verify_channel_signature("stable", &[signing.verifying_key()])),
        "bad_signature"
    );

    let other = key(2).verifying_key();
    envelope["sig"] = json!(sig);
    envelope["signer"] = json!(other.id());
    fs::write(&sig_path, serde_json::to_vec(&envelope).expect("bytes")).expect("relabel");
    assert_eq!(
        code_of(store.verify_channel_signature("stable", &[other])),
        "bad_signature"
    );
}

#[test]
fn an_unsigned_update_after_a_signed_one_is_a_mismatch_never_valid() {
    let dir = TestDir::new("chan-stale");
    let store = publish(&dir, "qa-summary", "1.0.0");
    publish_more(&dir, "qa-summary", "1.1.0");
    store
        .set_channel_releases(
            "stable",
            &[release_ref("qa-summary", "1.0.0")],
            0,
            Some(&key(1)),
        )
        .expect("signed");
    store
        .set_channel("stable", "qa-summary", "1.1.0", 1)
        .expect("unsigned");
    let view = store.read_channel_view("stable").expect("view");
    assert_eq!(view.state.revision, 2);
    let ChannelSignature::Mismatch(reason) = &view.signature else {
        panic!("expected mismatch, got {:?}", view.signature);
    };
    assert!(
        reason.contains("revision 1") && reason.contains("revision 2"),
        "{reason}"
    );
    assert_eq!(
        code_of(store.verify_channel_signature("stable", &[key(1).verifying_key()])),
        "signature_mismatch"
    );
}

#[test]
fn a_signature_for_another_state_or_a_damaged_file_is_a_mismatch() {
    let dir = TestDir::new("chan-mismatch");
    let store = publish(&dir, "qa-summary", "1.0.0");
    publish_more(&dir, "qa-summary", "1.1.0");
    let signing = key(1);
    store
        .set_channel_releases(
            "stable",
            &[release_ref("qa-summary", "1.0.0")],
            0,
            Some(&signing),
        )
        .expect("rev 1");
    let sig_path = dir.path().join("store/channels/stable.sig.json");
    let revision_one = fs::read(&sig_path).expect("rev 1 signature");
    store
        .set_channel_releases(
            "stable",
            &[release_ref("qa-summary", "1.1.0")],
            1,
            Some(&signing),
        )
        .expect("rev 2");
    assert_eq!(
        store
            .read_channel_view("stable")
            .expect("view")
            .signature
            .status(),
        "signed"
    );

    fs::write(&sig_path, &revision_one).expect("put the old signature back");
    assert_eq!(
        store
            .read_channel_view("stable")
            .expect("view")
            .signature
            .status(),
        "mismatch"
    );

    let mut forged: Value = serde_json::from_slice(&revision_one).expect("json");
    forged["channel"]["revision"] = json!(2);
    fs::write(&sig_path, serde_json::to_vec(&forged).expect("bytes")).expect("forge revision");
    let view = store.read_channel_view("stable").expect("view");
    assert_eq!(
        view.signature.status(),
        "mismatch",
        "same revision, different content"
    );
    assert_eq!(
        code_of(store.verify_channel_signature("stable", &[signing.verifying_key()])),
        "signature_mismatch"
    );

    fs::write(&sig_path, b"garbage").expect("garbage");
    assert_eq!(
        store
            .read_channel_view("stable")
            .expect("view")
            .signature
            .status(),
        "mismatch"
    );
    fs::remove_file(&sig_path).expect("rm");
    assert_eq!(
        store
            .read_channel_view("stable")
            .expect("view")
            .signature
            .status(),
        "unsigned"
    );
}

#[test]
fn set_many_activates_every_release_in_one_revision() {
    let dir = TestDir::new("many");
    let store = publish(&dir, "alpha", "1.0.0");
    publish_more(&dir, "beta", "2.0.0");
    let state = store
        .set_channel_releases(
            "stable",
            &[release_ref("alpha", "1.0.0"), release_ref("beta", "2.0.0")],
            0,
            None,
        )
        .expect("set many");
    assert_eq!(state.revision, 1);
    assert_eq!(state.active.len(), 2);
    assert_eq!(state.retained.len(), 2);
    assert_eq!(store.read_channel("stable").expect("read"), state);
}

#[test]
fn set_many_is_all_or_nothing() {
    let dir = TestDir::new("many-atomic");
    let store = publish(&dir, "alpha", "1.0.0");
    publish_more(&dir, "beta", "2.0.0");
    store
        .set_channel("stable", "alpha", "1.0.0", 0)
        .expect("seed");
    let before = fs::read(dir.path().join("store/channels/stable.json")).expect("channel");

    let missing = [release_ref("beta", "2.0.0"), release_ref("alpha", "9.9.9")];
    assert_eq!(
        code_of(store.set_channel_releases("stable", &missing, 1, None)),
        "unknown_release"
    );
    let duplicate = [release_ref("alpha", "1.0.0"), release_ref("alpha", "1.0.1")];
    assert_eq!(
        code_of(store.set_channel_releases("stable", &duplicate, 1, None)),
        "duplicate_skill"
    );
    assert_eq!(
        code_of(store.set_channel_releases("stable", &[], 1, None)),
        "no_releases"
    );
    let stale = [release_ref("beta", "2.0.0")];
    assert_eq!(
        code_of(store.set_channel_releases("stable", &stale, 0, None)),
        "stale_revision"
    );

    assert_eq!(
        fs::read(dir.path().join("store/channels/stable.json")).expect("channel"),
        before
    );
    assert_eq!(store.read_channel("stable").expect("read").revision, 1);
    assert!(
        !store
            .read_channel("stable")
            .expect("read")
            .active
            .contains_key("beta")
    );
}

#[test]
fn revoke_is_a_compare_and_swap_that_records_the_reason() {
    let dir = TestDir::new("revoke-cas");
    let store = publish(&dir, "alpha", "1.0.0");
    publish_more(&dir, "alpha", "1.1.0");
    store
        .set_channel("stable", "alpha", "1.0.0", 0)
        .expect("1.0.0");
    store
        .set_channel("stable", "alpha", "1.1.0", 1)
        .expect("1.1.0");
    let revocation = Revocation {
        release: release_ref("alpha", "1.0.0"),
        reason: "bad-prompt".into(),
        replace_with: None,
    };
    assert_eq!(
        code_of(store.revoke_release("stable", &revocation, 1, None)),
        "stale_revision"
    );
    assert_eq!(store.read_channel("stable").expect("read").revoked.len(), 0);
    let state = store
        .revoke_release("stable", &revocation, 2, None)
        .expect("revoke");
    assert_eq!(state.revision, 3);
    assert!(state.is_revoked("alpha", "1.0.0"));
    assert_eq!(
        state.revoked_entry("alpha", "1.0.0").expect("entry").reason,
        "bad-prompt"
    );
    assert_eq!(
        state.active["alpha"], "1.1.0",
        "revoking a non-active release keeps the active one"
    );
    assert!(
        state.is_retained("alpha", "1.0.0"),
        "the digest anchor stays"
    );
}

#[test]
fn revoking_the_active_release_without_a_replacement_leaves_the_skill_inactive() {
    let dir = TestDir::new("revoke-active");
    let store = publish(&dir, "alpha", "1.0.0");
    store
        .set_channel("stable", "alpha", "1.0.0", 0)
        .expect("set");
    let revocation = Revocation {
        release: release_ref("alpha", "1.0.0"),
        reason: "leak".into(),
        replace_with: None,
    };
    let state = store
        .revoke_release("stable", &revocation, 1, None)
        .expect("revoke");
    assert!(state.active.is_empty());
    assert_eq!(state.revision, 2);
}

#[test]
fn replace_with_swaps_the_active_release_in_the_same_revision() {
    let dir = TestDir::new("revoke-replace");
    let store = publish(&dir, "alpha", "1.0.0");
    publish_more(&dir, "alpha", "1.1.0");
    store
        .set_channel("stable", "alpha", "1.0.0", 0)
        .expect("set");
    let revocation = Revocation {
        release: release_ref("alpha", "1.0.0"),
        reason: "leak".into(),
        replace_with: Some(release_ref("alpha", "1.1.0")),
    };
    let state = store
        .revoke_release("stable", &revocation, 1, Some(&key(1)))
        .expect("revoke");
    assert_eq!(state.revision, 2);
    assert_eq!(state.active["alpha"], "1.1.0");
    assert!(state.is_retained("alpha", "1.1.0"));
    store
        .verify_channel_signature("stable", &[key(1).verifying_key()])
        .expect("revocation is signed with its revision");
    let view = store.read_channel_view("stable").expect("view");
    let ChannelSignature::Signed(envelope) = view.signature else {
        panic!("signed");
    };
    assert_eq!(envelope.channel.revoked.len(), 1);
    assert_eq!(envelope.channel.revoked[0].reason, "leak");
}

#[test]
fn a_revoked_release_cannot_be_activated_again() {
    let dir = TestDir::new("revoke-block");
    let store = publish(&dir, "alpha", "1.0.0");
    publish_more(&dir, "alpha", "1.1.0");
    store
        .set_channel("stable", "alpha", "1.0.0", 0)
        .expect("set");
    let revocation = Revocation {
        release: release_ref("alpha", "1.0.0"),
        reason: "leak".into(),
        replace_with: None,
    };
    store
        .revoke_release("stable", &revocation, 1, None)
        .expect("revoke");
    assert_eq!(
        code_of(store.set_channel("stable", "alpha", "1.0.0", 2)),
        "release_revoked"
    );
    let both = [release_ref("alpha", "1.1.0"), release_ref("alpha", "1.0.0")];
    assert_eq!(
        code_of(store.set_channel_releases("stable", &both, 2, None)),
        "duplicate_skill"
    );
    let via_replace = Revocation {
        release: release_ref("alpha", "1.1.0"),
        reason: "x".into(),
        replace_with: Some(release_ref("alpha", "1.0.0")),
    };
    store
        .set_channel("stable", "alpha", "1.1.0", 2)
        .expect("activate 1.1.0");
    assert_eq!(
        code_of(store.revoke_release("stable", &via_replace, 3, None)),
        "release_revoked"
    );
    assert_eq!(store.read_channel("stable").expect("read").revision, 3);
}

#[test]
fn revocation_requests_are_validated() {
    let dir = TestDir::new("revoke-invalid");
    let store = publish(&dir, "alpha", "1.0.0");
    publish_more(&dir, "alpha", "1.1.0");
    store
        .set_channel("stable", "alpha", "1.0.0", 0)
        .expect("set");
    let request =
        |release: ReleaseRef, reason: &str, replace_with: Option<ReleaseRef>| Revocation {
            release,
            reason: reason.into(),
            replace_with,
        };
    for reason in ["", "Upper", "has space", "dot.dot", &"a".repeat(65)] {
        let bad = request(release_ref("alpha", "1.0.0"), reason, None);
        assert_eq!(
            code_of(store.revoke_release("stable", &bad, 1, None)),
            "invalid_reason",
            "{reason}"
        );
    }
    let never_active = request(release_ref("alpha", "1.1.0"), "x", None);
    assert_eq!(
        code_of(store.revoke_release("stable", &never_active, 1, None)),
        "unknown_release"
    );
    let other_skill = request(
        release_ref("alpha", "1.0.0"),
        "x",
        Some(release_ref("beta", "1.0.0")),
    );
    assert_eq!(
        code_of(store.revoke_release("stable", &other_skill, 1, None)),
        "invalid_replacement"
    );
    let same_version = request(
        release_ref("alpha", "1.0.0"),
        "x",
        Some(release_ref("alpha", "1.0.0")),
    );
    assert_eq!(
        code_of(store.revoke_release("stable", &same_version, 1, None)),
        "invalid_replacement"
    );
    let missing = request(
        release_ref("alpha", "1.0.0"),
        "x",
        Some(release_ref("alpha", "9.9.9")),
    );
    assert_eq!(
        code_of(store.revoke_release("stable", &missing, 1, None)),
        "unknown_release"
    );

    store
        .set_channel("stable", "alpha", "1.1.0", 1)
        .expect("move active");
    let pointless = request(
        release_ref("alpha", "1.0.0"),
        "x",
        Some(release_ref("alpha", "1.1.0")),
    );
    assert_eq!(
        code_of(store.revoke_release("stable", &pointless, 2, None)),
        "invalid_replacement"
    );
    let ok = request(release_ref("alpha", "1.0.0"), "x", None);
    store
        .revoke_release("stable", &ok, 2, None)
        .expect("revoke");
    assert_eq!(
        code_of(store.revoke_release("stable", &ok, 3, None)),
        "already_revoked"
    );
    assert_eq!(store.read_channel("stable").expect("read").revision, 3);
}

#[test]
fn a_channel_file_that_activates_a_revoked_release_is_invalid() {
    let dir = TestDir::new("revoke-corrupt");
    let store = publish(&dir, "alpha", "1.0.0");
    store
        .set_channel("stable", "alpha", "1.0.0", 0)
        .expect("set");
    let path = dir.path().join("store/channels/stable.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&path).expect("read")).expect("json");
    value["revoked"] = json!([{ "release": "alpha@1.0.0", "reason": "leak" }]);
    fs::write(&path, serde_json::to_vec(&value).expect("bytes")).expect("write");
    assert_eq!(code_of(store.read_channel("stable")), "invalid_channel");
    value["active"] = json!({});
    value["revoked"] = json!([{ "release": "alpha@1.0.0", "reason": "Bad Reason" }]);
    fs::write(&path, serde_json::to_vec(&value).expect("bytes")).expect("write");
    assert_eq!(code_of(store.read_channel("stable")), "invalid_channel");
    value["revoked"] = json!([{ "release": "ghost@1.0.0", "reason": "leak" }]);
    fs::write(&path, serde_json::to_vec(&value).expect("bytes")).expect("write");
    assert_eq!(code_of(store.read_channel("stable")), "invalid_channel");
}

fn release_envelope_text() -> String {
    let envelope = ReleaseEnvelope::sign(&key(1), "qa-summary", "1.0.0", &files()).expect("sign");
    String::from_utf8(envelope.to_bytes().expect("bytes")).expect("utf8")
}

fn channel_envelope_text() -> String {
    let envelope = ChannelEnvelope::sign(&key(1), "stable", &sample_state()).expect("sign");
    String::from_utf8(envelope.to_bytes().expect("bytes")).expect("utf8")
}

#[test]
fn release_envelopes_with_escapes_non_ascii_or_duplicate_keys_are_refused() {
    let good = release_envelope_text();
    ReleaseEnvelope::parse(good.as_bytes()).expect("control");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "unicode escape",
            good.replace("\"qa-summary\"", "\"qa\\u002dsummary\"")
                .into_bytes(),
        ),
        (
            "slash escape",
            good.replace("references/a.md", "references\\/a.md")
                .into_bytes(),
        ),
        (
            "non-ascii path",
            good.replace("references/a.md", "references/\u{e9}.md")
                .into_bytes(),
        ),
        (
            "non-ascii outside strings",
            good.replace("{\"schema\"", "\u{a0}{\"schema\"")
                .into_bytes(),
        ),
        (
            "duplicate top key",
            good.replacen("\"schema\":1", "\"schema\":1,\"schema\":1", 1)
                .into_bytes(),
        ),
        (
            "duplicate manifest key",
            good.replacen(
                "\"version\":\"1.0.0\"",
                "\"version\":\"1.0.0\",\"version\":\"1.0.0\"",
                1,
            )
            .into_bytes(),
        ),
        (
            "duplicate file key",
            good.replacen("\"size\":6", "\"size\":6,\"size\":6", 1)
                .into_bytes(),
        ),
    ];
    for (label, bytes) in cases {
        assert_eq!(
            code_of(ReleaseEnvelope::parse(&bytes)),
            "invalid_envelope",
            "{label}"
        );
    }
}

#[test]
fn channel_envelopes_with_escapes_non_ascii_or_duplicate_keys_are_refused() {
    let good = channel_envelope_text();
    ChannelEnvelope::parse(good.as_bytes()).expect("control");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "duplicate key in the active map",
            good.replace(
                "\"active\":{\"qa-summary\":\"1.0.0\"}",
                "\"active\":{\"qa-summary\":\"1.0.0\",\"qa-summary\":\"1.0.0\"}",
            )
            .into_bytes(),
        ),
        (
            "duplicate key with another value",
            good.replace(
                "\"active\":{\"qa-summary\":\"1.0.0\"}",
                "\"active\":{\"qa-summary\":\"1.0.0\",\"qa-summary\":\"9.9.9\"}",
            )
            .into_bytes(),
        ),
        (
            "unicode escape in the channel name",
            good.replace("\"stable\"", "\"st\\u0061ble\"").into_bytes(),
        ),
        (
            "non-ascii reason",
            good.replace("key-compromise_1", "key-compromise_\u{e9}")
                .into_bytes(),
        ),
        (
            "duplicate key in a retained entry",
            good.replacen("\"release\":", "\"release\":\"x\",\"release\":", 1)
                .into_bytes(),
        ),
    ];
    for (label, bytes) in cases {
        assert_eq!(
            code_of(ChannelEnvelope::parse(&bytes)),
            "invalid_envelope",
            "{label}"
        );
    }
}

#[derive(serde::Serialize)]
struct PreRevocationChannel {
    schema: u32,
    revision: u64,
    active: std::collections::BTreeMap<String, String>,
    retained: Vec<RetainedRelease>,
}

#[test]
fn a_channel_without_revocations_is_stored_byte_identical_to_the_previous_format() {
    let dir = TestDir::new("p0b-bytes");
    let store = publish(&dir, "alpha", "1.0.0");
    let state = store
        .set_channel("stable", "alpha", "1.0.0", 0)
        .expect("set");
    let previous = PreRevocationChannel {
        schema: state.schema,
        revision: state.revision,
        active: state.active.clone(),
        retained: state.retained.clone(),
    };
    let on_disk = fs::read(dir.path().join("store/channels/stable.json")).expect("channel");
    assert_eq!(
        on_disk,
        serde_json::to_vec_pretty(&previous).expect("bytes")
    );
    assert!(
        !String::from_utf8(on_disk.clone())
            .expect("utf8")
            .contains("revoked")
    );
    assert_eq!(store.read_channel("stable").expect("read"), state);

    let revocation = Revocation {
        release: release_ref("alpha", "1.0.0"),
        reason: "leak".into(),
        replace_with: None,
    };
    store
        .revoke_release("stable", &revocation, 1, None)
        .expect("revoke");
    let revoked =
        fs::read_to_string(dir.path().join("store/channels/stable.json")).expect("channel");
    assert!(revoked.contains("\"revoked\""));
    assert_eq!(store.read_channel("stable").expect("read").revoked.len(), 1);
}

fn forge_crowded_channel(dir: &TestDir, versions: usize, active_version: usize) {
    let retained: Vec<Value> = (0..versions)
        .map(|index| {
            json!({
                "release": format!("alpha@1.0.{index}"),
                "manifestSha256": sha256_lower_hex(format!("{index}").as_bytes()),
            })
        })
        .collect();
    let state = json!({
        "schema": 2,
        "revision": 7,
        "active": { "alpha": format!("1.0.{active_version}") },
        "retained": retained,
    });
    let channels = dir.path().join("store/channels");
    fs::create_dir_all(&channels).expect("channels dir");
    fs::write(
        channels.join("stable.json"),
        serde_json::to_vec_pretty(&state).expect("bytes"),
    )
    .expect("write");
}

#[test]
fn a_signed_update_that_outgrows_the_envelope_fails_clearly_and_prune_recovers() {
    let dir = TestDir::new("prune-limit");
    let store = publish(&dir, "beta", "2.0.0");
    forge_crowded_channel(&dir, 700, 699);
    let signing = key(1);

    let err = store
        .set_channel_releases("stable", &[release_ref("beta", "2.0.0")], 7, Some(&signing))
        .expect_err("the retained list is too long to sign");
    assert_eq!(err.code(), "envelope_too_large");
    assert!(err.to_string().contains("channel prune"), "{err}");
    assert_eq!(
        store.read_channel("stable").expect("read").revision,
        7,
        "nothing was written"
    );
    assert!(!dir.path().join("store/channels/stable.sig.json").exists());

    let pruned = store
        .prune_channel("stable", 5, 7, Some(&signing))
        .expect("prune");
    assert_eq!(pruned.revision, 8);
    assert_eq!(pruned.retained.len(), 5);
    assert_eq!(pruned.active["alpha"], "1.0.699");
    store
        .verify_channel_signature("stable", &[signing.verifying_key()])
        .expect("the pruned state is signed");

    let after = store
        .set_channel_releases("stable", &[release_ref("beta", "2.0.0")], 8, Some(&signing))
        .expect("signing works again");
    assert_eq!(after.revision, 9);
}

#[test]
fn prune_keeps_the_newest_per_skill_the_active_release_and_every_revoked_one() {
    let dir = TestDir::new("prune-rules");
    let store = dir.store();
    forge_crowded_channel(&dir, 10, 2);
    let path = dir.path().join("store/channels/stable.json");
    let mut state: Value = serde_json::from_slice(&fs::read(&path).expect("read")).expect("json");
    state["revoked"] = json!([{ "release": "alpha@1.0.0", "reason": "leak" }]);
    state["retained"]
        .as_array_mut()
        .expect("retained")
        .push(json!({ "release": "beta@1.0.0", "manifestSha256": sha256_lower_hex(b"beta") }));
    fs::write(&path, serde_json::to_vec_pretty(&state).expect("bytes")).expect("write");

    assert_eq!(
        code_of(store.prune_channel("stable", 0, 7, None)),
        "invalid_keep"
    );
    assert_eq!(
        code_of(store.prune_channel("stable", 3, 6, None)),
        "stale_revision"
    );

    let pruned = store.prune_channel("stable", 3, 7, None).expect("prune");
    let kept: Vec<&str> = pruned.retained.iter().map(|r| r.release.as_str()).collect();
    assert_eq!(
        kept,
        [
            "alpha@1.0.0",
            "alpha@1.0.2",
            "alpha@1.0.7",
            "alpha@1.0.8",
            "alpha@1.0.9",
            "beta@1.0.0"
        ],
        "revoked 1.0.0 and active 1.0.2 survive besides the newest three; beta is untouched"
    );
    assert!(pruned.is_revoked("alpha", "1.0.0"));
    assert_eq!(pruned.active["alpha"], "1.0.2");
    assert_eq!(store.read_channel("stable").expect("read"), pruned);
    assert_eq!(
        code_of(store.prune_channel("stable", 3, 8, None)),
        "nothing_to_prune"
    );
    assert_eq!(store.read_channel("stable").expect("read").revision, 8);
}

#[test]
fn key_metadata_is_judged_by_kind_owner_and_mode_in_that_order() {
    use af_skill_bundle::store::keys::check_key_meta;
    assert_eq!(check_key_meta(true, 1000, 1000, 0o100600), Ok(()));
    assert_eq!(check_key_meta(true, 1000, 1000, 0o400), Ok(()));
    assert_eq!(
        check_key_meta(false, 1000, 1000, 0o600),
        Err("is not a regular file".to_string())
    );
    assert_eq!(
        check_key_meta(true, 0, 1000, 0o600),
        Err("is not owned by the current user".to_string())
    );
    assert_eq!(
        check_key_meta(true, 1000, 0, 0o600),
        Err("is not owned by the current user".to_string())
    );
    for mode in [0o640, 0o604, 0o660, 0o606, 0o644, 0o777] {
        let reason = check_key_meta(true, 7, 7, mode).expect_err("shared access");
        assert!(
            reason.starts_with("is accessible by group or others"),
            "{mode:o}: {reason}"
        );
    }
    assert_eq!(
        check_key_meta(false, 0, 1000, 0o777),
        Err("is not a regular file".to_string()),
        "the kind is judged before the owner"
    );
    assert_eq!(
        check_key_meta(true, 0, 1000, 0o777),
        Err("is not owned by the current user".to_string()),
        "the owner is judged before the mode"
    );
}

#[cfg(unix)]
#[test]
fn a_signing_key_owned_by_someone_else_is_refused_whoever_runs_the_test() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = TestDir::new("keyowner");
    let (private, public) = (dir.path().join("k.key"), dir.path().join("k.pub"));
    write_key_pair(&key(7), &private, &public).expect("write");
    SigningKey::read(&private).expect("own private key is accepted");

    let current_user = rustix::process::geteuid().as_raw();
    let foreign = if current_user == 0 {
        std::os::unix::fs::chown(&private, Some(4242), None).expect("chown as root");
        private.clone()
    } else {
        let passwd = Path::new("/etc/passwd");
        assert_ne!(fs::metadata(passwd).expect("meta").uid(), current_user);
        passwd.to_path_buf()
    };
    let err = SigningKey::read(&foreign).expect_err("owned by someone else");
    assert!(
        err.to_string().contains("not owned by the current user"),
        "{err}"
    );

    let _ = fs::set_permissions(&private, fs::Permissions::from_mode(0o600));
}

#[cfg(unix)]
#[test]
fn a_signing_key_path_that_is_a_directory_is_refused_as_not_a_regular_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TestDir::new("keydir");
    let folder = dir.path().join("keys");
    fs::create_dir(&folder).expect("dir");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).expect("chmod");
    let err = SigningKey::read(&folder).expect_err("a directory is not a key");
    assert!(err.to_string().contains("not a regular file"), "{err}");

    use std::os::unix::fs::symlink;
    let (private, public) = (dir.path().join("k.key"), dir.path().join("k.pub"));
    write_key_pair(&key(7), &private, &public).expect("write");
    let loose = dir.path().join("loose.key");
    fs::copy(&private, &loose).expect("copy");
    fs::set_permissions(&loose, fs::Permissions::from_mode(0o644)).expect("chmod");
    let link = dir.path().join("link.key");
    symlink(&loose, &link).expect("symlink");
    assert_eq!(
        code_of(SigningKey::read(&link)),
        "invalid_key",
        "a link to a loose file is judged by the target"
    );
    let good_link = dir.path().join("good-link.key");
    symlink(&private, &good_link).expect("symlink");
    SigningKey::read(&good_link).expect("a link to a private file is fine");
}
