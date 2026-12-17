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
fn attribute_traces_direct_and_inner_merge_fixes_without_overattributing_sibling_feat() {
    let repo = new_temp_repo("szz");
    let t0 = 1_760_000_000i64;

    run_git_at(&repo.0, &["config", "diff.noprefix", "true"], None);
    run_git_at(&repo.0, &["config", "color.diff", "always"], None);

    let origin_a = commit_file(
        &repo.0,
        "src/core.rs",
        "pub fn calc(x: i32) -> i32 {\n    x + 1\n}\n",
        "feat(core): initial calc",
        t0,
    );
    let origin_b = commit_file(
        &repo.0,
        "src/unrelated.rs",
        "pub fn helper() -> i32 {\n    10\n}\n",
        "feat(unrelated): helper",
        t0 + 1_800,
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

    run_git_at(&repo.0, &["checkout", "-b", "branch-mixed"], None);
    let _sibling_feat = commit_file(
        &repo.0,
        "src/unrelated.rs",
        "pub fn helper() -> i32 {\n    20\n}\n",
        "feat(unrelated): bump helper",
        t0 + 3 * 86_400,
    );
    let _inner_fix_sha = commit_file(
        &repo.0,
        "src/core.rs",
        "pub fn calc(x: i32) -> i32 {\n    x.saturating_add(2)\n}\n",
        "fix(core): guard overflow inside merge",
        t0 + 3 * 86_400 + 60,
    );
    run_git_at(&repo.0, &["checkout", "main"], None);
    let merge_ts = t0 + 3 * 86_400 + 600;
    run_git_at(
        &repo.0,
        &[
            "merge",
            "--no-ff",
            "branch-mixed",
            "-m",
            "Merge branch 'branch-mixed'",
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
    assert!(report1.skipped_errors.is_empty());

    let row_a = report1
        .commits
        .iter()
        .find(|c| c.sha == origin_a)
        .expect("origin a");
    assert!(row_a.followup_fix_within_window_title);
    assert!(row_a.followup_fix_within_window_upper_bound);

    let row_b = report1
        .commits
        .iter()
        .find(|c| c.sha == origin_b)
        .expect("origin b");
    assert!(
        !row_b.followup_fix_within_window_upper_bound,
        "sibling feat commit inside merge must not attribute origin_b as a fix"
    );

    let docs_row = report1
        .commits
        .iter()
        .find(|c| c.sha == docs_sha)
        .expect("docs commit");
    assert!(!docs_row.followup_fix_within_window_upper_bound);
    assert_eq!(docs_row.loc_added, 0);

    assert_eq!(report1.summary.title_pair_count, 1);
    assert_eq!(report1.summary.upper_bound_pair_count, 2);
    assert_eq!(report1.summary.inner_merge_fix_commits, 1);
    assert_eq!(report1.summary.null_sampled_pair_count, 2);
    assert!(report1.summary.within_7d_ratio > 0.99);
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
fn diff_parser_ignores_deleted_body_lines_resembling_diff_headers() {
    let diff = "\
diff --git a/src/demo.rs b/src/demo.rs
index 1111111..2222222 100644
--- a/src/demo.rs
+++ b/src/demo.rs
@@ -10,2 +10,1 @@
--- a/fake/path.rs
--- /dev/null
+replacement
@@ -20,1 +19,1 @@
-old_line
+new_line
";
    let ranges = parse_unified_zero_deleted_ranges(diff);
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges.get("src/demo.rs"), Some(&vec![(10, 2), (20, 1)]));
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
fn class_a_modules_never_import_class_b_attribute() {
    let src_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in [
        "tier.rs",
        "judge.rs",
        "eligibility.rs",
        "rounds.rs",
        "policy.rs",
        "submission.rs",
        "manifest.rs",
    ] {
        let body = fs::read_to_string(src_dir.join(file)).expect("read class A module");
        assert!(
            !body.contains("crate::attribute") && !body.contains("af_review_gate::attribute"),
            "Class A module {file} must not import Class B attribute"
        );
    }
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
fn outer_loop_collects_without_models_and_rejects_unrelated_or_stale_results() {
    use std::io::Write;
    use std::process::Stdio;
    let repo = new_temp_repo("daily");
    let root = &repo.0;
    let day = 86400;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let base = commit_file(root, "n.rs", "old", "initial", now - day * 17);
    let origin = commit_file(root, "n.rs", "wrong", "change (#1)", now - day * 16);
    let fix = commit_file(root, "n.rs", "correct", "fix: count (#2)", now - day * 12);
    let out = root.join("results");
    fs::create_dir(&out).unwrap();
    let case = serde_json::json!([{"name":"pr-1","head":origin,"base":base,"fix":fix,
        "source":"PR 2","expected_findings":[{"file":"n.rs","line":1}]}]);
    fs::write(out.join("cases.json"), case.to_string()).unwrap();
    let call = |verb: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_af-review-gate"));
        cmd.current_dir(root).args(["outer-loop", verb]).arg(&out);
        cmd
    };
    let run = || call("daily").arg("main").output().unwrap();
    let result = run();
    assert!(result.status.success(), "{:?}", result);
    let report = || {
        serde_json::from_slice::<serde_json::Value>(&fs::read(out.join("latest.json")).unwrap())
            .unwrap()
    };
    let r = report();
    assert_eq!(r["stats"]["small"]["direct"], 1);
    assert_eq!(r["stats"]["pending"], 1);
    assert_eq!(r["case_links"]["pr-1"], true);
    assert!(r["review_score"].is_null());
    assert!(
        call("label")
            .args([&origin, &fix, "false_positive"])
            .status()
            .unwrap()
            .success()
    );
    assert!(run().status.success());
    assert_eq!(report()["feedback"]["false_positive"], 1);
    fs::remove_file(out.join("run.lock")).unwrap();
    let other = new_temp_repo("daily-other");
    assert!(
        !call("mcp")
            .current_dir(&other.0)
            .stdin(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    assert!(!out.join("run.lock").exists());
    assert!(
        !call("mcp")
            .arg("extra")
            .stdin(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    assert!(!out.join("run.lock").exists());
    let query = || {
        let mut child = call("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        for (i, params) in [
            serde_json::json!({"name":"review_outcomes"}),
            serde_json::json!({"name":"review_candidates","arguments":{"path":".."}}),
            serde_json::json!({"name":"change_policy"}),
            serde_json::json!({"name":"review_candidates","arguments":null}),
            serde_json::json!({"name":"review_outcomes","arguments":{}}),
            serde_json::json!({"name":"skills_get","arguments":{"id":"project-review","version":"1.0.1"}}),
            serde_json::json!({"name":"skills_get","arguments":{"id":"qa-summary","version":"1.0.0"}}),
            serde_json::json!({"name":"skills_get","arguments":{"id":"project-review","version":"1.0.0"}}),
            serde_json::json!({"name":"skills_get","arguments":{"id":"project-review"}}),
        ]
        .into_iter()
        .enumerate()
        {
            writeln!(
                input,
                "{}",
                serde_json::json!({"jsonrpc":"2.0","id":i,"method":"tools/call","params":params})
            )
            .unwrap();
        }
        drop(input);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|row| serde_json::from_str::<serde_json::Value>(row).unwrap())
            .collect::<Vec<_>>()
    };
    let replies = query();
    let skill: serde_json::Value =
        serde_json::from_str(replies[5]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(skill["skill"]["id"], "project-review");
    assert_eq!(skill["skill"]["version"], "1.0.1");
    assert!(replies[6]["error"].is_object());
    assert!(replies[7]["error"].is_object());
    assert_eq!(
        replies[8]["result"]["content"],
        replies[5]["result"]["content"]
    );
    assert!(
        replies[0]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("false_positive")
    );
    assert!(replies[1]["error"].is_object());
    assert!(replies[2]["error"].is_object());
    assert!(replies[3]["result"]["content"].is_array());
    let snapshot = report();
    let mut damaged = snapshot.clone();
    damaged["candidates"] = serde_json::Value::Null;
    fs::write(out.join("latest.json"), damaged.to_string()).unwrap();
    let replies = query();
    assert_eq!(replies[3]["result"]["isError"], true);
    assert!(replies[4]["result"]["content"].is_array());
    fs::write(out.join("latest.json"), snapshot.to_string()).unwrap();
    fs::write(out.join("active-set.json"), "{").unwrap();
    let broken = query();
    assert_eq!(broken[0]["result"]["isError"], true);
    assert_eq!(broken[4]["id"], 4);
    fs::remove_file(out.join("active-set.json")).unwrap();
    let mut stale = report();
    stale["at"] = serde_json::json!(now - 2 * day);
    fs::write(out.join("latest.json"), stale.to_string()).unwrap();
    fs::write(
        out.join("status.json"),
        serde_json::json!({"state":"ok","head":fix,"at":now-2*day}).to_string(),
    )
    .unwrap();
    assert_eq!(query()[0]["result"]["isError"], true);
    assert!(run().status.success());
    assert!(
        call("label")
            .args([&origin, &fix, "true_defect"])
            .status()
            .unwrap()
            .success()
    );
    assert!(run().status.success());
    assert_eq!(report()["needs_case"], 0);
    let mut control = case.clone();
    control[0]["expected_findings"] = serde_json::json!([]);
    fs::write(out.join("cases.json"), control.to_string()).unwrap();
    assert!(run().status.success());
    assert_eq!(report()["needs_case"], 1);
    let mut changed = case;
    changed[0]["fix"] = serde_json::json!(base);
    fs::write(out.join("cases.json"), changed.to_string()).unwrap();
    assert!(!run().status.success());
    assert_eq!(query()[0]["result"]["isError"], true);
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
