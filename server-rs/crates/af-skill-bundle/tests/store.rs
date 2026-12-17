use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, SystemTime};

use af_skill_bundle::store::frontmatter::{parse_manifest_mapping, parse_skill_frontmatter};
use af_skill_bundle::store::intake::AddOutcome;
use af_skill_bundle::store::paths::{
    validate_channel_name, validate_rel_path, validate_skill_name, validate_version,
};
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

fn overwrite(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    let path = path.as_ref();
    if path.exists() {
        make_writable(path)?;
    }
    fs::write(path, bytes)
}

fn skill_md(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: Test skill {name}\n---\n{body}\n")
}

fn write_skill(parent: &Path, name: &str, body: &str, extra: &[(&str, &[u8])]) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir_all(&dir).expect("skill dir");
    overwrite(dir.join("SKILL.md"), skill_md(name, body)).expect("SKILL.md");
    for (rel, bytes) in extra {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        overwrite(path, bytes).expect("write extra");
    }
    dir
}

#[derive(Clone)]
struct TestClock(Arc<std::sync::atomic::AtomicU64>);

impl TestClock {
    fn at(time: SystemTime) -> Self {
        let clock = Self(Arc::default());
        clock.set(time);
        clock
    }

    fn set(&self, time: SystemTime) {
        let nanos = time
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("after epoch")
            .as_nanos();
        self.0.store(nanos as u64, Ordering::SeqCst);
    }

    fn now(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_nanos(self.0.load(Ordering::SeqCst))
    }
}

#[cfg(unix)]
fn newest_change(root: &Path) -> SystemTime {
    use std::os::unix::fs::MetadataExt;
    let mut newest = SystemTime::UNIX_EPOCH;
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let meta = fs::symlink_metadata(&path).expect("meta");
        let ctime = SystemTime::UNIX_EPOCH
            + Duration::new(
                meta.ctime().unsigned_abs(),
                meta.ctime_nsec().unsigned_abs() as u32,
            );
        newest = newest.max(meta.modified().expect("mtime")).max(ctime);
        if meta.is_dir() {
            for entry in fs::read_dir(&path).expect("read_dir") {
                stack.push(entry.expect("entry").path());
            }
        }
    }
    newest
}

fn open_store(dir: &TestDir) -> SkillStore {
    SkillStore::new(dir.path().join("store"))
}

fn parse_ok(frontmatter: &str) -> serde_json::Map<String, serde_json::Value> {
    let text = format!("---\nname: demo\ndescription: d\n{frontmatter}---\nbody\n");
    parse_skill_frontmatter(&text)
        .unwrap_or_else(|err| panic!("must accept {frontmatter:?}: {err}"))
        .fields
}

fn parse_err(frontmatter: &str) -> String {
    let text = format!("---\nname: demo\ndescription: d\n{frontmatter}---\nbody\n");
    match parse_skill_frontmatter(&text) {
        Ok(parsed) => panic!("must reject {frontmatter:?}, got {:?}", parsed.fields),
        Err(err) => err.code().to_string(),
    }
}

#[test]
fn frontmatter_scalars_are_typed_exactly_as_the_yaml_core_schema_does() {
    let fields = parse_ok(
        "a: true\nb: False\nc: TRUE\nd: null\ne: ~\nf: Null\ng: 42\nh: -7\ni: +3\nj: 0x1F\nk: 0o17\nl: 1.0\nm: 2.5e3\nn: .5\no: 007\np: 1_000\nq: yes\nr: v1.2.3\ns: http://example.com/x\nt: 0x\nv:\nw: 3.\n",
    );
    let expected = serde_json::json!({
        "name": "demo", "description": "d",
        "a": true, "b": false, "c": true, "d": null, "e": null, "f": null,
        "g": 42, "h": -7, "i": 3, "j": 31, "k": 15, "l": 1.0, "m": 2500.0, "n": 0.5,
        "o": 7, "p": "1_000", "q": "yes", "r": "v1.2.3", "s": "http://example.com/x",
        "t": "0x", "v": null, "w": 3.0
    });
    assert_eq!(serde_json::Value::Object(fields), expected);
}

#[test]
fn frontmatter_quoted_scalars_are_decoded_and_trailing_comments_dropped() {
    let fields = parse_ok(
        "q1: \"quoted\" # comment\nq2: 'it''s' # c\nq3: \"tabless \\u00e9 \\x41 \\\" \\\\ \\/\"\nq4: \"true\"\nq5: '42'\nq6: \"\"\nq7: plain text # dropped\nq8: has#hash\nq9: \"a: b\"\n",
    );
    assert_eq!(fields["q1"], "quoted");
    assert_eq!(fields["q2"], "it's");
    assert_eq!(fields["q3"], "tabless \u{e9} A \" \\ /");
    assert_eq!(fields["q4"], "true");
    assert_eq!(fields["q5"], "42");
    assert_eq!(fields["q6"], "");
    assert_eq!(fields["q7"], "plain text");
    assert_eq!(fields["q8"], "has#hash");
    assert_eq!(fields["q9"], "a: b");
}

#[test]
fn frontmatter_nested_mappings_and_sequences_round_trip_exactly() {
    let fields = parse_ok(
        "# leading comment\nmetadata:\n  version: \"2\"\n  owner: qa # trailing\n  deep:\n    flag: yes\n    n: 3\ntools:\n  - Read\n  - \"Grep\"\n  - 5\n  - true\nsame:\n- a\n- b\nitems:\n  - id: 1\n    name: first\n  - id: 2\n    tags:\n      - x\n      - y\n  -\n    solo: 1\nnested:\n  - - a\n    - b\n  - - c\nempty_seq_item:\n  -\n  - ~\nafter: done\n",
    );
    let expected = serde_json::json!({
        "metadata": {"version": "2", "owner": "qa", "deep": {"flag": "yes", "n": 3}},
        "tools": ["Read", "Grep", 5, true],
        "same": ["a", "b"],
        "items": [
            {"id": 1, "name": "first"},
            {"id": 2, "tags": ["x", "y"]},
            {"solo": 1}
        ],
        "nested": [["a", "b"], ["c"]],
        "empty_seq_item": [null, null],
        "after": "done"
    });
    for (key, want) in expected.as_object().expect("object") {
        assert_eq!(&fields[key], want, "{key}");
    }
}

#[test]
fn frontmatter_rejects_everything_outside_the_documented_subset() {
    let cases = [
        ("flow sequence", "k: [a, b]\n"),
        ("flow mapping", "k: {a: b}\n"),
        ("flow in a sequence item", "k:\n  - [a]\n"),
        ("literal block scalar", "k: |\n  text\n"),
        ("folded block scalar", "k: >\n  text\n"),
        ("anchor", "k: &a value\n"),
        ("alias", "k: *a\n"),
        ("tag", "k: !!str 1\n"),
        ("directive-like", "k: %x\n"),
        ("colon inside a plain scalar", "k: a: b\n"),
        ("trailing colon in a plain scalar", "k: a:\n"),
        ("duplicate key", "k: 1\nk: 2\n"),
        ("duplicate nested key", "m:\n  a: 1\n  a: 2\n"),
        ("tab indentation", "m:\n\ta: 1\n"),
        ("complex key", "? a\n: b\n"),
        ("key with spaces", "two words: 1\n"),
        ("bool key", "true: 1\n"),
        ("numeric key", "1: x\n"),
        ("document end marker", "k: 1\n...\n"),
        ("infinity", "k: .inf\n"),
        ("negative infinity", "k: -.Inf\n"),
        ("nan", "k: .nan\n"),
        ("integer overflow", "k: 99999999999999999999\n"),
        ("float overflow", "k: 1e999\n"),
        ("hex overflow", "k: 0xFFFFFFFFFFFFFFFFF\n"),
        ("unterminated quote", "k: \"abc\n"),
        ("text after quote", "k: \"abc\" tail\n"),
        ("comment without space after quote", "k: \"abc\"#c\n"),
        ("unknown escape", "k: \"\\q\"\n"),
        ("bad hex escape", "k: \"\\xZZ\"\n"),
        ("control escape", "k: \"a\\u202Eb\"\n"),
        ("nul escape", "k: \"a\\0b\"\n"),
        ("multi-line plain scalar", "k: first\n  second\n"),
        ("sequence inside mapping", "k: 1\n- a\n"),
        ("mixed mapping in sequence", "k:\n  - a\n  b: 1\n"),
        ("inconsistent indentation", "m:\n    a: 1\n  b: 2\n"),
        ("indicator start", "k: - a\n"),
        ("lone dash", "k: -\n"),
        ("tab escape", "k: \"a\\tb\"\n"),
        ("reserved comma start", "k: ,a\n"),
        (
            "too deep",
            "a:\n b:\n  c:\n   d:\n    e:\n     f:\n      g:\n       h:\n        i:\n         j: 1\n",
        ),
    ];
    for (label, input) in cases {
        let code = parse_err(input);
        assert!(
            code.starts_with("invalid_"),
            "{label}: unexpected code {code}"
        );
    }
}

#[test]
fn frontmatter_requires_string_name_and_description() {
    let wrap = |body: &str| format!("---\n{body}---\nbody\n");
    for bad in [
        "name: 123\ndescription: d\n",
        "name: true\ndescription: d\n",
        "name: null\ndescription: d\n",
        "name:\ndescription: d\n",
        "name: demo\ndescription: 7\n",
        "name: demo\ndescription: false\n",
        "name: demo\ndescription:\n",
        "name: demo\ndescription: \"\"\n",
        "name: demo\ndescription:\n  - a\n",
        "name: demo\n",
        "description: only\n",
        "name: Demo\ndescription: d\n",
        "name: con\ndescription: d\n",
    ] {
        assert!(
            parse_skill_frontmatter(&wrap(bad)).is_err(),
            "must reject {bad:?}"
        );
    }
    let long = format!("name: demo\ndescription: {}\n", "x".repeat(1025));
    assert!(parse_skill_frontmatter(&wrap(&long)).is_err());
    for missing in ["no frontmatter\n", "---\nname: demo\ndescription: d\n"] {
        assert!(parse_skill_frontmatter(missing).is_err(), "{missing:?}");
    }
    let quoted = parse_skill_frontmatter(&wrap("name: \"demo\"\ndescription: 'ok'\n"))
        .expect("quoted strings");
    assert_eq!(
        (quoted.name.as_str(), quoted.description.as_str()),
        ("demo", "ok")
    );
}

#[test]
fn skill_md_with_hidden_characters_or_frontmatter_control_characters_is_rejected() {
    for (label, bad) in [
        ("right-to-left override", "\u{202E}"),
        ("zero-width space", "\u{200B}"),
        ("zero-width joiner", "\u{200D}"),
        ("byte order mark", "\u{FEFF}"),
        ("word joiner", "\u{2060}"),
        ("delete", "\u{7f}"),
        ("escape", "\u{1b}"),
    ] {
        let in_body = format!("---\nname: demo\ndescription: d\n---\nbody {bad} text\n");
        let in_value = format!("---\nname: demo\ndescription: d {bad}\n---\nbody\n");
        for text in [in_body, in_value] {
            let err = parse_skill_frontmatter(&text).expect_err(label);
            assert_eq!(err.code(), "invalid_skill_markdown", "{label}");
        }
    }
    for (label, bad) in [("carriage return", "\r"), ("tab", "\t")] {
        let in_value = format!("---\nname: demo\ndescription: d {bad}x\n---\nbody\n");
        let err = parse_skill_frontmatter(&in_value).expect_err(label);
        assert_eq!(
            err.code(),
            "invalid_skill_markdown",
            "{label} in frontmatter"
        );
    }
    let bare_cr = "---\nname: demo\ndescription: d\n---\nbody\rmore\n";
    assert_eq!(
        parse_skill_frontmatter(bare_cr)
            .expect_err("bare CR in body")
            .code(),
        "invalid_skill_markdown"
    );
}

#[test]
fn separators_u2028_and_u2029_are_rejected_in_frontmatter_scalars_and_keys() {
    for bad in ["\u{2028}", "\u{2029}"] {
        for frontmatter in [
            format!("k: a{bad}b\n"),
            format!("k: \"a{bad}b\"\n"),
            format!("a{bad}b: 1\n"),
        ] {
            let text = format!("---\nname: demo\ndescription: d\n{frontmatter}---\nbody\n");
            assert!(parse_skill_frontmatter(&text).is_err(), "{frontmatter:?}");
        }
    }
    for escape in ["\\L", "\\P", "\\u2028", "\\U00002029"] {
        let text = format!("---\nname: demo\ndescription: d\nk: \"a{escape}b\"\n---\nbody\n");
        assert!(parse_skill_frontmatter(&text).is_err(), "{escape}");
    }
}

#[test]
fn the_body_may_keep_tabs_and_crlf_and_frontmatter_may_use_crlf() {
    let body = "# Title\r\n\r\n```make\r\nall:\r\n\tgo build\r\n```\r\n";
    let crlf = format!(
        "---\r\nname: demo\r\ndescription: \"quoted\" # c\r\nmetadata:\r\n  k: v\r\n---\r\n{body}"
    );
    let parsed = parse_skill_frontmatter(&crlf).expect("CRLF file");
    assert_eq!(parsed.description, "quoted");
    assert_eq!(parsed.fields["metadata"]["k"], "v");
    let lf_with_tabs = "---\nname: demo\ndescription: d\n---\nall:\n\tgo build\n";
    parse_skill_frontmatter(lf_with_tabs).expect("tab in body");
}

#[test]
fn raw_skill_md_bytes_with_crlf_and_tabs_are_published_unchanged() {
    let dir = TestDir::new("raw-bytes");
    let store = open_store(&dir);
    let raw = "---\r\nname: demo\r\ndescription: d\r\n---\r\nall:\r\n\tgo build\r\n";
    let src = dir.path().join("demo");
    fs::create_dir_all(&src).expect("dir");
    fs::write(src.join("SKILL.md"), raw).expect("write");
    let outcome = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let entry = outcome.manifest().file("SKILL.md").expect("entry");
    assert_eq!(entry.sha256, sha256_lower_hex(raw.as_bytes()));
    assert_eq!(entry.size, raw.len() as u64);
    let stored =
        fs::read(store.release_path("demo", "1.0.0").join("files/SKILL.md")).expect("stored");
    assert_eq!(stored, raw.as_bytes());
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

    overwrite(src.join("references/a.md"), b"changed").expect("modify source");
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
    overwrite(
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
            Box::new(|| overwrite(&target, b"abce").unwrap()),
        ),
        ("truncate", Box::new(|| overwrite(&target, b"abc").unwrap())),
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
        overwrite(&target, b"abcd").expect("restore");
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
    overwrite(&copy, b"abcd").expect("copy");
    fs::remove_file(&target).expect("remove");
    std::os::unix::fs::symlink(&copy, &target).expect("symlink");
    let err = store.verify_release("demo", "1.0.0").expect_err("symlink");
    assert_eq!(err.code(), "integrity_mismatch");
}

fn store_with_clock(dir: &TestDir) -> (SkillStore, TestClock) {
    let clock = TestClock::at(SystemTime::UNIX_EPOCH + Duration::from_secs(1));
    let handle = clock.clone();
    (open_store(dir).with_clock(move || handle.now()), clock)
}

#[cfg(unix)]
#[test]
fn manifest_cache_is_dropped_when_release_json_changes() {
    let dir = TestDir::new("cache-manifest");
    let (store, clock) = store_with_clock(&dir);
    let src = write_skill(dir.path(), "demo", "body", &[]);
    store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let release_dir = store.release_path("demo", "1.0.0");
    let settled = newest_change(&release_dir) + Duration::from_secs(10);

    clock.set(newest_change(&release_dir) + Duration::from_millis(100));
    let fresh = store.manifest("demo", "1.0.0").expect("manifest");
    let fresh_again = store.manifest("demo", "1.0.0").expect("manifest");
    assert!(
        !Arc::ptr_eq(&fresh, &fresh_again),
        "a manifest changed inside the settle window is never served from the cache"
    );

    clock.set(settled);
    let first = store.manifest("demo", "1.0.0").expect("manifest");
    let again = store.manifest("demo", "1.0.0").expect("manifest");
    assert!(
        Arc::ptr_eq(&first, &again),
        "settled manifest comes from the cache"
    );

    overwrite(release_dir.join("release.json"), b"{\"schema\":1}").expect("rewrite release.json");
    assert!(store.manifest("demo", "1.0.0").is_err());
}

#[cfg(unix)]
#[test]
fn only_settled_files_are_trusted_from_the_cache_and_reads_always_hash() {
    let dir = TestDir::new("cache-files");
    let (store, clock) = store_with_clock(&dir);
    let blob: Vec<u8> = (0..90_000u32).map(|i| b'a' + (i % 26) as u8).collect();
    let src = write_skill(dir.path(), "demo", "body", &[("assets/blob.bin", &blob)]);
    store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let release_dir = store.release_path("demo", "1.0.0");
    let newest = newest_change(&release_dir);
    clock.set(newest + Duration::from_millis(100));

    let loaded = store.load_manifest("demo", "1.0.0").expect("manifest");
    let anchor = loaded.sha256.as_str();
    let skill_md_len = loaded.manifest.file("SKILL.md").expect("entry").size;
    let manifest_len = fs::metadata(release_dir.join("release.json"))
        .expect("meta")
        .len();
    let total = skill_md_len + blob.len() as u64;

    let measure = |work: &dyn Fn()| {
        let before = store.hashed_bytes();
        work();
        store.hashed_bytes() - before
    };
    let verify = || {
        store
            .verify_release_anchored("demo", "1.0.0", anchor)
            .expect("verify");
    };

    assert_eq!(
        measure(&verify),
        total + manifest_len,
        "fresh files are fully hashed"
    );
    assert_eq!(
        measure(&verify),
        total + manifest_len,
        "files changed within the settle window are never trusted from the cache"
    );

    clock.set(newest + Duration::from_secs(10));
    assert_eq!(
        measure(&verify),
        total + manifest_len,
        "the first settled pass hashes everything and fills the cache"
    );
    assert_eq!(
        measure(&verify),
        skill_md_len,
        "a settled release re-hashes only SKILL.md"
    );
    assert_eq!(
        measure(&|| {
            store
                .read_verified_file(&loaded.manifest, "assets/blob.bin")
                .expect("read");
        }),
        blob.len() as u64,
        "bytes returned by a read are always hashed in full"
    );

    let target = release_dir.join("files/assets/blob.bin");
    let original_mtime = fs::metadata(&target)
        .expect("meta")
        .modified()
        .expect("mtime");
    let mut edited = blob.clone();
    edited[1234] ^= 0x01;
    overwrite(&target, &edited).expect("tamper");
    fs::OpenOptions::new()
        .write(true)
        .open(&target)
        .expect("open")
        .set_modified(original_mtime)
        .expect("restore mtime");
    let err = store
        .verify_release_anchored("demo", "1.0.0", anchor)
        .expect_err("same-size edit with the mtime put back");
    assert_eq!(err.code(), "integrity_mismatch");
}

#[cfg(not(unix))]
#[test]
fn nothing_is_trusted_from_the_cache_off_unix() {
    let dir = TestDir::new("cache-off-unix");
    let (store, clock) = store_with_clock(&dir);
    let blob = vec![7u8; 50_000];
    let src = write_skill(dir.path(), "demo", "body", &[("assets/blob.bin", &blob)]);
    store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    clock.set(SystemTime::now() + Duration::from_secs(3600));
    let anchor = store
        .load_manifest("demo", "1.0.0")
        .expect("manifest")
        .sha256;
    let first = store.hashed_bytes();
    store
        .verify_release_anchored("demo", "1.0.0", &anchor)
        .expect("verify");
    let second = store.hashed_bytes();
    store
        .verify_release_anchored("demo", "1.0.0", &anchor)
        .expect("verify");
    assert_eq!(store.hashed_bytes() - second, second - first);
}

#[test]
fn the_manifest_digest_recorded_on_the_channel_anchors_release_json() {
    let dir = TestDir::new("anchor");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "honest", &[]);
    store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let state = store
        .set_channel("stable", "demo", "1.0.0", 0)
        .expect("set");
    let anchor = state.retained[0].manifest_sha256.clone();
    let loaded = store.load_manifest("demo", "1.0.0").expect("manifest");
    assert_eq!(anchor, loaded.sha256);
    assert_eq!(
        anchor,
        sha256_lower_hex(
            &fs::read(store.release_path("demo", "1.0.0").join("release.json")).expect("bytes")
        )
    );
    store
        .verify_release_anchored("demo", "1.0.0", &anchor)
        .expect("anchored verify");

    let forged_md = skill_md("demo", "forged").into_bytes();
    let mut forged = (*loaded.manifest).clone();
    forged.files[0].sha256 = sha256_lower_hex(&forged_md);
    forged.files[0].size = forged_md.len() as u64;
    overwrite(
        store.release_path("demo", "1.0.0").join("files/SKILL.md"),
        &forged_md,
    )
    .expect("forge file");
    overwrite(
        store.release_path("demo", "1.0.0").join("release.json"),
        serde_json::to_vec_pretty(&forged).expect("encode"),
    )
    .expect("forge manifest");

    store
        .verify_release("demo", "1.0.0")
        .expect("a consistent forgery passes unanchored verification");
    let err = store
        .verify_release_anchored("demo", "1.0.0", &anchor)
        .expect_err("the channel digest rejects the forged manifest");
    assert_eq!(err.code(), "integrity_mismatch");
    let err = store
        .anchored_manifest("demo", "1.0.0", &anchor)
        .expect_err("anchored manifest load");
    assert_eq!(err.code(), "integrity_mismatch");
    let err = store
        .set_channel("stable", "demo", "1.0.0", 1)
        .expect_err("re-activation refuses a changed manifest");
    assert_eq!(err.code(), "integrity_mismatch");
}

#[test]
fn published_files_and_release_json_are_read_only() {
    let dir = TestDir::new("readonly");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "body", &[("references/a.md", b"a")]);
    let outcome = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let base = store.release_path("demo", "1.0.0");
    let mut paths = vec![base.join("release.json")];
    paths.extend(
        outcome
            .manifest()
            .files
            .iter()
            .map(|f| base.join("files").join(&f.path)),
    );
    assert_eq!(paths.len(), 3);
    for path in paths {
        assert!(
            fs::metadata(&path).expect("meta").permissions().readonly(),
            "{} must be read-only",
            path.display()
        );
    }
}

#[test]
fn windows_reserved_and_trailing_dot_names_are_refused() {
    for ok in [
        "references/console.md",
        "references/a.b.md",
        "scripts/comma.sh",
        "assets/lpt10.bin",
    ] {
        validate_rel_path(ok).expect(ok);
    }
    for bad in [
        "references/con",
        "references/CON.md",
        "references/nul.txt",
        "references/Aux.tar.gz",
        "references/prn.md",
        "references/com1.md",
        "references/COM9",
        "references/lpt1.sh",
        "references/LPT9.txt",
        "references/name.",
        "references/dir./x.md",
    ] {
        assert!(validate_rel_path(bad).is_err(), "must reject {bad:?}");
    }
    for bad in ["con", "aux", "com1", "lpt9", "nul"] {
        assert!(validate_skill_name(bad).is_err(), "skill name {bad}");
        assert!(validate_channel_name(bad).is_err(), "channel name {bad}");
    }
    validate_skill_name("console").expect("console is fine");
}

#[cfg(unix)]
#[test]
fn opening_never_follows_a_symlink_and_reads_are_bounded() {
    use af_skill_bundle::fs_no_follow::{open_dir_no_follow, open_regular_no_follow, read_bounded};

    let dir = TestDir::new("nofollow");
    let real = dir.path().join("real.txt");
    fs::write(&real, b"0123456789").expect("real");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&real, &link).expect("symlink");
    let err = open_regular_no_follow(&link).expect_err("symlink to a file");
    assert_eq!(err.code(), "symlink_rejected");

    let real_dir = dir.path().join("real-dir");
    fs::create_dir(&real_dir).expect("dir");
    let dir_link = dir.path().join("dir-link");
    std::os::unix::fs::symlink(&real_dir, &dir_link).expect("dir symlink");
    assert_eq!(
        open_dir_no_follow(&dir_link)
            .expect_err("symlink to a dir")
            .code(),
        "symlink_rejected"
    );
    assert!(open_dir_no_follow(&real_dir).is_ok());
    assert_eq!(
        open_regular_no_follow(&real_dir)
            .expect_err("dir as file")
            .code(),
        "non_regular_file"
    );

    let (file, meta) = open_regular_no_follow(&real).expect("regular");
    assert_eq!(meta.len(), 10);
    fs::write(&real, b"0123456789 and then it grew").expect("grow after open");
    let err = read_bounded(file, meta.len(), &real).expect_err("grew past the limit");
    assert_eq!(err.code(), "file_too_large");
    let (file, _) = open_regular_no_follow(&real).expect("reopen");
    assert_eq!(
        read_bounded(file, 100, &real).expect("within limit").len(),
        27
    );
}

#[cfg(unix)]
#[test]
fn a_release_add_never_publishes_bytes_reached_through_a_swapped_symlink() {
    let dir = TestDir::new("swap");
    let store = open_store(&dir);
    let secret = b"TOP SECRET OUTSIDE THE SKILL TREE";
    let secret_path = dir.path().join("secret.txt");
    fs::write(&secret_path, secret).expect("secret");
    let secret_hash = sha256_lower_hex(secret);
    let src = write_skill(
        dir.path(),
        "demo",
        "body",
        &[("references/x.md", b"benign\n")],
    );
    let target = src.join("references/x.md");

    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let swapper = {
        let stop = Arc::clone(&stop);
        let target = target.clone();
        let secret_path = secret_path.clone();
        let staging = dir.path().to_owned();
        thread::spawn(move || {
            let (link, plain) = (staging.join("a.tmp"), staging.join("b.tmp"));
            let mut swaps = 0usize;
            while !stop.load(Ordering::Relaxed) {
                std::os::unix::fs::symlink(&secret_path, &link).expect("stage link");
                fs::rename(&link, &target).expect("install link");
                fs::write(&plain, b"benign\n").expect("stage file");
                fs::rename(&plain, &target).expect("restore file");
                swaps += 1;
                if swaps.is_multiple_of(16) {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            swaps
        })
    };
    let mut published = 0;
    for round in 0..400 {
        let version = format!("1.0.{round}");
        if let Ok(outcome) = store.add_release(&src, &version, BTreeMap::new()) {
            published += 1;
            for file in &outcome.manifest().files {
                assert_ne!(file.sha256, secret_hash, "published the outside file");
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    assert!(swapper.join().expect("swapper") > 0);
    assert!(published > 0, "the race must let some adds through");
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
    let retained: Vec<&str> = rollback
        .retained
        .iter()
        .map(|r| r.release.as_str())
        .collect();
    assert_eq!(retained, ["demo@1.0.0", "demo@2.0.0"]);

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
    overwrite(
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
        "{\"schema\":2,\"revision\":1,\"active\":{\"demo\":\"1.0.0\"},\"retained\":[]}",
        "{\"schema\":1,\"revision\":1,\"active\":{},\"retained\":[]}",
        "{\"schema\":1,\"revision\":1,\"active\":{},\"retained\":[\"demo@1.0.0\"]}",
        "{\"schema\":3,\"revision\":1,\"active\":{},\"retained\":[]}",
        "{\"schema\":2,\"revision\":1,\"active\":{},\"retained\":[\"demo@1.0.0\"]}",
        "{\"schema\":2,\"revision\":1,\"active\":{},\"retained\":[{\"release\":\"nover\",\"manifestSha256\":\"00000000000000000000000000000000000000000000000000000000000000aa\"}]}",
        "{\"schema\":2,\"revision\":1,\"active\":{},\"retained\":[{\"release\":\"demo@1.0.0\",\"manifestSha256\":\"short\"}]}",
        "{\"schema\":2,\"revision\":1,\"active\":{},\"retained\":[{\"release\":\"demo@1.0.0\",\"manifestSha256\":\"00000000000000000000000000000000000000000000000000000000000000aa\"},{\"release\":\"demo@1.0.0\",\"manifestSha256\":\"00000000000000000000000000000000000000000000000000000000000000aa\"}]}",
        "not json",
    ];
    for case in cases {
        overwrite(store.root().join("channels/stable.json"), case).expect("write");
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
    let bytes: Vec<u8> = (0..256u32).map(|i| b'a' + (i % 26) as u8).collect();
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
        overwrite(
            &release_json,
            serde_json::to_vec(&manifest).expect("encode"),
        )
        .expect("rewrite");
        let err = store.verify_release("demo", "1.0.0").expect_err(forbidden);
        assert_eq!(err.code(), "invalid_release", "{forbidden}");
    }
}

#[cfg(unix)]
#[test]
fn a_release_add_never_publishes_bytes_reached_through_a_swapped_directory() {
    let dir = TestDir::new("swap-dir");
    let store = open_store(&dir);
    let secret = b"TOP SECRET OUTSIDE THE SKILL TREE";
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).expect("outside");
    fs::write(outside.join("x.md"), secret).expect("secret");
    let secret_hash = sha256_lower_hex(secret);
    let src = write_skill(
        dir.path(),
        "demo",
        "body",
        &[("references/x.md", b"benign\n")],
    );
    let stash = dir.path().join("stash");

    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let swapper = {
        let stop = Arc::clone(&stop);
        let live = src.join("references");
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if fs::rename(&live, &stash).is_err() {
                    continue;
                }
                if std::os::unix::fs::symlink(&outside, &live).is_ok() {
                    thread::yield_now();
                    let _ = fs::remove_file(&live);
                }
                let _ = fs::rename(&stash, &live);
            }
        })
    };
    let mut attempts = 0;
    for round in 0..400 {
        attempts += 1;
        let version = format!("1.0.{round}");
        if let Ok(outcome) = store.add_release(&src, &version, BTreeMap::new()) {
            for file in &outcome.manifest().files {
                assert_ne!(file.sha256, secret_hash, "published the outside file");
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    swapper.join().expect("swapper");
    assert_eq!(attempts, 400);
}

#[cfg(not(unix))]
#[test]
fn release_add_fails_closed_where_descriptor_relative_reads_are_unavailable() {
    let dir = TestDir::new("unsupported");
    let store = open_store(&dir);
    let src = write_skill(dir.path(), "demo", "body", &[]);
    let err = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect_err("unsupported platform");
    assert_eq!(err.code(), "intake_unsupported_platform");
    assert!(!store.root().exists());
}

#[test]
fn intake_never_builds_proc_or_path_based_directory_reads() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/store");
    for file in ["safe_fs.rs", "intake.rs"] {
        let source = fs::read_to_string(base.join(file)).expect("source");
        let production = source
            .split("#[cfg(all(test")
            .next()
            .expect("production code");
        for forbidden in [
            "/proc",
            "/dev/fd",
            "read_dir(",
            "File::open(",
            "OpenOptions",
            "fs::read(",
            "open_regular_no_follow",
            "open_dir_no_follow",
        ] {
            assert!(
                !production.contains(forbidden),
                "{file} must walk the source tree only through descriptors, found {forbidden}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn release_add_works_with_a_directory_tree_and_needs_nothing_from_proc() {
    let dir = TestDir::new("no-proc");
    let store = open_store(&dir);
    let src = write_skill(
        dir.path(),
        "demo",
        "body",
        &[
            ("references/deep/er/a.md", b"a"),
            ("scripts/run.sh", b"#!/bin/sh\n"),
            ("assets/b.bin", b"abc"),
        ],
    );
    let outcome = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let paths: Vec<&str> = outcome
        .manifest()
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(
        paths,
        [
            "SKILL.md",
            "assets/b.bin",
            "references/deep/er/a.md",
            "scripts/run.sh"
        ]
    );
}

#[test]
fn channel_set_records_the_digest_of_the_same_manifest_load_it_verified() {
    let dir = TestDir::new("single-load");
    let (store, _clock) = store_with_clock(&dir);
    let blob = vec![9u8; 4096];
    let src = write_skill(dir.path(), "demo", "body", &[("assets/b.bin", &blob)]);
    let outcome = store
        .add_release(&src, "1.0.0", BTreeMap::new())
        .expect("add");
    let manifest_len = fs::metadata(store.release_path("demo", "1.0.0").join("release.json"))
        .expect("meta")
        .len();
    let files_len: u64 = outcome.manifest().files.iter().map(|f| f.size).sum();

    let before = store.hashed_bytes();
    let state = store
        .set_channel("stable", "demo", "1.0.0", 0)
        .expect("set");
    assert_eq!(
        store.hashed_bytes() - before,
        manifest_len + files_len,
        "release.json is read and hashed exactly once and its digest is the one recorded"
    );
    let on_disk =
        fs::read(store.release_path("demo", "1.0.0").join("release.json")).expect("bytes");
    assert_eq!(
        state.retained[0].manifest_sha256,
        sha256_lower_hex(&on_disk)
    );
}

#[test]
fn manifest_mapping_rejects_bare_cr_and_allows_crlf() {
    for bad in [
        "name: demo\ncost_hint: low\rspoof\n",
        "name: demo\r",
        "name: demo\r\r\n",
    ] {
        let err = parse_manifest_mapping(bad).expect_err("bare CR must fail");
        assert_eq!(err.code(), "invalid_manifest");
    }
    let ok = parse_manifest_mapping("name: demo\r\ncost_hint: low\r\n").expect("CRLF allowed");
    assert_eq!(ok["name"], "demo");
}
