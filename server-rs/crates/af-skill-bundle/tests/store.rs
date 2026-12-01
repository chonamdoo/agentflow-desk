use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

use af_skill_bundle::store::frontmatter::parse_skill_frontmatter;
use af_skill_bundle::store::intake::AddOutcome;
use af_skill_bundle::store::paths::{validate_rel_path, validate_version};
use af_skill_bundle::store::{ChannelState, SkillStore};
use af_skill_bundle::tree::sha256_lower_hex;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("store-{label}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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

fn open_store(dir: &TestDir) -> SkillStore {
    SkillStore::new(dir.path().join("store"))
}

#[test]
fn frontmatter_passes_scalars_and_one_nested_mapping_through_as_strings() {
    let parsed = parse_skill_frontmatter(
        "---\nname: demo\ndescription: \"A \\\"quoted\\\" text\"\nlicense: 'it''s MIT'\nmetadata:\n  version: \"2\"\n  owner: qa # trailing\n---\nbody\n",
    )
    .expect("parse");
    assert_eq!(parsed.name, "demo");
    assert_eq!(parsed.description, "A \"quoted\" text");
    assert_eq!(parsed.fields["license"], "it's MIT");
    assert_eq!(parsed.fields["metadata"]["version"], "2");
    assert_eq!(parsed.fields["metadata"]["owner"], "qa");
}

#[test]
fn frontmatter_rejects_missing_fields_bad_names_and_unsupported_yaml() {
    let cases = [
        "no frontmatter\n",
        "---\nname: demo\n---\n",
        "---\ndescription: only\n---\n",
        "---\nname: Demo\ndescription: x\n---\n",
        "---\nname: demo\ndescription: x\n",
        "---\nname: demo\nname: demo\ndescription: x\n---\n",
        "---\nname: demo\ndescription: >\n  folded\n---\n",
        "---\nname: demo\ndescription: x\nallowed-tools: [Read]\n---\n",
        "---\nname: demo\ndescription: x\n  stray: 1\n---\n",
        "---\nname: demo\ndescription:\n---\n",
    ];
    for case in cases {
        assert!(
            parse_skill_frontmatter(case).is_err(),
            "must reject {case:?}"
        );
    }
    let long = format!("---\nname: demo\ndescription: {}\n---\n", "x".repeat(1025));
    assert!(parse_skill_frontmatter(&long).is_err());
}

#[test]
fn versions_and_paths_follow_the_allowlist() {
    for ok in ["0.0.0", "1.2.3", "10.20.30"] {
        validate_version(ok).expect(ok);
    }
    for bad in [
        "1.0",
        "01.0.0",
        "1.0.0-rc1",
        "v1.0.0",
        "1..0",
        "1.0.0.0",
        "",
    ] {
        assert!(validate_version(bad).is_err(), "must reject {bad:?}");
    }
    for ok in [
        "SKILL.md",
        "references/a.md",
        "scripts/x/y.sh",
        "assets/i.png",
    ] {
        validate_rel_path(ok).expect(ok);
    }
    for bad in [
        "README.md",
        "docs/a.md",
        "references",
        "references/../SKILL.md",
        "/SKILL.md",
        "references/.hidden",
        ".git/config",
        "references/a b.md",
        "references//a.md",
        "references\\a.md",
    ] {
        assert!(validate_rel_path(bad).is_err(), "must reject {bad:?}");
    }
}

#[test]
fn identical_readd_is_a_noop_and_different_bytes_are_refused_without_writing() {
    let dir = TestDir::new("immutable");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "v1 body", &[("references/a.md", b"a")]);

    let first = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("first add");
    assert!(matches!(first, AddOutcome::Created(_)));
    let release_json = store.release_path("demo", "1.0.0").join("release.json");
    let before = fs::read(&release_json).expect("release.json");

    let mut provenance = BTreeMap::new();
    provenance.insert("source".to_string(), "other".to_string());
    let again = store
        .add_release(&src, "1.0.0", provenance)
        .expect("re-add");
    assert!(matches!(again, AddOutcome::AlreadyPresent(_)));
    assert_eq!(fs::read(&release_json).expect("release.json"), before);

    fs::write(src.join("references/a.md"), b"changed").expect("modify source");
    let err = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect_err("conflict");
    assert_eq!(err.code(), "release_conflict");
    assert_eq!(fs::read(&release_json).expect("release.json"), before);
    let stored = fs::read(
        store
            .release_path("demo", "1.0.0")
            .join("files/references/a.md"),
    )
    .expect("stored file");
    assert_eq!(stored, b"a");

    let leftovers: Vec<_> = fs::read_dir(store.root().join("releases/demo"))
        .expect("read releases/demo")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(leftovers.len(), 1, "no staging leftovers: {leftovers:?}");
}

#[test]
fn identical_readd_of_a_tampered_release_is_refused() {
    let dir = TestDir::new("readd-tampered");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "body", &[]);
    store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    fs::write(
        store.release_path("demo", "1.0.0").join("files/SKILL.md"),
        b"tampered",
    )
    .expect("tamper");
    let err = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect_err("tampered existing release");
    assert_eq!(err.code(), "integrity_mismatch");
}

#[test]
fn verification_detects_same_size_edits_truncation_deletion_and_replacement() {
    let dir = TestDir::new("verify");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "body", &[("references/a.md", b"abcd")]);
    store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    store.verify_release("demo", "1.0.0").expect("intact");

    let target = store
        .release_path("demo", "1.0.0")
        .join("files/references/a.md");
    type Mutation<'a> = Box<dyn Fn() + 'a>;
    let mutations: [(&str, Mutation<'_>); 4] = [
        (
            "same-size edit",
            Box::new(|| fs::write(&target, b"abce").unwrap()),
        ),
        ("truncate", Box::new(|| fs::write(&target, b"abc").unwrap())),
        ("delete", Box::new(|| fs::remove_file(&target).unwrap())),
        (
            "replace with directory",
            Box::new(|| {
                let _ = fs::remove_file(&target);
                fs::create_dir(&target).unwrap();
            }),
        ),
    ];
    for (label, mutate) in mutations {
        let _ = fs::remove_dir(&target);
        fs::write(&target, b"abcd").expect("restore");
        store.verify_release("demo", "1.0.0").expect("restored");
        mutate();
        let err = store.verify_release("demo", "1.0.0").expect_err(label);
        assert_eq!(err.code(), "integrity_mismatch", "{label}");
    }
}

#[cfg(unix)]
#[test]
fn verification_refuses_a_symlink_even_to_identical_bytes() {
    let dir = TestDir::new("verify-symlink");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "body", &[("references/a.md", b"abcd")]);
    store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let target = store
        .release_path("demo", "1.0.0")
        .join("files/references/a.md");
    let copy = dir.path().join("copy.md");
    fs::write(&copy, b"abcd").expect("copy");
    fs::remove_file(&target).expect("remove");
    std::os::unix::fs::symlink(&copy, &target).expect("symlink");
    let err = store.verify_release("demo", "1.0.0").expect_err("symlink");
    assert_eq!(err.code(), "integrity_mismatch");
}

#[test]
fn cached_manifest_is_reloaded_when_release_json_changes() {
    let dir = TestDir::new("cache");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "body", &[]);
    store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let first = store.manifest("demo", "1.0.0").expect("manifest");
    let again = store.manifest("demo", "1.0.0").expect("manifest");
    assert!(std::sync::Arc::ptr_eq(&first, &again));

    fs::write(
        store.release_path("demo", "1.0.0").join("release.json"),
        b"{\"schema\":1}",
    )
    .expect("rewrite release.json");
    assert!(store.manifest("demo", "1.0.0").is_err());
}

#[test]
fn channel_set_is_compare_and_swap_and_keeps_every_activated_version() {
    let dir = TestDir::new("channel");
    let store = open_store(&dir);
    for (version, body) in [("1.0.0", "one"), ("2.0.0", "two")] {
        let src = write_skill(dir.path(), "demo", body, &[]);
        store
            .add_release(&src, version, BTreeMap::new())
            .expect("add");
    }
    assert_eq!(
        store.read_channel("stable").expect("empty"),
        ChannelState::empty()
    );

    let first = store
        .set_channel("stable", "demo", "1.0.0", 0)
        .expect("set v1");
    assert_eq!(first.revision, 1);
    let second = store
        .set_channel("stable", "demo", "2.0.0", 1)
        .expect("set v2");
    assert_eq!(second.active["demo"], "2.0.0");
    let rollback = store
        .set_channel("stable", "demo", "1.0.0", 2)
        .expect("rollback");
    assert_eq!(rollback.revision, 3);
    assert_eq!(rollback.active["demo"], "1.0.0");
    assert_eq!(rollback.retained, ["demo@1.0.0", "demo@2.0.0"]);

    let channel_file = store.root().join("channels/stable.json");
    let before = fs::read(&channel_file).expect("channel file");
    let err = store
        .set_channel("stable", "demo", "2.0.0", 2)
        .expect_err("stale");
    assert_eq!(err.code(), "stale_revision");
    assert_eq!(fs::read(&channel_file).expect("channel file"), before);

    let missing = store
        .set_channel("stable", "demo", "9.9.9", 3)
        .expect_err("missing release");
    assert_eq!(missing.code(), "unknown_release");
    assert_eq!(fs::read(&channel_file).expect("channel file"), before);
}

#[test]
fn channel_set_refuses_a_release_that_fails_verification() {
    let dir = TestDir::new("channel-tampered");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "body", &[]);
    store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    fs::write(
        store.release_path("demo", "1.0.0").join("files/SKILL.md"),
        b"tampered",
    )
    .expect("tamper");
    let err = store
        .set_channel("stable", "demo", "1.0.0", 0)
        .expect_err("tampered");
    assert_eq!(err.code(), "integrity_mismatch");
    assert!(!store.root().join("channels/stable.json").exists());
}

#[test]
fn inconsistent_channel_files_are_rejected() {
    let dir = TestDir::new("channel-corrupt");
    let store = open_store(&dir);
    fs::create_dir_all(store.root().join("channels")).expect("channels dir");
    let cases = [
        "{\"schema\":1,\"revision\":1,\"active\":{\"demo\":\"1.0.0\"},\"retained\":[]}",
        "{\"schema\":2,\"revision\":1,\"active\":{},\"retained\":[]}",
        "{\"schema\":1,\"revision\":1,\"active\":{},\"retained\":[\"nover\"]}",
        "not json",
    ];
    for case in cases {
        fs::write(store.root().join("channels/stable.json"), case).expect("write");
        assert!(store.read_channel("stable").is_err(), "must reject {case}");
    }
}

#[test]
fn concurrent_setters_with_the_same_expected_revision_have_exactly_one_winner() {
    let dir = TestDir::new("race");
    let store = open_store(&dir);
    for (version, body) in [("1.0.0", "one"), ("2.0.0", "two")] {
        let src = write_skill(dir.path(), "demo", body, &[]);
        store
            .add_release(&src, version, BTreeMap::new())
            .expect("add");
    }
    let contenders = 8;
    for round in 0..40u64 {
        let barrier = Arc::new(Barrier::new(contenders));
        let handles: Vec<_> = (0..contenders)
            .map(|index| {
                let store = store.clone();
                let barrier = Arc::clone(&barrier);
                let version = if index % 2 == 0 { "1.0.0" } else { "2.0.0" };
                thread::spawn(move || {
                    barrier.wait();
                    store.set_channel("stable", "demo", version, round).is_ok()
                })
            })
            .collect();
        let winners = handles
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .filter(|won| *won)
            .count();
        assert_eq!(winners, 1, "round {round}");
        assert_eq!(
            store.read_channel("stable").expect("state").revision,
            round + 1
        );
    }
}

#[test]
fn stored_files_hash_to_what_the_manifest_records() {
    let dir = TestDir::new("hashes");
    let store = open_store(&dir);
    let bytes: Vec<u8> = (0u8..=255).collect();
    let src = write_skill(dir.path(), "demo", "body", &[("assets/b.bin", &bytes)]);
    let outcome = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let entry = outcome.manifest().file("assets/b.bin").expect("entry");
    assert_eq!(entry.sha256, sha256_lower_hex(&bytes));
    assert_eq!(entry.size, 256);
    let on_disk = fs::read(
        store
            .release_path("demo", "1.0.0")
            .join("files/assets/b.bin"),
    )
    .expect("stored");
    assert_eq!(on_disk, bytes);
}

#[test]
fn a_manifest_that_lists_paths_outside_the_allowlist_is_not_trusted() {
    let dir = TestDir::new("manifest-paths");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "body", &[("references/a.md", b"a")]);
    let outcome = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let release_json = store.release_path("demo", "1.0.0").join("release.json");
    store.verify_release("demo", "1.0.0").expect("intact");

    for forbidden in [
        "docs/a.md",
        "references/.hidden",
        "../outside.md",
        "README.md",
    ] {
        let mut manifest = serde_json::to_value(outcome.manifest()).expect("manifest json");
        let files = manifest["files"].as_array_mut().expect("files");
        files.push(serde_json::json!({
            "path": forbidden,
            "sha256": sha256_lower_hex(b"a"),
            "size": 1
        }));
        files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        fs::write(
            &release_json,
            serde_json::to_vec(&manifest).expect("encode"),
        )
        .expect("rewrite");
        let err = store.verify_release("demo", "1.0.0").expect_err(forbidden);
        assert_eq!(err.code(), "invalid_release", "{forbidden}");
    }
}
