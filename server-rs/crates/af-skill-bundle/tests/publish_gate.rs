use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use af_skill_bundle::SkillBundleError;
use af_skill_bundle::store::SkillStore;
use af_skill_bundle::store::intake::AddOutcome;

static SEQ: AtomicU64 = AtomicU64::new(0);
const NAME: &str = "gated";

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("gate-{label}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src").join(NAME)).expect("source dir");
        Self { root }
    }

    fn source(&self) -> PathBuf {
        self.root.join("src").join(NAME)
    }

    fn store(&self) -> SkillStore {
        SkillStore::new(self.root.join("store"))
    }

    fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) {
        let path = self.source().join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, bytes).expect("write");
    }

    fn skill_md_of_len(&self, len: usize) {
        let head = format!("---\nname: {NAME}\ndescription: Gated skill\n---\n");
        assert!(len > head.len());
        self.write(
            "SKILL.md",
            format!("{head}{}", "x".repeat(len - head.len())),
        );
    }

    fn add(&self) -> Result<AddOutcome, SkillBundleError> {
        self.store()
            .add_release(&self.source(), "1.0.0", Default::default())
    }

    fn add_code(&self) -> &'static str {
        self.add().expect_err("should be rejected").code()
    }

    fn release_exists(&self) -> bool {
        self.store().release_path(NAME, "1.0.0").exists()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn kit_manifest() -> &'static str {
    "name: gated\nhost_delivery: none\ninject: []\nrequires_skills:\n- code-review\nskip_when:\n  mode:\n  - doc\n  - general\n  architecture:\n  - none\n  - cli\nrequired_read: false\n"
}

fn has_file(store: &SkillStore, rel: &str) -> bool {
    store
        .manifest(NAME, "1.0.0")
        .expect("manifest")
        .file(rel)
        .is_some()
}

#[test]
fn a_kit_style_root_manifest_yaml_is_accepted_and_published_with_the_release() {
    let fixture = Fixture::new("manifest-ok");
    fixture.skill_md_of_len(200);
    fixture.write("manifest.yaml", kit_manifest());
    fixture.write("references/extra.md", "extra");
    fixture.add().expect("manifest.yaml is allowed at the root");
    assert!(has_file(&fixture.store(), "manifest.yaml"));
    fixture
        .store()
        .verify_release(NAME, "1.0.0")
        .expect("verifies");
}

#[test]
fn every_core_kit_manifest_shape_is_accepted() {
    for (label, manifest) in [
        (
            "empty inject",
            "name: gated\nhost_delivery: none\ninject: []\n",
        ),
        ("no name", "host_delivery: explicit\n"),
        (
            "comment",
            "# note\nname: gated # trailing\nrequired_read: true\n",
        ),
        (
            "other keys",
            "version: 1.2.3\nattach:\n  node: x\ncost_hint: low\nhosts:\n- claude\nrouting: {}\n",
        ),
        (
            "stacks",
            "skip_when:\n  stacks_any:\n  - rust\n  stacks_none:\n  - node-18\n",
        ),
    ] {
        let fixture = Fixture::new("manifest-shapes");
        fixture.skill_md_of_len(200);
        fixture.write("manifest.yaml", manifest);
        fixture.add().unwrap_or_else(|err| panic!("{label}: {err}"));
    }
}

#[test]
fn simple_flow_sequences_are_accepted_wherever_a_list_is() {
    let fixture = Fixture::new("flow-ok");
    fixture.skill_md_of_len(200);
    fixture.write("references/a.md", "a");
    fixture.write(
        "manifest.yaml",
        "name: gated\ninject: [references/a.md]\nrequires_skills: [code-review, tdd] # trailing\nskip_when:\n  mode: [doc, general]\n  architecture: [none, cli]\n  stacks_any: [rust]\n  stacks_none: []\nrequired_read: true\n",
    );
    fixture.add().expect("flow sequences of plain scalars");
}

#[test]
fn repeated_mode_and_architecture_entries_are_tolerated_like_core_does() {
    let fixture = Fixture::new("dedup-ok");
    fixture.skill_md_of_len(200);
    fixture.write(
        "manifest.yaml",
        "skip_when:\n  mode:\n  - doc\n  - doc\n  architecture: [cli, cli]\n",
    );
    fixture.add().expect("core deduplicates these silently");
}

#[test]
fn an_inject_file_that_exists_is_accepted_and_counts_toward_the_injected_budget() {
    let fixture = Fixture::new("inject-ok");
    fixture.skill_md_of_len(200);
    fixture.write("manifest.yaml", "inject:\n- references/rules.md\n");
    fixture.write("references/rules.md", "rules");
    fixture.add().expect("accepted");
}

#[test]
fn an_invalid_manifest_yaml_is_rejected_and_creates_no_release() {
    let cases: Vec<(&str, String)> = vec![
        ("unknown key", "name: gated\ntier: kit\n".into()),
        ("name mismatch", "name: other\n".into()),
        ("name not a string", "name: 5\n".into()),
        ("bad delivery", "host_delivery: sometimes\n".into()),
        (
            "inject missing file",
            "inject:\n- references/none.md\n".into(),
        ),
        ("inject escapes", "inject:\n- ../outside.md\n".into()),
        (
            "inject names the manifest",
            "inject:\n- manifest.yaml\n".into(),
        ),
        ("inject null", "inject:\n".into()),
        ("inject scalar", "inject: references/a.md\n".into()),
        ("inject number", "inject:\n- 5\n".into()),
        (
            "requires uppercase",
            "requires_skills:\n- Code-Review\n".into(),
        ),
        ("requires scalar", "requires_skills: code-review\n".into()),
        ("skip_when scalar", "skip_when: always\n".into()),
        (
            "skip_when unknown",
            "skip_when:\n  weekday:\n  - mon\n".into(),
        ),
        (
            "skip_when bad mode",
            "skip_when:\n  mode:\n  - review\n".into(),
        ),
        (
            "skip_when bad architecture",
            "skip_when:\n  architecture:\n  - spaghetti\n".into(),
        ),
        (
            "skip_when bad stack",
            "skip_when:\n  stacks_any:\n  - Rust\n".into(),
        ),
        ("required_read string", "required_read: \"yes\"\n".into()),
        ("required_read int", "required_read: 1\n".into()),
        ("duplicate key", "name: gated\nname: gated\n".into()),
        ("flow nested", "requires_skills: [[a]]\n".into()),
        ("flow quoted", "skip_when:\n  mode: [\"doc\"]\n".into()),
        ("flow trailing comma", "skip_when:\n  mode: [doc,]\n".into()),
        ("flow empty entry", "skip_when:\n  mode: [,]\n".into()),
        ("flow unterminated", "skip_when:\n  mode: [doc\n".into()),
        ("flow mapping entry", "requires_skills: [a: b]\n".into()),
        ("flow object", "skip_when: {mode: doc}\n".into()),
        ("flow anchor entry", "requires_skills: [&a]\n".into()),
        (
            "requires duplicate",
            "requires_skills:\n- code-review\n- code-review\n".into(),
        ),
        (
            "requires flow duplicate",
            "requires_skills: [a, b, a]\n".into(),
        ),
        (
            "stacks_any duplicate",
            "skip_when:\n  stacks_any:\n  - rust\n  - rust\n".into(),
        ),
        (
            "stacks_none duplicate",
            "skip_when:\n  stacks_none: [go, go]\n".into(),
        ),
        ("flow mode value", "skip_when:\n  mode: [review]\n".into()),
        ("tab", "name:\tgated\n".into()),
        ("empty file", String::new()),
        ("only comments", "# nothing\n".into()),
        ("list at root", "- a\n".into()),
        ("indented root", "  name: gated\n".into()),
        ("anchor", "name: &x gated\n".into()),
        ("bidi control", "name: gated\u{202e}\n".into()),
        (
            "oversized",
            format!("cost_hint: {}\n", "a".repeat(17 * 1024)),
        ),
    ];
    for (label, manifest) in cases {
        let fixture = Fixture::new("manifest-bad");
        fixture.skill_md_of_len(200);
        fixture.write("references/a.md", "a");
        fixture.write("manifest.yaml", manifest);
        assert_eq!(fixture.add_code(), "invalid_manifest", "{label}");
        assert!(
            !fixture.release_exists(),
            "{label}: no release may be created"
        );
    }
    let fixture = Fixture::new("manifest-bytes");
    fixture.skill_md_of_len(200);
    fixture.write("manifest.yaml", [0xffu8, 0xfe, b'\n']);
    assert_eq!(fixture.add_code(), "invalid_manifest");
}

#[test]
fn other_root_files_are_still_refused() {
    for rel in ["notes.md", "manifest.yml", "Manifest.yaml", "config.yaml"] {
        let fixture = Fixture::new("root-files");
        fixture.skill_md_of_len(200);
        fixture.write(rel, "x");
        assert_eq!(fixture.add_code(), "path_not_allowed", "{rel}");
    }
}

#[test]
fn injected_bytes_are_capped_at_32_kib_exactly() {
    let fixture = Fixture::new("inject-skill-md");
    fixture.skill_md_of_len(32 * 1024);
    fixture
        .add()
        .expect("exactly 32 KiB of SKILL.md is accepted");

    let over = Fixture::new("inject-skill-md-over");
    over.skill_md_of_len(32 * 1024 + 1);
    assert_eq!(over.add_code(), "injected_too_large");
    assert!(!over.release_exists());
}

#[test]
fn inject_files_count_toward_the_same_32_kib() {
    let fixture = Fixture::new("inject-sum");
    fixture.skill_md_of_len(10_000);
    fixture.write(
        "manifest.yaml",
        "inject:\n- references/a.md\n- references/b.md\n",
    );
    fixture.write("references/a.md", "a".repeat(11_384));
    fixture.write("references/b.md", "b".repeat(11_384));
    fixture
        .add()
        .expect("10_000 + 2 * 11_384 = 32_768 is accepted");

    let over = Fixture::new("inject-sum-over");
    over.skill_md_of_len(10_000);
    over.write(
        "manifest.yaml",
        "inject:\n- references/a.md\n- references/b.md\n",
    );
    over.write("references/a.md", "a".repeat(11_384));
    over.write("references/b.md", "b".repeat(11_385));
    assert_eq!(over.add_code(), "injected_too_large");

    let not_injected = Fixture::new("inject-sum-companions");
    not_injected.skill_md_of_len(10_000);
    not_injected.write("references/a.md", "a".repeat(11_385));
    not_injected.write("references/b.md", "b".repeat(11_385));
    not_injected
        .add()
        .expect("companions that are not injected do not count");
}

#[test]
fn a_binary_inject_file_is_refused() {
    let fixture = Fixture::new("inject-binary");
    fixture.skill_md_of_len(200);
    fixture.write("manifest.yaml", "inject:\n- assets/blob.bin\n");
    fixture.write("assets/blob.bin", [0u8, 1, 2]);
    assert_eq!(fixture.add_code(), "inject_not_text");

    let bom = Fixture::new("inject-bom");
    bom.skill_md_of_len(200);
    bom.write("manifest.yaml", "inject:\n- references/a.md\n");
    bom.write("references/a.md", b"\xef\xbb\xbftext".as_slice());
    assert_eq!(bom.add_code(), "inject_not_text");
}

#[test]
fn a_non_text_companion_is_refused_whatever_its_size() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("nul byte", vec![b'a', 0, b'b']),
        ("invalid utf-8", vec![0xff, 0xfe, b'x']),
        ("byte order mark", b"\xef\xbb\xbftext".to_vec()),
        ("large binary", vec![0u8; 256 * 1024]),
    ];
    for (label, bytes) in cases {
        let fixture = Fixture::new("companion-binary");
        fixture.skill_md_of_len(200);
        fixture.write("assets/blob.bin", bytes);
        assert_eq!(
            fixture.add_code(),
            "binary_companion_unsupported",
            "{label}"
        );
        assert!(
            !fixture.release_exists(),
            "{label}: no release may be created"
        );
    }
}

#[test]
fn text_companions_are_capped_at_64_files() {
    let fixture = Fixture::new("companions-64");
    fixture.skill_md_of_len(200);
    for index in 0..64 {
        fixture.write(
            &format!("references/f{index:02}.md"),
            format!("file {index}"),
        );
    }
    fixture.add().expect("64 text companions are accepted");

    let over = Fixture::new("companions-65");
    over.skill_md_of_len(200);
    for index in 0..65 {
        over.write(
            &format!("references/f{index:02}.md"),
            format!("file {index}"),
        );
    }
    assert_eq!(over.add_code(), "too_many_companions");
    assert!(!over.release_exists());
}

#[test]
fn inject_files_do_not_count_as_companions() {
    let fixture = Fixture::new("companions-mixed");
    fixture.skill_md_of_len(200);
    let mut manifest = String::from("inject:\n");
    for index in 0..10 {
        manifest.push_str(&format!("- references/i{index}.md\n"));
        fixture.write(&format!("references/i{index}.md"), "inject");
    }
    fixture.write("manifest.yaml", manifest);
    for index in 0..64 {
        fixture.write(&format!("references/f{index:02}.md"), "text");
    }
    fixture.add().expect("64 text companions + 10 inject files");
}

fn long_path(index: usize) -> String {
    format!(
        "references/{}/{}/f{index:04}.md",
        "a".repeat(100),
        "b".repeat(100)
    )
}

#[test]
fn the_largest_release_the_gate_allows_signs_within_64_kib() {
    let fixture = Fixture::new("envelope-worst-case");
    fixture.skill_md_of_len(200);
    for index in 0..64 {
        fixture.write(&long_path(index), "x");
    }
    let mut manifest = String::from("inject:\n");
    let mut injected = 0;
    while manifest.len() + long_path(100 + injected).len() + 3 <= 16 * 1024 {
        let path = long_path(100 + injected);
        manifest.push_str(&format!("- {path}\n"));
        fixture.write(&path, "y");
        injected += 1;
    }
    fixture.write("manifest.yaml", manifest);
    assert!(injected > 50, "{injected} inject entries");
    fixture.add().expect("accepted");
    let store = fixture.store();
    let signer = af_skill_bundle::store::keys::SigningKey::from_seed([3u8; 32]).expect("key");
    let outcome = store.sign_release(NAME, "1.0.0", &signer).expect("signs");
    let len = outcome.envelope().to_bytes().expect("bytes").len();
    assert!(len < 64 * 1024 && len > 30 * 1024, "{len}");
}

#[test]
fn path_characters_outside_the_signed_alphabet_are_refused() {
    for rel in [
        "references/a b.md",
        "references/a+b.md",
        "references/é.md",
        "references/a@b.md",
    ] {
        let fixture = Fixture::new("path-chars");
        fixture.skill_md_of_len(200);
        fixture.write(rel, "x");
        assert_eq!(fixture.add_code(), "path_not_allowed", "{rel}");
    }
    let fixture = Fixture::new("path-chars-ok");
    fixture.skill_md_of_len(200);
    fixture.write("references/a_b-c.v2.md", "x");
    fixture.add().expect("[A-Za-z0-9._-] is accepted");
}

#[test]
fn existing_claude_limits_still_apply() {
    let fixture = Fixture::new("claude-limits");
    fixture.skill_md_of_len(200);
    fixture.write("references/t.md", "t".repeat(100_001));
    assert_eq!(fixture.add_code(), "text_file_too_large");

    let total = Fixture::new("claude-total");
    total.skill_md_of_len(200);
    for index in 0..5 {
        total.write(&format!("references/t{index}.md"), "t".repeat(90_000));
    }
    assert_eq!(total.add_code(), "skill_text_too_large");
    assert!(Path::new(&total.root).exists());
}

#[test]
fn the_400000_byte_text_cap_fires_long_before_one_mib() {
    let fixture = Fixture::new("text-cap-before-mib");
    fixture.skill_md_of_len(200);
    for index in 0..5 {
        fixture.write(&format!("references/t{index}.md"), "t".repeat(90_000));
    }
    assert_eq!(fixture.add_code(), "skill_text_too_large");

    let single = Fixture::new("text-cap-before-companion-limit");
    single.skill_md_of_len(200);
    single.write("references/t.md", "t".repeat(200_000));
    assert_eq!(single.add_code(), "text_file_too_large");
}
