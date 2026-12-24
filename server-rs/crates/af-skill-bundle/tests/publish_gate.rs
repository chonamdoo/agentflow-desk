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

fn long_path(index: usize) -> String {
    format!(
        "references/{}/{}/f{index:04}.md",
        "a".repeat(100),
        "b".repeat(100)
    )
}
