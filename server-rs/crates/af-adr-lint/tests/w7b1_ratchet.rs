#![forbid(unsafe_code)]

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::repo_guards::{
    RepoGuardConfig, RepoGuardRule as R, RepoGuardRules, check_repo_guards,
};
use af_adr_lint::w7b1_ratchets::{
    CLASS_AB_BOUNDARY_RULE, CLASS_B_UNSHIP_RULE, G1_PENDING_ZERO_RULE, G3_PENDING_ZERO_RULE,
    NOT_BUILT_ZERO_RULE, VERTICAL_SLICE_DOD_RULE,
};
use af_adr_lint::{Violation, lint_diff_text, lint_diff_text_with_files};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempRepo {
    path: PathBuf,
}

impl TempRepo {
    fn new(prefix: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("af-w7b1-{prefix}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.path.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(full, content).expect("write temp file");
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(&self.path)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "tester@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "tester@example.com")
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_cli(args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_af-adr-lint"));
    cmd.args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("ADR_ALLOW_LEGACY_TS");
    support::clear_ds_guard_disable_envs(&mut cmd)
        .output()
        .expect("run af-adr-lint")
}

fn make_added_file_diff(path: &str, body: &str) -> String {
    let lines: Vec<&str> = body.split('\n').collect();
    let count = lines.len();
    let mut diff = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n"
    );
    for line in lines {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
    }
    diff
}

fn has_rule(violations: &[Violation], rule: &str) -> bool {
    violations.iter().any(|v| v.rule == rule)
}

fn setup_base_repo(prefix: &str) -> TempRepo {
    let repo = TempRepo::new(prefix);
    repo.git(&["init", "-b", "main"]);
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"server-rs/crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    repo.write(
        "server-rs/crates/af-desk-server/Cargo.toml",
        "[package]\nname = \"af-desk-server\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[lints]\nworkspace = true\n",
    );
    repo.write("tools/g3-settings-pending.txt", "");
    repo.write(
        "tools/g1-wiring-pending.txt",
        "gpui GET /api/example | unguarded_capability:bots.templates\n",
    );
    repo.write(
        "server-rs/crates/af-desk-server/src/capability/mod.rs",
        "pub fn reason() -> &'static str { \"ok\" }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn checks_not_built() { let _ = Reason::NotBuilt; }\n}\n",
    );
    repo.write(
        "server-rs/crates/af-desk-server/src/capability/bots.rs",
        "pub const ROWS: &[Row] = &[Row { capability: Capability::Bots, state: available }];\n",
    );
    repo.write(
        "server-rs/crates/af-desk-db/src/lib.rs",
        "pub fn db_ok() -> bool { true }\n",
    );
    support::write_shared_parts_fixture(repo.path());
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);
    repo
}

#[test]
fn not_built_zero_ratchet_catches_diff_and_repo_and_allows_clean() {
    let repo = setup_base_repo("not-built");
    let root = repo.path().to_str().expect("utf8");

    let clean_guards = run_cli(&[
        "--repo-root",
        root,
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ]);
    assert!(
        clean_guards.status.success(),
        "clean repo failed: {}",
        String::from_utf8_lossy(&clean_guards.stderr)
    );

    let bad_diff = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/capability/new_cap.rs",
        "pub const ROWS: &[Row] = &[Row { capability: Capability::Demo, state: not_built }];\n",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_diff, false),
        NOT_BUILT_ZERO_RULE
    ));

    let bad_inline_diff = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/capability/inline_cap.rs",
        "fn gate() -> State { State::Unavailable(Reason::NotBuilt) }\n",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_inline_diff, false),
        NOT_BUILT_ZERO_RULE
    ));

    repo.git(&["checkout", "-b", "feat/not-built"]);
    repo.write(
        "server-rs/crates/af-desk-server/src/capability/bots.rs",
        "pub const ROWS: &[Row] = &[Row { capability: Capability::Bots, state: not_built }];\n",
    );
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "add not_built"]);

    let base_fail = run_cli(&["--repo-root", root, "--base", "main"]);
    assert_eq!(base_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&base_fail.stderr).contains(NOT_BUILT_ZERO_RULE));

    let guards_fail = run_cli(&[
        "--repo-root",
        root,
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ]);
    assert_eq!(guards_fail.status.code(), Some(1));
    let guards_stderr = String::from_utf8_lossy(&guards_fail.stderr);
    assert!(guards_stderr.contains(R::NoCapabilityNotBuilt.as_str()));
    support::assert_no_ds_violations(&guards_stderr);

    let manifests_fail = run_cli(&["--repo-root", root, "--check-manifests"]);
    assert_eq!(manifests_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&manifests_fail.stderr).contains(NOT_BUILT_ZERO_RULE));

    let cfg_off = RepoGuardConfig {
        rules: RepoGuardRules::all().without(R::NoCapabilityNotBuilt),
        ..RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false)
    };
    let mut off_v = Vec::new();
    check_repo_guards(&cfg_off, &mut off_v).expect("disabled check");
    assert!(!has_rule(&off_v, R::NoCapabilityNotBuilt.as_str()));
}

#[test]
fn g1_and_g3_pending_zero_ratchets_and_opt_in_flag() {
    let repo = setup_base_repo("pending-zero");
    let root = repo.path().to_str().expect("utf8");

    let default_ok = run_cli(&[
        "--repo-root",
        root,
        "--check-manifests",
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ]);
    assert!(
        default_ok.status.success(),
        "default mode must allow g1 pending until #574: {}",
        String::from_utf8_lossy(&default_ok.stderr)
    );

    let g1_opt_in_fail = run_cli(&["--repo-root", root, "--check-pending-zero"]);
    assert_eq!(g1_opt_in_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&g1_opt_in_fail.stderr).contains(G1_PENDING_ZERO_RULE));

    repo.write("tools/g1-wiring-pending.txt", "# cleared\n\n");
    let both_zero_pass = run_cli(&["--repo-root", root, "--check-pending-zero"]);
    assert!(
        both_zero_pass.status.success(),
        "both zero should pass: {}",
        String::from_utf8_lossy(&both_zero_pass.stderr)
    );

    let g3_grow_diff = concat!(
        "diff --git a/tools/g3-settings-pending.txt b/tools/g3-settings-pending.txt\n",
        "index e69de29..1111111 100644\n",
        "--- a/tools/g3-settings-pending.txt\n",
        "+++ b/tools/g3-settings-pending.txt\n",
        "@@ -0,0 +1,1 @@\n",
        "+G3-001\tsome.key\tunwired\n",
    );
    assert!(has_rule(
        &lint_diff_text(g3_grow_diff, false),
        G3_PENDING_ZERO_RULE
    ));

    let g3_delete_diff = concat!(
        "diff --git a/tools/g3-settings-pending.txt b/tools/g3-settings-pending.txt\n",
        "deleted file mode 100644\n",
        "--- a/tools/g3-settings-pending.txt\n",
        "+++ /dev/null\n",
        "@@ -1,0 +0,0 @@\n",
    );
    assert!(has_rule(
        &lint_diff_text(g3_delete_diff, false),
        G3_PENDING_ZERO_RULE
    ));

    repo.write(
        "tools/g3-settings-pending.txt",
        "G3-001\tsome.key\tunwired\n",
    );
    let g3_guards_fail = run_cli(&[
        "--repo-root",
        root,
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ]);
    assert_eq!(g3_guards_fail.status.code(), Some(1));
    let g3_stderr = String::from_utf8_lossy(&g3_guards_fail.stderr);
    assert!(g3_stderr.contains(R::NoG3SettingsPending.as_str()));
    support::assert_no_ds_violations(&g3_stderr);

    let g3_opt_in_fail = run_cli(&["--repo-root", root, "--check-pending-zero"]);
    assert_eq!(g3_opt_in_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&g3_opt_in_fail.stderr).contains(G3_PENDING_ZERO_RULE));

    fs::remove_file(repo.path().join("tools/g1-wiring-pending.txt")).expect("remove g1");
    let missing_g1_fail = run_cli(&["--repo-root", root, "--check-pending-zero"]);
    assert_eq!(missing_g1_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing_g1_fail.stderr).contains(G1_PENDING_ZERO_RULE));
}

#[test]
fn vertical_slice_dod_blocks_unpaired_ui_and_route_prs_and_allows_exempt_or_journey() {
    let repo = setup_base_repo("vertical-dod");
    let root = repo.path().to_str().expect("utf8");

    repo.git(&["checkout", "-b", "feat/ui-no-e2e"]);
    repo.write(
        "app/apps/web/src/routes/feature.tsx",
        "export function Feature() { return <button>Launch</button>; }\n",
    );
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "add ui without e2e"]);

    let missing_e2e = run_cli(&["--repo-root", root, "--base", "main"]);
    assert_eq!(missing_e2e.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing_e2e.stderr).contains(VERTICAL_SLICE_DOD_RULE));

    repo.write(
        "app/apps/web/test/feature.test.tsx",
        "import { expect, it } from 'vitest';\nit('renders', () => { expect(1).toBe(1); });\n",
    );
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "mocked unit test only"]);

    let mocked_only_fail = run_cli(&["--repo-root", root, "--base", "main"]);
    assert_eq!(mocked_only_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&mocked_only_fail.stderr).contains(VERTICAL_SLICE_DOD_RULE));

    repo.write(
        "app/apps/web/e2e/feature.spec.ts",
        "import { expect, test } from '@playwright/test';\ntest.skip('skipped', async () => { expect(1).toBe(1); });\n",
    );
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "skipped e2e does not qualify"]);

    let skipped_e2e_fail = run_cli(&["--repo-root", root, "--base", "main"]);
    assert_eq!(skipped_e2e_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&skipped_e2e_fail.stderr).contains(VERTICAL_SLICE_DOD_RULE));

    repo.write(
        "app/apps/web/e2e/feature.spec.ts",
        "import { expect, test } from '@playwright/test';\ntest('real flow', async ({ page }) => { await page.goto('/'); expect(1).toBe(1); });\n",
    );
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "add real playwright e2e"]);

    let e2e_pass = run_cli(&["--repo-root", root, "--base", "main"]);
    assert!(
        e2e_pass.status.success(),
        "real e2e should pass: {}",
        String::from_utf8_lossy(&e2e_pass.stderr)
    );

    let route_repo = setup_base_repo("vertical-route");
    let route_root = route_repo.path().to_str().expect("utf8");
    route_repo.git(&["checkout", "-b", "feat/route-journey"]);
    route_repo.write(
        "server-rs/crates/af-desk-server/src/routes_batch3/new_ep.rs",
        "pub fn handle() -> &'static str { \"/api/new-ep\" }\n",
    );
    route_repo.git(&["add", "."]);
    route_repo.git(&["commit", "-m", "route without journey"]);

    let route_fail = run_cli(&["--repo-root", route_root, "--base", "main"]);
    assert_eq!(route_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&route_fail.stderr).contains(VERTICAL_SLICE_DOD_RULE));

    route_repo.write(
        "server-rs/crates/af-journey-runner/tests/new_ep_journey.rs",
        "#[test]\nfn real_server_journey() { assert_eq!(1, 1); }\n",
    );
    route_repo.git(&["add", "."]);
    route_repo.git(&["commit", "-m", "add journey test"]);

    let route_pass = run_cli(&["--repo-root", route_root, "--base", "main"]);
    assert!(
        route_pass.status.success(),
        "journey test should pass: {}",
        String::from_utf8_lossy(&route_pass.stderr)
    );

    let gpui_repo = setup_base_repo("vertical-gpui-journey");
    let gpui_root = gpui_repo.path().to_str().expect("utf8");
    gpui_repo.git(&["checkout", "-b", "feat/gpui-ui-journey"]);
    gpui_repo.write(
        "experiments/desk-gpui/crates/desk-gpui/src/composer_panel.rs",
        "pub fn render_composer() -> &'static str { \"composer\" }\n",
    );
    gpui_repo.git(&["add", "."]);
    gpui_repo.git(&["commit", "-m", "gpui ui without journey"]);

    let gpui_missing = run_cli(&["--repo-root", gpui_root, "--base", "main"]);
    assert_eq!(gpui_missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&gpui_missing.stderr).contains(VERTICAL_SLICE_DOD_RULE));

    let gpui_journey =
        "experiments/desk-gpui/crates/desk-gpui/tests/composer_real_server_journey.rs";
    gpui_repo.write(
        gpui_journey,
        "#[test]\nfn composer_flow() { assert_eq!(1, 1); }\n",
    );
    gpui_repo.git(&["add", "."]);
    gpui_repo.git(&["commit", "-m", "journey without real server reference"]);

    let gpui_unreferenced = run_cli(&["--repo-root", gpui_root, "--base", "main"]);
    assert_eq!(gpui_unreferenced.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&gpui_unreferenced.stderr).contains(VERTICAL_SLICE_DOD_RULE));

    gpui_repo.write(
        gpui_journey,
        "#[test]\nfn composer_flow() {\n    let state = MockServerState::default();\n    let bin = std::env::var(\"AF_DESK_SERVER_BIN\");\n    assert!(bin.is_ok() || state.ready());\n}\n",
    );
    gpui_repo.git(&["add", "."]);
    gpui_repo.git(&["commit", "-m", "mocked journey"]);

    let gpui_mocked = run_cli(&["--repo-root", gpui_root, "--base", "main"]);
    assert_eq!(gpui_mocked.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&gpui_mocked.stderr).contains(VERTICAL_SLICE_DOD_RULE));

    gpui_repo.write(
        gpui_journey,
        "#[test]\nfn composer_flow() {\n    let bin = std::env::var(\"AF_DESK_SERVER_BIN\").expect(\"server bin\");\n    let mut child = std::process::Command::new(bin).spawn().expect(\"spawn af-desk-server\");\n    child.kill().expect(\"kill\");\n}\n",
    );
    gpui_repo.git(&["add", "."]);
    gpui_repo.git(&["commit", "-m", "real server journey"]);

    let gpui_pass = run_cli(&["--repo-root", gpui_root, "--base", "main"]);
    assert!(
        gpui_pass.status.success(),
        "gpui real-server journey should pass: {}",
        String::from_utf8_lossy(&gpui_pass.stderr)
    );

    let exempt_repo = setup_base_repo("vertical-exempt");
    let exempt_root = exempt_repo.path().to_str().expect("utf8");
    exempt_repo.git(&["checkout", "-b", "feat/exempt-tokens"]);
    exempt_repo.write(
        "experiments/desk-gpui/crates/desk-gpui/src/theme.rs",
        "pub const GAP: f32 = 8.0;\n",
    );
    exempt_repo.write(
        "app/apps/web/src/components/ui/button.tsx",
        "export function Button() { return <button>Ok</button>; }\n",
    );
    exempt_repo.write(
        "server-rs/crates/af-desk-server/src/routes_batch3/test_only.rs",
        "#[cfg(test)]\nmod tests {\n    #[test]\n    fn pure_unit() { assert_eq!(1, 1); }\n}\n",
    );
    exempt_repo.git(&["add", "."]);
    exempt_repo.git(&["commit", "-m", "exempt edits"]);

    let exempt_pass = run_cli(&["--repo-root", exempt_root, "--base", "main"]);
    assert!(
        exempt_pass.status.success(),
        "exempt edits should pass: {}",
        String::from_utf8_lossy(&exempt_pass.stderr)
    );

    let pane_repo = setup_base_repo("vertical-multicrate-pane");
    let pane_root = pane_repo.path().to_str().expect("utf8");
    pane_repo.git(&["checkout", "-b", "feat/pane-chat-theme"]);
    pane_repo.write(
        "experiments/desk-gpui/crates/desk-pane-chat/src/theme.rs",
        "pub fn render_fake_theme() -> u32 { 1 }\n",
    );
    pane_repo.git(&["add", "."]);
    pane_repo.git(&["commit", "-m", "fake theme in pane crate"]);

    let pane_fail = run_cli(&["--repo-root", pane_root, "--base", "main"]);
    assert!(!pane_fail.status.success());
    assert!(
        String::from_utf8_lossy(&pane_fail.stderr).contains("ADR-0029-VERTICAL-SLICE-DOD"),
        "{}",
        String::from_utf8_lossy(&pane_fail.stderr)
    );

    let ui_kit_repo = setup_base_repo("vertical-multicrate-uikit");
    let ui_kit_root = ui_kit_repo.path().to_str().expect("utf8");
    ui_kit_repo.git(&["checkout", "-b", "feat/uikit-theme"]);
    ui_kit_repo.write(
        "experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs",
        "pub const GAP: f32 = 8.0;\n",
    );
    ui_kit_repo.git(&["add", "."]);
    ui_kit_repo.git(&["commit", "-m", "ui-kit theme ssot"]);

    let ui_kit_pass = run_cli(&["--repo-root", ui_kit_root, "--base", "main"]);
    assert!(
        ui_kit_pass.status.success(),
        "desk-ui-kit theme.rs should stay exempt: {}",
        String::from_utf8_lossy(&ui_kit_pass.stderr)
    );
}

const GPUI_UI_FILE: &str = "experiments/desk-gpui/crates/desk-gpui/src/composer_panel.rs";
const GPUI_TESTS: &str = "experiments/desk-gpui/crates/desk-gpui/tests/";
const GPUI_SPAWN_BODY: &str = "#[test]\nfn flow() {\n    let bin = std::env::var(\"AF_DESK_SERVER_BIN\").expect(\"bin\");\n    let mut child = std::process::Command::new(bin).spawn().expect(\"spawn\");\n    child.kill().expect(\"kill\");\n}\n";

fn gpui_journey_passes(prefix: &str, base_files: &[(&str, &str)], files: &[(&str, &str)]) -> bool {
    let repo = setup_base_repo(prefix);
    let root = repo.path().to_str().expect("utf8");
    if !base_files.is_empty() {
        for (rel, body) in base_files {
            repo.write(rel, body);
        }
        repo.git(&["add", "."]);
        repo.git(&["commit", "-m", "base journey files"]);
    }
    repo.git(&["checkout", "-b", "feat/gpui-case"]);
    repo.write(
        GPUI_UI_FILE,
        "pub fn render_composer() -> &'static str { \"composer\" }\n",
    );
    for (rel, body) in files {
        repo.write(rel, body);
    }
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "case"]);
    let out = run_cli(&["--repo-root", root, "--base", "main"]);
    if out.status.success() {
        return true;
    }
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains(VERTICAL_SLICE_DOD_RULE));
    false
}

#[test]
fn gpui_ui_journey_requires_direct_child_named_file_with_server_token_and_spawn() {
    let tests = |name: &str| format!("{GPUI_TESTS}{name}");

    for (prefix, name, body) in [
        (
            "gpui-ok-rs",
            "composer_real_server_journey.rs",
            GPUI_SPAWN_BODY,
        ),
        (
            "gpui-ok-token",
            "composer_real_server_journey.rs",
            "#[test]\nfn flow() {\n    let mut child = std::process::Command::new(\"af-desk-server\").spawn().expect(\"spawn\");\n    child.kill().expect(\"kill\");\n}\n",
        ),
        ("gpui-ok-journey", "composer_journey.rs", GPUI_SPAWN_BODY),
        ("gpui-ok-e2e", "composer_e2e.rs", GPUI_SPAWN_BODY),
    ] {
        let path = tests(name);
        assert!(
            gpui_journey_passes(prefix, &[], &[(path.as_str(), body)]),
            "{name} should qualify"
        );
    }

    let layout = tests("settings_pane_layout.rs");
    assert!(!gpui_journey_passes(
        "gpui-bad-name",
        &[],
        &[(layout.as_str(), GPUI_SPAWN_BODY)]
    ));

    let nested = tests("support/real_server_helpers.rs");
    assert!(!gpui_journey_passes(
        "gpui-bad-nested",
        &[],
        &[(nested.as_str(), GPUI_SPAWN_BODY)]
    ));

    let no_spawn = tests("composer_real_server_journey.rs");
    assert!(!gpui_journey_passes(
        "gpui-bad-nospawn",
        &[],
        &[(
            no_spawn.as_str(),
            "#[test]\nfn flow() {\n    let bin = std::env::var(\"AF_DESK_SERVER_BIN\").expect(\"bin\");\n    let out = std::process::Command::new(bin).output().expect(\"run\");\n    assert!(out.status.success());\n}\n"
        )]
    ));

    assert!(!gpui_journey_passes(
        "gpui-bad-comment-token",
        &[],
        &[(
            no_spawn.as_str(),
            "// AF_DESK_SERVER_BIN af-desk-server\n#[test]\nfn flow() {\n    let mut child = std::process::Command::new(\"other\").spawn().expect(\"spawn\");\n    child.kill().expect(\"kill\");\n}\n"
        )]
    ));

    let premocked = "#[test]\nfn flow() {\n    let _state = MockServerState::default();\n    let bin = std::env::var(\"AF_DESK_SERVER_BIN\").expect(\"bin\");\n    let mut child = std::process::Command::new(bin).spawn().expect(\"spawn\");\n    child.kill().expect(\"kill\");\n}\n";
    assert!(!gpui_journey_passes(
        "gpui-bad-premocked",
        &[(no_spawn.as_str(), premocked)],
        &[(
            no_spawn.as_str(),
            &format!("{premocked}fn extra() {{ assert_eq!(1, 1); }}\n")
        )]
    ));

    let ignored = format!("#[ignore]\n{GPUI_SPAWN_BODY}");
    assert!(!gpui_journey_passes(
        "gpui-bad-preignored",
        &[(no_spawn.as_str(), ignored.as_str())],
        &[(
            no_spawn.as_str(),
            &format!("{ignored}fn extra() {{ assert_eq!(1, 1); }}\n")
        )]
    ));

    assert!(!gpui_journey_passes(
        "gpui-bad-thread-spawn",
        &[],
        &[(
            no_spawn.as_str(),
            "#[test]\nfn flow() {\n    let _bin = std::env::var(\"AF_DESK_SERVER_BIN\");\n    let h = std::thread::Builder::new().spawn(|| 1).expect(\"spawn\");\n    h.join().expect(\"join\");\n}\n"
        )]
    ));

    let bare = tests("x_real_server.rs");
    assert!(gpui_journey_passes(
        "gpui-ok-bare-real-server",
        &[],
        &[(bare.as_str(), GPUI_SPAWN_BODY)]
    ));
}

#[test]
fn class_ab_boundary_and_unship_trigger_on_class_b_additions() {
    let missing_trigger_diff = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/new_compat_class_b.rs",
        "pub const CLASS_B_OFF_ENV: &str = \"AFDESK_B_OFF\";\npub fn run_compat() -> bool { true }\n",
    );
    assert!(has_rule(
        &lint_diff_text(&missing_trigger_diff, false),
        CLASS_B_UNSHIP_RULE
    ));

    let with_const_trigger_diff = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/new_compat_class_b.rs",
        "pub const CLASS_B_OFF_ENV: &str = \"AFDESK_B_OFF\";\npub const UNSHIP_TRIGGER: &str = \"remove when upstream CLI emits structured codes\";\npub fn run_compat() -> bool { true }\n",
    );
    assert!(lint_diff_text(&with_const_trigger_diff, false).is_empty());

    let with_doc_trigger_diff = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/providers/helper.rs",
        "/// Class B fallback module.\n/// Unship Trigger: remove when CLI supports native JSON.\npub mod fallback_class_b {\n    pub const CLASS_B_OFF_ENV: &str = \"AFDESK_B_OFF\";\n}\n",
    );
    assert!(lint_diff_text(&with_doc_trigger_diff, false).is_empty());

    let scattered_diff = format!(
        "{}{}",
        make_added_file_diff(
            "server-rs/crates/af-desk-server/src/one.rs",
            "pub const CLASS_B_OFF_ENV: &str = \"AFDESK_B_OFF\";\npub const UNSHIP_TRIGGER: &str = \"remove when X\";\n",
        ),
        make_added_file_diff(
            "server-rs/crates/af-desk-server/src/two.rs",
            "pub const CLASS_B_OFF_ENV: &str = \"AFDESK_B_OFF\";\npub const UNSHIP_TRIGGER: &str = \"remove when Y\";\n",
        )
    );
    assert!(has_rule(
        &lint_diff_text(&scattered_diff, false),
        CLASS_AB_BOUNDARY_RULE
    ));

    let class_a_leak_diff = make_added_file_diff(
        "server-rs/crates/af-desk-db/src/bad_class_a.rs",
        "use crate::mcp_schema_compat;\npub const CLASS_B_OFF_ENV: &str = \"AFDESK_B_OFF\";\n",
    );
    assert!(has_rule(
        &lint_diff_text(&class_a_leak_diff, false),
        CLASS_AB_BOUNDARY_RULE
    ));

    let repo = setup_base_repo("class-ab-repo");
    repo.write(
        "server-rs/crates/af-desk-db/src/leak.rs",
        "pub fn off() -> &'static str { \"AFDESK_B_OFF\" }\n",
    );
    let root = repo.path().to_str().expect("utf8");
    let guards_fail = run_cli(&[
        "--repo-root",
        root,
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ]);
    assert_eq!(guards_fail.status.code(), Some(1));
    let guards_stderr = String::from_utf8_lossy(&guards_fail.stderr);
    assert!(guards_stderr.contains(R::ClassABBoundary.as_str()));
    support::assert_no_ds_violations(&guards_stderr);

    let cfg_off = RepoGuardConfig {
        rules: RepoGuardRules::all().without(R::ClassABBoundary),
        ..RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false)
    };
    let mut off_v = Vec::new();
    check_repo_guards(&cfg_off, &mut off_v).expect("disabled check");
    assert!(!has_rule(&off_v, R::ClassABBoundary.as_str()));
}

#[test]
fn adr0008_zero_external_names_tightened() {
    let brand_ui = make_added_file_diff(
        "app/apps/web/src/components/custom.tsx",
        "export function Panel() { return <div>Inspired by Rakazo and NanoClaw</div>; }\n",
    );
    assert!(has_rule(
        &lint_diff_text(&brand_ui, false),
        "ADR-0008-NO-EXTERNAL-REF-NAMES"
    ));

    let brand_ident = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/helper.rs",
        "pub fn orca_bridge_sync() -> bool { true }\n",
    );
    assert!(has_rule(
        &lint_diff_text(&brand_ident, false),
        "ADR-0008-NO-EXTERNAL-REF-NAMES"
    ));

    let brand_doc = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/helper.rs",
        "/// Ported from T3 Code behavior.\npub fn sync() -> bool { true }\n",
    );
    assert!(has_rule(
        &lint_diff_text(&brand_doc, false),
        "ADR-0008-NO-EXTERNAL-REF-NAMES"
    ));

    let brand_html = make_added_file_diff(
        "design/sync/preview.html",
        "<html><body><h1>OpenDesign Mirror</h1></body></html>\n",
    );
    assert!(has_rule(
        &lint_diff_text(&brand_html, false),
        "ADR-0008-NO-EXTERNAL-REF-NAMES"
    ));

    let ok_web = make_added_file_diff(
        "app/apps/web/src/lib/client_use.ts",
        "import type { CodeDenClient } from \"@codeden/contracts\";\nexport type C = CodeDenClient;\n",
    );
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/client_use.ts".to_string(),
        "import type { CodeDenClient } from \"@codeden/contracts\";\nexport type C = CodeDenClient;\n"
            .to_string(),
    );
    assert!(lint_diff_text_with_files(&ok_web, &files, false).is_empty());

    let repo = setup_base_repo("gpui-inspiration");
    repo.write(
        "experiments/desk-gpui/crates/desk-gpui/src/bad_name.rs",
        "pub const LABEL: &str = \"goose style\";\n",
    );
    let mut gpui_v = Vec::new();
    check_repo_guards(
        &RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false),
        &mut gpui_v,
    )
    .expect("repo guards");
    assert!(has_rule(&gpui_v, R::NoInspirationNames.as_str()));
}
