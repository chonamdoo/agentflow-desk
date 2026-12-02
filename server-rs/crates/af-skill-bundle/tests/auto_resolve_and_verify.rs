#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use af_skill_bundle::auto_resolve::{
    AutoSkillTaskKind, DEFAULT_MAX_AUTO_SKILLS, WorkspaceStack, affinity_skill_ids,
    detect_workspace_stacks, resolve_auto_skills, resolve_auto_skills_with_budget,
};
use af_skill_bundle::registry::reviewed_releases;
use af_skill_bundle::verify::{
    CHECK_DART_NO_IGNORE, CHECK_KOTLIN_CONCURRENCY, CHECK_NO_HARDCODED_SECRET,
    CHECK_NO_LINT_SUPPRESSION, CHECK_PYTHON_NO_BARE_EXCEPT, CHECK_TEST_EVIDENCE,
    CHECK_TS_NO_EXPLICIT_ANY, CheckStatus, LoadedSkillReceiptEntry, VerifyOptions, VerifyVerdict,
    verify_diff_text,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "af-skill-auto-{label}-{}-{id}",
            std::process::id()
        ));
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
    assert_eq!(releases.len(), 72);
    let embedded_ids: BTreeSet<&str> = releases.iter().map(|r| r.id.as_str()).collect();
    for id in affinity_skill_ids() {
        assert!(
            embedded_ids.contains(id),
            "Affinity skill '{id}' missing from embedded skills.lock.json"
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

    let coding = resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, DEFAULT_MAX_AUTO_SKILLS)
        .expect("resolve coding");
    let coding_ids: Vec<&str> = coding.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(coding_ids.contains(&"android-clean-architecture"), "{coding_ids:?}");
    assert!(coding_ids.contains(&"android-guides"), "{coding_ids:?}");
    assert!(coding_ids.contains(&"code-generation-discipline"), "{coding_ids:?}");
    assert!(coding_ids.contains(&"comment-authoring-discipline"), "{coding_ids:?}");
    assert!(coding.skills.iter().all(|s| !s.sha256.is_empty() && s.pinned_ref().contains("@sha256:")));

    let review = resolve_auto_skills(
        &ws.root,
        AutoSkillTaskKind::CodeReview,
        None,
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve review");
    let review_ids: Vec<&str> = review.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(review_ids.contains(&"android-code-review"), "{review_ids:?}");
    assert!(review_ids.contains(&"code-review"), "{review_ids:?}");
    assert!(review_ids.contains(&"solid-architecture-review"), "{review_ids:?}");
}

#[test]
fn detects_and_resolves_rust_workspace_for_coding_and_review() {
    let ws = TempWorkspace::new("rust");
    ws.write("Cargo.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n");
    ws.write("src/lib.rs", "pub fn add(a: i32, b: i32) -> i32 { a + b }\n");

    let stacks = detect_workspace_stacks(&ws.root);
    assert_eq!(stacks, vec![WorkspaceStack::Rust]);

    let coding = resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, DEFAULT_MAX_AUTO_SKILLS)
        .expect("resolve rust coding");
    let coding_ids: Vec<&str> = coding.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(coding_ids.contains(&"code-generation-discipline"), "{coding_ids:?}");
    assert!(coding_ids.contains(&"comment-authoring-discipline"), "{coding_ids:?}");
    assert!(coding_ids.contains(&"codebase-design"), "{coding_ids:?}");
    assert!(coding_ids.contains(&"tdd"), "{coding_ids:?}");

    let review = resolve_auto_skills(
        &ws.root,
        AutoSkillTaskKind::CodeReview,
        Some("security auth review"),
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve rust review");
    let review_ids: Vec<&str> = review.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(review_ids.contains(&"code-review"), "{review_ids:?}");
    assert!(review_ids.contains(&"solid-architecture-review"), "{review_ids:?}");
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

    let res = resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, DEFAULT_MAX_AUTO_SKILLS)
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
    let ios_res = resolve_auto_skills(&ios_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("ios");
    assert!(ios_res.detected_stacks.contains(&WorkspaceStack::Swift));
    assert!(ios_res.detected_stacks.contains(&WorkspaceStack::Ios));
    let ios_ids: Vec<&str> = ios_res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(ios_ids.contains(&"ios-clean-architecture"), "{ios_ids:?}");

    let py_ws = TempWorkspace::new("python");
    py_ws.write("pyproject.toml", "[project]\nname = \"api\"\n");
    let py_res = resolve_auto_skills(&py_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("python");
    assert_eq!(py_res.detected_stacks, vec![WorkspaceStack::Python]);
    let py_ids: Vec<&str> = py_res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(py_ids.contains(&"python-development-guide"), "{py_ids:?}");
    assert!(py_ids.contains(&"python-api-clean-architecture"), "{py_ids:?}");

    let fl_ws = TempWorkspace::new("flutter");
    fl_ws.write("pubspec.yaml", "name: demo\ndependencies:\n  flutter:\n    sdk: flutter\n");
    let fl_res = resolve_auto_skills(&fl_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("flutter");
    assert!(fl_res.detected_stacks.contains(&WorkspaceStack::Flutter));
    assert!(fl_res.detected_stacks.contains(&WorkspaceStack::Dart));
    let fl_ids: Vec<&str> = fl_res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(fl_ids.contains(&"flutter-development-guide"), "{fl_ids:?}");
    assert!(fl_ids.contains(&"dart-development-guide"), "{fl_ids:?}");

    let dart_ws = TempWorkspace::new("pure-dart");
    dart_ws.write("pubspec.yaml", "name: cli_tool\nenvironment:\n  sdk: '>=3.5.0 <4.0.0'\n");
    let dart_res = resolve_auto_skills(&dart_ws.root, AutoSkillTaskKind::Coding, None, 6).expect("dart");
    assert_eq!(dart_res.detected_stacks, vec![WorkspaceStack::Dart]);
    let dart_ids: Vec<&str> = dart_res.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(dart_ids.contains(&"dart-development-guide"), "{dart_ids:?}");
    assert!(!dart_ids.contains(&"flutter-development-guide"), "{dart_ids:?}");
}

#[test]
fn monorepo_resolution_is_strictly_bounded_by_count_and_byte_budget() {
    let ws = TempWorkspace::new("monorepo");
    ws.write("server/Cargo.toml", "[package]\nname = \"srv\"\n");
    ws.write("android/build.gradle.kts", "plugins { id(\"com.android.application\") }\nandroidx.compose");
    ws.write("mobile/package.json", r#"{"dependencies":{"react-native":"0.79.0","expo":"53.0.0"}}"#);
    ws.write("web/package.json", r#"{"dependencies":{"react":"19.0.0","next":"15.0.0","tailwindcss":"4.0.0"}}"#);
    ws.write("ml/pyproject.toml", "[project]\nname = \"ml\"\n");
    ws.write("infra/cdk.json", "{}");
    ws.write("node_modules/ignored/Cargo.toml", "[package]\nname = \"x\"\n");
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
            "+++ b/app/service.py\n@@ -1,0 +1,2 @@\n+try:\n+    work()\n+except:\n+    pass\n",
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
        let resolution = resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, 6)
            .expect("resolve");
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
    let resolution = resolve_auto_skills(&ws.root, AutoSkillTaskKind::Coding, None, 6).expect("resolve");
    let receipts: Vec<LoadedSkillReceiptEntry> = resolution
        .skills
        .iter()
        .map(|s| LoadedSkillReceiptEntry::from_resolved(s, "host_pre_turn_injection"))
        .collect();

    let prod_only_diff = "+++ b/src/lib.rs\n@@ -1,0 +1,1 @@\n+pub fn sum(a: i32, b: i32) -> i32 { a + b }\n";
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
    assert!(missing_tests
        .compliance_checks
        .iter()
        .any(|c| c.check_id == CHECK_TEST_EVIDENCE && c.status == CheckStatus::Failed));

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
    assert_eq!(disabled_test_rule.verdict, VerifyVerdict::Verified);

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
    assert_eq!(verified.verdict, VerifyVerdict::Verified);
    assert_eq!(verified.exit_code, 0);
    assert!(!verified.advisory_only.is_empty());
}
