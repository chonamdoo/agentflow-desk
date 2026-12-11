#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_review_gate::attribute::{
    ATTRIBUTE_SCHEMA, AttributeOptions, attribute_repo, is_excluded_path, is_fix_subject,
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
fn attribute_traces_direct_and_inner_merge_fixes_excludes_docs_and_is_deterministic() {
    let repo = new_temp_repo("szz");
    let t0 = 1_760_000_000i64;

    let origin_sha = commit_file(
        &repo.0,
        "src/core.rs",
        "pub fn calc(x: i32) -> i32 {\n    x + 1\n}\n",
        "feat(core): initial calc",
        t0,
    );
    let docs_sha = commit_file(
        &repo.0,
        "README.md",
        "# Docs\nold text\n",
        "docs: add readme",
        t0 + 3_600,
    );
    let _direct_fix_sha = commit_file(
        &repo.0,
        "src/core.rs",
        "pub fn calc(x: i32) -> i32 {\n    x + 2\n}\n",
        "fix(core): correct offset",
        t0 + 86_400,
    );
    let _docs_fix_sha = commit_file(
        &repo.0,
        "README.md",
        "# Docs\nnew text\n",
        "fix(docs): typo in readme",
        t0 + 2 * 86_400,
    );

    run_git_at(&repo.0, &["checkout", "-b", "branch-inner-fix"], None);
    let _inner_fix_sha = commit_file(
        &repo.0,
        "src/core.rs",
        "pub fn calc(x: i32) -> i32 {\n    x.saturating_add(2)\n}\n",
        "fix(core): guard overflow inside merge",
        t0 + 3 * 86_400,
    );
    run_git_at(&repo.0, &["checkout", "main"], None);
    let merge_ts = t0 + 3 * 86_400 + 600;
    run_git_at(
        &repo.0,
        &[
            "merge",
            "--no-ff",
            "branch-inner-fix",
            "-m",
            "Merge branch 'branch-inner-fix'",
        ],
        Some(merge_ts),
    );

    let opts = AttributeOptions {
        seed: 42,
        ..AttributeOptions::default()
    };
    let report1 = attribute_repo(&repo.0, &opts).expect("attribute run 1");
    let report2 = attribute_repo(&repo.0, &opts).expect("attribute run 2");
    assert_eq!(report1, report2);
    assert_eq!(report1.schema, ATTRIBUTE_SCHEMA);
    assert!(!report1.disabled);

    let origin_row = report1
        .commits
        .iter()
        .find(|c| c.sha == origin_sha)
        .expect("origin commit");
    assert!(origin_row.followup_fix_within_window);
    assert!(origin_row.attributed_fix_count >= 1);

    let docs_row = report1
        .commits
        .iter()
        .find(|c| c.sha == docs_sha)
        .expect("docs commit");
    assert!(!docs_row.followup_fix_within_window);
    assert_eq!(docs_row.loc_added, 0);

    assert!(
        report1.pairs.iter().any(|p| p.via_inner_merge),
        "inner merge fix commit must be attributed even when merge title is not fix:"
    );
    assert_eq!(report1.summary.inner_merge_fix_commits, 1);
    assert!(report1.summary.null_expected_attributed_commits > 0.0);
    assert!(report1.summary.within_7d_ratio > 0.99);

    let disabled = attribute_repo(
        &repo.0,
        &AttributeOptions {
            class_b_disabled: true,
            ..opts
        },
    )
    .expect("disabled report");
    assert!(disabled.disabled);
    assert!(disabled.commits.is_empty());
    assert!(disabled.pairs.is_empty());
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
