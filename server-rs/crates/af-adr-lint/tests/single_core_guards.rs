#![forbid(unsafe_code)]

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
    Command::new(env!("CARGO_BIN_EXE_af-adr-lint"))
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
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
}
