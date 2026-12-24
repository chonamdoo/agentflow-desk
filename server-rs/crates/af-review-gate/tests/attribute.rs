#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_review_gate::attribute::{
    ATTRIBUTE_SCHEMA, AttributeOptions, attribute_repo, is_excluded_path, is_fix_subject,
    parse_unified_zero_deleted_ranges,
};

static SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn new_temp_repo(label: &str) -> TempRepo {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-rg-attr-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    run_git_at(&dir, &["init", "-b", "main"], None);
    run_git_at(&dir, &["config", "user.name", "Test"], None);
    run_git_at(&dir, &["config", "user.email", "test@example.com"], None);
    TempRepo(dir)
}

fn run_git_at(dir: &Path, args: &[&str], date_secs: Option<i64>) -> String {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .args(args);
    if let Some(ts) = date_secs {
        let val = format!("{ts} +0000");
        cmd.env("GIT_AUTHOR_DATE", &val)
            .env("GIT_COMMITTER_DATE", &val);
    }
    let out = cmd.output().expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit_file(dir: &Path, rel: &str, content: &str, msg: &str, ts: i64) -> String {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(&path, content).expect("write file");
    run_git_at(dir, &["add", rel], Some(ts));
    run_git_at(dir, &["commit", "-m", msg], Some(ts));
    run_git_at(dir, &["rev-parse", "HEAD"], None)
}

#[test]
fn null_baseline_exact_when_single_logic_candidate_and_zero_when_only_docs_fix() {
    let repo = new_temp_repo("null-exact");
    let t0 = 1_760_100_000i64;
    let _c1 = commit_file(&repo.0, "src/a.rs", "fn a() {}\n", "feat: a", t0);
    let _docs = commit_file(&repo.0, "README.md", "hi\n", "docs: hi", t0 + 100);
    let _docs_fix = commit_file(&repo.0, "README.md", "hello\n", "fix: docs", t0 + 200);

    let r0 = attribute_repo(&repo.0, &AttributeOptions::default()).expect("docs-only fix");
    assert_eq!(r0.summary.null_sampled_pair_count, 0);
    assert_eq!(r0.summary.null_expected_attributed_commits, 0.0);

    let _logic_fix = commit_file(&repo.0, "src/a.rs", "fn a() { () }\n", "fix: a", t0 + 300);
    let r1 = attribute_repo(&repo.0, &AttributeOptions::default()).expect("one logic pair");
    assert_eq!(r1.summary.null_sampled_pair_count, 1);
    assert_eq!(
        r1.summary.null_expected_attributed_commits, 1.0,
        "with exactly 1 prior logic commit (docs excluded), null must pick it with probability 1.0"
    );
}

#[test]
fn cli_attribute_enforces_class_b_off_and_rejects_zero_max_commits() {
    let repo = new_temp_repo("cli");
    let t0 = 1_760_200_000i64;
    commit_file(&repo.0, "src/lib.rs", "pub fn x() {}\n", "feat: x", t0);

    let bin = env!("CARGO_BIN_EXE_af-review-gate");
    let bad = Command::new(bin)
        .args(["attribute", "--repo-root"])
        .arg(&repo.0)
        .args(["--max-commits", "0"])
        .output()
        .expect("run bin bad");
    assert_eq!(bad.status.code(), Some(2));

    let off = Command::new(bin)
        .env("AFDESK_B_OFF", "1")
        .args(["attribute", "--repo-root"])
        .arg(&repo.0)
        .output()
        .expect("run bin off");
    assert!(off.status.success());
    let val: serde_json::Value = serde_json::from_slice(&off.stdout).expect("parse json");
    assert_eq!(val["disabled"], true);
    assert_eq!(val["commits"].as_array().map(Vec::len), Some(0));
}

#[test]
fn exclusion_and_fix_subject_predicates_match_spec() {
    assert!(is_excluded_path("docs/guide.md"));
    assert!(is_excluded_path("package.json"));
    assert!(is_excluded_path("Cargo.toml"));
    assert!(is_excluded_path(
        "server-rs/crates/af-desk-server/tests/foo.rs"
    ));
    assert!(is_excluded_path("app/src/foo.spec.ts"));
    assert!(!is_excluded_path("server-rs/crates/af-policy/src/lib.rs"));

    assert!(is_fix_subject("fix(policy): deny path traversal"));
    assert!(is_fix_subject(
        "Merge pull request #783 from chonamdoo/fix/704-gallery"
    ));
    assert!(!is_fix_subject("feat(policy): add new crate"));
}

#[test]
fn portable_builder_keeps_answers_blind_and_compares_unregistered_models() {
    let repo = new_temp_repo("builder");
    let root = &repo.0;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let base = commit_file(root, "math.rs", "a\nb\n", "base", ts - 30);
    let head = commit_file(root, "math.rs", "a\nc\n", "feat: adjust", ts - 20);
    let fix = commit_file(root, "math.rs", "a\nb\n", "fix: math", ts - 10);
    let clean = commit_file(root, "math.rs", "a\nb\nd  \n", "feat: new", ts);
    let dir = root.join("out");
    let answers = root.join("responses");
    fs::create_dir(&answers).unwrap();
    fs::create_dir(&dir).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_af-review-gate"))
            .current_dir(&dir)
            .arg("outer-loop")
            .arg(args[0])
            .arg(&dir)
            .args(&args[1..])
            .output()
            .unwrap()
    };
    let cases = serde_json::json!([
        {"name":"hidden-defect","review_files":["math.rs"],"base":base,"head":head,"fix":fix,"expected_findings":[{"file":"math.rs","line":2,"summary":"secret answer"}]},
        {"name":"hidden-clean","base":fix,"head":clean,"expected_findings":[]}
    ]);
    fs::write(dir.join("cases.json"), cases.to_string()).unwrap();
    let daily = || run(&["daily", "main"]);
    assert!(daily().status.success());
    let build = || run(&["build", "owner", "2026-12-17"]);
    let built = build();
    assert!(built.status.success(), "{built:?}");
    let set: serde_json::Value = serde_json::from_slice(&built.stdout).unwrap();
    let mut found = 0;
    let grade = |model: &str| run(&["grade", "arbitrary", model, "../responses"]);
    assert!(!grade("missing").status.success());
    let mut defect = String::new();
    for entry in fs::read_dir(set["prompts"].as_str().unwrap()).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        for answer in ["hidden-", "secret answer", "expected_findings", &fix] {
            assert!(!text.contains(answer));
        }
        let id = path.file_stem().unwrap().to_str().unwrap();
        assert!(text.contains("+c\n") || text.ends_with("+d  \n"));
        let findings = if text.contains("+c\n") {
            defect = id.to_string();
            serde_json::json!([{"path":"math.rs","line":2,"message":"changed"}])
        } else {
            serde_json::json!([])
        };
        let response = serde_json::json!({"request":id,"findings":findings});
        fs::write(
            answers.join(format!("{id}.json")),
            serde_json::json!({"response":response.to_string()}).to_string(),
        )
        .unwrap();
        found += 1;
    }
    assert_eq!(found, 2);
    assert!(!defect.is_empty());
    let first = grade("future/v1");
    assert!(first.status.success(), "{first:?}");
    let one: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(one["score"]["recall"]["ratio"], 1.0);
    assert_eq!(one["score"]["clean_false_alarm_n3"]["ratio"], 0.0);
    let path = answers.join(format!("{defect}.json"));
    fs::write(&path, r#"{"request":"mismatched","findings":[]}"#).unwrap();
    assert!(!grade("misrouted").status.success());
    fs::write(&path,serde_json::json!({"request":defect,"findings":[{"path":"math.rs","line":1,"message":"outside"}]}).to_string()).unwrap();
    let second = grade("local/v2");
    assert!(second.status.success(), "{second:?}");
    let two: serde_json::Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(two["score"]["recall"]["ratio"], 0.0);
    assert_eq!(two["score"]["format_compliance"]["ratio"], 0.5);
    assert!(daily().status.success());
    let report = || {
        serde_json::from_slice::<serde_json::Value>(&fs::read(dir.join("latest.json")).unwrap())
            .unwrap()
    };
    assert_eq!(
        report()["model_scores"]["models"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    fs::write(dir.join("cases.json"), "[]").unwrap();
    assert!(!grade("stale").status.success());
    assert!(daily().status.success());
    assert!(report()["model_scores"].is_null());
}
