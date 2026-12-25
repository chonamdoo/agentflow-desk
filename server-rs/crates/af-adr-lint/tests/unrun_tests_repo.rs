#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::diff::DiffSource;
use af_adr_lint::rules::check_unrun_tests_repo;
use af_adr_lint::{LintConfig, Violation, run_lint};

const RULE: &str = "unrun-tests-shrink-only";
const LIST: &str = "tools/ci-unrun-tests-pending.txt";
const SCRIPT: &str = "tools/check-adr-ci.sh";

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempRepo(PathBuf);

impl TempRepo {
    fn new() -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("wp14-unrun-tests-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        let repo = Self(path);
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.email", "t@example.com"]);
        repo.git(&["config", "user.name", "t"]);
        repo.write(
            "server-rs/Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/af-x\"]\n",
        );
        repo.write(
            "server-rs/crates/af-x/Cargo.toml",
            "[package]\nname = \"af-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        repo.write("server-rs/crates/af-x/src/lib.rs", "pub fn x() {}\n");
        repo.write(
            "server-rs/crates/af-x/tests/alpha.rs",
            "#[test]\nfn a() {}\n",
        );
        repo.write(
            SCRIPT,
            "#!/bin/sh\necho 'TEST|server-rs/Cargo.toml|af-x|flags:--test+alpha'\n",
        );
        repo.write(LIST, "");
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

    fn lint(&self, config: impl FnOnce(&mut LintConfig)) -> Vec<Violation> {
        let mut cfg = LintConfig {
            repo_root: self.0.clone(),
            diff_source: None,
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
        config(&mut cfg);
        run_lint(&cfg)
            .expect("lint run")
            .into_iter()
            .filter(|v| v.rule == RULE)
            .collect()
    }

    fn pending_zero(&self) -> Vec<Violation> {
        self.lint(|cfg| cfg.check_pending_zero = true)
    }

    fn staged(&self) -> Vec<Violation> {
        self.git(&["add", "-A"]);
        self.lint(|cfg| cfg.diff_source = Some(DiffSource::Staged))
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_test_target_in_the_repo_is_run_by_ci_or_listed() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut violations = Vec::new();
    check_unrun_tests_repo(&repo_root, &mut violations);
    let rendered: Vec<String> = violations.iter().map(ToString::to_string).collect();
    assert!(rendered.is_empty(), "{}", rendered.join("\n"));
}

#[test]
fn a_consistent_temp_repo_passes_every_entry_point() {
    let repo = TempRepo::new();
    assert!(repo.pending_zero().is_empty());
    assert!(repo.staged().is_empty());
    assert!(repo.lint(|cfg| cfg.check_repo_guards = true).is_empty());
}

#[test]
fn a_new_unlisted_unrun_test_file_fails_every_entry_point() {
    let repo = TempRepo::new();
    repo.write("server-rs/crates/af-x/tests/new.rs", "#[test]\nfn n() {}\n");
    let expect = |hits: Vec<Violation>| {
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].message.contains("tests/new.rs"));
    };
    expect(repo.pending_zero());
    expect(repo.staged());
    expect(repo.lint(|cfg| cfg.check_repo_guards = true));
}

#[test]
fn a_listed_test_file_is_accepted_and_a_stale_line_fails() {
    let repo = TempRepo::new();
    repo.write("server-rs/crates/af-x/tests/new.rs", "#[test]\nfn n() {}\n");
    repo.write(LIST, "server-rs/crates/af-x/tests/new.rs\n");
    assert!(repo.pending_zero().is_empty());
    repo.write(
        LIST,
        "server-rs/crates/af-x/tests/new.rs\nserver-rs/crates/af-x/tests/alpha.rs\n",
    );
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].message.contains("is now run by a CI stage"));
}

#[test]
fn a_failing_print_ssot_fails_closed() {
    let repo = TempRepo::new();
    repo.write(SCRIPT, "#!/bin/sh\necho boom >&2\nexit 3\n");
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].message.contains("--print-ssot failed"));
}

#[test]
fn an_empty_or_malformed_ci_declaration_fails_closed() {
    let repo = TempRepo::new();
    repo.write(SCRIPT, "#!/bin/sh\necho 'STAGE|1|x'\n");
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].message.contains("declared no TEST runs"));
    repo.write(
        SCRIPT,
        "#!/bin/sh\necho 'TEST|server-rs/Cargo.toml|af-x|all'\necho 'TEST|server-rs/Cargo.toml|af-x|flags:--test+alpha'\n",
    );
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].message.contains("malformed TEST declaration"));
}

#[test]
fn a_missing_list_fails_closed() {
    let repo = TempRepo::new();
    fs::remove_file(repo.0.join(LIST)).expect("remove list");
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].message.contains("list is missing"));
}

#[test]
fn a_missing_script_or_manifest_fails_closed() {
    let repo = TempRepo::new();
    fs::remove_file(repo.0.join(SCRIPT)).expect("remove script");
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].message.contains("is missing"));

    let repo = TempRepo::new();
    fs::remove_file(repo.0.join("server-rs/Cargo.toml")).expect("remove manifest");
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].message.contains("server-rs/Cargo.toml is missing"));
}

#[test]
fn a_relative_repo_root_is_resolved_before_running_the_script() {
    let repo = TempRepo::new();
    let cwd = std::env::current_dir().expect("cwd");
    let relative = pathdiff(&repo.0, &cwd);
    let mut violations = Vec::new();
    check_unrun_tests_repo(&relative, &mut violations);
    assert!(violations.is_empty(), "{violations:?}");
}

#[test]
fn a_target_behind_required_features_that_are_off_must_be_listed() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/Cargo.toml",
        "[package]\nname = \"af-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\ngated = []\n\n[[test]]\nname = \"alpha\"\nrequired-features = [\"gated\"]\n",
    );
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].message.contains("tests/alpha.rs"));
}

#[test]
fn a_lib_with_only_a_string_literal_test_marker_has_no_unit_target() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/src/lib.rs",
        "pub const S: &str = \"#[cfg(test)]\";\n",
    );
    assert!(repo.pending_zero().is_empty());
    repo.write(
        "server-rs/crates/af-x/src/lib.rs",
        "#[cfg(test)]\nmod tests {}\n",
    );
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].message.contains("af-x#lib"));
}

fn pathdiff(target: &Path, base: &Path) -> PathBuf {
    let target = fs::canonicalize(target).expect("canon target");
    let base = fs::canonicalize(base).expect("canon base");
    let mut common = 0;
    let t: Vec<_> = target.components().collect();
    let b: Vec<_> = base.components().collect();
    while common < t.len() && common < b.len() && t[common] == b[common] {
        common += 1;
    }
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for component in &t[common..] {
        out.push(component);
    }
    out
}

#[test]
fn a_test_target_with_test_false_in_the_manifest_must_be_listed() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/Cargo.toml",
        "[package]\nname = \"af-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[[test]]\nname = \"alpha\"\ntest = false\n",
    );
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].message.contains("tests/alpha.rs"));
}

#[test]
fn autotests_false_catches_plain_orphan_test_file() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/Cargo.toml",
        "[package]\nname = \"af-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\nautotests = false\n\n[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/suite/all.rs",
        "#[path = \"../alpha.rs\"]\nmod alpha;\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/new_orphan.rs",
        "#[test]\nfn orphan() {}\n",
    );
    repo.write(
        SCRIPT,
        "#!/bin/sh\necho 'TEST|server-rs/Cargo.toml|af-x|flags:--test+all'\n",
    );
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].rule, RULE);
    assert!(hits[0].path.ends_with("tests/new_orphan.rs"));
    assert!(hits[0].message.contains("autotests = false"));
}

#[test]
fn autotests_false_catches_exact_reexec_orphan_test_file() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/Cargo.toml",
        "[package]\nname = \"af-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\nautotests = false\n\n[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/suite/all.rs",
        "#[path = \"../alpha.rs\"]\nmod alpha;\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/exact_orphan.rs",
        "#[test]\nfn self_exec() { let _ = [\"--exact\", \"self_exec\"]; }\n",
    );
    repo.write(
        SCRIPT,
        "#!/bin/sh\necho 'TEST|server-rs/Cargo.toml|af-x|flags:--test+all'\n",
    );
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].rule, RULE);
    assert!(hits[0].path.ends_with("tests/exact_orphan.rs"));
    assert!(hits[0].message.contains("autotests = false"));
}

#[test]
fn autotests_false_allows_file_included_in_ci_run_suite_all() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/Cargo.toml",
        "[package]\nname = \"af-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\nautotests = false\n\n[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/suite/all.rs",
        "#[path = \"../alpha.rs\"]\nmod alpha;\n#[path = \"../beta.rs\"]\nmod beta;\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/beta.rs",
        "#[test]\nfn included() {}\n",
    );
    repo.write(
        SCRIPT,
        "#!/bin/sh\necho 'TEST|server-rs/Cargo.toml|af-x|flags:--test+all'\n",
    );
    let hits = repo.pending_zero();
    assert!(hits.is_empty(), "{hits:?}");
}

#[test]
fn autotests_false_does_not_cover_cfg_or_cfg_attr_gated_mods() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/Cargo.toml",
        "[package]\nname = \"af-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\nautotests = false\n\n[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/suite/all.rs",
        concat!(
            "#[path = \"../alpha.rs\"]\nmod alpha;\n",
            "#[cfg(any())]\n#[path = \"../disabled.rs\"]\nmod disabled;\n",
            "#[cfg(feature = \"extra\")]\n#[path = \"../gated.rs\"]\nmod gated;\n",
            "#[cfg_attr(all(), path = \"../attr_gated.rs\")]\nmod attr_gated;\n",
        ),
    );
    repo.write(
        "server-rs/crates/af-x/tests/disabled.rs",
        "#[test]\nfn d() {}\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/gated.rs",
        "#[test]\nfn g() {}\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/attr_gated.rs",
        "#[test]\nfn a() {}\n",
    );
    repo.write(
        SCRIPT,
        "#!/bin/sh\necho 'TEST|server-rs/Cargo.toml|af-x|flags:--test+all'\n",
    );
    let hits = repo.pending_zero();
    let paths: Vec<&str> = hits.iter().map(|v| v.path.as_str()).collect();
    assert_eq!(hits.len(), 3, "{hits:?}");
    assert!(paths.iter().any(|p| p.ends_with("tests/disabled.rs")));
    assert!(paths.iter().any(|p| p.ends_with("tests/gated.rs")));
    assert!(paths.iter().any(|p| p.ends_with("tests/attr_gated.rs")));
}

#[test]
fn autotests_false_catches_orphan_main_whose_test_is_in_child_mod() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/Cargo.toml",
        "[package]\nname = \"af-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\nautotests = false\n\n[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/suite/all.rs",
        "#[path = \"../alpha.rs\"]\nmod alpha;\n",
    );
    repo.write("server-rs/crates/af-x/tests/sub/main.rs", "mod cases;\n");
    repo.write(
        "server-rs/crates/af-x/tests/sub/cases.rs",
        "#[test]\nfn nested() {}\n",
    );
    repo.write(
        SCRIPT,
        "#!/bin/sh\necho 'TEST|server-rs/Cargo.toml|af-x|flags:--test+all'\n",
    );
    let hits = repo.pending_zero();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].rule, RULE);
    assert!(hits[0].path.ends_with("tests/sub/main.rs"));
}

#[test]
fn autotests_false_does_not_cover_file_included_only_by_unrun_target() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/Cargo.toml",
        "[package]\nname = \"af-x\"\nversion = \"0.1.0\"\nedition = \"2024\"\nautotests = false\n\n[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\ntest = false\n",
    );
    repo.write(
        "server-rs/crates/af-x/tests/suite/all.rs",
        "#[path = \"../alpha.rs\"]\nmod alpha;\n",
    );
    repo.write(
        SCRIPT,
        "#!/bin/sh\necho 'TEST|server-rs/Cargo.toml|af-x|flags:--test+all'\n",
    );
    let hits = repo.pending_zero();
    let paths: Vec<&str> = hits.iter().map(|v| v.path.as_str()).collect();
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(paths.iter().any(|p| p.ends_with("tests/suite/all.rs")));
    assert!(paths.iter().any(|p| p.ends_with("tests/alpha.rs")));
}
