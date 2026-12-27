use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::Violation;
use crate::diff::{FileDiff, FileStatus};
use crate::lexer::{Language, lex_source};

pub const STANDALONE_TEST_RULE: &str = "server-standalone-test-shrink-only";
pub const NESTED_CARGO_TEST_RULE: &str = "server-nested-cargo-test-shrink-only";
pub const STANDALONE_TESTS_LIST: &str = "tools/server-standalone-tests-pending.txt";
pub const NESTED_CARGO_TESTS_LIST: &str = "tools/server-nested-cargo-tests-pending.txt";
pub const SERVER_TEST_TIME_RULE_SOURCE: &str =
    "server-rs/crates/af-adr-lint/src/rules/server_test_time.rs";
pub const DISABLE_ENV: &str = "AF_TEST_TIME_GUARD_OFF";
pub const UNSHIP_TRIGGER: &str = "remove server_test_time.rs, both pending lists, and the server-tests.sh slowest/target warning once Cargo/nextest removes per-binary test link overhead and both pending lists stay empty for 3 consecutive months";

const SERVER_CRATE_DIR: &str = "server-rs/crates/af-desk-server";
const SERVER_TESTS_DIR: &str = "server-rs/crates/af-desk-server/tests";
const SERVER_SUITE_ALL: &str = "server-rs/crates/af-desk-server/tests/suite/all.rs";
const SERVER_CARGO_TOML: &str = "server-rs/crates/af-desk-server/Cargo.toml";
const CRATES_ROOT: &str = "server-rs/crates";

fn is_disabled() -> bool {
    ["AF_TEST_TIME_GUARD_OFF", "AFDESK_B_OFF", "AF_B_OFF"]
        .into_iter()
        .any(|key| env::var(key).as_deref() == Ok("1"))
}

fn parse_entry(raw: &str) -> Option<(&str, &str)> {
    let trimmed = raw.trim();
    let (path, reason) = trimmed.split_once('\t')?;
    let path = path.trim();
    let reason = reason.trim();
    (!path.is_empty() && !reason.is_empty()).then_some((path, reason))
}

fn parse_list_paths(list: &str) -> BTreeSet<String> {
    list.lines()
        .filter_map(|raw| parse_entry(raw).map(|(path, _)| path.to_string()))
        .collect()
}

pub fn parse_suite_merged_names(suite_source: &str) -> BTreeSet<String> {
    let mut merged = BTreeSet::new();
    let mut pending_name: Option<String> = None;
    for raw in suite_source.lines() {
        let line = raw.trim();
        if line.is_empty() {
            pending_name = None;
            continue;
        }
        if let Some(inner) = line
            .strip_prefix("#[path = \"../")
            .and_then(|rest| rest.strip_suffix(".rs\"]"))
        {
            pending_name = if !inner.is_empty() && !inner.contains('/') {
                Some(inner.to_string())
            } else {
                None
            };
            continue;
        }
        if let Some(name) = line
            .strip_prefix("mod ")
            .and_then(|rest| rest.strip_suffix(';'))
        {
            if pending_name.as_deref() == Some(name) {
                merged.insert(name.to_string());
            }
            pending_name = None;
            continue;
        }
        pending_name = None;
    }
    merged
}

pub fn parse_feature_gated_tests(cargo_toml: &str) -> BTreeSet<String> {
    let mut gated = BTreeSet::new();
    let mut in_test = false;
    let mut name: Option<String> = None;
    let mut has_features = false;

    let flush =
        |name: &mut Option<String>, has_features: &mut bool, gated: &mut BTreeSet<String>| {
            if *has_features && let Some(test_name) = name.take() {
                gated.insert(test_name);
            } else {
                *name = None;
            }
            *has_features = false;
        };

    for raw in cargo_toml.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            if in_test {
                flush(&mut name, &mut has_features, &mut gated);
            }
            in_test = line == "[[test]]";
            continue;
        }
        if !in_test {
            continue;
        }
        if let Some(rest) = line.strip_prefix("name")
            && let Some(val) = rest.trim_start().strip_prefix('=')
            && let Some(quoted) = val.trim().strip_prefix('"')
            && let Some(end) = quoted.find('"')
        {
            name = Some(quoted[..end].to_string());
        } else if let Some(rest) = line.strip_prefix("required-features")
            && let Some(val) = rest.trim_start().strip_prefix('=')
        {
            let trimmed = val.trim();
            if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                has_features = inner.contains('"');
            }
        }
    }
    if in_test {
        flush(&mut name, &mut has_features, &mut gated);
    }
    gated
}

fn tail_ends_with_compact(source: &str, end_byte: usize, needle: &str) -> bool {
    let start = end_byte.saturating_sub(needle.len() + 64);
    let Some(slice) = source.get(start..end_byte) else {
        return false;
    };
    let compact: String = slice.chars().filter(|c| !c.is_whitespace()).collect();
    compact.ends_with(needle)
}

pub fn find_nested_cargo_line(source: &str) -> Option<usize> {
    let lexed = lex_source(Language::Rust, source);
    let mut cargo_env_line: Option<usize> = None;

    for lit in &lexed.strings {
        if lit.value == "cargo"
            && tail_ends_with_compact(&lexed.normalized_source, lit.start_byte, "Command::new(")
        {
            return Some(lit.start_line);
        }
        if lit.value == "CARGO" {
            if tail_ends_with_compact(&lexed.normalized_source, lit.start_byte, "env!(")
                || tail_ends_with_compact(&lexed.normalized_source, lit.start_byte, "option_env!(")
            {
                return Some(lit.start_line);
            }
            if cargo_env_line.is_none()
                && (tail_ends_with_compact(&lexed.normalized_source, lit.start_byte, "var(")
                    || tail_ends_with_compact(&lexed.normalized_source, lit.start_byte, "var_os("))
            {
                cargo_env_line = Some(lit.start_line);
            }
        }
    }

    if cargo_env_line.is_some() && lexed.code_no_strings.contains("Command::new(") {
        cargo_env_line
    } else {
        None
    }
}

fn collect_rs_under(dir: &Path, repo_root: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_rs_under(&path, repo_root, out);
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && let Ok(rel) = path.strip_prefix(repo_root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

pub fn scan_standalone_server_tests(repo_root: &Path) -> Result<BTreeSet<String>, String> {
    let tests_dir = repo_root.join(SERVER_TESTS_DIR);
    if !tests_dir.is_dir() {
        return Ok(BTreeSet::new());
    }
    let suite_src = fs::read_to_string(repo_root.join(SERVER_SUITE_ALL))
        .map_err(|err| format!("could not read {SERVER_SUITE_ALL}: {err}"))?;
    let cargo_src = fs::read_to_string(repo_root.join(SERVER_CARGO_TOML))
        .map_err(|err| format!("could not read {SERVER_CARGO_TOML}: {err}"))?;
    let merged = parse_suite_merged_names(&suite_src);
    let gated = parse_feature_gated_tests(&cargo_src);

    let mut standalone = BTreeSet::new();
    let entries = fs::read_dir(&tests_dir)
        .map_err(|err| format!("could not read {SERVER_TESTS_DIR}: {err}"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if merged.contains(stem) || gated.contains(stem) {
            continue;
        }
        standalone.insert(format!("{SERVER_TESTS_DIR}/{stem}.rs"));
    }
    Ok(standalone)
}

pub fn scan_nested_cargo_tests(repo_root: &Path) -> Result<Vec<(String, usize)>, String> {
    let crates_dir = repo_root.join(CRATES_ROOT);
    if !crates_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    let entries =
        fs::read_dir(&crates_dir).map_err(|err| format!("could not read {CRATES_ROOT}: {err}"))?;
    for entry in entries.flatten() {
        let tests_dir = entry.path().join("tests");
        if tests_dir.is_dir() {
            collect_rs_under(&tests_dir, repo_root, &mut files);
        }
    }
    files.sort();
    let mut hits = Vec::new();
    for rel in files {
        let Ok(source) = fs::read_to_string(repo_root.join(&rel)) else {
            continue;
        };
        if let Some(line) = find_nested_cargo_line(&source) {
            hits.push((rel, line));
        }
    }
    Ok(hits)
}

fn check_list_state(
    rule: &'static str,
    list_path: &str,
    list: Option<&str>,
    actual: &[(String, usize)],
    base_entries: Option<&BTreeSet<String>>,
    remedy: &dyn Fn(&str) -> String,
    violations: &mut Vec<Violation>,
) {
    let Some(list) = list else {
        violations.push(Violation {
            rule,
            path: list_path.to_string(),
            line: 1,
            message: format!(
                "{list_path} is missing; keep it and only remove stale lines as entries are fixed (Issue #3152)"
            ),
        });
        return;
    };

    let actual_set: BTreeSet<&str> = actual.iter().map(|(path, _)| path.as_str()).collect();
    let mut listed = BTreeSet::new();

    for (index, raw) in list.lines().enumerate() {
        let line = index + 1;
        if raw.trim().is_empty() {
            continue;
        }
        let Some((path, _reason)) = parse_entry(raw) else {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line,
                message: format!(
                    "malformed entry `{raw}`; expected `<repo-relative-path>\\t<reason>`"
                ),
            });
            continue;
        };
        if !listed.insert(path) {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line,
                message: format!("duplicate entry `{path}`; remove the duplicate line"),
            });
            continue;
        }
        if !actual_set.contains(path) {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line,
                message: format!(
                    "stale entry `{path}` no longer violates this rule; remove this line from {list_path} so the list shrinks"
                ),
            });
        }
        if let Some(base) = base_entries
            && !base.contains(path)
        {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line,
                message: format!(
                    "entry `{path}` was not in the base branch copy of {list_path}; this list may only shrink. {}",
                    remedy(path)
                ),
            });
        }
    }

    for (path, line) in actual {
        if !listed.contains(path.as_str()) {
            violations.push(Violation {
                rule,
                path: path.clone(),
                line: *line,
                message: format!("{} ({list_path} may only shrink)", remedy(path)),
            });
        }
    }
}

fn read_git_file(repo_root: &Path, base_ref: &str, rel_path: &str) -> Option<String> {
    let spec = format!("{base_ref}:{rel_path}");
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["show", &spec])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn check_server_test_time_repo(
    repo_root: &Path,
    base_ref: Option<&str>,
    violations: &mut Vec<Violation>,
) {
    if is_disabled() {
        return;
    }
    let has_rule = repo_root.join(SERVER_TEST_TIME_RULE_SOURCE).exists();
    let has_standalone_list = repo_root.join(STANDALONE_TESTS_LIST).exists();
    let has_cargo_list = repo_root.join(NESTED_CARGO_TESTS_LIST).exists();
    if !has_rule && !has_standalone_list && !has_cargo_list {
        return;
    }
    if !repo_root.join(SERVER_CRATE_DIR).is_dir() {
        return;
    }

    match scan_standalone_server_tests(repo_root) {
        Ok(standalone) => {
            let actual: Vec<(String, usize)> = standalone.into_iter().map(|p| (p, 1)).collect();
            let list = fs::read_to_string(repo_root.join(STANDALONE_TESTS_LIST)).ok();
            let base_entries = base_ref
                .and_then(|base| read_git_file(repo_root, base, STANDALONE_TESTS_LIST))
                .map(|src| parse_list_paths(&src));
            check_list_state(
                STANDALONE_TEST_RULE,
                STANDALONE_TESTS_LIST,
                list.as_deref(),
                &actual,
                base_entries.as_ref(),
                &|path| {
                    let stem = Path::new(path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("<name>");
                    format!(
                        "standalone server test `{path}` adds a separate test binary; register `#[path = \"../{stem}.rs\"] mod {stem};` in {SERVER_SUITE_ALL} (or add `required-features` in {SERVER_CARGO_TOML} if feature-gated)"
                    )
                },
                violations,
            );
        }
        Err(message) => violations.push(Violation {
            rule: STANDALONE_TEST_RULE,
            path: STANDALONE_TESTS_LIST.to_string(),
            line: 1,
            message,
        }),
    }

    match scan_nested_cargo_tests(repo_root) {
        Ok(actual) => {
            let list = fs::read_to_string(repo_root.join(NESTED_CARGO_TESTS_LIST)).ok();
            let base_entries = base_ref
                .and_then(|base| read_git_file(repo_root, base, NESTED_CARGO_TESTS_LIST))
                .map(|src| parse_list_paths(&src));
            check_list_state(
                NESTED_CARGO_TEST_RULE,
                NESTED_CARGO_TESTS_LIST,
                list.as_deref(),
                &actual,
                base_entries.as_ref(),
                &|path| {
                    format!(
                        "test `{path}` invokes `cargo` directly; pass a prebuilt binary via env var + `TEST_BINS` in tools/server-tests.sh or use `env!(\"CARGO_BIN_EXE_<bin>\")`"
                    )
                },
                violations,
            );
        }
        Err(message) => violations.push(Violation {
            rule: NESTED_CARGO_TEST_RULE,
            path: NESTED_CARGO_TESTS_LIST.to_string(),
            line: 1,
            message,
        }),
    }
}

fn check_one_list_diff(
    file_diffs: &[FileDiff],
    rule: &'static str,
    list_path: &str,
    bootstrap: bool,
    violations: &mut Vec<Violation>,
) {
    for file_diff in file_diffs.iter().filter(|diff| {
        [&diff.old_path, &diff.new_path]
            .into_iter()
            .any(|path| path.as_deref() == Some(list_path))
    }) {
        if file_diff.is_binary {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line: 1,
                message: format!("{list_path} must remain a plain text shrink-only list"),
            });
            continue;
        }
        match file_diff.status {
            FileStatus::Deleted => violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line: 1,
                message: format!(
                    "{list_path} may not be deleted; only remove stale lines as entries are resolved"
                ),
            }),
            FileStatus::Renamed => violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line: 1,
                message: format!("{list_path} may not be renamed or replaced by a rename"),
            }),
            FileStatus::Added if !bootstrap => violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line: 1,
                message: format!(
                    "{list_path} may only be created together with {SERVER_TEST_TIME_RULE_SOURCE}"
                ),
            }),
            FileStatus::Added => {}
            FileStatus::Modified => {
                for (line, text) in file_diff.added_lines() {
                    violations.push(Violation {
                        rule,
                        path: list_path.to_string(),
                        line,
                        message: format!(
                            "added line `{text}` grows {list_path}; this list may only shrink, so fix the test instead"
                        ),
                    });
                }
            }
        }
    }
}

pub fn check_server_test_time_lists_diff(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    if is_disabled() {
        return;
    }
    let bootstrap = file_diffs.iter().any(|diff| {
        diff.status == FileStatus::Added
            && diff.new_path.as_deref() == Some(SERVER_TEST_TIME_RULE_SOURCE)
    });
    check_one_list_diff(
        file_diffs,
        STANDALONE_TEST_RULE,
        STANDALONE_TESTS_LIST,
        bootstrap,
        violations,
    );
    check_one_list_diff(
        file_diffs,
        NESTED_CARGO_TEST_RULE,
        NESTED_CARGO_TESTS_LIST,
        bootstrap,
        violations,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint_diff_text;

    #[test]
    fn parses_suite_merged_and_feature_gated_tests() {
        let suite = "#[path = \"../common/codemode.rs\"]\nmod support;\n\n#[path = \"../alpha.rs\"]\nmod alpha;\n#[path = \"../suite/nested.rs\"]\nmod nested;\n#[path = \"../mismatch.rs\"]\nmod other;\n";
        let merged = parse_suite_merged_names(suite);
        assert_eq!(merged, BTreeSet::from(["alpha".to_string()]));

        let cargo_toml = "[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\ntest = false\n\n[[test]]\nname = \"gated\"\nrequired-features = [\"extra\"]\n\n[[test]]\nname = \"empty_feat\"\nrequired-features = []\n";
        let gated = parse_feature_gated_tests(cargo_toml);
        assert_eq!(gated, BTreeSet::from(["gated".to_string()]));
    }

    #[test]
    fn detects_nested_cargo_calls_without_prose_false_positives() {
        assert_eq!(
            find_nested_cargo_line("fn t() { let _ = std::process::Command::new(\"cargo\"); }\n"),
            Some(1)
        );
        assert_eq!(
            find_nested_cargo_line(
                "fn t() {\n    let _ = Command::new(\n        \"cargo\"\n    );\n}\n"
            ),
            Some(3)
        );
        assert_eq!(
            find_nested_cargo_line("fn t() { let _ = Command::new(env!(\"CARGO\")); }\n"),
            Some(1)
        );
        assert_eq!(
            find_nested_cargo_line(
                "fn t() { let c = std::env::var(\"CARGO\").unwrap(); Command::new(c); }\n"
            ),
            Some(1)
        );
        assert_eq!(
            find_nested_cargo_line(
                "fn t() { let _ = \"cargo test PASS\"; let _ = env!(\"CARGO_BIN_EXE_app\"); let _ = std::env::var_os(\"CARGO_MANIFEST_DIR\"); }\n"
            ),
            None
        );
        assert_eq!(
            find_nested_cargo_line("fn t() { assert!(std::env::var(\"CARGO\").is_some()); }\n"),
            None
        );
    }

    #[test]
    fn reports_new_violations_stale_entries_and_base_growth() {
        let mut violations = Vec::new();
        let actual = vec![
            (
                "server-rs/crates/af-desk-server/tests/new_one.rs".to_string(),
                1,
            ),
            (
                "server-rs/crates/af-desk-server/tests/kept.rs".to_string(),
                1,
            ),
        ];
        let list = "server-rs/crates/af-desk-server/tests/kept.rs\treason\nserver-rs/crates/af-desk-server/tests/stale.rs\treason\n";
        let base = BTreeSet::new();
        check_list_state(
            STANDALONE_TEST_RULE,
            STANDALONE_TESTS_LIST,
            Some(list),
            &actual,
            Some(&base),
            &|p| format!("fix {p}"),
            &mut violations,
        );
        assert!(
            violations.iter().any(|v| v.message.contains("stale entry")),
            "{violations:?}"
        );
        assert!(
            violations
                .iter()
                .any(|v| v.message.contains("not in the base branch")),
            "{violations:?}"
        );
        assert!(
            violations
                .iter()
                .any(|v| v.path.ends_with("new_one.rs") && v.message.contains("fix ")),
            "{violations:?}"
        );
    }

    #[test]
    fn shrink_only_diff_blocks_additions_deletions_renames_and_binary() {
        for list_path in [STANDALONE_TESTS_LIST, NESTED_CARGO_TESTS_LIST] {
            let add_line = format!(
                "diff --git a/{list_path} b/{list_path}\nindex 1111111..2222222 100644\n--- a/{list_path}\n+++ b/{list_path}\n@@ -1,1 +1,2 @@\n a.rs\treason\n+b.rs\treason\n"
            );
            assert!(
                lint_diff_text(&add_line, false)
                    .iter()
                    .any(|v| v.path == list_path),
                "expected violation for {list_path}"
            );

            let remove_line = format!(
                "diff --git a/{list_path} b/{list_path}\nindex 1111111..2222222 100644\n--- a/{list_path}\n+++ b/{list_path}\n@@ -1,2 +1,1 @@\n a.rs\treason\n-b.rs\treason\n"
            );
            assert!(
                !lint_diff_text(&remove_line, false)
                    .iter()
                    .any(|v| v.path == list_path),
                "expected no violation when shrinking {list_path}"
            );

            let deleted = format!(
                "diff --git a/{list_path} b/{list_path}\ndeleted file mode 100644\n--- a/{list_path}\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-a.rs\treason\n"
            );
            assert!(
                lint_diff_text(&deleted, false)
                    .iter()
                    .any(|v| v.path == list_path)
            );
        }

        let bootstrap = format!(
            "diff --git a/{SERVER_TEST_TIME_RULE_SOURCE} b/{SERVER_TEST_TIME_RULE_SOURCE}\nnew file mode 100644\n--- /dev/null\n+++ b/{SERVER_TEST_TIME_RULE_SOURCE}\n@@ -0,0 +1,1 @@\n+pub fn ok() {{}}\n\
diff --git a/{STANDALONE_TESTS_LIST} b/{STANDALONE_TESTS_LIST}\nnew file mode 100644\n--- /dev/null\n+++ b/{STANDALONE_TESTS_LIST}\n@@ -0,0 +1,1 @@\n+a.rs\treason\n"
        );
        assert!(
            !lint_diff_text(&bootstrap, false)
                .iter()
                .any(|v| v.path == STANDALONE_TESTS_LIST)
        );
    }
}
