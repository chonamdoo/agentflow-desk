#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::Violation;
use af_adr_lint::lexer::{Language, lex_source};
use af_adr_lint::repo_guards::af_boundaries::{
    scan_af_boundaries, scan_af_boundaries_source, scan_diff_low_value_comments, scan_test_hygiene,
};
use af_adr_lint::repo_guards::anti_slop::{
    find_unreferenced_internal_exports, scan_anti_slop_source,
};
use af_adr_lint::repo_guards::bot_walls::{
    scan_cargo_lock_for_bot_walls, scan_cargo_toml_for_bot_walls, scan_js_source_for_bot_walls,
    scan_package_json_for_bot_walls, scan_rust_source_for_bot_walls,
    scan_web_lockfile_for_bot_walls,
};
use af_adr_lint::repo_guards::ts_tok::{for_each_js_import_spec, tokenize_js};
use af_adr_lint::repo_guards::{
    RepoGuardConfig, RepoGuardRule as R, RepoGuardRules, check_repo_guards,
};
use af_adr_lint::rules::{DS_SHARED_PARTS_LIST, DS_SHARED_PARTS_MANIFEST};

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

    fn write_shared_parts_fixture(&self) {
        self.write(
            DS_SHARED_PARTS_MANIFEST,
            concat!(
                "{\n",
                "  \"schema\": \"agentflow.design.shared-parts.v1\",\n",
                "  \"parts\": [\n",
                "    {\n",
                "      \"id\": \"brand_logo\",\n",
                "      \"label\": \"Brand Logo\",\n",
                "      \"forbidden_suffixes\": [\"BrandLogo\"],\n",
                "      \"platforms\": {\n",
                "        \"web\": {\n",
                "          \"canonical_path\": \"app/apps/web/src/components/ui/brand-logo.tsx\",\n",
                "          \"symbol\": \"BrandLogo\",\n",
                "          \"search_roots\": [\"app/apps/web/src\"],\n",
                "          \"exclude_prefixes\": [\"app/apps/web/src/components/ui/brand-logo.tsx\"]\n",
                "        }\n",
                "      }\n",
                "    }\n",
                "  ]\n",
                "}\n",
            ),
        );
        self.write(DS_SHARED_PARTS_LIST, "");
        self.write(
            "app/apps/web/src/components/ui/brand-logo.tsx",
            "export function BrandLogo() { return null; }\n",
        );
        self.write(
            "app/apps/web/src/components/shell/header.tsx",
            concat!(
                "import { BrandLogo } from \"../ui/brand-logo\";\n",
                "export const Header = () => <BrandLogo />;\n",
            ),
        );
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
    let p_rs = "server-rs/crates/af-desk-db/src/lib.rs";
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
        "server-rs/crates/af-desk-server/src/lib.rs",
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
        "server-rs/crates/af-desk-server/src/lib.rs",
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
    repo.write_shared_parts_fixture();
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

#[test]
fn r2_regression_jsx_apostrophes_templates_utf8_void0_ext_variants_and_drawer_bypass() {
    let tsx = concat!(
        "export function View() { return <p>Don't run; isn't safe</p>; }\n",
        "const u = \"\\한\\é\";\n",
        "const t1 = `a ${\"}\"} b ${prefix + \"{\"} c`;\n",
        "export function bad() { try { work(); } catch { void 0; } try { work(); } catch (e) { void 0; } return { ok: true }; }\n",
    );
    let tsx_hits = scan_all("app/apps/web/src/routes/bots.tsx", tsx);
    assert!(has(&tsx_hits, R::NoSilentCatch));
    assert!(has(&tsx_hits, R::NoStubOkTrue));
    assert_eq!(
        tsx_hits
            .iter()
            .filter(|v| v.rule == R::NoSilentCatch.as_str())
            .count(),
        2
    );

    let hot_tpl = "export function tick(xs: string[]) { return `k=${(() => { try { return xs.sort().join(''); } catch {} })()}`; }\n";
    let hot_hits = scan_all("app/apps/web/src/components/bots/p.hot.ts", hot_tpl);
    assert!(has(&hot_hits, R::HotPathNoPerTickAllocOrSort));
    assert!(has(&hot_hits, R::NoSilentCatch));

    let ext_variants = concat!(
        "export function a() {}\n",
        "export const b = { import: 1, export: 2 };\n",
        "export { x } from \"../../extensions/ext-mcp-tasks.js\";\n",
        "import y from \"../../extensions/ext-mcp-tasks?raw\";\n",
        "import z from \"../../extensions/ext-mcp-foo_bar/index.js\";\n",
    );
    let ext_hits = scan_all("app/apps/server/src/mcp/endpoint.ts", ext_variants);
    let ext_lines: Vec<usize> = ext_hits.iter().map(|v| v.line).collect();
    assert_eq!(ext_lines, vec![3, 4, 5]);

    let drawer_bypass = concat!(
        "export function V() {\n",
        "  return <div>{/* data-diagnostics-drawer */} L0 InputArbiter</div>;\n",
        "}\n",
        "export function W() { return <div>Class\n  B and SOUL\n  SHA-256</div>; }\n",
    );
    let ui_hits = scan_all(
        "app/apps/web/src/components/bots/work-board.tsx",
        drawer_bypass,
    );
    assert_eq!(
        ui_hits
            .iter()
            .filter(|v| v.rule == R::NoPrimaryUiForbiddenTokens.as_str())
            .count(),
        3
    );

    let sub_schema = "app/apps/server/src/db/schema/sub/helper.ts".to_string();
    let root_schema = "app/apps/server/src/db/schema-p5.ts".to_string();
    let strict = BTreeMap::from([
        (
            sub_schema.clone(),
            "export function deadSubSchema() { return 1; }\n".to_string(),
        ),
        (
            root_schema.clone(),
            "export function schemaExport() { return 1; }\n".to_string(),
        ),
    ]);
    let mut exp_hits = Vec::new();
    find_unreferenced_internal_exports(&strict, &strict, &BTreeMap::new(), &mut exp_hits);
    assert_eq!(exp_hits.len(), 1);
    assert_eq!(exp_hits[0].path, sub_schema);
}

#[test]
fn r2_regression_non_utf8_file_staged_server_rs_and_stage7_wiring() {
    let repo = TempRepo::new("non-utf8-and-staged");
    repo.git(&["init", "-b", "main"]);
    repo.write("app/apps/web/src/routes/bots.tsx", "export const ok = 1;\n");
    repo.write("server-rs/crates/demo/src/lib.rs", "pub fn clean() {}\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);

    let raw_bytes: Vec<u8> =
        [b"const x = \"\xff\";\nexport function f() { return { ok: true }; }\n".as_slice()]
            .concat();
    fs::write(
        repo.path().join("app/apps/web/src/routes/bots.tsx"),
        raw_bytes,
    )
    .expect("write non-utf8");
    repo.write("server-rs/crates/demo/src/lib.rs", "mod ext_mcp_tasks;\n");
    repo.git(&["add", "app/apps/web/src/routes/bots.tsx"]);

    let mut staged_v = Vec::new();
    let staged_cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "HEAD".to_string(), true);
    check_repo_guards(&staged_cfg, &mut staged_v).expect("staged check");
    assert!(has(&staged_v, R::NoStubOkTrue));
    assert!(!has(&staged_v, R::NoStaticExtensionImport));

    let mut full_v = Vec::new();
    let full_cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false);
    check_repo_guards(&full_cfg, &mut full_v).expect("full check");
    assert!(has(&full_v, R::NoStubOkTrue));
    assert!(has(&full_v, R::NoStaticExtensionImport));

    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../tools/check-adr-ci.sh");
    let body = fs::read_to_string(&script).expect("read tools/check-adr-ci.sh");
    assert!(
        body.contains("--check-repo-guards --repo-guards-base"),
        "tools/check-adr-ci.sh Stage 7 must invoke --check-repo-guards --repo-guards-base"
    );
}

#[test]
fn r3_regression_dynamic_import_callbacks_and_ts_import_equals_require() {
    let cases = [
        "import tasks = require(\"../../extensions/ext-mcp-tasks/index.js\");\n",
        "await import(specPath).catch(() => import(\"../../extensions/ext-mcp-tasks/index.js\"));\n",
        "const loaders = [() => import(specPath), () => require(\"../../extensions/ext-mcp-tasks/index.js\")];\n",
    ];
    for src in cases {
        let hits = scan_all("app/apps/server/src/mcp/endpoint.ts", src);
        assert!(
            has(&hits, R::NoStaticExtensionImport),
            "expected no-static-extension-import hit for {src:?}"
        );
    }
}

fn assert_af(hits: &[Violation], want: &str) {
    let mut got: Vec<_> = hits
        .iter()
        .map(|v| {
            let c = v.message.rsplit_once(" via ").map_or("", |(_, c)| c);
            format!("{}@{}#{}:{c}", v.rule, v.path, v.line)
        })
        .collect();
    let mut exp: Vec<_> = want
        .split('|')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    got.sort();
    exp.sort();
    assert_eq!(got, exp);
}

fn af_src(rel: &str, src: &str, rules: &RepoGuardRules) -> Vec<Violation> {
    let mut out = Vec::new();
    scan_af_boundaries_source(rel, src, rules, &mut out);
    out
}

fn chk_s(rel: &str, src: &str, rule: &str, want: &str) {
    let exp: Vec<_> = want
        .split('|')
        .filter(|s| !s.is_empty())
        .map(|s| format!("{rule}@{rel}#{s}"))
        .collect();
    assert_af(&af_src(rel, src, &RepoGuardRules::all()), &exp.join("|"));
}

fn chk_t(tag: &str, files: &[(&str, &str)], want: &str) {
    let tree = TempRepo::new(tag);
    for (p, s) in files {
        tree.write(p, s);
    }
    let mut out = Vec::new();
    scan_af_boundaries(tree.path(), &RepoGuardRules::all(), &mut out).expect(tag);
    assert_af(&out, want);
}

fn git_repo(tag: &str, rel: &str, src: &str) -> TempRepo {
    let r = TempRepo::new(tag);
    r.write(rel, src);
    r.git(&["init", "-b", "main"]);
    r.git(&["add", "."]);
    r.git(&["commit", "-m", "i"]);
    r
}

#[test]
fn af_boundaries_flags_spawns_taint_shells_and_role_input_outside_allowlists() {
    let sp = "import { spawn } from \"node:child_process\";\nexport function run() { return spawn(\"af\", [\"status\"]); }\n";
    let wk = "export function nudge(svc: { sendRoleInput: (id: string) => void }) {\n  svc.sendRoleInput(\"s1\");\n}\n";
    let fs = [
        ("apps/server/src/bad-spawn.ts", sp),
        ("apps/server/src/bad-wake.ts", wk),
        ("apps/server/src/af/invoke.ts", sp),
        ("apps/server/src/af/wake.ts", wk),
    ];
    let w = "no-af-outside-invoker@apps/server/src/bad-spawn.ts#2:spawn|no-role-input-outside-wake@apps/server/src/bad-wake.ts#2:sendRoleInput";
    chk_t("af-spawn-wake", &fs, w);

    let adv = "import * as cp from \"node:child_process\";\nimport util from \"node:util\";\nconst ef = util.promisify(cp.execFile);\nconst p1 = resolveLockedAfPath();\nconst { af: { path: p2 } } = lock;\nconst { path: p3 } = kit.af;\nexport async function bad() {\n  (0, cp.spawn)(\"af\", [\"s\"]);\n  require(\"node:child_process\").spawn(\"/opt/bin/af\");\n  (await import(\"node:child_process\")).execFile(\"afx\");\n  cp[\"spawn\"](p1);\n  await ef(p2);\n  cp.exec('sh -c \"env FOO=1 /usr/bin/af run\"');\n  cp.exec(\"echo ok && afx status\");\n  cp.spawn(p3);\n  cp.exec(\"echo af\");\n  /af/.exec(\"af\");\n  (0,)();\n}\n";
    let aw = "8:cp.spawn|9:child_process.spawn|10:child_process.execFile|11:cp[\"spawn\"]|12:ef|13:cp.exec|14:cp.exec|15:cp.spawn";
    chk_s("apps/server/src/adv.ts", adv, "no-af-outside-invoker", aw);

    let orch = "export function f(ctx: any) {\n  ctx.steerRoleInput('x');\n  ctx.sessions.send('x');\n  ctx.sessions?.steer('x');\n}\n";
    let op = "apps/server/src/services/orchestration/plan.ts";
    let ow = "2:steerRoleInput|3:sessions.send|4:sessions.steer";
    chk_s(op, orch, "no-role-input-outside-wake", ow);
}

#[test]
fn af_boundaries_flags_direct_ledger_writes_and_scopes_compositions_writes() {
    let (all, rl) = (RepoGuardRules::all(), "no-direct-af-ledger-write");
    let bad = "import { appendFileSync, readFileSync, writeFileSync, openSync } from \"node:fs\";\nimport * as fs from \"node:fs/promises\";\nimport { join } from \"node:path\";\nconst ledgerPath = join(root, \".agent-flow\", \"runs\", \"r1\", \"ledger.jsonl\");\nexport async function mutate(root: string) {\n  const text = readFileSync(ledgerPath, \"utf8\");\n  const fd = openSync(ledgerPath, \"r\");\n  appendFileSync(ledgerPath, \"{}\\n\");\n  writeFileSync(join(root, \".agent-flow\", \"abort.intent\"), \"1\");\n  writeFileSync(join(root, \".git\", \"agent-flow\", \"kit\", \"kit.json\"), \"{}\");\n  await fs.rm(join(root, \".agent-flow\", \"tools.lock.json\"));\n  openSync(join(root, \"control.jsonl\"), \"a\");\n  return [text, fd];\n}";
    let bw = "8:appendFileSync|9:writeFileSync|10:writeFileSync|11:fs.rm|12:openSync";
    chk_s("apps/server/src/bad-ledger.ts", bad, rl, bw);

    let clean = "import { writeFileSync } from \"node:fs\";\nimport { join } from \"node:path\";\nexport function saveNote(dir: string) { writeFileSync(join(dir, \"notes.txt\"), \"hello\"); }\n";
    chk_s("apps/server/src/clean.ts", clean, rl, "");

    let comp = "import { mkdir, rename, unlink, writeFile } from \"node:fs/promises\";\nimport { join } from \"node:path\";\nexport async function save(root: string, id: string, yaml: string) {\n  const dir = join(root, \".agent-flow\", \"compositions\");\n  await mkdir(dir, { recursive: true });\n  const tmp = join(dir, `.${id}.tmp`);\n  const dst = join(dir, `${id}.yaml`);\n  await writeFile(tmp, yaml, \"utf8\");\n  await rename(tmp, dst);\n  await unlink(dst);\n}";
    let cp = "apps/server/src/af/compositions.ts";
    chk_s(cp, comp, rl, "");
    let other = af_src("apps/server/src/af/other.ts", comp, &all);
    assert!(other.len() >= 3 && other.iter().all(|v| v.rule == rl));

    let bad_c = "import { writeFile } from \"node:fs/promises\";\nimport { join } from \"node:path\";\nexport async function bad(root: string) {\n  await writeFile(join(root, \".agent-flow\", \"runs\", \"r1\", \"ledger.jsonl\"), \"x\");\n  await writeFile(join(root, \".agent-flow\", \"compositions\", \"ledger.jsonl\"), \"x\");\n  await writeFile(join(root, \".agent-flow\", \"abort.intent\"), \"x\");\n  await writeFile(join(root, \".agent-flow\", \"other.yaml\"), \"x\");\n}";
    let hits = af_src(cp, bad_c, &all);
    assert!(hits.len() == 4 && hits.iter().all(|v| v.rule == rl));
}

#[test]
fn af_boundaries_enforces_test_hygiene_comments_and_diff_guard() {
    let ts = "import { describe, it, test } from \"vitest\";\ndescribe.only(\"focused\", () => {\n  it.only(\"one\", () => {});\n  fit(\"two\", () => {});\n  it.skip(\"three\", () => {});\n  test.todo(\"four\");\n  it.skipIf(true)(\"five\", () => {});\n  it.skipIf(process.platform === \"win32\")(\"conditional platform guard\", () => {});\n  test.skip(process.platform === \"win32\");\n  test.skip(process.platform === \"win32\", \"\");\n  test.skip(process.platform === \"win32\", \"POSIX-only symlink behavior\");\n  it(\"ignores string literals\", (ctx) => {\n    const sample = \"it.only('x', () => {}) test.skip('y')\";\n    if (sample.length === 0) ctx.skip();\n  });\n  test.skip(process.platform === \"win32\", `${env} only`);\n  it.skipIf(!false)(\"six\", () => {});\n});";
    let mut th = Vec::new();
    scan_test_hygiene(ts, "apps/server/test/sample.test.ts", &mut th);
    let tw = "no-focused-test@apps/server/test/sample.test.ts#2:describe.only|no-focused-test@apps/server/test/sample.test.ts#3:it.only|no-focused-test@apps/server/test/sample.test.ts#4:fit|no-unreasoned-test-skip@apps/server/test/sample.test.ts#5:it.skip|no-unreasoned-test-skip@apps/server/test/sample.test.ts#6:test.todo|no-unreasoned-test-skip@apps/server/test/sample.test.ts#7:it.skipIf|no-unreasoned-test-skip@apps/server/test/sample.test.ts#9:test.skip|no-unreasoned-test-skip@apps/server/test/sample.test.ts#10:test.skip|no-unreasoned-test-skip@apps/server/test/sample.test.ts#17:it.skipIf";
    assert_af(&th, tw);

    let cs = "/** Public API contract documented via JSDoc. */\nexport const url = \"https://example.com//not-a-comment\";\n// SPDX-License-Identifier: MIT\n// biome-ignore lint/suspicious/noControlCharactersInRegex: strips ANSI escape codes\n// ---- helpers ----\n// TODO clean this up later\n// TODO(#123): tracked by issue\n// do not remove this call\n// increment counter\n// const oldValue = compute();\n// @ts-ignore\n// biome-ignore lint/style/noNonNullAssertion\n// @ts-expect-error missing ref\n/**/\nexport const ok = 1;";
    let cw = "5:section-banner|6:unlinked-todo|8:constraint-excuse|9:narrating-comment|10:commented-out-code|11:unsafe-ts-suppression|12:unjustified-lint-suppression|13:unlinked-ts-expect-error|14:empty-comment";
    let (sp, cr) = ("apps/server/src/af/sample.ts", "no-low-value-comments");
    chk_s(sp, cs, cr, cw);

    let mp = "app/apps/server/src/af/mod.ts";
    let repo = git_repo("diff-comments", mp, "export const initial = 1;\n");
    let mod2 = "export const initial = 1;\n// TODO fix this later\nexport const next = 2;\n";
    repo.write(mp, mod2);
    let dh = scan_diff_low_value_comments(&repo.path().join("app"), "HEAD").expect("diff");
    let dw = "no-low-value-comments@app/apps/server/src/af/mod.ts#2:unlinked-todo";
    assert_af(&dh, dw);
}

#[test]
fn af_boundaries_enforces_qa_imports_and_disable_to_fail_and_cli() {
    let qx = "import { createAfInvoker } from \"../af/invoke\";\nimport { createAfControlBridge } from \"../af/control-bridge\";\nexport const refs = [createAfInvoker, createAfControlBridge];\n";
    let qr = "import type { AfInvoker } from \"../../af/invoke.ts\";\nexport async function load() {\n  const routes = await import(\"../../af/routes-table\");\n  const pm = require(\"../../af/pm-af\");\n  return [routes, pm];\n}\nexport type Inv = AfInvoker;\n";
    let qy = "import { af } from \"../af/invoke\";\nexport { createAfControlBridge } from \"../af/control-bridge.js\";\nexport const fn = af;\n";
    let qbf = [
        ("apps/server/src/qa/x.ts", qx),
        ("apps/server/src/qa/nested/runner.ts", qr),
        ("apps/server/src/qa-evidence/y.ts", qy),
    ];
    let qbw = "no-af-import-from-qa@apps/server/src/qa-evidence/y.ts#1:../af/invoke|no-af-import-from-qa@apps/server/src/qa-evidence/y.ts#2:../af/control-bridge.js|no-af-import-from-qa@apps/server/src/qa/nested/runner.ts#1:../../af/invoke.ts|no-af-import-from-qa@apps/server/src/qa/nested/runner.ts#3:../../af/routes-table|no-af-import-from-qa@apps/server/src/qa/nested/runner.ts#4:../../af/pm-af|no-af-import-from-qa@apps/server/src/qa/x.ts#1:../af/invoke|no-af-import-from-qa@apps/server/src/qa/x.ts#2:../af/control-bridge";
    chk_t("qa-bad", &qbf, qbw);

    let q1 = "import type { AfBoardPrRow, AfBoardRunRow } from \"../af/projection-types\";\nimport { ProjectionDb } from \"../af/projection-db\";\nimport { projectionSnapshot } from \"../af/projection-snapshot\";\nimport type { QaEvidenceSubmitRequest } from \"@codeden/contracts\";\nexport const docNote = \"../af/invoke\";\nexport type Row = AfBoardPrRow | AfBoardRunRow | QaEvidenceSubmitRequest;\nexport const readers = [ProjectionDb, projectionSnapshot];\n";
    let q2 = "import type { AfBoardAllSnapshot } from \"../af/projection-types.ts\";\nimport { readRunFromDb } from \"../af/projection-store\";\nimport { QaEvidenceCollector } from \"./store\";\nexport type Snap = AfBoardAllSnapshot;\nexport const refs = [readRunFromDb, QaEvidenceCollector];\n";
    let q3 = "import { createAfControlBridge } from \"./af/control-bridge\";\nimport { createAfInvoker } from \"./af/invoke\";\nexport const wired = [createAfInvoker, createAfControlBridge];\n";
    let qof = [
        ("apps/server/src/qa/read-only.ts", q1),
        ("apps/server/src/qa-evidence/clean.ts", q2),
        ("apps/server/src/server.ts", q3),
    ];
    chk_t("qa-ok", &qof, "");

    let all = RepoGuardRules::all();
    let off = |r: R, f: &str, s: &str| {
        let p = format!("apps/server/src/{f}");
        assert!(has(&af_src(&p, s, &all), r) && !has(&af_src(&p, s, &all.clone().without(r)), r));
    };
    let s1 = "import { spawn } from 'node:child_process';\nspawn('af');\n";
    let s2 = "import { writeFileSync } from 'node:fs';\nwriteFileSync('.agent-flow/abort.intent', '1');\n";
    let s3 = "svc.sendRoleInput('s');\n";
    let s4 = "import { x } from '../af/invoke';\nexport { x };\n";
    let s5 = "// TODO unlinked\nexport const x = 1;\n";
    off(R::NoAfOutsideInvoker, "a.ts", s1);
    off(R::NoRoleInputOutsideWake, "a.ts", s3);
    off(R::NoDirectAfLedgerWrite, "a.ts", s2);
    off(R::NoAfImportFromQa, "qa/a.ts", s4);
    off(R::NoLowValueComments, "af/a.ts", s5);

    let ts = "it.only('x', () => {});\nit.skip('y', () => {});\n";
    let repo = git_repo("af-cli-disable", "app/apps/server/test/t.test.ts", ts);
    repo.write_shared_parts_fixture();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "ds fixture"]);
    let app = repo.path().join("app");
    for r in [R::NoFocusedTest, R::NoUnreasonedTestSkip] {
        let (mut on, mut off_v) = (Vec::new(), Vec::new());
        scan_af_boundaries(&app, &all, &mut on).expect("on");
        scan_af_boundaries(&app, &all.clone().without(r), &mut off_v).expect("off");
        assert!(has(&on, r) && !has(&off_v, r));
    }
    let root = repo.path().to_str().expect("utf8");
    let a = [
        "--repo-root",
        root,
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ];
    let out = run_cli(&a);
    let e = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.code() == Some(1)
            && e.contains("no-focused-test")
            && e.contains("no-unreasoned-test-skip")
    );
}

#[test]
fn r2_neon_fixes_asi_for_of_chained_utf8_shell_skipif_and_type_ns() {
    let qa_utf8 = "import x from \"../af/한a\";\nimport y from \"../af/한.ts\";\nimport ok from \"../af/projection-db\";\nexport const refs = [x, y, ok];\n";
    chk_s(
        "apps/server/src/qa/utf8.ts",
        qa_utf8,
        "no-af-import-from-qa",
        "1:../af/한a|2:../af/한.ts",
    );

    let asi_spawn = concat!(
        "const cp = require(\"node:child_process\")\n",
        "cp.spawn(\"af\", [\"status\"])\n",
        "const { spawn: sp } = require(\"node:child_process\")\n",
        "sp(\"af\", [\"status\"])\n",
        "const { path: p3 } = kit.af\n",
        "cp.spawn(p3)\n",
        "const p4 = kit\n",
        "  .af\n",
        "  .path\n",
        "cp.spawn(p4)\n",
        "const cp2 = require(\"node:child_process\"), k = 1\n",
        "cp2.spawn(\"af\")\n",
        "const typed: typeof import(\"node:child_process\") = require(\"node:child_process\")\n",
        "typed.spawn(\"af\")\n",
    );
    chk_s(
        "apps/server/src/asi-spawn.ts",
        asi_spawn,
        "no-af-outside-invoker",
        "2:cp.spawn|4:sp|6:cp.spawn|10:cp.spawn|12:cp2.spawn|14:typed.spawn",
    );

    let asi_fs =
        "const fs = require(\"node:fs\")\nfs.writeFileSync(\".agent-flow/abort.intent\", \"1\")\n";
    chk_s(
        "apps/server/src/asi-fs.ts",
        asi_fs,
        "no-direct-af-ledger-write",
        "2:fs.writeFileSync",
    );

    let ledger_fp = concat!(
        "import { writeFileSync } from \"node:fs\";\n",
        "import { join } from \"node:path\";\n",
        "export function ok(dir: string, items: string[], obj: Record<string, string>) {\n",
        "  const tmp = join(dir, \"notes.txt\")\n",
        "  log(\".agent-flow/ledger.jsonl\")\n",
        "  const a = join(dir, \"a.txt\"), b = join(dir, \".agent-flow\", \"ledger.jsonl\");\n",
        "  for (const p of items) x = \".agent-flow/ledger.jsonl\";\n",
        "  for (const k in obj) y = \".agent-flow/ledger.jsonl\";\n",
        "  let u\n",
        "  z = \".agent-flow/ledger.jsonl\";\n",
        "  writeFileSync(tmp, \"ok\");\n",
        "  writeFileSync(a, \"ok\");\n",
        "  writeFileSync(p, \"ok\");\n",
        "  writeFileSync(k, \"ok\");\n",
        "  writeFileSync(u, \"ok\");\n",
        "}\n",
    );
    chk_s(
        "apps/server/src/ledger-fp.ts",
        ledger_fp,
        "no-direct-af-ledger-write",
        "",
    );

    let for_of = concat!(
        "const { spawn: sp } = require(\"node:child_process\")\n",
        "for (const p of items) y = kit.af.path\n",
        "for (const k in obj) z = kit.af.path\n",
        "let u\n",
        "w = kit.af.path\n",
        "let typed: string\n",
        "v = kit.af.path\n",
        "sp(p)\n",
        "sp(k)\n",
        "sp(u)\n",
        "sp(v)\n",
        "sp(w)\n",
        "sp(y)\n",
        "sp(z)\n",
    );
    chk_s(
        "apps/server/src/for-of.ts",
        for_of,
        "no-af-outside-invoker",
        "11:sp|12:sp|13:sp|14:sp",
    );

    let chained_and_shell = concat!(
        "import * as cp from \"node:child_process\";\n",
        "const obj = { cp };\n",
        "class S { supervisor = { spawn: cp.spawn }; run() { this.supervisor.spawn(\"af\", [\"status\"]); } }\n",
        "obj.cp[\"spawn\"](\"af\");\n",
        "cp.exec('sh -c \"exec \\\\\"af\\\\\"\"');\n",
        "cp.exec(\"sh -c \\\"exec \\\\\\\"af\\\\\\\"\\\"\");\n",
    );
    chk_s(
        "apps/server/src/chained-shell.ts",
        chained_and_shell,
        "no-af-outside-invoker",
        "3:supervisor.spawn|4:cp[\"spawn\"]|5:cp.exec|6:cp.exec",
    );

    let skip_if = concat!(
        "import { it } from \"vitest\";\n",
        "it.skipIf((true)!)(\"a\", () => {});\n",
        "it.skipIf(!(false))(\"b\", () => {});\n",
        "it.skipIf(true as boolean)(\"c\", () => {});\n",
        "it.skipIf(!(false satisfies boolean))(\"d\", () => {});\n",
        "it.skipIf(flag && (true as boolean))(\"e\", () => {});\n",
        "it.skipIf((true as boolean) || flag)(\"f\", () => {});\n",
    );
    let mut th = Vec::new();
    scan_test_hygiene(skip_if, "apps/server/test/skip.test.ts", &mut th);
    assert_af(
        &th,
        "no-unreasoned-test-skip@apps/server/test/skip.test.ts#2:it.skipIf|no-unreasoned-test-skip@apps/server/test/skip.test.ts#3:it.skipIf|no-unreasoned-test-skip@apps/server/test/skip.test.ts#4:it.skipIf|no-unreasoned-test-skip@apps/server/test/skip.test.ts#5:it.skipIf",
    );

    let type_ns = concat!(
        "import type * as fs from \"node:fs\";\n",
        "import type * as cp from \"node:child_process\";\n",
        "fs.writeFileSync(\".agent-flow/abort.intent\", \"1\");\n",
        "cp.spawn(\"af\");\n",
    );
    chk_t("type-ns", &[("apps/server/src/type-ns.ts", type_ns)], "");
}

#[test]
fn repo_guards_block_server_rs_to_desk_gpui_deps_across_sections_and_cli() {
    let repo = TempRepo::new("server-rs-dep-guard");
    repo.git(&["init", "-b", "main"]);
    repo.write_shared_parts_fixture();
    repo.write(
        "server-rs/Cargo.toml",
        "[workspace]\nmembers = [\"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    repo.write(
        "server-rs/crates/af-desk-server/Cargo.toml",
        "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n",
    );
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

    let cases = [
        "[dependencies]\ndesk-protocol = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
        "[dev-dependencies]\ndesk-protocol = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
        "[build-dependencies]\nalias = { package = \"desk-gpui\", version = \"0.1\" }\n",
        "[target.'cfg(unix)'.dev-dependencies]\nproto = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
    ];
    for body in cases {
        repo.write(
            "server-rs/crates/af-desk-server/Cargo.toml",
            &format!("[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n{body}"),
        );
        let cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false);
        let mut enabled_v = Vec::new();
        check_repo_guards(&cfg, &mut enabled_v).expect("enabled check");
        assert!(
            has(&enabled_v, R::NoServerRsToDeskGpuiDep),
            "expected guard violation for:\n{body}"
        );

        let mut disabled_cfg = cfg;
        disabled_cfg.rules = RepoGuardRules::all().without(R::NoServerRsToDeskGpuiDep);
        let mut disabled_v = Vec::new();
        check_repo_guards(&disabled_cfg, &mut disabled_v).expect("disabled check");
        assert!(!has(&disabled_v, R::NoServerRsToDeskGpuiDep));
    }

    let ws_bad = "[workspace]\nmembers = [\"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n[workspace.dependencies]\ndesk-protocol = { path = \"../experiments/desk-gpui/crates/desk-protocol\" }\n";
    repo.write("server-rs/Cargo.toml", ws_bad);
    repo.write(
        "server-rs/crates/af-desk-server/Cargo.toml",
        "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n",
    );
    let fail = run_cli(&[
        "--repo-root",
        root,
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ]);
    assert_eq!(fail.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&fail.stderr).contains("no-server-rs-to-desk-gpui-dep"),
        "{}",
        String::from_utf8_lossy(&fail.stderr)
    );

    for (ws_body, crate_body) in [
        (
            "[workspace]\nmembers = [\"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
            "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n[dev-dependencies]\nfoo = { package = '''desk-protocol''', path = '''../../../experiments/desk-gpui/crates/desk-protocol''' }\n",
        ),
        (
            "[workspace]\nmembers = [\"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
            "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n[dependencies]\nfoo = { package = \"\"\"\ndesk-protocol\"\"\", path = \"\\u002e\\u002e/../../experiments/desk-gpui/crates/desk-protocol\" }\n",
        ),
        (
            "[workspace]\nmembers = [\"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
            "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n[replace]\n\"desk-protocol:0.1.0\" = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
        ),
        (
            "[workspace]\nmembers = [\"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
            "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n[target.'cfg(unix)'.dev_dependencies]\ndesk-protocol = \"0.1\"\n",
        ),
        (
            "[workspace]\nmembers = [\"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n[workspace.dev_dependencies]\ndesk-protocol = { path = \"../experiments/desk-gpui/crates/desk-protocol\" }\n",
            "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n",
        ),
    ] {
        repo.write("server-rs/Cargo.toml", ws_body);
        repo.write("server-rs/crates/af-desk-server/Cargo.toml", crate_body);
        let bypass_fail = run_cli(&[
            "--repo-root",
            root,
            "--check-repo-guards",
            "--repo-guards-base",
            "main",
        ]);
        assert_eq!(bypass_fail.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&bypass_fail.stderr).contains("no-server-rs-to-desk-gpui-dep"),
            "{}",
            String::from_utf8_lossy(&bypass_fail.stderr)
        );
        let manifest_fail = run_cli(&["--repo-root", root, "--check-manifests"]);
        assert_eq!(manifest_fail.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&manifest_fail.stderr)
                .contains("no-server-rs-to-desk-gpui-dep"),
            "{}",
            String::from_utf8_lossy(&manifest_fail.stderr)
        );
    }
}

#[test]
fn bot_walls_surface1_blocks_cargo_toml_and_cargo_lock_across_sections_and_aliases() {
    let bad_toml = concat!(
        "[package]\nname = \"probe\"\n",
        "[dependencies]\n",
        "chromiumoxide-stealth = \"0.1\"\n",
        "alias_pkg = { package = \"2captcha\", version = \"0.1\" }\n",
        "git_dep = { git = \"https://github.com/org/capsolver-rs.git#main\" }\n",
        "path_dep = { path = \"../vendor/nodriver/\" }\n",
        "[dev_dependencies]\n",
        "tq = { package = '''ja3-spoof''', version = \"0.1\" }\n",
        "[build_dependencies]\n",
        "bd = { package = \"\"\"\ncloakbrowser\"\"\", version = \"0.1\" }\n",
        "[target.'cfg(unix)'.dependencies]\n",
        "u = { package = \"\\u0032captcha\", version = \"0.1\" }\n",
        "[replace]\n",
        "\"patchright:0.1.0\" = { path = \"../patchright\" }\n",
    );
    let mut v = Vec::new();
    scan_cargo_toml_for_bot_walls(bad_toml, "server-rs/crates/probe/Cargo.toml", &mut v);
    assert!(has(&v, R::BotWallsCargoDeps));
    assert!(
        v.len() >= 8,
        "expected >=8 Cargo.toml violations, got {v:?}"
    );

    let ok_toml = "[package]\nname = \"clean\"\n[dependencies]\nserde = \"1\"\n";
    let mut ok_v = Vec::new();
    scan_cargo_toml_for_bot_walls(ok_toml, "server-rs/crates/clean/Cargo.toml", &mut ok_v);
    assert!(ok_v.is_empty(), "{ok_v:?}");

    let bad_lock = concat!(
        "[[package]]\nname = \"camoufox\"\nversion = \"0.1.0\"\n",
        "[[package]]\nname = \"helper\"\nsource = \"git+https://github.com/org/turnstile-solver.git#abc\"\n",
    );
    let mut lv = Vec::new();
    scan_cargo_lock_for_bot_walls(bad_lock, "server-rs/Cargo.lock", &mut lv);
    assert_eq!(lv.len(), 2, "{lv:?}");
    assert!(has(&lv, R::BotWallsCargoDeps));
}

#[test]
fn bot_walls_surface2_blocks_rust_cdp_js_switches_concat_escapes_and_imports() {
    let bad_rs = concat!(
        "use chromiumoxide_stealth::Client;\n",
        "pub(crate) use ::{two_captcha::Solver};\n",
        "extern crate nodriver;\n",
        "pub fn inject() {\n",
        "    let _a = \"Object.defineProperty(navigator, 'webdriver', { get: () => false })\";\n",
        "    let _b = concat!(\"Reflect.set(nav\", \"igator, 'webdriver', false)\");\n",
        "    let _c = \"--disable-blink-features=AutomationControlled\";\n",
        "    let _d = concat!(\"--disable-blink-features=Automation\", \"Controlled\");\n",
        "    let _e = \"excludeSwitches\";\n",
        "    let _f = \"enable-automation\";\n",
        "    let _g = \"\\x6eavigator.\\u{77}ebdriver = false\";\n",
        "    let _h = \"Page.addScriptToEvaluateOnNewDocument\";\n",
        "    let _i = \"HTMLCanvasElement.prototype.toDataURL = () => 'x'\";\n",
        "}\n",
        "#[cfg(test)]\nmod tests {\n",
        "    use two_captcha::Solver;\n",
        "    fn t() { let _x = \"AutomationControlled\"; let _y = \"navigator.webdriver = false\"; }\n",
        "}\n",
    );
    let mut v = Vec::new();
    scan_rust_source_for_bot_walls(
        bad_rs,
        "server-rs/crates/af-desk-server/src/qa_browser/cdp.rs",
        &mut v,
    );
    assert!(has(&v, R::BotWallsRustCdpInjection));
    assert!(
        v.iter().all(|x| x.line <= 14),
        "cfg(test) must be exempt: {v:?}"
    );
    assert!(v.len() >= 10, "expected >=10 Rust violations, got {v:?}");

    let clean_rs = concat!(
        "pub async fn evaluate(cdp: &Cdp, expr: &str) {\n",
        "    let _ = cdp.command(\"Runtime.evaluate\", json!({\"expression\": expr}));\n",
        "    let _ = \"enable-automation\";\n",
        "}\n",
    );
    let mut clean_v = Vec::new();
    scan_rust_source_for_bot_walls(
        clean_rs,
        "server-rs/crates/af-desk-server/src/qa_browser/cdp.rs",
        &mut clean_v,
    );
    assert!(
        clean_v.is_empty(),
        "clean CDP inspect must pass: {clean_v:?}"
    );

    let mut self_v = Vec::new();
    scan_rust_source_for_bot_walls(
        bad_rs,
        "server-rs/crates/af-adr-lint/src/repo_guards/bot_walls.rs",
        &mut self_v,
    );
    assert!(self_v.is_empty());
}

#[test]
fn bot_walls_surface2_r2_regression_prefilter_escapes_imports_asi_and_templates() {
    let r2_cases = [
        (
            "screen_prefilter",
            "pub fn f() -> &'static str { \"Object.defineProperty(screen, 'width', { value: 1920 })\" }\n",
        ),
        (
            "globalthis_concat",
            "pub fn f() -> &'static str { \"globalThis['nav' + 'igator']['web' + 'driver'] = false\" }\n",
        ),
        (
            "object_bracket",
            "pub fn f() -> &'static str { \"Object['define' + 'Property'](navigator, 'webdriver', { value: false })\" }\n",
        ),
        (
            "plus_concat",
            "pub fn f() -> &'static str { \"'--disable-blink-features=Automation' + 'Controlled'\" }\n",
        ),
        (
            "rust_continuation",
            "pub fn f() -> &'static str { \"--disable-blink-features=Automation\\\n    Controlled\" }\n",
        ),
        (
            "c_str_with_r_hash",
            "pub fn f() -> &'static std::ffi::CStr { c\"r# \\x6eavigator.\\u{7_7}ebdriver = false\" }\n",
        ),
        (
            "concat_ws",
            "pub fn f() -> &'static str { concat ! (\"nav\", \"igator.webdriver = false\") }\n",
        ),
        (
            "multiline_use",
            "use {\n    serde::Serialize,\n    two_captcha::Solver,\n};\npub fn f() {}\n",
        ),
        ("tight_use_brace", "use{nodriver::Client};\npub fn f() {}\n"),
        (
            "raw_ident_use",
            "use r#patchright::Browser;\npub fn f() {}\n",
        ),
        (
            "asi_alias",
            "pub fn f() -> &'static str { \"const nav = window.navigator\\nObject.defineProperty(nav, 'webdriver', { value: false })\" }\n",
        ),
        (
            "ts_type_multi_decl",
            "pub fn f() -> &'static str { \"const a = 1, nav: Navigator = window.navigator; nav.webdriver = false\" }\n",
        ),
        (
            "delete_asi_and_and",
            "pub fn f() -> &'static str { \"delete navigator.webdriver\\nconsole.log(1)\" }\n",
        ),
        (
            "delete_binop",
            "pub fn f() -> &'static str { \"delete navigator.webdriver && true\" }\n",
        ),
        (
            "shorthand_define_props",
            "pub fn f() -> &'static str { \"Object.defineProperties(navigator, { webdriver })\" }\n",
        ),
        (
            "proto_define_getter",
            "pub fn f() -> &'static str { \"Object.getPrototypeOf(navigator).__defineGetter__('webdriver', () => false)\" }\n",
        ),
        (
            "bracket_define_getter",
            "pub fn f() -> &'static str { \"navigator['__defineGetter__']('webdriver', () => false)\" }\n",
        ),
        (
            "js_hex_unicode_escape",
            "pub fn f() -> &'static str { \"Object.defineProperty(navigator, '\\\\x77ebdriver', { value: false })\" }\n",
        ),
        (
            "js_tpl_interp",
            "pub fn f() -> &'static str { \"`(() => { ${'Object.defineProperty(navigator, \\\"webdriver\\\", { value: false })'} })()`\" }\n",
        ),
        (
            "js_tpl_trailing",
            "pub fn f() -> &'static str { \"`Object.defineProperty(navigator, ${rest})`\" }\n",
        ),
        (
            "raw_rust_self_hex_escape",
            "pub fn f() -> &'static str { r#\"self[\"\\x6eavigator\"][\"\\x77ebdriver\"] = false\"# }\n",
        ),
        (
            "raw_rust_self_unicode_escape",
            "pub fn f() -> &'static str { r#\"self[\"\\u006eavigator\"][\"\\u0077ebdriver\"] = false\"# }\n",
        ),
        (
            "raw_rust_self_identity_escape",
            "pub fn f() -> &'static str { r#\"self[\"nav\\igator\"][\"web\\driver\"] = false\"# }\n",
        ),
    ];
    for (name, src) in r2_cases {
        let mut hits = Vec::new();
        scan_rust_source_for_bot_walls(
            src,
            "server-rs/crates/af-desk-server/src/qa_browser/cdp.rs",
            &mut hits,
        );
        assert!(
            has(&hits, R::BotWallsRustCdpInjection),
            "regression case {name} was missed: {src}"
        );
    }

    let js_src =
        "import('2cap' + 'tcha', { with: { type: 'json' } });\nrequire('\\x32captcha', opts);\n";
    let lex = lex_source(Language::TsJs { is_jsx: false }, js_src);
    let toks = tokenize_js(&lex);
    let mut specs = Vec::new();
    for_each_js_import_spec(&toks, &lex.normalized_source, |_, s| {
        specs.push(s.to_string())
    });
    assert_eq!(specs, vec!["2captcha", "2captcha"]);
}

#[test]
fn bot_walls_enforced_by_repo_guards_base_staged_and_rule_disabling() {
    let repo = TempRepo::new("bot-walls-e2e");
    repo.git(&["init", "-b", "main"]);
    repo.write_shared_parts_fixture();
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/demo\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    repo.write(
        "crates/demo/Cargo.toml",
        "[package]\nname = \"demo\"\n[lints]\nworkspace = true\n",
    );
    repo.write("crates/demo/src/lib.rs", "pub fn ok() -> bool { true }\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);

    let root = repo.path().to_str().expect("utf8");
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

    repo.write(
        "crates/demo/Cargo.toml",
        "[package]\nname = \"demo\"\n[lints]\nworkspace = true\n[dependencies]\n2captcha = \"0.1\"\n",
    );
    repo.write(
        "crates/demo/src/lib.rs",
        "pub fn s() -> &'static str { \"Object.defineProperty(navigator, 'webdriver', {get:()=>false})\" }\n",
    );

    let mut all_v = Vec::new();
    let cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false);
    check_repo_guards(&cfg, &mut all_v).expect("check_repo_guards");
    for rule in [R::BotWallsCargoDeps, R::BotWallsRustCdpInjection] {
        assert!(has(&all_v, rule), "missing {rule:?}: {all_v:?}");
        let mut dis = cfg.clone();
        dis.rules = RepoGuardRules::all().without(rule);
        let mut dv = Vec::new();
        check_repo_guards(&dis, &mut dv).expect("disabled");
        assert!(!has(&dv, rule), "{rule:?} still fired when disabled");
    }

    let base_only = run_cli(&["--repo-root", root, "--base", "main"]);
    assert_eq!(base_only.status.code(), Some(1));
    let base_err = String::from_utf8_lossy(&base_only.stderr);
    assert!(
        base_err.contains("bot-walls-cargo-deps")
            && base_err.contains("bot-walls-rust-cdp-injection"),
        "{base_err}"
    );

    repo.git(&["add", "crates/demo/src/lib.rs"]);
    let staged_only = run_cli(&["--repo-root", root, "--staged"]);
    assert_eq!(staged_only.status.code(), Some(1));
    let staged_err = String::from_utf8_lossy(&staged_only.stderr);
    assert!(
        staged_err.contains("bot-walls-rust-cdp-injection")
            && !staged_err.contains("bot-walls-cargo-deps"),
        "{staged_err}"
    );
}

#[test]
fn bot_walls_surface3_covers_web_manifests_lockfiles_imports_aliases_and_fingerprints() {
    let bad_pkg = r#"{
        "dependencies": { "puppeteer-extra-plugin-stealth": "^2.11.2" },
        "devDependencies": { "alias": "npm:@2captcha/captcha-solver@^1.0.0" },
        "optionalDependencies": { "gitdep": "https://github.com/org/capsolver.git#main" },
        "bundledDependencies": ["nopecha"],
        "overrides": { "anticaptcha": "1.0.0" },
        "resolutions": { "capsolver-npm": "1.0.0" },
        "pnpm": { "overrides": { "playwright-stealth": "1.0.0" } }
    }"#;
    let mut pv = Vec::new();
    scan_package_json_for_bot_walls(bad_pkg, "app/package.json", &mut pv);
    assert_eq!(pv.len(), 7, "{pv:?}");
    assert!(has(&pv, R::BotWallsWebDeps));

    let mut bad_json = Vec::new();
    scan_package_json_for_bot_walls("{broken", "app/package.json", &mut bad_json);
    assert_eq!(bad_json.len(), 1);
    assert!(has(&bad_json, R::BotWallsWebDeps));

    let dup_pkg =
        r#"{"dependencies":{"puppeteer-stealth":"1.0.0"},"dependencies":{"serde":"1.0.0"}}"#;
    let mut dv = Vec::new();
    scan_package_json_for_bot_walls(dup_pkg, "app/package.json", &mut dv);
    assert!(dv.is_empty(), "last-wins JSON.parse parity: {dv:?}");

    let pnpm_lock = concat!(
        "packages:\n",
        "  2captcha@1.0.0:\n",
        "  /@2captcha/captcha-solver@1.2.0:\n",
        "  alias@1.0.0:\n",
        "    version: npm:capmonster@1.0.0\n",
        "  spec-alias:\n",
        "    specifier: npm:nopecha@1.0.0\n",
    );
    let mut plv = Vec::new();
    scan_web_lockfile_for_bot_walls(pnpm_lock, "app/pnpm-lock.yaml", &mut plv);
    assert_eq!(plv.len(), 4, "{plv:?}");

    let pkg_lock = r#"{"packages":{"node_modules/fingerprint-injector":{"version":"1.0.0"},"node_modules/safe-alias":{"name":"puppeteer-extra-plugin-stealth","version":"2.11.2"}},"dependencies":{"anticaptcha":{"version":"1.0.0"}}}"#;
    let mut nlv = Vec::new();
    scan_web_lockfile_for_bot_walls(pkg_lock, "app/package-lock.json", &mut nlv);
    assert_eq!(nlv.len(), 3, "{nlv:?}");

    let yarn_lock = "\"safe@^1.0.0, deathbycaptcha@^1.0.0\":\n  version \"1.0.0\"\n";
    let mut ylv = Vec::new();
    scan_web_lockfile_for_bot_walls(yarn_lock, "app/yarn.lock", &mut ylv);
    assert_eq!(ylv.len(), 1, "{ylv:?}");

    let js_cases: &[(&str, &str, R)] = &[
        (
            "import_esm",
            "import stealth from 'puppeteer-extra-plugin-stealth';\n",
            R::BotWallsWebDeps,
        ),
        (
            "reexport",
            "export * from 'rebrowser-playwright/utils';\n",
            R::BotWallsWebDeps,
        ),
        (
            "require",
            "const s = require('capsolver');\n",
            R::BotWallsWebDeps,
        ),
        (
            "require_opt_chain",
            "const s = require?.('capsolver');\n",
            R::BotWallsWebDeps,
        ),
        (
            "require_resolve",
            "const r = require.resolve('nopecha', { paths: ['.'] });\n",
            R::BotWallsWebDeps,
        ),
        (
            "require_resolve_opt_chain",
            "const r = require.resolve?.('nopecha', { paths: ['.'] });\n",
            R::BotWallsWebDeps,
        ),
        (
            "create_require_concat",
            "const c = createRequire(import.meta.url)('2cap' + 'tcha');\n",
            R::BotWallsWebDeps,
        ),
        (
            "create_require_opt_chain",
            "const c = createRequire(import.meta.url)?.('capsolver');\n",
            R::BotWallsWebDeps,
        ),
        (
            "dynamic_import_opts",
            "const d = await import('fingerprint-generator', { with: { type: 'json' } });\n",
            R::BotWallsWebDeps,
        ),
        (
            "import_backslash_newline",
            "import \"cap\\\nsolver\";\n",
            R::BotWallsWebDeps,
        ),
        (
            "import_identity_escape",
            "import \"cap\\solver\";\n",
            R::BotWallsWebDeps,
        ),
        (
            "define_property_alias",
            "const nav = window.navigator;\nObject.defineProperty(nav, 'webdriver', { get: () => false });\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "define_properties_proto",
            "const proto = Object.getPrototypeOf(navigator);\nObject.defineProperties(proto, { webdriver: { get: () => false } });\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "reflect_set",
            "Reflect.set(Navigator.prototype, 'webdriver', false);\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_assign",
            "navigator.webdriver = false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_logical_and_assign",
            "navigator.webdriver &&= false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_logical_or_assign",
            "navigator.webdriver ||= false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_nullish_assign",
            "navigator.webdriver ??= false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_bit_and_assign",
            "navigator.webdriver &= 0;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_bit_or_assign",
            "navigator.webdriver |= 0;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_bit_xor_assign",
            "navigator.webdriver ^= 1;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_add_assign",
            "navigator.webdriver += 0;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_sub_assign",
            "navigator.webdriver -= 1;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_mul_assign",
            "navigator.webdriver *= 0;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_div_assign",
            "navigator.webdriver /= 1;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_rem_assign",
            "navigator.webdriver %= 1;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_pow_assign",
            "navigator.webdriver **= 0;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_shl_assign",
            "navigator.webdriver <<= 1;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_shr_assign",
            "navigator.webdriver >>= 1;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "nav_ushr_assign",
            "navigator.webdriver >>>= 1;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "paren_lhs_assign",
            "(navigator.webdriver) = false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "delete_direct",
            "delete navigator.webdriver;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "delete_paren",
            "delete (navigator.webdriver);\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "proxy_window_nav",
            "new Proxy(window.navigator, {});\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "proxy_paren_window_nav",
            "new Proxy((window.navigator), {});\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "alias_window_nav_assign",
            "const n = window.navigator;\nn.webdriver = false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "opt_chain_bracket_define_property",
            "Object?.['defineProperty'](navigator, 'webdriver', { value: false });\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "opt_chain_call_define_property",
            "Object.defineProperty?.(navigator, 'webdriver', { value: false });\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "multi_decl_uninit_typed",
            "let a: number, nav = window.navigator;\nObject.defineProperty(nav, 'webdriver', { get: () => false });\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "multi_decl_destructured",
            "const { x } = foo, nav = window.navigator;\nnav.webdriver = false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "delete_bracket",
            "delete navigator['webdriver'];\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "proxy_nav",
            "const p = new Proxy(navigator, {});\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "window_chrome",
            "window.chrome = { runtime: {} };\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "webgl_param",
            "WebGLRenderingContext.prototype.getParameter = (x) => x === UNMASKED_VENDOR_WEBGL ? 'Intel' : null;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "audio_buffer",
            "AudioBuffer.prototype.getChannelData = () => new Float32Array();\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "analyser_node",
            "AnalyserNode.prototype.getFloatFrequencyData = () => {};\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "permissions_query",
            "Permissions.prototype.query = () => Promise.resolve({ state: 'granted' });\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "computed_exclude_switches",
            "const opts = { ['excludeSwitches']: ['enable-automation'] };\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "automation_concat",
            "const args = ['--disable-blink-features=Automation' + 'Controlled'];\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "automation_backslash_newline",
            "const args = [\"--disable-blink-features=Automation\\\nControlled\"];\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "automation_identity_escape",
            "const args = [\"--disable-blink-features=Automation\\Controlled\"];\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "self_backslash_newline",
            "self[\"nav\\\nigator\"][\"web\\\ndriver\"] = false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "self_identity_escape",
            "self[\"nav\\igator\"][\"web\\driver\"] = false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "self_hex_escape",
            "self['\\x6eavigator']['\\x77ebdriver'] = false;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "tpl_automation_empty_interp",
            "const args = [`--disable-blink-features=Automation${\"\"}Controlled`];\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "tpl_nav_split_empty_interp",
            "const s = `nav${\"\"}igator.webdriver = false`;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "tpl_prop_split_empty_interp",
            "const s = `navigator.${\"\"}webdriver = false`;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "tpl_both_split_empty_interp",
            "const s = `nav${\"\"}igator.web${\"\"}driver = false`;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "tpl_escaped_backticks",
            "const s = `Object.defineProperty(navigator, \\`${x}\\`, { value: false })`;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "tpl_nested_interp",
            "const tpl = `(() => { ${'Object.defineProperty(navigator, \"webdriver\", { value: false })'} })()`;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "tpl_trailing_interp",
            "const tpl2 = `Object.defineProperty(navigator, ${rest})`;\n",
            R::BotWallsWebStealthScript,
        ),
        (
            "str_concat_embedded",
            "const cat = 'Object.define' + 'Property(navigator, \"webdriver\", { value: false })';\n",
            R::BotWallsWebStealthScript,
        ),
    ];
    for &(name, src, rule) in js_cases {
        for ext in ["ts", "tsx", "js", "mjs", "cjs"] {
            let path = format!("app/apps/web/src/probe.{ext}");
            let mut jv = Vec::new();
            scan_js_source_for_bot_walls(src, &path, &RepoGuardRules::all(), &mut jv);
            assert!(
                has(&jv, rule),
                "isolated case {name} missed {rule:?} on {path}: {src:?} (got {jv:?})"
            );
        }
    }

    let clean_js =
        "import { z } from 'zod';\nexport const App = () => <div>{z.string().parse('ok')}</div>;\n";
    let mut clean_v = Vec::new();
    scan_js_source_for_bot_walls(
        clean_js,
        "app/apps/web/src/clean.tsx",
        &RepoGuardRules::all(),
        &mut clean_v,
    );
    assert!(clean_v.is_empty(), "{clean_v:?}");
}

#[test]
fn bot_walls_surface3_enforced_by_repo_guards_cli_and_rule_disabling() {
    let repo = TempRepo::new("bot-walls-surface3-e2e");
    repo.git(&["init", "-b", "main"]);
    repo.write(
        "app/package.json",
        "{\"name\":\"web\",\"dependencies\":{\"zod\":\"3.0.0\"}}\n",
    );
    repo.write("app/pnpm-lock.yaml", "packages:\n  zod@3.0.0:\n");
    repo.write("app/apps/web/src/index.ts", "export const ok = 1;\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);

    repo.write(
        "app/package.json",
        "{\"name\":\"web\",\"dependencies\":{\"puppeteer-extra-plugin-stealth\":\"1.0.0\"}}\n",
    );
    repo.write(
        "app/apps/web/src/index.ts",
        "export const run = () => { Object.defineProperty(navigator, 'webdriver', { get: () => false }); };\n",
    );
    repo.write(
        "app/apps/web/e2e/ignore.spec.ts",
        "import 'puppeteer-extra-plugin-stealth';\nObject.defineProperty(navigator, 'webdriver', { get: () => false });\n",
    );
    repo.write(
        "server-rs/crates/demo/tests/fixture.js",
        "import 'puppeteer-extra-plugin-stealth';\nnavigator.webdriver = false;\n",
    );
    repo.write(
        "server-rs/crates/demo/tests/package.json",
        "{\"dependencies\":{\"puppeteer-extra-plugin-stealth\":\"1.0.0\"}}\n",
    );

    let mut all_v = Vec::new();
    let cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false);
    check_repo_guards(&cfg, &mut all_v).expect("check_repo_guards");
    assert!(all_v.iter().all(|v| !v.path.contains("/e2e/")));
    assert!(
        all_v.iter().all(|v| !v.path.contains("/tests/")),
        "Rust test fixtures must not trigger web guards: {all_v:?}"
    );
    for rule in [R::BotWallsWebDeps, R::BotWallsWebStealthScript] {
        assert!(has(&all_v, rule), "missing {rule:?}: {all_v:?}");
        let mut dis = cfg.clone();
        dis.rules = RepoGuardRules::all().without(rule);
        let mut dv = Vec::new();
        check_repo_guards(&dis, &mut dv).expect("disabled");
        assert!(!has(&dv, rule), "{rule:?} still fired when disabled");
    }

    let mut web_only_cfg = cfg.clone();
    web_only_cfg.rules = RepoGuardRules::all()
        .without(R::BotWallsCargoDeps)
        .without(R::BotWallsRustCdpInjection);
    repo.write("tools/probe.js", "import 'capsolver';\n");
    let mut web_only_v = Vec::new();
    check_repo_guards(&web_only_cfg, &mut web_only_v).expect("web-only check");
    assert!(
        web_only_v
            .iter()
            .any(|v| v.path == "tools/probe.js" && v.rule == R::BotWallsWebDeps.as_str()),
        "tools/ web scan must be decoupled from Rust/Cargo rules: {web_only_v:?}"
    );

    let root = repo.path().to_str().expect("utf8");
    let base_only = run_cli(&["--repo-root", root, "--base", "main"]);
    assert_eq!(base_only.status.code(), Some(1));
    let base_err = String::from_utf8_lossy(&base_only.stderr);
    assert!(
        base_err.contains("bot-walls-web-deps")
            && base_err.contains("bot-walls-web-stealth-script"),
        "{base_err}"
    );

    repo.git(&["add", "app/apps/web/src/index.ts"]);
    let staged_only = run_cli(&["--repo-root", root, "--staged"]);
    assert_eq!(staged_only.status.code(), Some(1));
    let staged_err = String::from_utf8_lossy(&staged_only.stderr);
    assert!(
        staged_err.contains("bot-walls-web-stealth-script")
            && !staged_err.contains("bot-walls-web-deps"),
        "{staged_err}"
    );
}

#[test]
fn bot_walls_comparisons_and_opt_generic_calls_are_clean() {
    let benign_cases = [
        ("eq", "if (navigator.webdriver == false) {}\n"),
        ("strict_eq", "if (navigator.webdriver === false) {}\n"),
        ("neq", "if (navigator.webdriver != true) {}\n"),
        ("strict_neq", "if (navigator.webdriver !== true) {}\n"),
        ("lte", "if (navigator.webdriver <= 1) {}\n"),
        ("gte", "if (navigator.webdriver >= 0) {}\n"),
        (
            "proxy_opt_chain_call",
            "const p = new Proxy(serialize?.(window.navigator), {});\n",
        ),
        (
            "proxy_generic_call",
            "const p = new Proxy(wrap<Foo>(window.navigator), {});\n",
        ),
        (
            "delete_opt_chain_call",
            "delete fn?.(navigator.webdriver);\n",
        ),
        (
            "delete_generic_call",
            "delete fn<Foo>(navigator.webdriver);\n",
        ),
        ("delete_paren_call", "delete (fn)(navigator.webdriver);\n"),
        (
            "alias_opt_chain_call",
            "const ua = readUserAgent?.(window.navigator);\nua.webdriver = false;\nnew Proxy(ua, {});\n",
        ),
        (
            "alias_generic_call",
            "const ua = readUserAgent<string>(window.navigator);\nua.webdriver = false;\nnew Proxy(ua, {});\n",
        ),
    ];
    for (name, src) in benign_cases {
        for ext in ["ts", "tsx", "js", "mjs", "cjs"] {
            let path = format!("app/apps/web/src/{name}.{ext}");
            let mut v = Vec::new();
            scan_js_source_for_bot_walls(src, &path, &RepoGuardRules::all(), &mut v);
            assert!(v.is_empty(), "{name} on {path} falsely flagged: {v:?}");
        }
    }
}

#[test]
fn bot_walls_changed_mode_ignores_test_dir_web_manifests() {
    let repo = TempRepo::new("bot-walls-test-manifests");
    repo.git(&["init", "-b", "main"]);
    repo.write_shared_parts_fixture();
    repo.write("app/package.json", "{\"name\":\"web\"}\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);

    repo.write(
        "server-rs/crates/demo/tests/package.json",
        "{\"dependencies\":{\"puppeteer-extra-plugin-stealth\":\"1.0.0\"}}\n",
    );
    repo.write(
        "app/apps/web/e2e/package.json",
        "{\"dependencies\":{\"puppeteer-extra-plugin-stealth\":\"1.0.0\"}}\n",
    );
    repo.write(
        "app/apps/web/tests/pnpm-lock.yaml",
        "packages:\n  puppeteer-extra-plugin-stealth@1.0.0:\n",
    );
    repo.write(
        "app/apps/web/__tests__/package-lock.json",
        "{\"packages\":{\"node_modules/puppeteer-extra-plugin-stealth\":{}}}\n",
    );
    repo.git(&["add", "."]);

    let root = repo.path().to_str().expect("utf8");
    for args in [
        &["--repo-root", root, "--staged"][..],
        &["--repo-root", root, "--base", "main"][..],
        &[
            "--repo-root",
            root,
            "--check-repo-guards",
            "--repo-guards-base",
            "main",
        ][..],
    ] {
        let out = run_cli(args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "args={args:?} stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    repo.write(
        "app/package.json",
        "{\"name\":\"web\",\"dependencies\":{\"puppeteer-extra-plugin-stealth\":\"1.0.0\"}}\n",
    );
    repo.git(&["add", "app/package.json"]);
    let prod_out = run_cli(&["--repo-root", root, "--staged"]);
    assert_eq!(prod_out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&prod_out.stderr);
    assert!(err.contains("app/package.json"), "{err}");
    assert!(
        !err.contains("/tests/") && !err.contains("/e2e/") && !err.contains("/__tests__/"),
        "{err}"
    );
}

fn write_parity_fixture(
    repo: &TempRepo,
    lock_json: &str,
    publish_json: &str,
    auto_resolve_rs: &str,
) {
    repo.write("skills/skills.lock.json", lock_json);
    repo.write(
        "server-rs/crates/af-skills-mcp/publish.config.json",
        publish_json,
    );
    repo.write(
        "server-rs/crates/af-skill-bundle/src/auto_resolve.rs",
        auto_resolve_rs,
    );
}

#[test]
fn skill_catalog_parity_enforces_three_way_equality_and_disable_to_fail() {
    let lock_ok = r#"{
  "schema": 1,
  "skills": [
    {"id": "coding-and-review-principles", "releases": [{"version": "1.1.0", "revoked": false}]},
    {"id": "app-qa", "releases": [{"version": "1.0.0", "revoked": false}]},
    {"id": "control-desk", "releases": [{"version": "1.0.0", "revoked": false}, {"version": "1.0.3", "revoked": false}]}
  ]
}"#;
    let publish_ok = r#"{
  "releases": [
    "coding-and-review-principles@1.1.0",
    "app-qa@1.0.0",
    "control-desk@1.0.3"
  ]
}"#;
    let auto_resolve_ok = r#"
pub const MANDATORY_CODING_PRINCIPLES_SKILL_ID: &str = "coding-and-review-principles";
struct SkillAffinity { id: &'static str }
const AFFINITIES: &[SkillAffinity] = &[
    SkillAffinity { id: MANDATORY_CODING_PRINCIPLES_SKILL_ID },
    SkillAffinity { id: "app-qa" },
    SkillAffinity { id: "control-desk" },
];
"#;

    let repo = TempRepo::new("skill-parity-ok");
    repo.git(&["init", "-b", "main"]);
    write_parity_fixture(&repo, lock_ok, publish_ok, auto_resolve_ok);
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);

    let cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false);
    let mut clean_v = Vec::new();
    check_repo_guards(&cfg, &mut clean_v).expect("clean parity");
    assert!(
        !has(&clean_v, R::SkillCatalogParity),
        "unexpected violations: {clean_v:?}"
    );

    let publish_missing = r#"{"releases":["coding-and-review-principles@1.1.0","app-qa@1.0.0"]}"#;
    write_parity_fixture(&repo, lock_ok, publish_missing, auto_resolve_ok);
    let mut pub_miss_v = Vec::new();
    check_repo_guards(&cfg, &mut pub_miss_v).expect("missing publish");
    assert!(
        has(&pub_miss_v, R::SkillCatalogParity),
        "expected SkillCatalogParity on missing publish entry: {pub_miss_v:?}"
    );
    let mut disabled_cfg = cfg.clone();
    disabled_cfg.rules = RepoGuardRules::all().without(R::SkillCatalogParity);
    let mut disabled_v = Vec::new();
    check_repo_guards(&disabled_cfg, &mut disabled_v).expect("disabled parity");
    assert!(!has(&disabled_v, R::SkillCatalogParity));

    let auto_resolve_missing = r#"
pub const MANDATORY_CODING_PRINCIPLES_SKILL_ID: &str = "coding-and-review-principles";
struct SkillAffinity { id: &'static str }
const AFFINITIES: &[SkillAffinity] = &[
    SkillAffinity { id: MANDATORY_CODING_PRINCIPLES_SKILL_ID },
    SkillAffinity { id: "control-desk" },
];
"#;
    write_parity_fixture(&repo, lock_ok, publish_ok, auto_resolve_missing);
    let mut aff_miss_v = Vec::new();
    check_repo_guards(&cfg, &mut aff_miss_v).expect("missing affinity");
    assert!(
        has(&aff_miss_v, R::SkillCatalogParity),
        "expected SkillCatalogParity on missing AFFINITIES entry: {aff_miss_v:?}"
    );

    let publish_stale = r#"{
  "releases": [
    "coding-and-review-principles@1.1.0",
    "app-qa@1.0.0",
    "control-desk@1.0.0"
  ]
}"#;
    write_parity_fixture(&repo, lock_ok, publish_stale, auto_resolve_ok);
    let mut stale_v = Vec::new();
    check_repo_guards(&cfg, &mut stale_v).expect("stale publish version");
    assert!(
        has(&stale_v, R::SkillCatalogParity),
        "expected SkillCatalogParity on stale version: {stale_v:?}"
    );

    let auto_resolve_dup = r#"
pub const MANDATORY_CODING_PRINCIPLES_SKILL_ID: &str = "coding-and-review-principles";
struct SkillAffinity { id: &'static str }
const AFFINITIES: &[SkillAffinity] = &[
    SkillAffinity { id: MANDATORY_CODING_PRINCIPLES_SKILL_ID },
    SkillAffinity { id: "app-qa" },
    SkillAffinity { id: "app-qa" },
    SkillAffinity { id: "control-desk" },
];
"#;
    write_parity_fixture(&repo, lock_ok, publish_ok, auto_resolve_dup);
    let mut dup_v = Vec::new();
    check_repo_guards(&cfg, &mut dup_v).expect("duplicate affinity");
    assert!(has(&dup_v, R::SkillCatalogParity));

    let lock_with_retired = r#"{
  "schema": 1,
  "skills": [
    {"id": "coding-and-review-principles", "releases": [{"version": "1.1.0", "revoked": false}]},
    {"id": "app-qa", "releases": [{"version": "1.0.0", "revoked": false}]},
    {"id": "control-desk", "releases": [{"version": "1.0.0", "revoked": false}, {"version": "1.0.3", "revoked": false}]},
    {"id": "retired-skill", "releases": [{"version": "1.0.0", "revoked": true}, {"version": "1.1.0", "revoked": true}]}
  ]
}"#;
    write_parity_fixture(&repo, lock_with_retired, publish_ok, auto_resolve_ok);
    let mut retired_ok_v = Vec::new();
    check_repo_guards(&cfg, &mut retired_ok_v).expect("retired omitted ok");
    assert!(
        !has(&retired_ok_v, R::SkillCatalogParity),
        "fully revoked skill omitted from publish/affinities must pass: {retired_ok_v:?}"
    );

    let publish_with_retired = r#"{
  "releases": [
    "coding-and-review-principles@1.1.0",
    "app-qa@1.0.0",
    "control-desk@1.0.3",
    "retired-skill@1.1.0"
  ]
}"#;
    write_parity_fixture(
        &repo,
        lock_with_retired,
        publish_with_retired,
        auto_resolve_ok,
    );
    let mut retired_pub_v = Vec::new();
    check_repo_guards(&cfg, &mut retired_pub_v).expect("retired in publish rejected");
    assert!(has(&retired_pub_v, R::SkillCatalogParity));

    let auto_resolve_with_retired = r#"
pub const MANDATORY_CODING_PRINCIPLES_SKILL_ID: &str = "coding-and-review-principles";
struct SkillAffinity { id: &'static str }
const AFFINITIES: &[SkillAffinity] = &[
    SkillAffinity { id: MANDATORY_CODING_PRINCIPLES_SKILL_ID },
    SkillAffinity { id: "app-qa" },
    SkillAffinity { id: "control-desk" },
    SkillAffinity { id: "retired-skill" },
];
"#;
    write_parity_fixture(
        &repo,
        lock_with_retired,
        publish_ok,
        auto_resolve_with_retired,
    );
    let mut retired_aff_v = Vec::new();
    check_repo_guards(&cfg, &mut retired_aff_v).expect("retired in affinities rejected");
    assert!(has(&retired_aff_v, R::SkillCatalogParity));

    let lock_empty_releases = r#"{
  "schema": 1,
  "skills": [
    {"id": "coding-and-review-principles", "releases": [{"version": "1.1.0", "revoked": false}]},
    {"id": "empty-skill", "releases": []}
  ]
}"#;
    write_parity_fixture(&repo, lock_empty_releases, publish_ok, auto_resolve_ok);
    let mut empty_rel_v = Vec::new();
    check_repo_guards(&cfg, &mut empty_rel_v).expect("empty releases rejected");
    assert!(has(&empty_rel_v, R::SkillCatalogParity));

    let real_repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repo root");
    let mut real_v = Vec::new();
    af_adr_lint::repo_guards::skill_parity::check_skill_catalog_parity(
        &real_repo_root,
        &RepoGuardRules::all(),
        &mut real_v,
    )
    .expect("real repo parity");
    assert!(
        real_v.is_empty(),
        "real repo skill catalog parity failed: {real_v:?}"
    );
}
