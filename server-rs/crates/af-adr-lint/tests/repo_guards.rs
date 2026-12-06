#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::Violation;
use af_adr_lint::repo_guards::anti_slop::{
    find_unreferenced_internal_exports, scan_anti_slop_source,
};
use af_adr_lint::repo_guards::{
    RepoGuardConfig, RepoGuardRule as R, RepoGuardRules, check_repo_guards,
};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempRepo(PathBuf);

impl TempRepo {
    fn new(prefix: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let name = format!("af-repo-guards-{prefix}-{}-{id}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.0.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(full, content).expect("write temp file");
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(&self.0)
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
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_af-adr-lint"))
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run af-adr-lint")
}

fn scan(rel: &str, src: &str, strict: bool, rules: &RepoGuardRules) -> Vec<Violation> {
    let mut out = Vec::new();
    scan_anti_slop_source(rel, src, strict, rules, &mut out);
    out
}

fn scan_all(rel: &str, src: &str) -> Vec<Violation> {
    scan(rel, src, false, &RepoGuardRules::all())
}

fn has(v: &[Violation], rule: R) -> bool {
    v.iter().any(|x| x.rule == rule.as_str())
}

#[test]
fn rejects_static_extension_imports_in_ts_and_rust_crates() {
    let ts = "import { runTasks } from \"../../../../extensions/ext-mcp-tasks/index.js\";\n";
    let p_ts = "app/apps/server/src/mcp/endpoint.ts";
    let p_rs = "crates/af-provider-exec/src/lib.rs";
    let p_srv = "server-rs/crates/af-desk-server/src/lib.rs";
    assert!(has(&scan_all(p_ts, ts), R::NoStaticExtensionImport));
    assert!(has(
        &scan_all(p_rs, "mod ext_mcp_tasks;\n"),
        R::NoStaticExtensionImport
    ));
    assert!(has(
        &scan_all(p_srv, "pub mod ext_mcp_files;\n"),
        R::NoStaticExtensionImport
    ));
    assert!(scan_all(p_rs, "pub const S: &str = \"mod ext_mcp_tasks;\";\n").is_empty());
}

#[test]
fn rejects_hot_path_timers_allocs_and_sorts() {
    let src = "export function tick(xs: string[]) {\n  setInterval(() => {}, 1000);\n  const seen = new Set(xs);\n  return [...seen].sort();\n}\n";
    let hits = scan_all("app/apps/server/src/bots/board/projector.hot.ts", src);
    assert!(has(&hits, R::HotPathNoTimers));
    assert!(has(&hits, R::HotPathNoPerTickAllocOrSort));
}

#[test]
fn rejects_inspiration_names_slop_comments_silent_catches_and_stub_returns() {
    let src = concat!(
        "// === banner ===\n",
        "const label = 'paseo style';\n",
        "// biome-ignore lint/suspicious/noExplicitAny: excuse\n",
        "try { work(); } catch {}\n",
        "try { work(); } catch (err) { void err; }\n",
        "export function fakeHandler() { return { ok: true }; }\n",
    );
    let hits = scan_all("app/apps/server/src/bots/runtime/bot-live-run.ts", src);
    assert!(has(&hits, R::NoInspirationNames));
    assert!(has(&hits, R::P5NoSlopCommentsOrEmptyCatch));
    assert!(has(&hits, R::NoSilentCatch));
    assert!(has(&hits, R::NoStubOkTrue));

    let allow = scan_all(
        "app/packages/contracts/src/p45-templates.ts",
        "export const s = ['hermes'];\n",
    );
    assert!(!has(&allow, R::NoInspirationNames));

    let fsm = scan_all(
        "app/apps/server/src/bots/subscriptions/fsm.ts",
        "export function f() { try { return 1; } catch {} }\n",
    );
    assert!(has(&fsm, R::NoSilentCatch));

    let rs = scan(
        "crates/af-provider-exec/src/lib.rs",
        "#[allow(dead_code)]\npub fn f() {}\n",
        true,
        &RepoGuardRules::all(),
    );
    assert!(has(&rs, R::P5NoSlopCommentsOrEmptyCatch));
}

#[test]
fn rejects_primary_ui_forbidden_tokens_outside_diagnostics_drawer() {
    let ui = "export function View() { return <div>L0 InputArbiter Arbiter Inert SOUL SHA-256 Class B</div>; }\n";
    for path in [
        "app/apps/web/src/components/bots/work-board.tsx",
        "app/apps/web/src/components/bots/bot-workspace.tsx",
        "app/apps/web/src/components/bots/p45-pages/BotPackInstallerModal.tsx",
        "app/apps/web/src/routes/bots.tsx",
    ] {
        assert!(has(&scan_all(path, ui), R::NoPrimaryUiForbiddenTokens));
    }
    assert!(
        scan_all(
            "app/apps/web/src/components/bots/diagnostics-drawer.tsx",
            ui
        )
        .is_empty()
    );
    let inline = "export function View() { return <details data-diagnostics-drawer>L0 Arbiter SOUL SHA-256</details>; }\n";
    assert!(scan_all("app/apps/web/src/components/bots/work-board.tsx", inline).is_empty());
}

#[test]
fn rejects_unreferenced_internal_exports_and_respects_base_exports() {
    let f1 = "app/apps/server/src/bots/p45-wiring/adapters.ts".to_string();
    let src = "export function legacyExport() { return 1; }\nexport function deadInternalHelper() { return 42; }\nexport function usedInternalHelper() { return 7; }\n";
    let strict = BTreeMap::from([(f1.clone(), src.to_string())]);
    let mut all = strict.clone();
    all.insert(
        "app/apps/server/src/bots/p45-wiring/run-driver.ts".to_string(),
        "import { usedInternalHelper } from './adapters';\nconsole.log(usedInternalHelper());\n"
            .to_string(),
    );
    let base = BTreeMap::from([(
        f1,
        "export function legacyExport() { return 1; }\n".to_string(),
    )]);
    let mut hits = Vec::new();
    find_unreferenced_internal_exports(&strict, &all, &base, &mut hits);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, R::NoUnreferencedInternalExport.as_str());
    assert!(hits[0].message.contains("deadInternalHelper"));
}

#[test]
fn disabling_each_rule_causes_detection_to_drop_to_zero() {
    let all = RepoGuardRules::all();
    let check_disable = |rule: R, path: &str, src: &str| {
        assert!(has(&scan(path, src, false, &all), rule));
        assert!(!has(
            &scan(path, src, false, &all.clone().without(rule)),
            rule
        ));
    };

    check_disable(
        R::NoStaticExtensionImport,
        "crates/af-provider-exec/src/lib.rs",
        "mod ext_mcp_tasks;\n",
    );
    check_disable(
        R::NoInspirationNames,
        "app/apps/web/src/routes/bots.tsx",
        "export const t = 'paseo';\n",
    );
    check_disable(
        R::NoPrimaryUiForbiddenTokens,
        "app/apps/web/src/routes/bots.tsx",
        "export const V = () => <div>InputArbiter</div>;\n",
    );
    check_disable(
        R::HotPathNoTimers,
        "app/apps/web/src/components/bots/p.hot.ts",
        "export const r = () => setTimeout(() => {}, 1);\n",
    );
    check_disable(
        R::HotPathNoPerTickAllocOrSort,
        "app/apps/web/src/components/bots/p.hot.ts",
        "export const r = (xs: number[]) => xs.sort();\n",
    );
    check_disable(
        R::P5NoSlopCommentsOrEmptyCatch,
        "app/apps/web/src/routes/bots.tsx",
        "// TODO clean\nexport const x = 1;\n",
    );
    check_disable(
        R::NoSilentCatch,
        "app/apps/web/src/routes/bots.tsx",
        "export function f() { try { g(); } catch {} }\n",
    );
    check_disable(
        R::NoStubOkTrue,
        "app/apps/web/src/routes/bots.tsx",
        "export function f() { return { ok: true }; }\n",
    );

    let repo = TempRepo::new("disable-unreferenced");
    repo.git(&["init", "-b", "main"]);
    let helper = "app/apps/web/src/components/bots/helper.ts";
    repo.write(helper, "export const a = 1;\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);
    repo.write(
        helper,
        "export const a = 1;\nexport function unusedHelper() { return 2; }\n",
    );

    let cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false);
    let mut enabled_v = Vec::new();
    check_repo_guards(&cfg, &mut enabled_v).expect("enabled");
    assert!(has(&enabled_v, R::NoUnreferencedInternalExport));

    let mut disabled_cfg = cfg;
    disabled_cfg.rules = RepoGuardRules::all().without(R::NoUnreferencedInternalExport);
    let mut disabled_v = Vec::new();
    check_repo_guards(&disabled_cfg, &mut disabled_v).expect("disabled");
    assert!(!has(&disabled_v, R::NoUnreferencedInternalExport));
}

#[test]
fn fails_closed_when_base_ref_is_missing() {
    let repo = TempRepo::new("missing-main");
    repo.git(&["init", "-b", "trunk"]);
    repo.write(
        "app/apps/web/src/components/bots/panel.tsx",
        "export const P = () => <div>ok</div>;\n",
    );
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);

    let mut violations = Vec::new();
    let cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false);
    let err = check_repo_guards(&cfg, &mut violations).expect_err("missing main must fail closed");
    assert!(err.contains("merge-base"), "unexpected error: {err}");
}

#[test]
fn enforces_strict_branch_diff_staged_mode_and_cli_exit_codes() {
    let repo = TempRepo::new("branch-diff");
    repo.git(&["init", "-b", "main"]);
    let panel = "app/apps/web/src/components/bots/panel.tsx";
    repo.write(panel, "export const P = () => <div>ok</div>;\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);

    let root = repo.path().to_str().expect("utf8 path");
    let clean = run_cli(&[
        "--repo-root",
        root,
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ]);
    assert!(
        clean.status.success(),
        "{}",
        String::from_utf8_lossy(&clean.stderr)
    );

    repo.git(&["checkout", "-b", "feature/slop-check"]);
    repo.write(
        panel,
        "export function deadBranchExport() { return { ok: true }; }\nexport function P() { try { work(); } catch (err) { void err; } return <div>u</div>; }\n",
    );
    repo.git(&["add", "."]);

    let staged = run_cli(&["--repo-root", root, "--staged", "--check-repo-guards"]);
    assert_eq!(staged.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&staged.stderr).contains("no-stub-ok-true"));

    repo.git(&["commit", "-m", "commit slop"]);
    let mut violations = Vec::new();
    let cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false);
    check_repo_guards(&cfg, &mut violations).expect("check_repo_guards");
    assert!(has(&violations, R::NoStubOkTrue));
    assert!(has(&violations, R::NoSilentCatch));
    assert!(has(&violations, R::NoUnreferencedInternalExport));

    let dirty = run_cli(&[
        "--repo-root",
        root,
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ]);
    assert_eq!(dirty.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&dirty.stderr);
    assert!(stderr.contains("no-stub-ok-true"));
    assert!(stderr.contains("no-silent-catch"));
    assert!(stderr.contains("no-unreferenced-internal-export"));
}
