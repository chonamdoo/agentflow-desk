#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use af_adr_lint::diff::DiffSource;
use af_adr_lint::rules::{
    PROVIDER_NAMES_LIST, PROVIDER_NAMES_RULE, PROVIDER_REGISTRY_SOURCE, check_provider_names_repo,
};
use af_adr_lint::{LintConfig, Violation, run_lint};

const SHARED: &str = "server-rs/crates/af-desk-server/src/routes.rs";
const ADAPTER: &str = "server-rs/crates/af-desk-server/src/providers/foo.rs";
const WEB: &str = "app/apps/web/src/picker.ts";
const ONE_BRANCH: &str = "pub fn f(id: &str) -> bool {\n    id == \"foo\"\n}\n";
const TWO_BRANCHES: &str =
    "pub fn f(id: &str) -> bool {\n    id == \"foo\" || id == \"foo-code\"\n}\n";
const NO_BRANCH: &str = "pub fn f(resumable: bool) -> bool {\n    resumable\n}\n";

struct TempRepo(PathBuf);

impl TempRepo {
    fn new(label: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("provider-names-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        let repo = Self(path);
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.email", "t@example.com"]);
        repo.git(&["config", "user.name", "t"]);
        repo.write(
            PROVIDER_REGISTRY_SOURCE,
            "provider_registry! {\n    Foo => ProviderRegistration {\n        id: \"foo\",\n        aliases: &[\"foo-code\"],\n    },\n}\n",
        );
        repo.write(SHARED, ONE_BRANCH);
        repo.write(ADAPTER, TWO_BRANCHES);
        repo.write(WEB, "export const a = 1;\n");
        repo.write(PROVIDER_NAMES_LIST, &format!("{SHARED} 1\n"));
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "base"]);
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

    fn staged(&self, edits: &[(&str, &str)]) -> Vec<String> {
        for (path, content) in edits {
            self.write(path, content);
        }
        self.git(&["add", "-A"]);
        let found = self.lint(Some(DiffSource::Staged), false);
        assert_eq!(found, self.lint_state(), "staged and repo checks disagree");
        self.git(&["commit", "-q", "--allow-empty", "-m", "next"]);
        found
    }

    fn lint_state(&self) -> Vec<String> {
        let mut violations: Vec<Violation> = Vec::new();
        check_provider_names_repo(&self.0, &mut violations);
        paths(violations)
    }

    fn lint(&self, diff_source: Option<DiffSource>, check_repo_guards: bool) -> Vec<String> {
        let config = LintConfig {
            repo_root: self.0.clone(),
            diff_source,
            check_manifests: false,
            check_design_tokens: false,
            check_repo_guards,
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
        paths(run_lint(&config).expect("lint run"))
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn paths(violations: Vec<Violation>) -> Vec<String> {
    violations
        .into_iter()
        .filter(|v| v.rule == PROVIDER_NAMES_RULE)
        .map(|v| v.path)
        .collect()
}

#[test]
fn a_new_name_branch_fails_outside_an_adapter_and_passes_inside_one() {
    let repo = TempRepo::new("branch");
    let three = TWO_BRANCHES.replace("||", "|| id == \"foo\" ||");
    assert_eq!(repo.staged(&[(ADAPTER, &three)]), Vec::<String>::new());
    assert_eq!(repo.staged(&[(SHARED, TWO_BRANCHES)]), [SHARED]);
    assert_eq!(
        repo.staged(&[
            (SHARED, ONE_BRANCH),
            (WEB, "export const a = (id: string) => id === 'foo';\n")
        ]),
        [WEB]
    );
}

#[test]
fn removing_a_branch_requires_the_list_to_shrink_with_it() {
    let repo = TempRepo::new("shrink");
    assert_eq!(repo.staged(&[(SHARED, NO_BRANCH)]), [PROVIDER_NAMES_LIST]);
    assert_eq!(
        repo.staged(&[(PROVIDER_NAMES_LIST, "")]),
        Vec::<String>::new()
    );
}

#[test]
fn repo_guards_run_the_same_check() {
    let repo = TempRepo::new("guards");
    repo.write(SHARED, TWO_BRANCHES);
    assert_eq!(repo.lint(None, true), [SHARED]);
}

#[test]
fn a_provider_added_to_the_registry_is_covered_without_changing_the_rule() {
    let repo = TempRepo::new("new-provider");
    let branch = "export const a = (id: string) => id === 'bar';\n";
    assert_eq!(repo.staged(&[(WEB, branch)]), Vec::<String>::new());
    assert_eq!(
        repo.staged(&[(
            PROVIDER_REGISTRY_SOURCE,
            "provider_registry! {\n    Foo => ProviderRegistration {\n        id: \"foo\",\n        aliases: &[\"foo-code\"],\n    },\n    Bar => ProviderRegistration {\n        id: \"bar\",\n        aliases: &[],\n    },\n}\n",
        )]),
        [WEB]
    );
}

#[test]
fn new_file_with_only_alias_or_variant_is_caught_even_when_aliases_span_lines() {
    let repo = TempRepo::new("alias-only");
    let alias_file = "server-rs/crates/af-desk-server/src/alias_only.rs";
    let variant_file = "server-rs/crates/af-desk-server/src/variant_only.rs";
    assert_eq!(
        repo.staged(&[(
            PROVIDER_REGISTRY_SOURCE,
            "provider_registry! {\n    Foo => ProviderRegistration {\n        id: \"foo\",\n        aliases: &[\"foo-code\"],\n    },\n    AgyVariant => ProviderRegistration {\n        id: \"agy\",\n        aliases: &[\n            \"antigravity\",\n        ],\n    },\n}\n",
        )]),
        Vec::<String>::new()
    );
    assert_eq!(
        repo.staged(&[(
            alias_file,
            "pub fn f(id: &str) -> bool {\n    id == \"antigravity\"\n}\n",
        )]),
        [alias_file]
    );
    assert_eq!(
        repo.staged(&[
            (alias_file, NO_BRANCH),
            (
                variant_file,
                "pub fn g(p: P) -> bool {\n    p == P::AgyVariant\n}\n",
            ),
        ]),
        [variant_file]
    );
}
