#![forbid(unsafe_code)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::Violation;
use af_adr_lint::repo_guards::af_boundaries::{scan_af_boundaries, scan_af_boundaries_source};
use af_adr_lint::repo_guards::{
    RepoGuardConfig, RepoGuardRule as R, RepoGuardRules, check_repo_guards,
};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempRepo(PathBuf);

impl TempRepo {
    fn new(prefix: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let name = format!("af-single-core-{prefix}-{}-{id}", std::process::id());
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
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_af-adr-lint"));
    cmd.args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    support::clear_ds_guard_disable_envs(&mut cmd)
        .output()
        .expect("run af-adr-lint")
}

fn scan_src(rel: &str, src: &str, rules: &RepoGuardRules) -> Vec<Violation> {
    let mut out = Vec::new();
    scan_af_boundaries_source(rel, src, rules, &mut out);
    out
}

fn by_rule(hits: &[Violation], rule: R) -> Vec<&Violation> {
    hits.iter().filter(|v| v.rule == rule.as_str()).collect()
}

#[test]
fn bots_af_import_guard_flags_direct_and_dynamic_imports_outside_delegation() {
    let all = RepoGuardRules::all();
    let bad = concat!(
        "import { createAfInvoker } from \"../af/invoke\";\n",
        "import type { AfCfg } from \"@codeden/server/af/config\";\n",
        "import \"@codeden/server/af-bootstrap\";\n",
        "export { x } from \"~/src/af/wake\";\n",
        "export * from \"#/af/routes\";\n",
        "import { createRequire } from \"node:module\";\n",
        "const req = createRequire(import.meta.url);\n",
        "const base = \"@codeden/server\";\n",
        "export async function load() {\n",
        "  const a = await import(`${base}/af/invoke`);\n",
        "  const b = require(\"apps/server/src/af/compositions\");\n",
        "  const c = req([\"..\", \"af\", \"wake\"].join(\"/\"));\n",
        "  const d = await import(\"../af\");\n",
        "  const e = require?.(\"@/af/control\");\n",
        "  const f = createRequire(import.meta.url)(\"@src/af/store\");\n",
        "  return [a, b, c, d, e, f];\n",
        "}\n",
    );
    let hits = scan_src("app/apps/server/src/bots/runtime/runner.ts", bad, &all);
    let lines: Vec<usize> = by_rule(&hits, R::NoDirectAfImportInBots)
        .into_iter()
        .map(|v| v.line)
        .collect();
    assert_eq!(lines, vec![1, 2, 3, 4, 5, 10, 11, 12, 13, 14, 15]);

    let clean = concat!(
        "import { z } from \"zod\";\n",
        "import { delegate } from \"../af-delegation/client\";\n",
        "import { sub } from \"../../bots/af-delegation/af/helper\";\n",
        "import { helper } from \"./helper\";\n",
        "export const note = \"../af/invoke\";\n",
        "export const obj = { require: (s: string) => s };\n",
        "export const call = obj.require(\"../af/invoke\");\n",
        "export const refs = [z, delegate, sub, helper];\n",
    );
    assert!(
        by_rule(
            &scan_src("app/apps/server/src/bots/runtime/clean.ts", clean, &all),
            R::NoDirectAfImportInBots,
        )
        .is_empty()
    );
    for exempt in [
        "apps/server/src/bots/af-delegation/bridge.ts",
        "apps/server/src/routes/bots.ts",
        "apps/server/src/bots.ts",
        "scripts/bots/tool.ts",
    ] {
        assert!(
            by_rule(&scan_src(exempt, bad, &all), R::NoDirectAfImportInBots,).is_empty(),
            "expected exempt path {exempt}"
        );
    }

    let off = all.without(R::NoDirectAfImportInBots);
    assert!(
        by_rule(
            &scan_src("app/apps/server/src/bots/runtime/runner.ts", bad, &off),
            R::NoDirectAfImportInBots,
        )
        .is_empty()
    );
}

#[test]
fn extension_process_and_core_import_guard_enforces_sandbox_boundary() {
    let all = RepoGuardRules::all();
    let bad = concat!(
        "import { spawn } from \"node:child_process\";\n",
        "import type { Db } from \"NODE:SQLITE\";\n",
        "import execa from \"execa/index.js\";\n",
        "export * from \"@codeden/server/routes\";\n",
        "import { createRequire } from \"node:module\";\n",
        "const r = createRequire(import.meta.url);\n",
        "const modName = \"child_\" + \"process\";\n",
        "export async function run() {\n",
        "  const a = await import(modName);\n",
        "  const b = require(\"../../app/apps/server/src/index\");\n",
        "  const c = r(\"cross-spawn\");\n",
        "  const d = process.getBuiltinModule(\"sqlite\");\n",
        "  const e = await import(\"@/af/invoke\");\n",
        "  const f = require(\"../../../outside\");\n",
        "  const g = await import(\"../../..\");\n",
        "  const h = require(\"Apps/Web/src/app\");\n",
        "  return [spawn, execa, a, b, c, d, e, f, g, h];\n",
        "}\n",
        "export type T = Db;\n",
    );
    let hits = scan_src("extensions/ext-mcp-tasks/src/index.ts", bad, &all);
    let lines: Vec<usize> = by_rule(&hits, R::NoExtensionProcessOrCoreImport)
        .into_iter()
        .map(|v| v.line)
        .collect();
    assert_eq!(lines, vec![1, 2, 3, 4, 9, 10, 11, 12, 13, 14, 15, 16]);

    let clean = concat!(
        "import { join } from \"node:path\";\n",
        "import { readFile } from \"node:fs/promises\";\n",
        "import type { ToolSpec } from \"@codeden/contracts\";\n",
        "import { helper } from \"./helper\";\n",
        "import { shared } from \"../shared/util\";\n",
        "import { rootExt } from \"../../other/util\";\n",
        "export const refs = [join, readFile, helper, shared, rootExt];\n",
        "export type T = ToolSpec;\n",
    );
    assert!(
        by_rule(
            &scan_src("extensions/ext-mcp-tasks/src/clean.ts", clean, &all),
            R::NoExtensionProcessOrCoreImport,
        )
        .is_empty()
    );
    assert!(
        by_rule(
            &scan_src("apps/server/src/proc.ts", bad, &all),
            R::NoExtensionProcessOrCoreImport,
        )
        .is_empty()
    );

    let off = all.without(R::NoExtensionProcessOrCoreImport);
    assert!(
        by_rule(
            &scan_src("extensions/ext-mcp-tasks/src/index.ts", bad, &off),
            R::NoExtensionProcessOrCoreImport,
        )
        .is_empty()
    );
}

#[test]
fn agent_flow_write_parity_covers_fs_fns_two_path_args_open_modes_and_bindings() {
    let all = RepoGuardRules::all();
    let bad = concat!(
        "import fsDefault, { chmodSync, copyFile, copyFileSync, cpSync, createWriteStream, lchownSync, lutimes, openSync, promises as fsp, symlinkSync } from \"node:fs\";\n",
        "import { join } from \"node:path\";\n",
        "const MODE_R = \"r\";\n",
        "const MODE_W = \"r+\";\n",
        "const ledger = join(root, \".agent-flow\", \"runs\", \"r1\", \"ledger.jsonl\");\n",
        "const wf = fsDefault.writeFileSync;\n",
        "const { chownSync } = fsDefault;\n",
        "const pr = fsDefault.promises;\n",
        "const { utimesSync } = require(\"node:fs\").promises;\n",
        "export async function mutate(root: string, safeDir: string, id: string) {\n",
        "  openSync(ledger, \"r\");\n",
        "  openSync(ledger, MODE_R);\n",
        "  await fsp.open(ledger, \"r\");\n",
        "  openSync.call(null, ledger, \"r\");\n",
        "  openSync(ledger, MODE_W);\n",
        "  openSync(ledger);\n",
        "  chmodSync(join(root, \".agent-flow\", \"run.lock\"), 0o600);\n",
        "  chownSync(join(root, \"agent-flow\", \"kit\", \"kit.json\"), 0, 0);\n",
        "  createWriteStream(join(root, \".agent-flow\", \"project.json\"));\n",
        "  await copyFile(join(safeDir, \"a.txt\"), join(root, \".agent-flow\", \"runs\", \"r1\", \"x\"));\n",
        "  cpSync(join(root, \".agent-flow\", \"kit\"), join(safeDir, \"bak\"));\n",
        "  copyFileSync(join(safeDir, \"a\"), new URL(\"file:///repo/.agent-flow/ledger.jsonl\"));\n",
        "  symlinkSync(join(safeDir, \"a\"), [root, \".agent-flow\", \"abort.intent\"].join(\"/\"));\n",
        "  lchownSync(join(root, \"control.jsonl\"), 0, 0);\n",
        "  await lutimes(join(root, \".agent-flow\", \"run.lock\"), 0, 0);\n",
        "  utimesSync(join(root, \".agent-flow\", \"tools.lock.json\"), 0, 0);\n",
        "  await fsp.mkdir(join(root, \".agent-flow\", \"runs\", \"r2\"));\n",
        "  wf(`ledger${id}.jsonl`, \"x\");\n",
        "  pr.utimes(join(root, \"abort.intent\"), 0, 0);\n",
        "  fsDefault.rmdirSync.call(null, join(root, \".agent-flow\", \"kit\"));\n",
        "  fsDefault.chmodSync.apply(null, [join(root, \".agent-flow\", \"run.lock\"), 0o600]);\n",
        "  require(\"node:fs\").chmodSync(join(root, \"tools.lock.json\"), 0o644);\n",
        "  (await import(\"node:fs/promises\")).writeFile(join(root, \".agent-flow\", \"abort.intent\"), \"1\");\n",
        "  process.getBuiltinModule(\"node:fs\").chmodSync(join(root, \".agent-flow\", \"run.lock\"), 0o600);\n",
        "  import(\"node:fs/promises\").then(({ link }) => link(safeDir, join(root, \"aborted.json\")));\n",
        "  cpSync(join(safeDir, \"a.txt\"), join(safeDir, \"b.txt\"));\n",
        "}\n",
    );
    let hits = scan_src("apps/server/src/bad-writes.ts", bad, &all);
    let lines: Vec<usize> = by_rule(&hits, R::NoDirectAfLedgerWrite)
        .into_iter()
        .map(|v| v.line)
        .collect();
    assert_eq!(
        lines,
        vec![
            15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35
        ]
    );

    let comp_ok = concat!(
        "import { chmod, copyFile, mkdir, rename, unlink, writeFile } from \"node:fs/promises\";\n",
        "import { join } from \"node:path\";\n",
        "export async function save(root: string, id: string, yaml: string) {\n",
        "  const dir = join(root, \".agent-flow\", \"compositions\");\n",
        "  await mkdir(dir, { recursive: true });\n",
        "  await writeFile(`${root}/.agent-flow/compositions/${id}.yaml`, yaml, \"utf8\");\n",
        "  await rename(join(dir, `.${id}.tmp`), join(dir, `${id}.yaml`));\n",
        "  await copyFile(join(dir, `${id}.yaml`), join(dir, `${id}.bak.yaml`));\n",
        "  await chmod(join(dir, `${id}.yaml`), 0o644);\n",
        "  await unlink(join(dir, `${id}.yaml`));\n",
        "}\n",
    );
    assert!(
        by_rule(
            &scan_src("app/apps/server/src/af/compositions.ts", comp_ok, &all),
            R::NoDirectAfLedgerWrite,
        )
        .is_empty()
    );

    let comp_bad = concat!(
        "import { writeFile } from \"node:fs/promises\";\n",
        "import { join } from \"node:path\";\n",
        "export async function bad(root: string) {\n",
        "  await writeFile(join(root, \".agent-flow\", \"compositions\", \"runs\", \"x.yaml\"), \"x\");\n",
        "  await writeFile(join(root, \".agent-flow\", \"compositions\", \"kit\", \"x.yaml\"), \"x\");\n",
        "  await writeFile(join(root, \".agent-flow\", \"compositions\", \"project.json\"), \"x\");\n",
        "  await writeFile(join(root, \".agent-flow\", \"project.json\"), \"x\");\n",
        "}\n",
    );
    let comp_hits = scan_src("app/apps/server/src/af/compositions.ts", comp_bad, &all);
    let comp_lines: Vec<usize> = by_rule(&comp_hits, R::NoDirectAfLedgerWrite)
        .into_iter()
        .map(|v| v.line)
        .collect();
    assert_eq!(comp_lines, vec![4, 5, 6, 7]);
}

#[test]
fn repo_walk_staged_mode_and_cli_enforce_bots_extensions_and_ledger_guards() {
    let repo = TempRepo::new("single-core-cli");
    repo.git(&["init", "-b", "main"]);
    repo.write(
        "app/apps/server/src/bots/worker.ts",
        "import { x } from \"../af/invoke\";\nexport const v = x;\n",
    );
    repo.write(
        "app/apps/server/src/bots/worker.d.ts",
        "import { x } from \"../af/invoke\";\nexport type V = typeof x;\n",
    );
    repo.write(
        "app/apps/server/src/bots/worker.test.ts",
        "import { x } from \"../af/invoke\";\nexport const v = x;\n",
    );
    repo.write(
        "app/apps/server/src/bots/af-delegation/client.ts",
        "import { x } from \"../../af/invoke\";\nexport const v = x;\n",
    );
    repo.write(
        "extensions/ext-mcp-tasks/index.ts",
        "import { spawn } from \"node:child_process\";\nexport const s = spawn;\n",
    );
    repo.write(
        "app/apps/server/src/mutator.ts",
        "import { chmodSync } from \"node:fs\";\nchmodSync(\".agent-flow/runs/r1/run.lock\", 0o600);\n",
    );
    support::write_shared_parts_fixture(repo.path());
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);

    let mut direct_hits = Vec::new();
    scan_af_boundaries(repo.path(), &RepoGuardRules::all(), &mut direct_hits).expect("scan");
    assert!(!by_rule(&direct_hits, R::NoDirectAfImportInBots).is_empty());
    assert!(!by_rule(&direct_hits, R::NoExtensionProcessOrCoreImport).is_empty());
    assert!(!by_rule(&direct_hits, R::NoDirectAfLedgerWrite).is_empty());

    let cfg = RepoGuardConfig::new(repo.path().to_path_buf(), "main".to_string(), false);
    let mut repo_hits = Vec::new();
    check_repo_guards(&cfg, &mut repo_hits).expect("check_repo_guards");
    assert_eq!(by_rule(&repo_hits, R::NoDirectAfImportInBots).len(), 1);
    assert_eq!(
        by_rule(&repo_hits, R::NoExtensionProcessOrCoreImport).len(),
        1
    );
    assert_eq!(by_rule(&repo_hits, R::NoDirectAfLedgerWrite).len(), 1);

    let staged_clean_cfg =
        RepoGuardConfig::new(repo.path().to_path_buf(), "HEAD".to_string(), true);
    let mut staged_clean = Vec::new();
    check_repo_guards(&staged_clean_cfg, &mut staged_clean).expect("staged clean");
    assert!(staged_clean.is_empty());

    repo.write(
        "extensions/ext-mcp-tasks/staged-bad.ts",
        "import db from \"node:sqlite\";\nexport const d = db;\n",
    );
    repo.git(&["add", "extensions/ext-mcp-tasks/staged-bad.ts"]);
    let mut staged_hits = Vec::new();
    check_repo_guards(&staged_clean_cfg, &mut staged_hits).expect("staged bad");
    assert_eq!(
        by_rule(&staged_hits, R::NoExtensionProcessOrCoreImport).len(),
        1
    );

    let root = repo.path().to_str().expect("utf8 path");
    let out = run_cli(&[
        "--repo-root",
        root,
        "--check-repo-guards",
        "--repo-guards-base",
        "main",
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr.contains("no-direct-af-import-in-bots"));
    assert!(stderr.contains("no-extension-process-or-core-import"));
    assert!(stderr.contains("no-direct-af-ledger-write"));
    support::assert_no_ds_violations(&stderr);
}
