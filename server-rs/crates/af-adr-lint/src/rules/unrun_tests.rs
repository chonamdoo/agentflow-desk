use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::Violation;
use crate::diff::{FileDiff, FileStatus};

pub const UNRUN_TESTS_RULE: &str = "unrun-tests-shrink-only";
pub const UNRUN_TESTS_LIST: &str = "tools/ci-unrun-tests-pending.txt";
pub const CI_SCRIPT: &str = "tools/check-adr-ci.sh";
pub const UNRUN_TESTS_RULE_SOURCE: &str = "server-rs/crates/af-adr-lint/src/rules/unrun_tests.rs";
pub const UNRUN_TESTS_BOOTSTRAP_LINES: usize = 215;

const SERVER_MANIFEST: &str = "server-rs/Cargo.toml";
const SERVER_CRATES_DIR: &str = "server-rs/crates";
const GPUI_MANIFEST: &str = "experiments/desk-gpui/Cargo.toml";
const GPUI_CRATE_DIRS: [&str; 1] = ["experiments/desk-gpui/crates/desk-protocol"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetKind {
    Integration(String),
    Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestTarget {
    pub manifest: String,
    pub package: String,
    pub kind: TargetKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunScope {
    All,
    Flags(Vec<String>),
    LibFiltered,
    Test(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiRun {
    pub manifest: String,
    pub package: String,
    pub scope: RunScope,
}

pub fn parse_ci_runs(ssot: &str) -> Vec<CiRun> {
    ssot.lines()
        .filter_map(|line| line.strip_prefix("TEST|"))
        .filter_map(|rest| {
            let mut parts = rest.splitn(3, '|');
            let manifest = parts.next()?;
            let package = parts.next()?;
            let scope = parts.next()?;
            let scope = match scope {
                "all" => RunScope::All,
                "lib-filtered" => RunScope::LibFiltered,
                other => {
                    if let Some(name) = other.strip_prefix("test:") {
                        RunScope::Test(name.to_string())
                    } else if let Some(flags) = other.strip_prefix("flags:") {
                        RunScope::Flags(flags.split('+').map(str::to_string).collect())
                    } else {
                        return None;
                    }
                }
            };
            Some(CiRun {
                manifest: manifest.to_string(),
                package: package.to_string(),
                scope,
            })
        })
        .collect()
}

pub fn target_is_run(runs: &[CiRun], target: &TestTarget) -> bool {
    runs.iter()
        .filter(|run| run.manifest == target.manifest && run.package == target.package)
        .any(|run| match (&run.scope, &target.kind) {
            (RunScope::All, _) => true,
            (RunScope::LibFiltered, _) => false,
            (RunScope::Test(name), TargetKind::Integration(target_name)) => name == target_name,
            (RunScope::Test(_), TargetKind::Unit) => false,
            (RunScope::Flags(flags), TargetKind::Unit) => {
                flags.iter().any(|f| f == "--lib" || f == "--bins")
            }
            (RunScope::Flags(flags), TargetKind::Integration(_)) => {
                flags.iter().any(|f| f == "--tests")
            }
        })
}

fn touches_pending_list(file_diff: &FileDiff) -> bool {
    [&file_diff.old_path, &file_diff.new_path]
        .into_iter()
        .any(|path| path.as_deref() == Some(UNRUN_TESTS_LIST))
}

fn introduces_rule(file_diffs: &[FileDiff]) -> bool {
    file_diffs.iter().any(|file_diff| {
        file_diff.status == FileStatus::Added
            && file_diff.new_path.as_deref() == Some(UNRUN_TESTS_RULE_SOURCE)
    })
}

fn list_violation(line: usize, message: String) -> Violation {
    Violation {
        rule: UNRUN_TESTS_RULE,
        path: UNRUN_TESTS_LIST.to_string(),
        line,
        message,
    }
}

pub fn check_unrun_tests_list_diff(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    let bootstrap = introduces_rule(file_diffs);
    for file_diff in file_diffs.iter().filter(|diff| touches_pending_list(diff)) {
        if file_diff.is_binary {
            violations.push(list_violation(
                1,
                "the unrun-tests pending list changed as a binary diff; it must stay a reviewable text file that only shrinks (ADR-0029 §3)".to_string(),
            ));
            continue;
        }
        match file_diff.status {
            FileStatus::Deleted => violations.push(list_violation(
                1,
                "the unrun-tests pending list may not be deleted; remove only the lines of test targets a CI stage now runs (ADR-0029 §3)".to_string(),
            )),
            FileStatus::Renamed => violations.push(list_violation(
                1,
                "the unrun-tests pending list may not be renamed or replaced by a rename (ADR-0029 §3)".to_string(),
            )),
            FileStatus::Added if !bootstrap => violations.push(list_violation(
                1,
                format!(
                    "the unrun-tests pending list may be created only together with {UNRUN_TESTS_RULE_SOURCE}; recreating it later would let it grow (ADR-0029 §3)"
                ),
            )),
            FileStatus::Added => {
                if let Some((line, _)) = file_diff.added_lines().get(UNRUN_TESTS_BOOTSTRAP_LINES) {
                    violations.push(list_violation(
                        *line,
                        format!(
                            "the unrun-tests pending list may be created with at most {UNRUN_TESTS_BOOTSTRAP_LINES} lines; wire the test target into a CI stage in {CI_SCRIPT} instead (ADR-0029 §3)"
                        ),
                    ));
                }
            }
            FileStatus::Modified => {
                for (line, text) in file_diff.added_lines() {
                    violations.push(list_violation(
                        line,
                        format!(
                            "added line `{text}` grows the unrun-tests pending list; it may only shrink, so wire the test target into a CI stage in {CI_SCRIPT} instead (ADR-0029 §3)"
                        ),
                    ));
                }
            }
        }
    }
}

pub fn target_id(crate_dir: &str, kind: &TargetKind, entry: &str) -> String {
    match kind {
        TargetKind::Unit => format!("{crate_dir}#unit"),
        TargetKind::Integration(_) => format!("{crate_dir}/tests/{entry}"),
    }
}

pub fn check_unrun_tests_state(
    targets: &BTreeMap<String, TestTarget>,
    runs: &[CiRun],
    list: Option<&str>,
    violations: &mut Vec<Violation>,
) {
    let Some(list) = list else {
        violations.push(list_violation(
            1,
            "the unrun-tests pending list is missing; it may not be deleted, only emptied line by line as CI stages run the targets (ADR-0029 §3)".to_string(),
        ));
        return;
    };

    let mut listed = BTreeSet::new();
    for (index, raw) in list.lines().enumerate() {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        listed.insert(id);
        match targets.get(id) {
            None => violations.push(list_violation(
                index + 1,
                format!(
                    "listed test target `{id}` no longer exists; remove its line from the unrun-tests pending list (ADR-0029 §3)"
                ),
            )),
            Some(target) if target_is_run(runs, target) => violations.push(list_violation(
                index + 1,
                format!(
                    "listed test target `{id}` is now run by a CI stage in {CI_SCRIPT}; remove its line from the unrun-tests pending list (ADR-0029 §3)"
                ),
            )),
            Some(_) => {}
        }
    }

    for (id, target) in targets {
        if !listed.contains(id.as_str()) && !target_is_run(runs, target) {
            violations.push(Violation {
                rule: UNRUN_TESTS_RULE,
                path: id.clone(),
                line: 1,
                message: format!(
                    "test target `{id}` is neither run by a CI stage in {CI_SCRIPT} nor listed in {UNRUN_TESTS_LIST}; wire it into a CI stage (the list may only shrink) (ADR-0029 §3)"
                ),
            });
        }
    }
}

fn file_has_test_marker(path: &Path) -> bool {
    fs::read_to_string(path)
        .map(|src| src.contains("#[cfg(test)]") || src.contains("#[test]"))
        .unwrap_or(false)
}

fn tree_has_test_marker(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        if path.is_dir() {
            tree_has_test_marker(&path)
        } else {
            path.extension().is_some_and(|ext| ext == "rs") && file_has_test_marker(&path)
        }
    })
}

fn collect_crate_targets(
    repo_root: &Path,
    manifest: &str,
    crate_dir: &str,
    targets: &mut BTreeMap<String, TestTarget>,
) {
    let Some(package) = crate_dir.rsplit('/').next() else {
        return;
    };
    let crate_path = repo_root.join(crate_dir);
    if !crate_path.join("Cargo.toml").is_file() {
        return;
    }
    if tree_has_test_marker(&crate_path.join("src")) {
        let kind = TargetKind::Unit;
        targets.insert(
            target_id(crate_dir, &kind, ""),
            TestTarget {
                manifest: manifest.to_string(),
                package: package.to_string(),
                kind,
            },
        );
    }
    let Ok(entries) = fs::read_dir(crate_path.join("tests")) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let (stem, entry_name) = if path.is_file() && name.ends_with(".rs") {
            (name.trim_end_matches(".rs").to_string(), name.clone())
        } else if path.is_dir() && path.join("main.rs").is_file() {
            (name.clone(), format!("{name}/main.rs"))
        } else {
            continue;
        };
        let kind = TargetKind::Integration(stem);
        targets.insert(
            target_id(crate_dir, &kind, &entry_name),
            TestTarget {
                manifest: manifest.to_string(),
                package: package.to_string(),
                kind,
            },
        );
    }
}

pub fn enumerate_test_targets(repo_root: &Path) -> BTreeMap<String, TestTarget> {
    let mut targets = BTreeMap::new();
    if let Ok(entries) = fs::read_dir(repo_root.join(SERVER_CRATES_DIR)) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                let crate_dir = format!("{SERVER_CRATES_DIR}/{name}");
                collect_crate_targets(repo_root, SERVER_MANIFEST, &crate_dir, &mut targets);
            }
        }
    }
    for crate_dir in GPUI_CRATE_DIRS {
        collect_crate_targets(repo_root, GPUI_MANIFEST, crate_dir, &mut targets);
    }
    targets
}

pub fn check_unrun_tests_repo(repo_root: &Path, violations: &mut Vec<Violation>) {
    let script = repo_root.join(CI_SCRIPT);
    if !script.is_file() || !repo_root.join(SERVER_MANIFEST).is_file() {
        return;
    }
    let output = Command::new("bash")
        .arg(&script)
        .arg("--print-ssot")
        .current_dir(repo_root)
        .output();
    let ssot = match output {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
        Ok(out) => {
            violations.push(list_violation(
                1,
                format!(
                    "{CI_SCRIPT} --print-ssot failed ({}); the CI-run test set cannot be derived: {}",
                    out.status,
                    String::from_utf8_lossy(&out.stderr).trim()
                ),
            ));
            return;
        }
        Err(err) => {
            violations.push(list_violation(
                1,
                format!("could not run bash {CI_SCRIPT} --print-ssot: {err}"),
            ));
            return;
        }
    };
    let runs = parse_ci_runs(&ssot);
    let list = fs::read_to_string(repo_root.join(UNRUN_TESTS_LIST)).ok();
    check_unrun_tests_state(
        &enumerate_test_targets(repo_root),
        &runs,
        list.as_deref(),
        violations,
    );
}

#[cfg(test)]
mod tests {
    use super::{
        CiRun, RunScope, TargetKind, TestTarget, UNRUN_TESTS_BOOTSTRAP_LINES, UNRUN_TESTS_LIST,
        UNRUN_TESTS_RULE, UNRUN_TESTS_RULE_SOURCE, check_unrun_tests_state, parse_ci_runs,
        target_is_run,
    };
    use crate::{Violation, lint_diff_text};
    use std::collections::BTreeMap;

    const CRATE: &str = "server-rs/crates/af-x";

    fn integration(name: &str) -> (String, TestTarget) {
        (
            format!("{CRATE}/tests/{name}.rs"),
            TestTarget {
                manifest: "server-rs/Cargo.toml".to_string(),
                package: "af-x".to_string(),
                kind: TargetKind::Integration(name.to_string()),
            },
        )
    }

    fn unit() -> (String, TestTarget) {
        (
            format!("{CRATE}#unit"),
            TestTarget {
                manifest: "server-rs/Cargo.toml".to_string(),
                package: "af-x".to_string(),
                kind: TargetKind::Unit,
            },
        )
    }

    fn run(scope: RunScope) -> CiRun {
        CiRun {
            manifest: "server-rs/Cargo.toml".to_string(),
            package: "af-x".to_string(),
            scope,
        }
    }

    fn state_hits(
        targets: Vec<(String, TestTarget)>,
        runs: &[CiRun],
        list: Option<&str>,
    ) -> Vec<Violation> {
        let targets: BTreeMap<_, _> = targets.into_iter().collect();
        let mut violations = Vec::new();
        check_unrun_tests_state(&targets, runs, list, &mut violations);
        violations
    }

    fn diff_hits(diff: &str) -> Vec<usize> {
        lint_diff_text(diff, false)
            .into_iter()
            .filter(|v| v.rule == UNRUN_TESTS_RULE)
            .map(|v| v.line)
            .collect()
    }

    fn modified_diff(body: &str) -> String {
        format!(
            "diff --git a/{UNRUN_TESTS_LIST} b/{UNRUN_TESTS_LIST}\nindex 1111111..2222222 100644\n--- a/{UNRUN_TESTS_LIST}\n+++ b/{UNRUN_TESTS_LIST}\n{body}"
        )
    }

    #[test]
    fn a_target_neither_run_nor_listed_is_a_violation() {
        let hits = state_hits(
            vec![integration("alpha"), integration("beta")],
            &[run(RunScope::Test("alpha".to_string()))],
            Some(""),
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rule, UNRUN_TESTS_RULE);
        assert!(hits[0].path.ends_with("tests/beta.rs"));
        assert!(hits[0].message.contains("neither run by a CI stage"));
    }

    #[test]
    fn a_listed_target_that_ci_runs_is_stale() {
        let (id, _) = integration("alpha");
        let hits = state_hits(
            vec![integration("alpha")],
            &[run(RunScope::Test("alpha".to_string()))],
            Some(&format!("{id}\n")),
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 1);
        assert!(hits[0].message.contains("is now run by a CI stage"));
    }

    #[test]
    fn a_listed_target_that_no_longer_exists_is_stale() {
        let hits = state_hits(vec![], &[], Some("server-rs/crates/af-x/tests/gone.rs\n"));
        assert_eq!(hits.len(), 1);
        assert!(hits[0].message.contains("no longer exists"));
    }

    #[test]
    fn a_missing_list_is_a_violation() {
        let hits = state_hits(vec![], &[], None);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].message.contains("is missing"));
    }

    #[test]
    fn listed_unrun_targets_and_ci_run_targets_pass() {
        let (listed, _) = integration("beta");
        let hits = state_hits(
            vec![integration("alpha"), integration("beta"), unit()],
            &[
                run(RunScope::Test("alpha".to_string())),
                run(RunScope::Flags(vec!["--lib".to_string()])),
            ],
            Some(&format!("{listed}\n")),
        );
        assert!(hits.is_empty());
    }

    #[test]
    fn growing_the_list_is_a_violation() {
        let diff = modified_diff("@@ -1,1 +1,2 @@\n a.rs\n+b.rs\n");
        assert_eq!(diff_hits(&diff), vec![2]);
    }

    #[test]
    fn deleting_the_list_is_a_violation() {
        let diff = format!(
            "diff --git a/{UNRUN_TESTS_LIST} b/{UNRUN_TESTS_LIST}\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/{UNRUN_TESTS_LIST}\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-a.rs\n"
        );
        assert_eq!(diff_hits(&diff), vec![1]);
    }

    #[test]
    fn recreating_the_list_without_the_rule_is_a_violation() {
        let diff = format!(
            "diff --git a/{UNRUN_TESTS_LIST} b/{UNRUN_TESTS_LIST}\nnew file mode 100644\n--- /dev/null\n+++ b/{UNRUN_TESTS_LIST}\n@@ -0,0 +1,1 @@\n+a.rs\n"
        );
        assert_eq!(diff_hits(&diff), vec![1]);
        let with_rule = format!(
            "diff --git a/{UNRUN_TESTS_RULE_SOURCE} b/{UNRUN_TESTS_RULE_SOURCE}\nnew file mode 100644\n--- /dev/null\n+++ b/{UNRUN_TESTS_RULE_SOURCE}\n@@ -0,0 +1,1 @@\n+x\n{diff}"
        );
        assert!(diff_hits(&with_rule).is_empty());
    }

    #[test]
    fn creating_the_list_with_the_rule_is_capped_at_the_bootstrap_size() {
        let create = |lines: usize| {
            let mut diff = format!(
                "diff --git a/{UNRUN_TESTS_RULE_SOURCE} b/{UNRUN_TESTS_RULE_SOURCE}\nnew file mode 100644\n--- /dev/null\n+++ b/{UNRUN_TESTS_RULE_SOURCE}\n@@ -0,0 +1,1 @@\n+x\ndiff --git a/{UNRUN_TESTS_LIST} b/{UNRUN_TESTS_LIST}\nnew file mode 100644\n--- /dev/null\n+++ b/{UNRUN_TESTS_LIST}\n@@ -0,0 +1,{lines} @@\n"
            );
            for index in 0..lines {
                diff.push_str(&format!("+t{index}.rs\n"));
            }
            diff
        };
        assert!(diff_hits(&create(UNRUN_TESTS_BOOTSTRAP_LINES)).is_empty());
        assert_eq!(
            diff_hits(&create(UNRUN_TESTS_BOOTSTRAP_LINES + 1)),
            vec![UNRUN_TESTS_BOOTSTRAP_LINES + 1]
        );
    }

    #[test]
    fn shrinking_the_list_is_allowed() {
        let diff = modified_diff("@@ -1,3 +1,1 @@\n a.rs\n-b.rs\n-c.rs\n");
        assert!(diff_hits(&diff).is_empty());
    }

    #[test]
    fn scope_decides_which_targets_ci_runs() {
        let (_, alpha) = integration("alpha");
        let (_, unit_target) = unit();
        let lib_bins = [run(RunScope::Flags(vec![
            "--lib".to_string(),
            "--bins".to_string(),
        ]))];
        assert!(target_is_run(&lib_bins, &unit_target));
        assert!(!target_is_run(&lib_bins, &alpha));
        let filtered = [run(RunScope::LibFiltered)];
        assert!(!target_is_run(&filtered, &unit_target));
        assert!(target_is_run(&[run(RunScope::All)], &alpha));
        assert!(!target_is_run(
            &[run(RunScope::Test("beta".to_string()))],
            &alpha
        ));
    }

    #[test]
    fn parses_test_declarations_from_the_ssot() {
        let ssot = "STAGE|1|x|run_stage_1|t|m\nTEST|server-rs/Cargo.toml|af-x|all\nTEST|server-rs/Cargo.toml|af-x|test:alpha\nTEST|server-rs/Cargo.toml|af-x|flags:--lib+--bins\nTEST|server-rs/Cargo.toml|af-x|lib-filtered\nTEST|bad\n";
        let runs = parse_ci_runs(ssot);
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[1].scope, RunScope::Test("alpha".to_string()));
        assert_eq!(
            runs[2].scope,
            RunScope::Flags(vec!["--lib".to_string(), "--bins".to_string()])
        );
        assert_eq!(runs[3].scope, RunScope::LibFiltered);
    }
}
