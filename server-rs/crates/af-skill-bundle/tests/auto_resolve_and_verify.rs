#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use af_skill_bundle::auto_resolve::{
    AutoSkillTaskKind, DEFAULT_MAX_AUTO_SKILLS, EMBEDDED_REVIEWED_CATALOG_SOURCE,
    MANDATORY_CODING_PRINCIPLES_SKILL_ID, RegisteredSkillCatalog, SkillCatalogEntry,
    WorkspaceStack, affinity_skill_ids, detect_workspace_stacks, list_embedded_skill_catalog_page,
    registered_embedded_skill_catalog, resolve_auto_skills, resolve_auto_skills_with_budget,
};
use af_skill_bundle::registry::reviewed_releases;
use af_skill_bundle::verify::{
    CHECK_DART_NO_IGNORE, CHECK_KOTLIN_CONCURRENCY, CHECK_LOADED_RECEIPT,
    CHECK_NO_HARDCODED_SECRET, CHECK_NO_LINT_SUPPRESSION, CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN,
    CHECK_PYTHON_NO_BARE_EXCEPT, CHECK_TEST_EVIDENCE, CHECK_TS_NO_EXPLICIT_ANY,
    CHECK_UNTRACKED_SCAN_COMPLETE, CheckStatus, LoadedSkillReceiptEntry, SkillComplianceCheck,
    SkillVerifyReport, VerifyOptions, VerifyVerdict, validate_git_base_ref, verify_diff_text,
    verify_workspace_diff,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("af-skill-auto-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create workspace");
        Self { root }
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, content).expect("write file");
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn every_affinity_table_entry_matches_an_embedded_reviewed_release() {
    let releases = reviewed_releases().expect("reviewed releases");
    assert_eq!(releases.len(), 122);
    let retired_ids = [
        "tdd",
        "solid-architecture-review",
        "code-generation-discipline",
        "comment-authoring-discipline",
    ];
    let embedded_ids: BTreeSet<&str> = releases
        .iter()
        .filter(|r| !r.release.revoked)
        .map(|r| r.id.as_str())
        .collect();
    for retired in retired_ids {
        let matching: Vec<_> = releases.iter().filter(|r| r.id == retired).collect();
        assert!(
            !matching.is_empty(),
            "retired skill '{retired}' missing from lock history"
        );
        assert!(
            matching.iter().all(|r| r.release.revoked),
            "retired skill '{retired}' must have all releases revoked"
        );
        assert!(
            !embedded_ids.contains(retired),
            "retired skill '{retired}' must not be active"
        );
    }
    assert!(
        embedded_ids.contains(MANDATORY_CODING_PRINCIPLES_SKILL_ID),
        "Bundled coding-and-review-principles skill missing from embedded skills.lock.json"
    );
    assert!(
        embedded_ids.contains("database-design"),
        "Bundled database-design skill missing from embedded skills.lock.json"
    );
    assert!(
        embedded_ids.contains("multi-platform-ui-design"),
        "Bundled multi-platform-ui-design skill missing from embedded skills.lock.json"
    );
    assert!(
        embedded_ids.contains("app-qa"),
        "Bundled app-qa skill missing from embedded skills.lock.json"
    );
    assert!(
        embedded_ids.contains("control-desk"),
        "Bundled control-desk skill missing from embedded skills.lock.json"
    );
    assert!(
        embedded_ids.contains("deep-research"),
        "Bundled deep-research skill missing from embedded skills.lock.json"
    );
    assert!(
        embedded_ids.contains("oncall-repro"),
        "Bundled oncall-repro skill missing from embedded skills.lock.json"
    );
    assert!(
        embedded_ids.contains("codebase-gardener"),
        "Bundled codebase-gardener skill missing from embedded skills.lock.json"
    );
    assert!(embedded_ids.contains("project-review"));
    let affinity_vec = affinity_skill_ids();
    let affinity_ids: BTreeSet<&str> = affinity_vec.iter().copied().collect();
    assert_eq!(
        affinity_vec.len(),
        affinity_ids.len(),
        "Duplicate skill id detected in AFFINITIES"
    );
    for id in &affinity_ids {
        assert!(
            embedded_ids.contains(id),
            "Affinity skill '{id}' missing from embedded skills.lock.json"
        );
    }
    for id in &embedded_ids {
        assert!(
            affinity_ids.contains(id),
            "Embedded skill '{id}' missing from AFFINITIES"
        );
    }
}

#[test]
fn detects_and_resolves_kotlin_android_compose_workspace_for_coding_and_review() {
    let ws = TempWorkspace::new("kotlin-android");
    ws.write(
        "app/build.gradle.kts",
        "plugins { id(\"com.android.application\") }\nandroid { buildFeatures { compose = true } }\ndependencies { implementation(\"androidx.compose.ui:ui\") }",
    );
    ws.write("app/src/main/AndroidManifest.xml", "<manifest />");
    ws.write("app/src/main/kotlin/MainActivity.kt", "class MainActivity");

    let stacks = detect_workspace_stacks(&ws.root);
    assert!(stacks.contains(&WorkspaceStack::Kotlin));
    assert!(stacks.contains(&WorkspaceStack::Android));
    assert!(stacks.contains(&WorkspaceStack::Compose));
    assert!(stacks.contains(&WorkspaceStack::Gradle));

    let coding = resolve_auto_skills(
        &ws.root,
        AutoSkillTaskKind::Coding,
        None,
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve coding");
    let coding_ids: Vec<&str> = coding.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(
        coding_ids.contains(&"android-clean-architecture"),
        "{coding_ids:?}"
    );
    assert!(coding_ids.contains(&"android-guides"), "{coding_ids:?}");
    assert!(
        !coding_ids.contains(&"code-generation-discipline"),
        "{coding_ids:?}"
    );
    assert!(
        !coding_ids.contains(&"comment-authoring-discipline"),
        "{coding_ids:?}"
    );
    assert!(
        coding
            .skills
            .iter()
            .all(|s| !s.sha256.is_empty() && s.pinned_ref().contains("@sha256:"))
    );

    let review = resolve_auto_skills(
        &ws.root,
        AutoSkillTaskKind::CodeReview,
        None,
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve review");
    let review_ids: Vec<&str> = review.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(
        review_ids.contains(&"android-code-review"),
        "{review_ids:?}"
    );
    assert!(review_ids.contains(&"code-review"), "{review_ids:?}");
    assert!(
        !review_ids.contains(&"solid-architecture-review"),
        "{review_ids:?}"
    );
}

#[test]
fn detects_and_resolves_rust_workspace_for_coding_and_review() {
    let ws = TempWorkspace::new("rust");
    ws.write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    );
    ws.write(
        "src/lib.rs",
        "pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
    );

    let stacks = detect_workspace_stacks(&ws.root);
    assert_eq!(stacks, vec![WorkspaceStack::Rust]);

    let coding = resolve_auto_skills(
        &ws.root,
        AutoSkillTaskKind::Coding,
        None,
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve rust coding");
    let coding_ids: Vec<&str> = coding.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(
        !coding_ids.contains(&"code-generation-discipline"),
        "{coding_ids:?}"
    );
    assert!(
        !coding_ids.contains(&"comment-authoring-discipline"),
        "{coding_ids:?}"
    );
    assert!(coding_ids.contains(&"codebase-design"), "{coding_ids:?}");
    assert!(!coding_ids.contains(&"tdd"), "{coding_ids:?}");

    let review = resolve_auto_skills(
        &ws.root,
        AutoSkillTaskKind::CodeReview,
        Some("security auth review"),
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve rust review");
    let review_ids: Vec<&str> = review.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(
        !review_ids.contains(&"comment-authoring-discipline"),
        "{review_ids:?}"
    );
    assert!(review_ids.contains(&"code-review"), "{review_ids:?}");
    assert!(
        !review_ids.contains(&"solid-architecture-review"),
        "{review_ids:?}"
    );
    assert!(review_ids.contains(&"security-audit"), "{review_ids:?}");
}

#[test]
fn detects_and_resolves_react_native_expo_without_web_pollution() {
    let ws = TempWorkspace::new("rn-expo");
    ws.write(
        "package.json",
        r#"{"dependencies":{"react":"19.0.0","react-native":"0.79.0","expo":"53.0.0"},"devDependencies":{"typescript":"5.8.0"}}"#,
    );
    ws.write("tsconfig.json", "{}");

    let stacks = detect_workspace_stacks(&ws.root);
    assert!(stacks.contains(&WorkspaceStack::ReactNative));
    assert!(stacks.contains(&WorkspaceStack::Expo));
    assert!(stacks.contains(&WorkspaceStack::TypeScript));
    assert!(!stacks.contains(&WorkspaceStack::ReactWeb));

    let res = resolve_auto_skills(
        &ws.root,
        AutoSkillTaskKind::Coding,
        None,
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve rn");
    let ids: Vec<&str> = res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(ids.contains(&"react-native-development-guide"), "{ids:?}");
    assert!(ids.contains(&"react-native-clean-architecture"), "{ids:?}");
    assert!(ids.contains(&"typescript-development-guide"), "{ids:?}");
    assert!(!ids.contains(&"react-web-seo"), "{ids:?}");
    assert!(!ids.contains(&"nextjs-api-routing"), "{ids:?}");
}

#[test]
fn detects_and_resolves_swift_ios_python_and_flutter_dart_workspaces() {
    let ios_ws = TempWorkspace::new("swift-ios");
    ios_ws.write("Package.swift", "// swift-tools-version: 5.9");
    fs::create_dir_all(ios_ws.root.join("App.xcodeproj")).expect("xcodeproj");
    let ios_res =
        resolve_auto_skills(&ios_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("ios");
    assert!(ios_res.detected_stacks.contains(&WorkspaceStack::Swift));
    assert!(ios_res.detected_stacks.contains(&WorkspaceStack::Ios));
    let ios_ids: Vec<&str> = ios_res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(ios_ids.contains(&"ios-clean-architecture"), "{ios_ids:?}");

    let py_ws = TempWorkspace::new("python");
    py_ws.write("pyproject.toml", "[project]\nname = \"api\"\n");
    let py_res =
        resolve_auto_skills(&py_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("python");
    assert_eq!(py_res.detected_stacks, vec![WorkspaceStack::Python]);
    let py_ids: Vec<&str> = py_res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(py_ids.contains(&"python-development-guide"), "{py_ids:?}");
    assert!(
        py_ids.contains(&"python-api-clean-architecture"),
        "{py_ids:?}"
    );

    let fl_ws = TempWorkspace::new("flutter");
    fl_ws.write(
        "pubspec.yaml",
        "name: demo\ndependencies:\n  flutter:\n    sdk: flutter\n",
    );
    let fl_res =
        resolve_auto_skills(&fl_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("flutter");
    assert!(fl_res.detected_stacks.contains(&WorkspaceStack::Flutter));
    assert!(fl_res.detected_stacks.contains(&WorkspaceStack::Dart));
    let fl_ids: Vec<&str> = fl_res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(fl_ids.contains(&"flutter-development-guide"), "{fl_ids:?}");
    assert!(fl_ids.contains(&"dart-development-guide"), "{fl_ids:?}");

    let dart_ws = TempWorkspace::new("pure-dart");
    dart_ws.write(
        "pubspec.yaml",
        "name: cli_tool\nenvironment:\n  sdk: '>=3.5.0 <4.0.0'\n",
    );
    let dart_res =
        resolve_auto_skills(&dart_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("dart");
    assert_eq!(dart_res.detected_stacks, vec![WorkspaceStack::Dart]);
    let dart_ids: Vec<&str> = dart_res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(dart_ids.contains(&"dart-development-guide"), "{dart_ids:?}");
    assert!(
        !dart_ids.contains(&"flutter-development-guide"),
        "{dart_ids:?}"
    );
}

#[test]
fn monorepo_resolution_is_strictly_bounded_by_count_and_byte_budget() {
    let ws = TempWorkspace::new("monorepo");
    ws.write("server/Cargo.toml", "[package]\nname = \"srv\"\n");
    ws.write(
        "android/build.gradle.kts",
        "plugins { id(\"com.android.application\") }\nandroidx.compose",
    );
    ws.write(
        "mobile/package.json",
        r#"{"dependencies":{"react-native":"0.79.0","expo":"53.0.0"}}"#,
    );
    ws.write(
        "web/package.json",
        r#"{"dependencies":{"react":"19.0.0","next":"15.0.0","tailwindcss":"4.0.0"}}"#,
    );
    ws.write("ml/pyproject.toml", "[project]\nname = \"ml\"\n");
    ws.write("infra/cdk.json", "{}");
    ws.write(
        "node_modules/ignored/Cargo.toml",
        "[package]\nname = \"x\"\n",
    );
    ws.write(".env", "SECRET_KEY=never_read");

    let bounded = resolve_auto_skills_with_budget(
        &ws.root,
        AutoSkillTaskKind::Coding,
        Some("fix nextjs auth session cookie"),
        4,
        24_000,
    )
    .expect("resolve monorepo");
    assert!(bounded.detected_stacks.len() >= 6);
    assert!(bounded.skills.len() <= 4);
    assert!(bounded.total_body_bytes <= 24_000);
    let ids: Vec<&str> = bounded.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(ids.contains(&"nextjs-auth-session"), "{ids:?}");
}

#[test]
fn detector_skips_vendor_dirs_and_hidden_trees() {
    let ws = TempWorkspace::new("skip-dirs");
    ws.write("node_modules/fake/Cargo.toml", "[package]");
    ws.write("target/debug/pyproject.toml", "[project]");
    ws.write(".git/hooks/pubspec.yaml", "name: x");

    let stacks = detect_workspace_stacks(&ws.root);
    assert!(stacks.is_empty(), "Expected empty stacks, got {stacks:?}");
}

#[test]
fn verifier_blocks_forbidden_patterns_and_proves_disable_to_fail_for_each_rule() {
    let cases: &[(&str, &str, &str, &str, &str)] = &[
        (
            "rust-suppression",
            "Cargo.toml",
            "[package]\nname = \"r\"\n",
            "+++ b/src/lib.rs\n@@ -1,0 +1,2 @@\n+#[allow(dead_code)]\n+pub fn x() {}\n",
            CHECK_NO_LINT_SUPPRESSION,
        ),
        (
            "kotlin-global-scope",
            "app/build.gradle.kts",
            "plugins { id(\"com.android.application\") }\n",
            "+++ b/app/src/main/App.kt\n@@ -1,0 +1,2 @@\n+fun start() { GlobalScope.launch { } }\n",
            CHECK_KOTLIN_CONCURRENCY,
        ),
        (
            "ts-explicit-any",
            "package.json",
            r#"{"dependencies":{"react":"19.0.0","react-dom":"19.0.0"},"devDependencies":{"typescript":"5.8.0"}}"#,
            "+++ b/src/app.ts\n@@ -1,0 +1,1 @@\n+export const x: any = 1;\n",
            CHECK_TS_NO_EXPLICIT_ANY,
        ),
        (
            "dart-ignore",
            "pubspec.yaml",
            "name: app\ndependencies:\n  flutter:\n    sdk: flutter\n",
            "+++ b/lib/main.dart\n@@ -1,0 +1,1 @@\n+// ignore: avoid_print\n",
            CHECK_DART_NO_IGNORE,
        ),
        (
            "python-bare-except",
            "pyproject.toml",
            "[project]\nname = \"py\"\n",
            "+++ b/app/service.py\n@@ -1,0 +1,4 @@\n+try:\n+    work()\n+except:\n+    pass\n",
            CHECK_PYTHON_NO_BARE_EXCEPT,
        ),
        (
            "aws-hardcoded-secret",
            "cdk.json",
            "{}",
            "+++ b/infra/config.ts\n@@ -1,0 +1,1 @@\n+const key = \"AKIAIOSFODNN7EXAMPLE\";\n",
            CHECK_NO_HARDCODED_SECRET,
        ),
    ];

    for (label, manifest, manifest_body, diff, check_id) in cases {
        let ws = TempWorkspace::new(label);
        ws.write(manifest, manifest_body);
        let resolution =
            resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, 6).expect("resolve");
        let receipts: Vec<LoadedSkillReceiptEntry> = resolution
            .skills
            .iter()
            .map(|s| LoadedSkillReceiptEntry::from_resolved(s, "host_pre_turn_injection"))
            .collect();

        let enabled = verify_diff_text(
            label,
            &resolution,
            diff,
            &VerifyOptions {
                loaded_receipt: receipts.clone(),
                ..VerifyOptions::default()
            },
        );
        assert_eq!(enabled.verdict, VerifyVerdict::Blocked, "case {label}");
        assert_eq!(enabled.exit_code, 1, "case {label}");
        assert!(
            enabled
                .compliance_checks
                .iter()
                .any(|c| c.check_id == *check_id && c.status == CheckStatus::Failed),
            "case {label} missing failed {check_id}: {:?}",
            enabled.compliance_checks
        );

        let mut disabled_set = BTreeSet::new();
        disabled_set.insert((*check_id).to_string());
        let disabled = verify_diff_text(
            label,
            &resolution,
            diff,
            &VerifyOptions {
                disabled_checks: disabled_set,
                loaded_receipt: receipts,
                ..VerifyOptions::default()
            },
        );
        assert!(
            !disabled
                .compliance_checks
                .iter()
                .any(|c| c.check_id == *check_id && c.status == CheckStatus::Failed),
            "disable-to-fail failed for {label}"
        );
    }
}

#[test]
fn verifier_enforces_test_evidence_receipts_and_advisory_honesty() {
    let ws = TempWorkspace::new("verify-3way");
    ws.write("Cargo.toml", "[package]\nname = \"demo\"\n");
    let resolution =
        resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, 6).expect("resolve");
    let receipts: Vec<LoadedSkillReceiptEntry> = resolution
        .skills
        .iter()
        .map(|s| LoadedSkillReceiptEntry::from_resolved(s, "host_pre_turn_injection"))
        .collect();

    let prod_only_diff =
        "+++ b/src/lib.rs\n@@ -1,0 +1,1 @@\n+pub fn sum(a: i32, b: i32) -> i32 { a + b }\n";
    let with_test_diff = concat!(
        "+++ b/src/lib.rs\n@@ -1,0 +1,1 @@\n+pub fn sum(a: i32, b: i32) -> i32 { a + b }\n",
        "+++ b/tests/sum_test.rs\n@@ -1,0 +1,2 @@\n+#[test]\n+fn works() { assert_eq!(sum(1, 2), 3); }\n"
    );

    let missing_tests = verify_diff_text(
        "missing-tests",
        &resolution,
        prod_only_diff,
        &VerifyOptions {
            require_test_evidence: true,
            loaded_receipt: receipts.clone(),
            ..VerifyOptions::default()
        },
    );
    assert_eq!(missing_tests.verdict, VerifyVerdict::Blocked);
    assert_eq!(missing_tests.exit_code, 1);
    assert!(
        missing_tests
            .compliance_checks
            .iter()
            .any(|c| c.check_id == CHECK_TEST_EVIDENCE && c.status == CheckStatus::Failed)
    );

    let mut disable_test_rule = BTreeSet::new();
    disable_test_rule.insert(CHECK_TEST_EVIDENCE.to_string());
    let disabled_test_rule = verify_diff_text(
        "disabled-test-rule",
        &resolution,
        prod_only_diff,
        &VerifyOptions {
            disabled_checks: disable_test_rule,
            require_test_evidence: true,
            loaded_receipt: receipts.clone(),
            ..VerifyOptions::default()
        },
    );
    assert_eq!(disabled_test_rule.verdict, VerifyVerdict::AdvisoryOnly);
    assert!(
        disabled_test_rule
            .compliance_checks
            .iter()
            .any(|c| c.check_id == CHECK_TEST_EVIDENCE && c.status == CheckStatus::Disabled)
    );

    let no_receipts = verify_diff_text(
        "no-receipts",
        &resolution,
        with_test_diff,
        &VerifyOptions {
            loaded_receipt: Vec::new(),
            ..VerifyOptions::default()
        },
    );
    assert_ne!(no_receipts.verdict, VerifyVerdict::Verified);
    assert_eq!(no_receipts.verdict, VerifyVerdict::AdvisoryOnly);

    let strict_no_receipts = verify_diff_text(
        "strict-no-receipts",
        &resolution,
        with_test_diff,
        &VerifyOptions {
            require_loaded_receipt: true,
            loaded_receipt: Vec::new(),
            ..VerifyOptions::default()
        },
    );
    assert_eq!(strict_no_receipts.verdict, VerifyVerdict::Blocked);
    assert_eq!(strict_no_receipts.exit_code, 1);

    let verified = verify_diff_text(
        "verified",
        &resolution,
        with_test_diff,
        &VerifyOptions {
            require_loaded_receipt: true,
            require_test_evidence: true,
            loaded_receipt: receipts,
            ..VerifyOptions::default()
        },
    );
    assert_eq!(verified.verdict, VerifyVerdict::AdvisoryOnly);
    assert_eq!(verified.exit_code, 0);
    assert!(!verified.advisory_only.is_empty());
}

#[test]
fn base_ref_rejects_git_flag_injection_and_forged_receipts_block_verification() {
    assert!(validate_git_base_ref("--output=/tmp/pwned").is_err());
    assert!(validate_git_base_ref("-p").is_err());
    assert!(validate_git_base_ref("").is_err());
    assert!(validate_git_base_ref("HEAD~1").is_ok());

    let ws = TempWorkspace::new("b1-b2");
    ws.write("Cargo.toml", "[package]\nname = \"demo\"\n");
    let resolution =
        resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, 6).expect("resolve");
    let clean_diff = "+++ b/src/lib.rs\n@@ -1,0 +1,1 @@\n+pub fn ok() {}\n+++ b/tests/ok_test.rs\n@@ -1,0 +1,2 @@\n+#[test]\n+fn t() {}\n";

    let forged_slug = verify_diff_text(
        "forged-slug",
        &resolution,
        clean_diff,
        &VerifyOptions {
            loaded_receipt: vec![
                LoadedSkillReceiptEntry::parse_pin("foo@sha256:deadbeef", "host").unwrap(),
            ],
            require_loaded_receipt: true,
            ..VerifyOptions::default()
        },
    );
    assert_eq!(forged_slug.verdict, VerifyVerdict::Blocked);
    assert!(
        forged_slug
            .compliance_checks
            .iter()
            .any(|c| c.check_id == CHECK_LOADED_RECEIPT && c.status == CheckStatus::Failed)
    );

    let mismatched_digest = verify_diff_text(
        "bad-digest",
        &resolution,
        clean_diff,
        &VerifyOptions {
            loaded_receipt: vec![
                LoadedSkillReceiptEntry::parse_pin(
                    "codebase-design@sha256:0000000000000000",
                    "host",
                )
                .unwrap(),
            ],
            require_loaded_receipt: true,
            ..VerifyOptions::default()
        },
    );
    assert_eq!(mismatched_digest.verdict, VerifyVerdict::Blocked);

    let discovery_only = verify_diff_text(
        "discovery-only",
        &resolution,
        clean_diff,
        &VerifyOptions {
            loaded_receipt: vec![LoadedSkillReceiptEntry::from_resolved(
                &resolution.skills[0],
                "mcp_discovery:search_skills",
            )],
            require_loaded_receipt: true,
            ..VerifyOptions::default()
        },
    );
    assert_eq!(discovery_only.verdict, VerifyVerdict::Blocked);
}

#[test]
fn suppression_lexer_catches_all_variants_without_self_blocking_and_prevents_hunk_spoofing() {
    let ws = TempWorkspace::new("m1-m2");
    ws.write("Cargo.toml", "[package]\nname = \"demo\"\n");
    ws.write(
        "app/build.gradle.kts",
        "plugins { id(\"com.android.application\") }\n",
    );
    ws.write("pyproject.toml", "[project]\nname = \"p\"\n");
    ws.write("package.json", r#"{"dependencies":{"react":"19.0.0","react-dom":"19.0.0"},"devDependencies":{"typescript":"5.8.0"}}"#);
    let resolution =
        resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, 10).expect("resolve");
    let receipts: Vec<LoadedSkillReceiptEntry> = resolution
        .skills
        .iter()
        .map(|s| LoadedSkillReceiptEntry::from_resolved(s, "host_pre_turn_injection"))
        .collect();

    for (label, diff) in [
        (
            "inner-allow",
            "+++ b/src/lib.rs\n@@ -1,0 +1,1 @@\n+#![allow(dead_code)]\n",
        ),
        (
            "spaced-allow",
            "+++ b/src/lib.rs\n@@ -1,0 +1,1 @@\n+#[ allow (dead_code)]\n",
        ),
        (
            "kotlin-file-suppress",
            "+++ b/app/Latest.kt\n@@ -1,0 +1,1 @@\n+@file:Suppress(\"ALL\")\n",
        ),
        (
            "py-noqa-compact",
            "+++ b/app/a.py\n@@ -1,0 +1,1 @@\n+x = 1 #noqa\n",
        ),
        (
            "py-type-ignore-compact",
            "+++ b/app/a.py\n@@ -1,0 +1,1 @@\n+x = 1 # type:ignore\n",
        ),
        (
            "ts-comment-ignore",
            "+++ b/src/a.ts\n@@ -1,0 +1,1 @@\n+// @ts-ignore\n",
        ),
        (
            "hunk-spoof",
            "+++ b/app/Latest.kt\n@@ -1,0 +1,2 @@\n++++ b/fake_test.kt\n+fun x() { GlobalScope.launch {} }\n",
        ),
    ] {
        let rep = verify_diff_text(
            label,
            &resolution,
            diff,
            &VerifyOptions {
                loaded_receipt: receipts.clone(),
                ..VerifyOptions::default()
            },
        );
        assert_eq!(
            rep.verdict,
            VerifyVerdict::Blocked,
            "expected blocked for {label}: {rep:?}"
        );
    }

    let own_verify_rs = include_str!("../src/verify.rs");
    let line_count = own_verify_rs.lines().count();
    let mut self_diff = format!("+++ b/src/verify.rs\n@@ -0,0 +1,{line_count} @@\n");
    for line in own_verify_rs.lines() {
        self_diff.push('+');
        self_diff.push_str(line);
        self_diff.push('\n');
    }
    self_diff.push_str("+++ b/tests/self_test.rs\n@@ -1,0 +1,2 @@\n+#[test]\n+fn ok() {}\n");
    let self_report = verify_diff_text(
        "self-verify",
        &resolution,
        &self_diff,
        &VerifyOptions {
            loaded_receipt: receipts,
            ..VerifyOptions::default()
        },
    );
    assert!(
        !self_report
            .compliance_checks
            .iter()
            .any(|c| c.check_id == CHECK_NO_LINT_SUPPRESSION && c.status == CheckStatus::Failed),
        "verify.rs must not false-positive on its own string literals: {:?}",
        self_report.compliance_checks
    );
}

#[test]
fn verifier_scans_untracked_files_without_git_add_and_stops_stopwords_polluting_stacks() {
    let py_ws = TempWorkspace::new("stopwords-py");
    py_ws.write("pyproject.toml", "[project]\nname = \"svc\"\n");
    let res = resolve_auto_skills(
        &py_ws.root,
        AutoSkillTaskKind::Coding,
        Some("fix issue in and for the file"),
        6,
    )
    .expect("resolve py");
    let ids: Vec<&str> = res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(ids.contains(&"python-development-guide"), "{ids:?}");
    assert!(!ids.iter().any(|id| id.starts_with("android-")), "{ids:?}");
    assert!(!ids.iter().any(|id| id.starts_with("kotlin-")), "{ids:?}");

    let git_ws = TempWorkspace::new("untracked-scan");
    git_ws.write(
        "app/build.gradle.kts",
        "plugins { id(\"com.android.application\") }\n",
    );
    git_ws.write("app/src/main/AndroidManifest.xml", "<manifest />");
    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&git_ws.root)
            .args(args)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .expect("git");
        assert!(out.status.success());
    };
    run_git(&["init"]);
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "init"]);

    git_ws.write(
        "app/src/main/Latest.kt",
        "fun go() { GlobalScope.launch { } }\n",
    );
    let report = verify_workspace_diff(
        &git_ws.root,
        AutoSkillTaskKind::Coding,
        None,
        None,
        &VerifyOptions::default(),
    )
    .expect("verify untracked");
    assert_eq!(report.verdict, VerifyVerdict::Blocked);
    assert!(
        report
            .compliance_checks
            .iter()
            .any(|c| c.check_id == CHECK_KOTLIN_CONCURRENCY && c.status == CheckStatus::Failed)
    );
}

#[cfg(unix)]
#[test]
fn detector_security_guards_skip_symlinks_deep_dirs_oversized_manifests_and_env_files() {
    use std::os::unix::fs::symlink;

    let ws = TempWorkspace::new("sec-guards");
    let outside = TempWorkspace::new("sec-outside");
    outside.write("Cargo.toml", "[package]\nname = \"outside\"\n");

    symlink(outside.root.join("Cargo.toml"), ws.root.join("Cargo.toml")).expect("symlink file");
    symlink(&outside.root, ws.root.join("linked_sub")).expect("symlink dir");
    ws.write(
        "a/b/c/d/e/f/pyproject.toml",
        "[project]\nname = \"too-deep\"\n",
    );
    ws.write(
        "package.json",
        &format!(
            "{{\"dependencies\":{{\"react\":\"{}\"}}}}",
            "x".repeat(70_000)
        ),
    );
    ws.write(".env", "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE\n");

    let stacks = detect_workspace_stacks(&ws.root);
    assert!(
        stacks.is_empty(),
        "Symlinks, deep trees, oversized manifests, and .env must not produce stacks: {stacks:?}"
    );
}

#[test]
fn untracked_non_source_flood_does_not_starve_source_scan_and_oversized_untracked_source_blocks() {
    let ws = TempWorkspace::new("untracked-flood-oversized");
    ws.write("Cargo.toml", "[package]\nname = \"demo\"\n");
    ws.write("src/lib.rs", "pub fn ok() -> i32 { 1 }\n");
    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&ws.root)
            .args(args)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .expect("git");
        assert!(out.status.success());
    };
    run_git(&["init"]);
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "init"]);

    let resolution =
        resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, 6).expect("res");
    let receipts: Vec<LoadedSkillReceiptEntry> = resolution
        .skills
        .iter()
        .map(|s| LoadedSkillReceiptEntry::from_resolved(s, "host_pre_turn_injection"))
        .collect();

    for idx in 0..270 {
        ws.write(&format!("assets/item_{idx:03}.json"), "{\"ok\":true}\n");
    }
    ws.write(
        "src/zzz_bad.rs",
        "#[cfg_attr(all(), allow(dead_code))]\npub fn hidden() {}\n",
    );

    let flood_report = verify_workspace_diff(
        &ws.root,
        AutoSkillTaskKind::Coding,
        None,
        None,
        &VerifyOptions {
            loaded_receipt: receipts.clone(),
            ..VerifyOptions::default()
        },
    )
    .expect("verify flood");
    assert_eq!(flood_report.verdict, VerifyVerdict::Blocked);
    assert_eq!(flood_report.exit_code, 1);
    assert!(
        flood_report
            .compliance_checks
            .iter()
            .any(|c| c.check_id == CHECK_NO_LINT_SUPPRESSION && c.status == CheckStatus::Failed),
        "270 non-source files must not starve untracked source file scanning: {:?}",
        flood_report.compliance_checks
    );

    fs::remove_file(ws.root.join("src/zzz_bad.rs")).expect("remove zzz_bad");
    let mut huge_rs = String::with_capacity(360 * 1024);
    for idx in 0..10_000 {
        huge_rs.push_str(&format!("pub fn f_{idx}() -> usize {{ {idx} }}\n"));
    }
    huge_rs.push_str("#![allow(warnings)]\n");
    assert!(huge_rs.len() > 256 * 1024);
    ws.write("src/huge.rs", &huge_rs);

    let huge_report = verify_workspace_diff(
        &ws.root,
        AutoSkillTaskKind::Coding,
        None,
        None,
        &VerifyOptions {
            loaded_receipt: receipts,
            ..VerifyOptions::default()
        },
    )
    .expect("verify oversized untracked");
    assert_eq!(
        huge_report.verdict,
        VerifyVerdict::Blocked,
        "Oversized untracked source file must fail closed and never return Verified"
    );
    assert_eq!(huge_report.exit_code, 1);
    assert!(
        huge_report
            .compliance_checks
            .iter()
            .any(|c| c.check_id == CHECK_UNTRACKED_SCAN_COMPLETE && c.status == CheckStatus::Failed),
        "Expected failed untracked_scan_complete check: {:?}",
        huge_report.compliance_checks
    );
}

#[test]
fn cfg_attr_whitespace_kotlin_suppress_disabled_verdict_cap_and_octal_git_paths() {
    let rs_ws = TempWorkspace::new("ma-mc-me-rs");
    rs_ws.write("Cargo.toml", "[package]\nname = \"rs\"\n");
    let rs_res = resolve_auto_skills(&rs_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("res");
    let rs_receipts: Vec<LoadedSkillReceiptEntry> = rs_res
        .skills
        .iter()
        .map(|s| LoadedSkillReceiptEntry::from_resolved(s, "host_pre_turn_injection"))
        .collect();

    let cfg_attr_expect = verify_diff_text(
        "cfg-attr-expect",
        &rs_res,
        "+++ b/src/lib.rs\n@@ -1,0 +1,2 @@\n+#[ cfg_attr ( not(test) , expect ( dead_code ) ) ]\n+pub fn x() {}\n",
        &VerifyOptions {
            loaded_receipt: rs_receipts.clone(),
            ..VerifyOptions::default()
        },
    );
    assert_eq!(cfg_attr_expect.verdict, VerifyVerdict::Blocked);
    assert!(
        cfg_attr_expect
            .compliance_checks
            .iter()
            .any(|c| c.check_id == CHECK_NO_LINT_SUPPRESSION && c.status == CheckStatus::Failed)
    );

    let benign_cfg_attr = verify_diff_text(
        "benign-cfg-attr",
        &rs_res,
        concat!(
            "+++ b/src/lib.rs\n@@ -1,0 +1,2 @@\n+#[cfg_attr(feature = \"serde\", derive(Serialize))]\n+pub struct Ok;\n",
            "+++ b/tests/ok_test.rs\n@@ -1,0 +1,2 @@\n+#[test]\n+fn ok() {}\n"
        ),
        &VerifyOptions {
            loaded_receipt: rs_receipts.clone(),
            ..VerifyOptions::default()
        },
    );
    assert_eq!(benign_cfg_attr.verdict, VerifyVerdict::Verified);

    let mut disabled = BTreeSet::new();
    disabled.insert(CHECK_NO_LINT_SUPPRESSION.to_string());
    let disabled_report = verify_diff_text(
        "disabled-cap",
        &rs_res,
        concat!(
            "+++ b/src/lib.rs\n@@ -1,0 +1,1 @@\n+pub fn clean() {}\n",
            "+++ b/tests/clean_test.rs\n@@ -1,0 +1,2 @@\n+#[test]\n+fn clean_works() {}\n"
        ),
        &VerifyOptions {
            disabled_checks: disabled,
            loaded_receipt: rs_receipts.clone(),
            ..VerifyOptions::default()
        },
    );
    assert_eq!(
        disabled_report.verdict,
        VerifyVerdict::AdvisoryOnly,
        "Disabled checks must cap verdict at AdvisoryOnly, never Verified"
    );

    let octal_diff = "+++ \"b/src/caf\\303\\251.rs\"\n@@ -1,0 +1,2 @@\n+#[allow(dead_code)]\n+pub fn coffee() {}\n";
    let octal_report = verify_diff_text(
        "octal-path",
        &rs_res,
        octal_diff,
        &VerifyOptions {
            loaded_receipt: rs_receipts,
            ..VerifyOptions::default()
        },
    );
    assert_eq!(octal_report.verdict, VerifyVerdict::Blocked);
    let supp = octal_report
        .compliance_checks
        .iter()
        .find(|c| c.check_id == CHECK_NO_LINT_SUPPRESSION)
        .expect("suppression check");
    assert!(
        supp.evidence.iter().any(|e| e.contains("src/café.rs:1")),
        "Octal git escape must decode to UTF-8 path src/café.rs: {:?}",
        supp.evidence
    );

    let kt_ws = TempWorkspace::new("ma-kt-ws");
    kt_ws.write(
        "app/build.gradle.kts",
        "plugins { id(\"com.android.application\") }\n",
    );
    let kt_res = resolve_auto_skills(&kt_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("kt");
    let kt_receipts: Vec<LoadedSkillReceiptEntry> = kt_res
        .skills
        .iter()
        .map(|s| LoadedSkillReceiptEntry::from_resolved(s, "host_pre_turn_injection"))
        .collect();
    let kt_padded = verify_diff_text(
        "kt-padded-suppress",
        &kt_res,
        "+++ b/app/src/main/Foo.kt\n@@ -1,0 +1,2 @@\n+@file : Suppress(\"UNCHECKED_CAST\")\n+fun foo() {}\n",
        &VerifyOptions {
            loaded_receipt: kt_receipts,
            ..VerifyOptions::default()
        },
    );
    assert_eq!(kt_padded.verdict, VerifyVerdict::Blocked);
    assert!(
        kt_padded
            .compliance_checks
            .iter()
            .any(|c| c.check_id == CHECK_NO_LINT_SUPPRESSION && c.status == CheckStatus::Failed)
    );
}

#[test]
fn coding_and_review_principles_is_mandatory_for_coding_and_review_but_excluded_for_general() {
    let empty_ws = TempWorkspace::new("empty-mandatory");
    let releases = reviewed_releases().expect("reviewed releases");
    let embedded = releases
        .iter()
        .rev()
        .find(|r| r.id == MANDATORY_CODING_PRINCIPLES_SKILL_ID)
        .expect("embedded coding-and-review-principles release");
    assert_eq!(embedded.release.version, "2.1.0");
    let expected_pin = format!(
        "{MANDATORY_CODING_PRINCIPLES_SKILL_ID}@sha256:{}",
        embedded.release.tree.sha256
    );
    assert!(embedded.parsed.instructions_md.contains("10 Core Checks"));
    assert!(
        embedded
            .parsed
            .instructions_md
            .contains("Single Responsibility Principle (SRP)")
    );
    assert!(embedded.parsed.instructions_md.contains("No-Comments"));
    assert!(
        embedded
            .parsed
            .instructions_md
            .contains("No Over-Testing and Test Lifecycle")
    );
    assert!(embedded.parsed.instructions_md.contains("Mock boundaries"));
    assert!(
        embedded
            .parsed
            .instructions_md
            .contains("Measured UI layout verification")
    );

    let coding_empty = resolve_auto_skills(&empty_ws.root, AutoSkillTaskKind::Coding, None, 1)
        .expect("resolve coding empty");
    assert!(coding_empty.detected_stacks.is_empty());
    assert_eq!(coding_empty.skills.len(), 1);
    assert_eq!(
        coding_empty.skills[0].id,
        MANDATORY_CODING_PRINCIPLES_SKILL_ID
    );
    assert_eq!(coding_empty.skills[0].pinned_ref(), expected_pin);
    assert!(
        coding_empty.skills[0]
            .reasons
            .iter()
            .any(|r| r == "mandatory:coding")
    );

    let review_empty = resolve_auto_skills(&empty_ws.root, AutoSkillTaskKind::CodeReview, None, 1)
        .expect("resolve review empty");
    assert_eq!(review_empty.skills.len(), 1);
    assert_eq!(
        review_empty.skills[0].id,
        MANDATORY_CODING_PRINCIPLES_SKILL_ID
    );
    assert_eq!(review_empty.skills[0].pinned_ref(), expected_pin);
    assert!(
        review_empty.skills[0]
            .reasons
            .iter()
            .any(|r| r == "mandatory:code_review")
    );

    let receipt =
        LoadedSkillReceiptEntry::from_resolved(&coding_empty.skills[0], "host_pre_turn_injection");
    let verified = verify_diff_text(
        "mandatory-receipt-check",
        &coding_empty,
        "+++ b/src/lib.rs\n@@ -1,0 +1,1 @@\n+pub fn ok() -> bool { true }\n+++ b/tests/ok_test.rs\n@@ -1,0 +1,2 @@\n+#[test]\n+fn ok_works() { assert!(ok()); }\n",
        &VerifyOptions {
            require_loaded_receipt: true,
            loaded_receipt: vec![receipt],
            ..VerifyOptions::default()
        },
    );
    assert_eq!(verified.exit_code, 0);
    assert_eq!(verified.verdict, VerifyVerdict::Verified);
    assert!(verified.compliance_checks.iter().any(|c| {
        c.skill_slug == MANDATORY_CODING_PRINCIPLES_SKILL_ID
            && c.check_id == CHECK_NO_LINT_SUPPRESSION
            && c.status == CheckStatus::Passed
    }));
    assert_eq!(verified.loaded_receipt.len(), 1);
    assert_eq!(verified.loaded_receipt[0].pinned_ref, expected_pin);

    let blocked = verify_diff_text(
        "mandatory-suppression-blocked",
        &coding_empty,
        "+++ b/src/lib.rs\n@@ -1,0 +1,2 @@\n+#[allow(dead_code)]\n+pub fn hidden() {}\n",
        &VerifyOptions {
            require_loaded_receipt: true,
            loaded_receipt: vec![LoadedSkillReceiptEntry::from_resolved(
                &coding_empty.skills[0],
                "host_pre_turn_injection",
            )],
            ..VerifyOptions::default()
        },
    );
    assert_eq!(blocked.exit_code, 1);
    assert_eq!(blocked.verdict, VerifyVerdict::Blocked);
    assert!(blocked.compliance_checks.iter().any(|c| {
        c.skill_slug == MANDATORY_CODING_PRINCIPLES_SKILL_ID
            && c.check_id == CHECK_NO_LINT_SUPPRESSION
            && c.status == CheckStatus::Failed
    }));

    let forged = verify_diff_text(
        "mandatory-forged-receipt-check",
        &coding_empty,
        "+++ b/src/lib.rs\n@@ -1,0 +1,1 @@\n+pub fn ok() -> bool { true }\n",
        &VerifyOptions {
            require_loaded_receipt: true,
            loaded_receipt: vec![
                LoadedSkillReceiptEntry::parse_pin(
                    "coding-and-review-principles@sha256:0000000000000000000000000000000000000000000000000000000000000000",
                    "host_pre_turn_injection",
                )
                .expect("forged pin"),
            ],
            ..VerifyOptions::default()
        },
    );
    assert_eq!(forged.verdict, VerifyVerdict::Blocked);
    assert_eq!(forged.exit_code, 1);

    let multi_ws = TempWorkspace::new("multi-mandatory");
    multi_ws.write("Cargo.toml", "[package]\nname = \"demo\"\n");
    multi_ws.write(
        "app/build.gradle.kts",
        "plugins { id(\"com.android.application\") }\nandroidx.compose\n",
    );
    let coding_capped = resolve_auto_skills(&multi_ws.root, AutoSkillTaskKind::Coding, None, 1)
        .expect("resolve coding capped");
    assert_eq!(
        coding_capped.skills[0].id,
        MANDATORY_CODING_PRINCIPLES_SKILL_ID
    );
    let review_capped = resolve_auto_skills(&multi_ws.root, AutoSkillTaskKind::CodeReview, None, 1)
        .expect("resolve review capped");
    assert_eq!(
        review_capped.skills[0].id,
        MANDATORY_CODING_PRINCIPLES_SKILL_ID
    );

    let general_plain = resolve_auto_skills(&multi_ws.root, AutoSkillTaskKind::General, None, 6)
        .expect("resolve general plain");
    assert!(
        !general_plain
            .skills
            .iter()
            .any(|s| s.id == MANDATORY_CODING_PRINCIPLES_SKILL_ID),
        "General turns must never auto-resolve coding-and-review-principles: {:?}",
        general_plain.skills
    );
    let general_with_hint = resolve_auto_skills(
        &empty_ws.root,
        AutoSkillTaskKind::General,
        Some("coding-and-review-principles srp code review checklist"),
        6,
    )
    .expect("resolve general with hint");
    assert!(
        !general_with_hint
            .skills
            .iter()
            .any(|s| s.id == MANDATORY_CODING_PRINCIPLES_SKILL_ID),
        "General turns must not auto-resolve coding-and-review-principles even on matching query hints"
    );

    let tiny_budget_coding =
        resolve_auto_skills_with_budget(&multi_ws.root, AutoSkillTaskKind::Coding, None, 6, 1_024)
            .expect("resolve coding with small byte budget");
    assert_eq!(tiny_budget_coding.skills.len(), 1);
    assert_eq!(
        tiny_budget_coding.skills[0].id,
        MANDATORY_CODING_PRINCIPLES_SKILL_ID
    );
    assert!(tiny_budget_coding.truncated_by_budget);

    let tiny_budget_review = resolve_auto_skills_with_budget(
        &multi_ws.root,
        AutoSkillTaskKind::CodeReview,
        None,
        6,
        1_024,
    )
    .expect("resolve review with small byte budget");
    assert_eq!(tiny_budget_review.skills.len(), 1);
    assert_eq!(
        tiny_budget_review.skills[0].id,
        MANDATORY_CODING_PRINCIPLES_SKILL_ID
    );
    assert!(tiny_budget_review.truncated_by_budget);
}

#[test]
fn resolves_multi_platform_ui_design_on_ui_queries_and_pin_without_backend_pollution() {
    let expected = reviewed_releases()
        .expect("reviewed releases")
        .iter()
        .find(|r| r.id == "multi-platform-ui-design" && r.release.version == "1.0.2")
        .expect("multi-platform-ui-design@1.0.2 embedded");
    assert!(
        expected
            .files
            .iter()
            .any(|(path, _)| *path == "references/platform-token-mapping.md"),
        "platform-token-mapping.md reference must be bundled"
    );
    let expected_pin = format!(
        "multi-platform-ui-design@sha256:{}",
        expected.release.tree.sha256
    );

    let rust_ws = TempWorkspace::new("ui-design-rust");
    rust_ws.write(
        "Cargo.toml",
        "[package]\nname = \"desk-ui\"\nversion = \"0.1.0\"\n",
    );

    for query in [
        "UI 디자인 시스템과 4플랫폼 프리뷰 설계",
        "컴포즈 화면 설계 및 Material 3 토큰",
        "스위프트UI 다크 모드 목업",
        "design system W3C DTCG tokens WCAG",
        "jetpack compose UI design layout",
        "화면 디자인 Apple HIG",
        "multi-platform-ui-design",
    ] {
        let general = resolve_auto_skills(
            &rust_ws.root,
            AutoSkillTaskKind::General,
            Some(query),
            DEFAULT_MAX_AUTO_SKILLS,
        )
        .expect("resolve ui general");
        let matched = general
            .skills
            .iter()
            .find(|s| s.id == "multi-platform-ui-design")
            .unwrap_or_else(|| {
                panic!(
                    "Expected multi-platform-ui-design for query '{query}', got {:?}",
                    general.skills.iter().map(|s| &s.id).collect::<Vec<_>>()
                )
            });
        assert_eq!(matched.pinned_ref(), expected_pin);
    }

    let backend_ws = TempWorkspace::new("non-ui-backend");
    backend_ws.write(
        "Cargo.toml",
        "[package]\nname = \"api\"\nversion = \"0.1.0\"\n",
    );
    backend_ws.write("pyproject.toml", "[project]\nname = \"db-worker\"\n");

    for (task_kind, query) in [
        (AutoSkillTaskKind::Coding, None),
        (AutoSkillTaskKind::CodeReview, None),
        (
            AutoSkillTaskKind::Coding,
            Some("postgresql migration index sql query"),
        ),
        (
            AutoSkillTaskKind::General,
            Some("postgresql migration index sql backend"),
        ),
        (
            AutoSkillTaskKind::General,
            Some("auth token expiry jwt refresh backend"),
        ),
        (AutoSkillTaskKind::General, Some("database schema design")),
        (AutoSkillTaskKind::Coding, Some("database schema design")),
        (AutoSkillTaskKind::General, Some("docker compose postgres")),
        (AutoSkillTaskKind::Coding, Some("docker compose postgres")),
        (AutoSkillTaskKind::General, Some("multi-tenant backend")),
        (AutoSkillTaskKind::General, Some("cross-platform build")),
        (AutoSkillTaskKind::General, Some("API design")),
        (AutoSkillTaskKind::General, Some("API 디자인")),
        (AutoSkillTaskKind::General, Some("DB 스키마 디자인")),
    ] {
        let resolved =
            resolve_auto_skills(&backend_ws.root, task_kind, query, DEFAULT_MAX_AUTO_SKILLS)
                .expect("resolve backend");
        assert!(
            !resolved
                .skills
                .iter()
                .any(|s| s.id == "multi-platform-ui-design"),
            "Non-UI task ({task_kind:?}, {query:?}) must not be polluted by multi-platform-ui-design: {:?}",
            resolved.skills.iter().map(|s| &s.id).collect::<Vec<_>>()
        );
    }
}

#[test]
fn database_design_resolves_for_rdb_nosql_concurrency_and_migration_queries_without_ui_cross_trigger()
 {
    let releases = reviewed_releases().expect("reviewed releases");
    let embedded = releases
        .iter()
        .find(|r| r.id == "database-design")
        .expect("embedded database-design release");
    let expected_pin = format!("database-design@sha256:{}", embedded.release.tree.sha256);

    let ws = TempWorkspace::new("db-design-queries");
    ws.write("main.go", "package main\nfunc main() {}\n");

    let go_coding = resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, 1)
        .expect("manifestless Go workspace must still resolve mandatory coding principles");
    assert_eq!(go_coding.skills[0].id, MANDATORY_CODING_PRINCIPLES_SKILL_ID);

    for query in [
        "database schema design",
        "postgresql index deadlock migration",
        "mysql innodb deadlock transaction isolation",
        "mongodb redis cache",
        "dynamodb partition key sharding",
        "EXPLAIN ANALYZE query plan tuning",
        "DB 스키마 설계 및 디비 인덱스 튜닝",
        "디비 스키마 인덱스 트랜잭션",
        "트랜잭션 격리 수준과 데드락 방지",
        "레디스 캐시 및 몽고DB 샤딩",
    ] {
        let resolved = resolve_auto_skills(
            &ws.root,
            AutoSkillTaskKind::General,
            Some(query),
            DEFAULT_MAX_AUTO_SKILLS,
        )
        .expect("resolve db query");
        let matched = resolved
            .skills
            .iter()
            .find(|s| s.id == "database-design")
            .unwrap_or_else(|| {
                panic!(
                    "Expected database-design for query '{query}', got {:?}",
                    resolved.skills.iter().map(|s| &s.id).collect::<Vec<_>>()
                )
            });
        assert_eq!(matched.pinned_ref(), expected_pin);
    }

    let ui_ws = TempWorkspace::new("non-db-ui");
    ui_ws.write("package.json", r#"{"dependencies":{"react":"19.0.0"}}"#);
    for (task_kind, query) in [
        (AutoSkillTaskKind::Coding, None),
        (AutoSkillTaskKind::General, Some("UI design system tokens")),
        (
            AutoSkillTaskKind::General,
            Some("React button component layout"),
        ),
        (AutoSkillTaskKind::General, Some("API design REST endpoint")),
        (AutoSkillTaskKind::General, Some("화면 디자인 시안")),
        (AutoSkillTaskKind::General, Some("Explain React hooks")),
        (AutoSkillTaskKind::General, Some("Fix index.ts")),
        (AutoSkillTaskKind::General, Some("Update Cargo.lock")),
        (AutoSkillTaskKind::General, Some("React Native migration")),
        (AutoSkillTaskKind::General, Some("HTTP browser cache")),
        (AutoSkillTaskKind::General, Some("UI pagination component")),
        (AutoSkillTaskKind::General, Some("이미지 캐시 추가")),
        (AutoSkillTaskKind::General, Some("배열 인덱스 버그")),
        (AutoSkillTaskKind::General, Some("샌드박스 격리")),
        (AutoSkillTaskKind::General, Some("zod schema")),
        (AutoSkillTaskKind::General, Some("JSON schema")),
        (AutoSkillTaskKind::General, Some("GraphQL 스키마")),
    ] {
        let resolved = resolve_auto_skills(&ui_ws.root, task_kind, query, DEFAULT_MAX_AUTO_SKILLS)
            .expect("resolve non-db");
        assert!(
            !resolved.skills.iter().any(|s| s.id == "database-design"),
            "Non-DB task ({task_kind:?}, {query:?}) must not be polluted by database-design: {:?}",
            resolved.skills.iter().map(|s| &s.id).collect::<Vec<_>>()
        );
    }

    let pr_plan = resolve_auto_skills(
        &ui_ws.root,
        AutoSkillTaskKind::Coding,
        Some("PR review plan"),
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve PR review plan on react workspace");
    let react_idx = pr_plan
        .skills
        .iter()
        .position(|s| s.id == "react-development-guide")
        .expect("react-development-guide must remain ranked in top skills");
    if let Some(plan_idx) = pr_plan.skills.iter().position(|s| s.id == "plan-reviewer") {
        assert!(
            react_idx < plan_idx,
            "non-query-primary niche skill plan-reviewer must not outrank stack guides: {:?}",
            pr_plan
                .skills
                .iter()
                .map(|s| (&s.id, s.score))
                .collect::<Vec<_>>()
        );
    }

    let withdrawn_query = resolve_auto_skills(
        &ui_ws.root,
        AutoSkillTaskKind::Coding,
        Some("grill interview design-tree plan spec milestone review"),
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve withdrawn query");
    for withdrawn_id in ["grilling", "plan-reviewer"] {
        assert!(
            !withdrawn_query.skills.iter().any(|s| s.id == withdrawn_id),
            "{withdrawn_id} must not be recommended by auto_resolve: {:?}",
            withdrawn_query
                .skills
                .iter()
                .map(|s| &s.id)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn resolves_app_qa_control_desk_deep_research_and_oncall_repro_without_unrelated_pollution() {
    let releases = reviewed_releases().expect("reviewed releases");
    let rust_ws = TempWorkspace::new("new-4-skills-rust");
    rust_ws.write(
        "Cargo.toml",
        "[package]\nname = \"desk-app\"\nversion = \"0.1.0\"\n",
    );

    let cases = [
        (
            "app-qa",
            "1.0.0",
            AutoSkillTaskKind::Coding,
            "app-qa android emulator hierarchy element-action",
        ),
        (
            "app-qa",
            "1.0.0",
            AutoSkillTaskKind::General,
            "로컬 브라우저 에뮬레이터 시뮬레이터 UI 계층 요소 조작",
        ),
        (
            "control-desk",
            "1.0.7",
            AutoSkillTaskKind::General,
            "control-desk desk-doctor feature map user pov",
        ),
        (
            "control-desk",
            "1.0.7",
            AutoSkillTaskKind::Coding,
            "피처 맵 사전 진단 desk-doctor gpui-id",
        ),
        (
            "deep-research",
            "1.0.0",
            AutoSkillTaskKind::General,
            "deep-research multi-agent survey synthesis",
        ),
        (
            "deep-research",
            "1.0.0",
            AutoSkillTaskKind::General,
            "심층 조사 시장 조사 비교 리서치",
        ),
        (
            "oncall-repro",
            "1.0.0",
            AutoSkillTaskKind::CodeReview,
            "oncall-repro incident regression repro-plan",
        ),
        (
            "oncall-repro",
            "1.0.0",
            AutoSkillTaskKind::General,
            "온콜 장애 재현 회귀 재현",
        ),
        (
            "codebase-gardener",
            "3.0.0",
            AutoSkillTaskKind::General,
            "프로젝트 개선 점검",
        ),
    ];

    for (expected_id, expected_ver, task_kind, query) in cases {
        let embedded = releases
            .iter()
            .find(|r| r.id == expected_id && r.release.version == expected_ver)
            .unwrap_or_else(|| panic!("missing {expected_id}@{expected_ver} in reviewed_releases"));
        let expected_pin = format!("{expected_id}@sha256:{}", embedded.release.tree.sha256);

        let res = resolve_auto_skills(
            &rust_ws.root,
            task_kind,
            Some(query),
            DEFAULT_MAX_AUTO_SKILLS,
        )
        .expect("resolve domain query");
        let hit = res
            .skills
            .iter()
            .find(|s| s.id == expected_id)
            .unwrap_or_else(|| {
                panic!(
                    "expected {expected_id} for ({task_kind:?}, '{query}'), got {:?}",
                    res.skills
                        .iter()
                        .map(|s| (&s.id, s.score))
                        .collect::<Vec<_>>()
                )
            });
        assert!(hit.score > 0);
        assert_eq!(hit.version, expected_ver);
        assert_eq!(hit.pinned_ref(), expected_pin);
    }

    for (task_kind, query) in [
        (AutoSkillTaskKind::Coding, None),
        (AutoSkillTaskKind::CodeReview, None),
        (AutoSkillTaskKind::General, None),
        (AutoSkillTaskKind::General, Some("create react app build")),
        (AutoSkillTaskKind::General, Some("access control flow")),
        (AutoSkillTaskKind::General, Some("deep link routing")),
        (AutoSkillTaskKind::General, Some("PR 올려 줘")),
        (AutoSkillTaskKind::General, Some("CI 실패 고쳐 줘")),
        (AutoSkillTaskKind::General, Some("CI timeout 오류 고쳐 줘")),
        (AutoSkillTaskKind::General, Some("CI 시간 초과로 실패한 시험 고쳐 줘")),
        (AutoSkillTaskKind::General, Some("CI 시간대 설정을 KST로 바꿔 줘")),
        (AutoSkillTaskKind::General, Some("Fix stale props in the React form")),
        (AutoSkillTaskKind::General, Some("오래된 props 정리해 줘")),
        (AutoSkillTaskKind::General, Some("Reduce CI timeout")),
        (AutoSkillTaskKind::General, Some("PR 정리해서 올려 줘")),
        (AutoSkillTaskKind::General, Some("불필요한 코드 없이 로그인 화면 만들어 줘")),
        (AutoSkillTaskKind::Coding, Some("테스트 추가해 줘")),
    ] {
        let res = resolve_auto_skills(&rust_ws.root, task_kind, query, DEFAULT_MAX_AUTO_SKILLS)
            .expect("resolve unrelated");
        for niche_id in [
            "app-qa",
            "control-desk",
            "deep-research",
            "oncall-repro",
            "codebase-gardener",
        ] {
            assert!(
                !res.skills.iter().any(|s| s.id == niche_id),
                "unrelated ({task_kind:?}, {query:?}) must not include {niche_id}: {:?}",
                res.skills.iter().map(|s| &s.id).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn unhooked_discipline_skills_require_explicit_opt_in_with_negation_guard() {
    let ws = TempWorkspace::new("discipline-opt-in");
    ws.write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    );
    ws.write("src/lib.rs", "pub fn demo() {}\n");

    for task_kind in [AutoSkillTaskKind::Coding, AutoSkillTaskKind::CodeReview] {
        let auto_res = resolve_auto_skills(&ws.root, task_kind, None, DEFAULT_MAX_AUTO_SKILLS)
            .expect("resolve auto skills without query");
        let auto_ids: Vec<&str> = auto_res.skills.iter().map(|s| s.id.as_str()).collect();
        assert!(
            !auto_ids.contains(&"comment-authoring-discipline"),
            "{task_kind:?}: {auto_ids:?}"
        );
        assert!(
            !auto_ids.contains(&"code-generation-discipline"),
            "{task_kind:?}: {auto_ids:?}"
        );
    }

    for generic_query in [
        "comment doc lint suppress",
        "coding implement refactor discipline rust",
        "do not use code-generation-discipline",
        "code-generation-discipline 없이 구현해줘",
        "do not use comment-authoring-discipline",
        "comment-authoring-discipline 제외",
    ] {
        let res = resolve_auto_skills(
            &ws.root,
            AutoSkillTaskKind::Coding,
            Some(generic_query),
            DEFAULT_MAX_AUTO_SKILLS,
        )
        .expect("resolve generic or declined query");
        let ids: Vec<&str> = res.skills.iter().map(|s| s.id.as_str()).collect();
        assert!(
            !ids.contains(&"code-generation-discipline"),
            "query={generic_query:?}: {ids:?}"
        );
        assert!(
            !ids.contains(&"comment-authoring-discipline"),
            "query={generic_query:?}: {ids:?}"
        );
    }

    for skill_id in ["code-generation-discipline", "comment-authoring-discipline"] {
        let query = format!("Apply {skill_id} for this change");
        let queried = resolve_auto_skills(
            &ws.root,
            AutoSkillTaskKind::Coding,
            Some(&query),
            DEFAULT_MAX_AUTO_SKILLS,
        )
        .expect("resolve retired skill id query");
        let queried_ids: Vec<&str> = queried.skills.iter().map(|s| s.id.as_str()).collect();
        assert!(
            !queried_ids.contains(&skill_id),
            "retired skill_id={skill_id} must not resolve: {queried_ids:?}"
        );
    }
}

#[test]
fn behavior_qa_routes_requests_without_capturing_validation_code() {
    let workspace = TempWorkspace::new("behavior-qa");
    workspace.write(
        "Cargo.toml",
        "[package]\nname = \"api\"\nversion = \"0.1.0\"\n",
    );
    for (query, expected) in [
        ("이메일 검증하고 저장하는 함수 만들어줘", false),
        ("테스트하고 디버깅하는 법 설명해줘", false),
        ("테스트해서 통과하도록 구현해줘", false),
        ("어떻게 테스트해?", false),
        ("이거 왜 검증해?", false),
        ("입력값을 검증해줘", false),
        ("유효성을 검증해줘", false),
        ("unit 테스트해봐", false),
        ("유닛으로만 테스트해봐", false),
        ("이거 테스트해봐. 실패하면 테스트 코드 고쳐줘", true),
        ("이거 검증해줘, 검증 결과만 알려줘", true),
        ("테스트 돌려줘", true),
        ("테스트 실행해줘", true),
        ("테스트 다시 해줘", true),
        ("다음 문장 번역해: 이거 검증해줘", false),
        ("단위 테스트만으로는 부족해. 실제 동작 검증해줘", true),
        ("유닛 테스트로는 못 잡아. 테스트해봐", true),
        ("검증해주고, 결과 알려줘", true),
        ("검증해볼까요?", true),
        ("테스트 부탁드려요", true),
        ("테스트를 한번 좀 해줘", true),
        ("테스트하고 디버깅하는 법 알려줘", false),
        ("테스트하고 디버깅하는 법 정리해줘", false),
        ("unit 테스트로 검증해줘", false),
        ("unit 테스트만으로 검증해줘", false),
        ("번역해: 좋은 아침. 이거 검증해줘", false),
        ("검증", true),
        ("검증해줘", true),
        ("이거 테스트 한번 해봐", true),
        ("한글 입력 테스트해봐", true),
        ("테스트해보고 결과 알려주세요", true),
        ("테스트해봐도 될까?", false),
        ("테스트하지 말고 구현해줘", false),
        ("이거 검증하지 마", false),
        ("이거 검증해줘", true),
        ("테스트해봐", true),
        ("이것도  테스트 해 봐!", true),
        ("방금 수정한 부분을 검증해 주세요.", true),
        ("승인 전파가 잘 되는지 테스트해 봐줘", true),
        ("로그인 동작 테스트 부탁해", true),
        ("이거 검증해주고 결과 알려줘", true),
        ("이거 테스트해 줄래?", true),
        ("테스트해보지 마", false),
        ("이거 검증해주지 마", false),
        ("실제 동작을 검증해 달라는 뜻이 뭐야?", false),
        ("이거 검증해줘라는 문구를 번역해", false),
        ("테스트해봐 버튼 문구를 바꿔줘", false),
        ("이거 테스트 코드 작성해줘", false),
        ("유닛 테스트만 해봐", false),
        ("단위 테스트해봐", false),
        ("입력값 검증해줘", false),
        ("코드 리뷰로만 검증해줘", false),
        ("단위 테스트는 통과했어. 실제 동작 검증해줘", true),
        ("실제 동작을 검증해주고 결과를 설명해줘", true),
        ("실제 동작 검증법을 설명해줘", false),
        ("단위 테스트로 실제 동작을 검증해줘", false),
        ("오스마니 검증은 제외해줘", false),
        ("애디 오스마니 검증법으로 검증해줘", true),
        (
            "실제 동작을 확인하고 실패 대조군과 재현 절차를 검증해",
            true,
        ),
        (
            "다른 창에서 승인했을 때 실시간으로 반영되는지 오스마니 방식으로 검증해줘.",
            true,
        ),
        ("Verify behavior with a negative control", true),
        ("입력값 검증 로직을 구현해", false),
        ("애디 오스마니 검증법이 뭐지?", false),
        ("단위 테스트로 입력 검증해줘", false),
        ("온콜 장애 재현 계획", false),
    ] {
        let resolution =
            resolve_auto_skills(&workspace.root, AutoSkillTaskKind::Coding, Some(query), 6)
                .expect("resolve");
        assert_eq!(
            resolution.skills.iter().any(|s| s.id == "qa"),
            expected,
            "{query}"
        );
    }
}

#[test]
fn express_authoring_requires_an_a2ui_hint() {
    let workspace = TempWorkspace::new("a2ui-authoring");
    for (query, expected) in [
        ("A2UI Express 선택 카드를 만들어줘", true),
        ("Write an a2ui form", true),
        ("a2ui-express", true),
        ("Create an Express.js server", false),
        ("Build a web UI with an input form", false),
        ("선택 카드를 만들어줘", false),
    ] {
        let resolution =
            resolve_auto_skills(&workspace.root, AutoSkillTaskKind::General, Some(query), 6)
                .expect("resolve");
        assert_eq!(
            resolution.skills.iter().any(|s| s.id == "a2ui-express"),
            expected,
            "{query}"
        );
    }
}

fn committed_crate_in_repo_subdir(label: &str) -> (TempWorkspace, PathBuf) {
    let ws = TempWorkspace::new(label);
    ws.write(
        "pkg/Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    );
    ws.write(
        "pkg/src/lib.rs",
        "pub const API_ENDPOINT_PATH: &str = \"a\";\n",
    );
    ws.write("pkg/tests/existing.rs", "const SAMPLE: &str = r#\"\n\"#;\n");
    ws.write(
        "pkg/.agent-flow/fixtures/rule/negative/tests/sample.rs",
        "\n",
    );
    for args in [
        &["init"][..],
        &["add", "."][..],
        &["commit", "-m", "init"][..],
    ] {
        let out = std::process::Command::new("git")
            .current_dir(&ws.root)
            .args(args)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .expect("git");
        assert!(out.status.success());
    }
    let pkg = ws.root.join("pkg");
    (ws, pkg)
}

fn verify_pkg(pkg: &std::path::Path) -> SkillVerifyReport {
    let resolution = resolve_auto_skills(pkg, AutoSkillTaskKind::Coding, None, 4).expect("resolve");
    let options = VerifyOptions {
        loaded_receipt: resolution
            .skills
            .iter()
            .map(|s| LoadedSkillReceiptEntry::from_resolved(s, "host_pre_turn_injection"))
            .collect(),
        max_skills: Some(4),
        ..VerifyOptions::default()
    };
    verify_workspace_diff(pkg, AutoSkillTaskKind::Coding, None, None, &options)
        .expect("verify workspace")
}

fn low_value_check(report: &SkillVerifyReport) -> &SkillComplianceCheck {
    report
        .compliance_checks
        .iter()
        .find(|c| c.check_id == CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN)
        .expect("antipattern check present")
}

#[test]
fn low_value_test_antipattern_check_warns_on_mirrors_and_allows_behavioral_fixtures() {
    let (ws, pkg) = committed_crate_in_repo_subdir("no-over-testing");
    ws.write(
        "pkg/tests/existing.rs",
        "const SAMPLE: &str = r#\"\nlet _s = include_str!(\"../src/lib.rs\");\n\"#;\n",
    );
    ws.write("pkg/tests/data/sample.py", "print(1)\n");
    ws.write("pkg/tests/cases/input.ts", "export {};\n");
    ws.write("pkg/tests/fixtures/input.rs", "fn main() {}\n");
    ws.write(
        "pkg/tests/fixtures/mod.rs",
        "pub const INPUT: &str = include_str!(\"input.rs\");\n",
    );
    ws.write(
        "pkg/tests/reads_data.rs",
        "const A: &str = include_str!(\"data/sample.py\");\nconst B: &str = include_str!(\"cases/input.ts\");\nconst C: &str = include_str!(concat!(env!(\"OUT_DIR\"), \"/src/lib.rs\"));\n",
    );
    ws.write(
        "pkg/.agent-flow/fixtures/rule/negative/tests/sample.rs",
        "const S: &str = include_str!(\"../../../../../src/lib.rs\");\n",
    );
    ws.write(
        "pkg/app/test/tokens.test.ts",
        "expect(totalVarRefs).toBe(3);\n",
    );
    let clean = verify_pkg(&pkg);
    let check = low_value_check(&clean);
    assert_eq!(check.status, CheckStatus::Passed, "{:?}", check.evidence);
    assert_eq!(
        clean.verdict,
        VerifyVerdict::Verified,
        "{:?}",
        clean.compliance_checks
    );

    ws.write(
        "pkg/tests/mirror_bad.rs",
        r##"fn mirrors() {
    let _q = ('"', b'"', cr#"a "b"#);
    let _a = include_str!["../src/lib.rs"];
    let _b = include_str! {"../src/lib.rs"};
    let _c = include_str!("fixtures/../../src/lib.rs");
    let _d = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"));
    assert_eq![
        crate::API_ENDPOINT_PATH,
        "a, b",
        "custom msg",
    ];
}
"##,
    );
    let warned = verify_pkg(&pkg);
    assert_eq!(warned.verdict, VerifyVerdict::AdvisoryOnly);
    assert_eq!(warned.exit_code, 0);
    let check = low_value_check(&warned);
    assert_eq!(check.status, CheckStatus::AdvisoryOnly);
    assert_eq!(check.evidence.len(), 5, "evidence={:?}", check.evidence);

    ws.write("pkg/src/suppressed.rs", "#[allow(dead_code)]\nfn x() {}\n");
    assert_eq!(verify_pkg(&pkg).verdict, VerifyVerdict::Blocked);

    let mut review_res =
        resolve_auto_skills(&pkg, AutoSkillTaskKind::CodeReview, None, 4).expect("review");
    review_res
        .skills
        .retain(|s| s.id != MANDATORY_CODING_PRINCIPLES_SKILL_ID);
    let diff_only = verify_diff_text(
        "demo",
        &review_res,
        "+++ b/tests/x.rs\n@@ -0,0 +1 @@\n+assert_eq!(API_PATH, \"a\");\n",
        &VerifyOptions::default(),
    );
    let check = low_value_check(&diff_only);
    assert_eq!(check.skill_slug, "code-review");
    assert_eq!(check.status, CheckStatus::AdvisoryOnly);
}

#[test]
fn class_b_off_skips_the_low_value_test_check() {
    if std::env::var("AFDESK_B_OFF").as_deref() != Ok("1") {
        let out = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", "class_b_off_skips_the_low_value_test_check"])
            .env("AFDESK_B_OFF", "1")
            .output()
            .expect("rerun with Class B off");
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1 passed"),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        return;
    }
    let (ws, pkg) = committed_crate_in_repo_subdir("class-b-off");
    ws.write(
        "pkg/tests/mirror_bad.rs",
        "const S: &str = include_str!(\"../src/lib.rs\");\n",
    );
    let report = verify_pkg(&pkg);
    assert_eq!(low_value_check(&report).status, CheckStatus::Disabled);
    assert_eq!(report.verdict, VerifyVerdict::AdvisoryOnly);
}

#[test]
fn tdd_and_solid_architecture_review_require_explicit_opt_in() {
    let rust_ws = TempWorkspace::new("unhook-tdd-solid-rust");
    rust_ws.write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    );
    rust_ws.write(
        "src/lib.rs",
        "pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
    );

    let android_ws = TempWorkspace::new("unhook-solid-android");
    android_ws.write(
        "build.gradle.kts",
        "plugins { id(\"com.android.application\") }\n",
    );
    android_ws.write("app/src/main/AndroidManifest.xml", "<manifest />");
    android_ws.write("app/src/main/kotlin/MainActivity.kt", "class MainActivity");

    let react_ws = TempWorkspace::new("unhook-solid-react");
    react_ws.write(
        "package.json",
        r#"{"dependencies":{"react":"19.0.0","next":"15.0.0"},"devDependencies":{"typescript":"5.8.0"}}"#,
    );
    react_ws.write("tsconfig.json", "{}");

    let stacks = [
        ("rust", &rust_ws.root),
        ("android", &android_ws.root),
        ("react", &react_ws.root),
    ];

    let tdd_positive = [
        "tdd",
        "red-green-refactor",
        "test-first",
        "test-driven",
        "테스트 주도 개발로 해줘",
    ];
    let tdd_negative = [
        "테스트 줄여줘",
        "테스트 정리해줘",
        "Rust 함수 구현해줘",
        "reduce test suite",
        "remove redundant unit tests",
        "unit 테스트 줄여줘",
        "fix regression in parser",
        "do not use tdd",
        "don't use tdd",
        "without tdd",
        "no tdd",
        "skip tdd",
        "avoid tdd",
        "tdd 없이 구현해줘",
        "tdd 쓰지 마",
        "tdd 제외",
        "tdd 말고",
        "latest-first",
        "my_tdd_helper",
        "test suite",
    ];
    let solid_positive = [
        "SOLID architecture review",
        "SOLID 리뷰해줘",
        "SOLID 원칙 점검",
    ];
    let solid_negative = [
        "코드 리뷰해줘",
        "review this PR",
        "LSP 서버 오류 고쳐줘",
        "fix the LSP client crash",
        "ISP 장애 로그 봐줘",
        "dip in latency graph",
        "give me a solid review of this PR",
        "we need a solid design for the button",
        "solid border color",
        "solid border color fix",
        "do not use solid-architecture-review",
        "without SOLID review",
        "SOLID 없이 리뷰해줘",
        "SOLID 제외",
        "SOLID 말고",
    ];

    for (label, root) in stacks {
        for query in tdd_positive {
            let resolved = resolve_auto_skills(
                root,
                AutoSkillTaskKind::Coding,
                Some(query),
                DEFAULT_MAX_AUTO_SKILLS,
            )
            .expect("resolve retired tdd query");
            let ids: Vec<&str> = resolved.skills.iter().map(|s| s.id.as_str()).collect();
            assert!(
                !ids.contains(&"tdd"),
                "stack={label} query={query:?} must not select retired tdd: {ids:?}"
            );
        }

        for query in tdd_negative {
            let resolved = resolve_auto_skills(
                root,
                AutoSkillTaskKind::Coding,
                Some(query),
                DEFAULT_MAX_AUTO_SKILLS,
            )
            .expect("resolve negative tdd");
            let ids: Vec<&str> = resolved.skills.iter().map(|s| s.id.as_str()).collect();
            assert!(
                !ids.contains(&"tdd"),
                "stack={label} query={query:?} must not select tdd: {ids:?}"
            );
        }

        let none_review = resolve_auto_skills(
            root,
            AutoSkillTaskKind::CodeReview,
            None,
            DEFAULT_MAX_AUTO_SKILLS,
        )
        .expect("resolve none review");
        let none_ids: Vec<&str> = none_review.skills.iter().map(|s| s.id.as_str()).collect();
        assert!(
            !none_ids.contains(&"solid-architecture-review"),
            "stack={label} query=None must not select solid-architecture-review: {none_ids:?}"
        );

        for query in solid_positive {
            let resolved = resolve_auto_skills(
                root,
                AutoSkillTaskKind::CodeReview,
                Some(query),
                DEFAULT_MAX_AUTO_SKILLS,
            )
            .expect("resolve retired solid review");
            let ids: Vec<&str> = resolved.skills.iter().map(|s| s.id.as_str()).collect();
            assert!(
                !ids.contains(&"solid-architecture-review"),
                "stack={label} query={query:?} must not select retired solid-architecture-review: {ids:?}"
            );
        }

        for query in solid_negative {
            for task_kind in [AutoSkillTaskKind::Coding, AutoSkillTaskKind::CodeReview] {
                let resolved =
                    resolve_auto_skills(root, task_kind, Some(query), DEFAULT_MAX_AUTO_SKILLS)
                        .expect("resolve negative solid");
                let ids: Vec<&str> = resolved.skills.iter().map(|s| s.id.as_str()).collect();
                assert!(
                    !ids.contains(&"solid-architecture-review"),
                    "stack={label} task={task_kind:?} query={query:?} must not select solid-architecture-review: {ids:?}"
                );
            }
        }
    }
}

#[test]
fn deterministic_catalog_enumerates_all_active_embedded_skills_without_body_or_paths() {
    let releases = reviewed_releases().expect("reviewed releases");
    let expected_active_ids: BTreeSet<&str> = releases
        .iter()
        .filter(|r| {
            !r.release.revoked && !r.release.purged && r.id != MANDATORY_CODING_PRINCIPLES_SKILL_ID
        })
        .map(|r| r.id.as_str())
        .collect();

    let catalog = registered_embedded_skill_catalog().expect("embedded catalog");
    assert_eq!(catalog.len(), expected_active_ids.len());
    assert!(catalog.len() > af_skill_bundle::auto_resolve::MAX_AUTO_SKILLS_LIMIT);

    let scope = "project-a:worker-1:turn-1";
    let all = catalog.list_all(scope).expect("list all");
    assert_eq!(all.total_count, expected_active_ids.len());
    assert_eq!(all.entries.len(), expected_active_ids.len());
    assert!(all.next_cursor.is_none());

    let mut collected = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = list_embedded_skill_catalog_page(scope, 11, cursor.as_deref()).expect("page");
        assert_eq!(page.snapshot_sha256, all.snapshot_sha256);
        assert_eq!(page.total_count, all.total_count);
        collected.extend(page.entries);
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(collected, all.entries);

    let listed_ids: BTreeSet<&str> = collected.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(listed_ids, expected_active_ids);
    for entry in &collected {
        assert_eq!(entry.source, EMBEDDED_REVIEWED_CATALOG_SOURCE);
        assert!(!entry.description.is_empty());
        assert_eq!(entry.sha256.len(), 64);
        assert!(entry.pinned_ref().contains("@sha256:"));
        let json = serde_json::to_value(entry).expect("serialize entry");
        let obj = json.as_object().expect("entry object");
        assert!(!obj.contains_key("instructionsMd"));
        assert!(!obj.contains_key("rawSkillMd"));
        assert!(!obj.contains_key("path"));
        assert!(!obj.contains_key("sourcePath"));
        assert!(!obj.contains_key("relPath"));
    }

    let first_page = list_embedded_skill_catalog_page(scope, 11, None).expect("first page");
    let first_cursor = first_page.next_cursor.expect("next cursor");
    assert_eq!(
        list_embedded_skill_catalog_page("project-b:worker-1:turn-1", 11, Some(&first_cursor))
            .expect_err("scope mismatch")
            .code(),
        "catalog_cursor_scope_mismatch"
    );
    assert_eq!(
        catalog
            .list_page(scope, 0, None)
            .expect_err("zero page size")
            .code(),
        "invalid_page_size"
    );
    let mut injected = serde_json::to_value(&collected[0]).expect("entry json");
    injected["instructionsMd"] = serde_json::Value::String("body".to_string());
    assert!(serde_json::from_value::<SkillCatalogEntry>(injected).is_err());
}

#[test]
fn catalog_isolates_sources_sanitizes_metadata_and_rejects_incomplete_entries() {
    let sha_a = "a".repeat(64);
    let sha_b = "b".repeat(64);
    let catalog = RegisteredSkillCatalog::from_entries(vec![
        SkillCatalogEntry {
            source: "project_approved".to_string(),
            id: "shared-skill".to_string(),
            version: "1.0.0".to_string(),
            name: "shared-skill".to_string(),
            description: "Token sk-ant-secret1234567890 value".to_string(),
            sha256: format!("sha256:{sha_b}"),
            origin: None,
            body_bytes: None,
            reference_count: None,
        },
        SkillCatalogEntry {
            source: EMBEDDED_REVIEWED_CATALOG_SOURCE.to_string(),
            id: "shared-skill".to_string(),
            version: "2.0.0".to_string(),
            name: "shared-skill".to_string(),
            description: "Clean <tag>\u{202E} description".to_string(),
            sha256: sha_a.clone(),
            origin: Some("agentflow-desk".to_string()),
            body_bytes: Some(120),
            reference_count: Some(1),
        },
    ])
    .expect("valid multi-source catalog");

    assert_eq!(catalog.len(), 2);
    let embedded = catalog
        .find(EMBEDDED_REVIEWED_CATALOG_SOURCE, "shared-skill")
        .expect("embedded");
    let project = catalog
        .find("project_approved", "shared-skill")
        .expect("project");
    assert_eq!(embedded.sha256, sha_a);
    assert_eq!(project.sha256, sha_b);
    assert_eq!(embedded.description, "Clean tag description");
    assert_eq!(project.description, "[redacted description]");
    assert!(catalog.find("other_source", "shared-skill").is_none());

    let page = catalog.list_page("scope-1", 1, None).expect("page 1");
    let cursor = page.next_cursor.expect("cursor");
    assert_eq!(page.entries[0].source, EMBEDDED_REVIEWED_CATALOG_SOURCE);

    let changed = RegisteredSkillCatalog::from_entries(vec![SkillCatalogEntry {
        source: EMBEDDED_REVIEWED_CATALOG_SOURCE.to_string(),
        id: "shared-skill".to_string(),
        version: "2.0.1".to_string(),
        name: "shared-skill".to_string(),
        description: "Updated".to_string(),
        sha256: sha_a.clone(),
        origin: None,
        body_bytes: None,
        reference_count: None,
    }])
    .expect("changed catalog");
    assert_eq!(
        changed
            .list_page("scope-1", 1, Some(&cursor))
            .expect_err("snapshot mismatch")
            .code(),
        "catalog_cursor_scope_mismatch"
    );

    let missing_desc = RegisteredSkillCatalog::from_entries(vec![SkillCatalogEntry {
        source: "project_approved".to_string(),
        id: "shared-skill".to_string(),
        version: "1.0.0".to_string(),
        name: "shared-skill".to_string(),
        description: "   ".to_string(),
        sha256: sha_a.clone(),
        origin: None,
        body_bytes: None,
        reference_count: None,
    }]);
    assert_eq!(
        missing_desc.expect_err("missing desc").code(),
        "invalid_catalog_description"
    );

    let path_source = RegisteredSkillCatalog::from_entries(vec![SkillCatalogEntry {
        source: ".claude/skills".to_string(),
        id: "shared-skill".to_string(),
        version: "1.0.0".to_string(),
        name: "shared-skill".to_string(),
        description: "Valid description".to_string(),
        sha256: sha_a.clone(),
        origin: None,
        body_bytes: None,
        reference_count: None,
    }]);
    assert_eq!(
        path_source.expect_err("path source").code(),
        "invalid_catalog_source"
    );

    let duplicate = RegisteredSkillCatalog::from_entries(vec![
        SkillCatalogEntry {
            source: "project_approved".to_string(),
            id: "dup-skill".to_string(),
            version: "1.0.0".to_string(),
            name: "dup-skill".to_string(),
            description: "First".to_string(),
            sha256: sha_a,
            origin: None,
            body_bytes: None,
            reference_count: None,
        },
        SkillCatalogEntry {
            source: "project_approved".to_string(),
            id: "dup-skill".to_string(),
            version: "2.0.0".to_string(),
            name: "dup-skill".to_string(),
            description: "Second".to_string(),
            sha256: sha_b,
            origin: None,
            body_bytes: None,
            reference_count: None,
        },
    ]);
    assert_eq!(
        duplicate.expect_err("duplicate").code(),
        "duplicate_catalog_entry"
    );
}
