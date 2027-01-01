#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::diff::DiffSource;
use af_adr_lint::rules::{DOC_REFS_LIST, DOC_REFS_RULE, check_doc_refs_repo};
use af_adr_lint::{LintConfig, Violation, run_lint};

const DOC: &str = "docs/guide.md";
const SOURCE: &str = "src/a.rs";

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempRepo(PathBuf);

impl TempRepo {
    fn new() -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("q5-doc-refs-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        let repo = Self(path);
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.email", "t@example.com"]);
        repo.git(&["config", "user.name", "t"]);
        repo.write(SOURCE, "fn a() {}\nfn b() {}\nfn c() {}\n");
        repo.write(DOC, "See `src/a.rs:2`.\n");
        repo.write(DOC_REFS_LIST, "");
        repo.commit("base");
        repo
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.0)
            .output()
            .expect("git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, content).expect("write");
    }

    fn stage(&self) {
        self.git(&["add", "-A"]);
    }

    fn commit(&self, message: &str) {
        self.stage();
        self.git(&["commit", "-q", "-m", message]);
    }

    fn repo_hits(&self) -> Vec<Violation> {
        let mut violations = Vec::new();
        check_doc_refs_repo(&self.0, &mut violations);
        violations
    }

    fn staged_hits(&self) -> Vec<Violation> {
        let cfg = LintConfig {
            repo_root: self.0.clone(),
            diff_source: Some(DiffSource::Staged),
            check_manifests: false,
            check_design_tokens: false,
            check_repo_guards: false,
            repo_guards_base: None,
            allow_legacy_ts: false,
            check_pending_zero: false,
            check_vertical_slice: false,
            skip_vertical_slice_dod: false,
            check_dead_writes: false,
            dead_write_mode: af_adr_lint::dead_write::DeadWriteMode::Ratchet,
            dead_write_format: af_adr_lint::dead_write::DeadWriteFormat::Text,
            dead_write_baseline: None,
        };
        run_lint(&cfg)
            .expect("lint runs")
            .into_iter()
            .filter(|v| v.rule == DOC_REFS_RULE)
            .collect()
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn single_hit(hits: &[Violation]) -> &Violation {
    assert_eq!(hits.len(), 1, "{hits:?}");
    &hits[0]
}

#[test]
fn valid_in_repo_reference_passes() {
    let repo = TempRepo::new();
    repo.write(
        DOC,
        "Root `src/a.rs:1-3`, suffix `a.rs:3`, relative `../src/a.rs:2`, list `src/a.rs:1, 2-3`.\n",
    );
    repo.stage();
    assert!(repo.repo_hits().is_empty(), "{:?}", repo.repo_hits());
}

#[test]
fn missing_file_reference_fails() {
    let repo = TempRepo::new();
    repo.write(DOC, "intro\nSee `src/gone.rs:1`.\n");
    repo.stage();
    let hits = repo.repo_hits();
    let hit = single_hit(&hits);
    assert_eq!((hit.path.as_str(), hit.line), (DOC, 2));
    assert!(hit.message.contains("no tracked file"), "{}", hit.message);
}

#[test]
fn out_of_bounds_line_number_fails() {
    let repo = TempRepo::new();
    repo.write(DOC, "See `src/a.rs:2-4`.\n");
    repo.stage();
    let hits = repo.repo_hits();
    assert!(
        single_hit(&hits)
            .message
            .contains("past the end of `src/a.rs` (3 lines)"),
        "{hits:?}"
    );
}

#[test]
fn zero_or_reversed_ranges_fail() {
    let repo = TempRepo::new();
    repo.write(DOC, "See `src/a.rs:0`.\nSee `src/a.rs:3-2`.\n");
    repo.stage();
    assert_eq!(repo.repo_hits().len(), 2);
}

#[test]
fn external_repo_prefixed_reference_passes() {
    let repo = TempRepo::new();
    repo.write(
        DOC,
        "Core `agentflow-core:crates/af-cli/src/start.rs:9999`, pinned `agentflow-core@5942482:x.rs:1`, other `external:other-repo/src/y.ts:5`.\n",
    );
    repo.stage();
    assert!(repo.repo_hits().is_empty(), "{:?}", repo.repo_hits());
}

#[test]
fn unknown_prefix_fails() {
    let repo = TempRepo::new();
    repo.write(DOC, "See `server:src/a.rs:1`.\n");
    repo.stage();
    let hits = repo.repo_hits();
    assert!(
        single_hit(&hits)
            .message
            .contains("unknown repository prefix `server:`"),
        "{hits:?}"
    );
}

#[test]
fn ambiguous_suffix_fails() {
    let repo = TempRepo::new();
    repo.write("lib/a.rs", "fn z() {}\n");
    repo.write(DOC, "See `a.rs:1`.\n");
    repo.stage();
    let hits = repo.repo_hits();
    assert!(single_hit(&hits).message.contains("ambiguous"), "{hits:?}");
}

#[test]
fn fenced_blocks_and_untracked_docs_are_not_scanned_but_sub_agents_files_are() {
    let repo = TempRepo::new();
    repo.write(DOC, "```\n`src/gone.rs:1`\n```\n");
    repo.write("docs/untracked.md", "`src/gone.rs:1`\n");
    repo.write("app/AGENTS.md", "`src/gone.rs:7`\n");
    repo.git(&["add", DOC, "app/AGENTS.md"]);
    let hits = repo.repo_hits();
    assert_eq!(single_hit(&hits).path, "app/AGENTS.md");
}

#[test]
fn listed_broken_reference_passes_and_stale_entry_fails() {
    let repo = TempRepo::new();
    repo.write(DOC, "See `src/gone.rs:1`.\n");
    repo.write(DOC_REFS_LIST, "docs/guide.md src/gone.rs:1\n");
    repo.stage();
    assert!(repo.repo_hits().is_empty(), "{:?}", repo.repo_hits());

    repo.write(DOC, "See `src/a.rs:1`.\n");
    repo.stage();
    let hits = repo.repo_hits();
    let hit = single_hit(&hits);
    assert_eq!((hit.path.as_str(), hit.line), (DOC_REFS_LIST, 1));
    assert!(
        hit.message.contains("no longer a broken reference"),
        "{}",
        hit.message
    );
}

#[test]
fn missing_list_fails_once_the_rule_is_installed() {
    let repo = TempRepo::new();
    fs::remove_file(repo.0.join(DOC_REFS_LIST)).expect("remove list");
    repo.write(
        "server-rs/crates/af-adr-lint/src/rules/doc_refs.rs",
        "pub fn x() {}\n",
    );
    repo.stage();
    let hits = repo.repo_hits();
    assert!(single_hit(&hits).message.contains("missing"), "{hits:?}");
}

#[test]
fn growing_baseline_fails_on_staged_diff() {
    let repo = TempRepo::new();
    repo.write(DOC, "See `src/gone.rs:1`.\n");
    repo.write(DOC_REFS_LIST, "docs/guide.md src/gone.rs:1\n");
    repo.commit("freeze one broken reference");

    repo.write(DOC, "See `src/gone.rs:1`.\nAlso `src/missing.rs:2`.\n");
    repo.write(
        DOC_REFS_LIST,
        "docs/guide.md src/gone.rs:1\ndocs/guide.md src/missing.rs:2\n",
    );
    repo.stage();
    let hits = repo.staged_hits();
    let hit = single_hit(&hits);
    assert_eq!((hit.path.as_str(), hit.line), (DOC_REFS_LIST, 2));
    assert!(hit.message.contains("may only shrink"), "{}", hit.message);
}

#[test]
fn new_broken_reference_fails_on_staged_diff_without_touching_the_list() {
    let repo = TempRepo::new();
    repo.write(DOC, "See `src/a.rs:2`.\nNew `src/a.rs:40`.\n");
    repo.stage();
    let hits = repo.staged_hits();
    let hit = single_hit(&hits);
    assert_eq!((hit.path.as_str(), hit.line), (DOC, 2));
    assert!(
        hit.message.contains("new broken reference"),
        "{}",
        hit.message
    );
}

#[test]
fn shrinking_baseline_passes_on_staged_diff() {
    let repo = TempRepo::new();
    repo.write(DOC, "See `src/gone.rs:1`.\n");
    repo.write(DOC_REFS_LIST, "docs/guide.md src/gone.rs:1\n");
    repo.commit("freeze one broken reference");

    repo.write(DOC, "See `src/a.rs:1`.\n");
    repo.write(DOC_REFS_LIST, "");
    repo.stage();
    assert!(repo.staged_hits().is_empty(), "{:?}", repo.staged_hits());
}

#[test]
fn deleting_the_list_fails_on_staged_diff() {
    let repo = TempRepo::new();
    repo.write(DOC_REFS_LIST, "docs/guide.md src/gone.rs:1\n");
    repo.write(DOC, "See `src/gone.rs:1`.\n");
    repo.commit("freeze one broken reference");

    repo.git(&["rm", "-q", DOC_REFS_LIST]);
    let hits = repo.staged_hits();
    assert!(
        hits.iter()
            .any(|v| v.path == DOC_REFS_LIST && v.message.contains("may not be deleted")),
        "{hits:?}"
    );
}

#[test]
fn core_files_are_checked_only_by_full_path() {
    let repo = TempRepo::new();
    repo.write("core/src/a.rs", "fn core() {}\n");
    repo.write("core/AGENTS.md", "See `gone.rs:9`.\n");
    repo.write(DOC, "See `a.rs:2` and `core/src/a.rs:1`.\n");
    repo.stage();
    assert_eq!(repo.repo_hits(), Vec::new());
    repo.write(DOC, "See `core/src/a.rs:5`.\n");
    assert_eq!(repo.repo_hits().len(), 1);
}
