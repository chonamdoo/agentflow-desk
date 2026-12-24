#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use af_skill_bundle::auto_resolve::{
    AutoSkillTaskKind, DEFAULT_MAX_AUTO_SKILLS, MANDATORY_CODING_PRINCIPLES_SKILL_ID,
    WorkspaceStack, affinity_skill_ids, detect_workspace_stacks, resolve_auto_skills,
    resolve_auto_skills_with_budget,
};
use af_skill_bundle::registry::reviewed_releases;
use af_skill_bundle::verify::{
    CHECK_DART_NO_IGNORE, CHECK_KOTLIN_CONCURRENCY, CHECK_LOADED_RECEIPT,
    CHECK_NO_HARDCODED_SECRET, CHECK_NO_LINT_SUPPRESSION, CHECK_PYTHON_NO_BARE_EXCEPT,
    CHECK_TEST_EVIDENCE, CHECK_TS_NO_EXPLICIT_ANY, CHECK_UNTRACKED_SCAN_COMPLETE, CheckStatus,
    LoadedSkillReceiptEntry, VerifyOptions, VerifyVerdict, validate_git_base_ref, verify_diff_text,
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
    assert_eq!(releases.len(), 93);
    let embedded_ids: BTreeSet<&str> = releases.iter().map(|r| r.id.as_str()).collect();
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
                    "code-generation-discipline@sha256:0000000000000000",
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
fn resolves_multi_platform_ui_design_on_ui_queries_and_pin_without_backend_pollution() {
    let expected = reviewed_releases()
        .expect("reviewed releases")
        .iter()
        .find(|r| r.id == "multi-platform-ui-design" && r.release.version == "1.0.1")
        .expect("multi-platform-ui-design@1.0.1 embedded");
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
            "1.0.5",
            AutoSkillTaskKind::General,
            "control-desk desk-doctor feature map user pov",
        ),
        (
            "control-desk",
            "1.0.5",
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
            "1.0.0",
            AutoSkillTaskKind::General,
            "codebase-gardener paired-fixture af-arch-lint revert-mining",
        ),
        (
            "codebase-gardener",
            "1.0.0",
            AutoSkillTaskKind::General,
            "코드 정원사 리버트 채굴 쌍 픽스처 산문 절감",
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
fn comment_authoring_discipline_is_not_auto_injected_but_remains_keyword_discoverable() {
    let ws = TempWorkspace::new("comment-authoring-unship");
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
    }

    let queried = resolve_auto_skills(
        &ws.root,
        AutoSkillTaskKind::Coding,
        Some("comment doc lint suppress"),
        DEFAULT_MAX_AUTO_SKILLS,
    )
    .expect("resolve keyword query");
    let queried_ids: Vec<&str> = queried.skills.iter().map(|s| s.id.as_str()).collect();
    assert!(
        queried_ids.contains(&"comment-authoring-discipline"),
        "{queried_ids:?}"
    );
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
