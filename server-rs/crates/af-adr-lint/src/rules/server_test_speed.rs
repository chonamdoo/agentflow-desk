use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use super::unrun_tests::{collect_rs_files, quoted_value};
use crate::Violation;
use crate::diff::{FileDiff, FileStatus};

pub const SERVER_TEST_SPEED_RULE: &str = "server-test-speed";
pub const SERVER_TEST_BINARIES_LIST: &str = "tools/server-test-binaries-pending.txt";
pub const TEST_CARGO_CALLS_LIST: &str = "tools/test-cargo-calls-pending.txt";
pub const SERVER_TEST_SPEED_RULE_SOURCE: &str =
    "server-rs/crates/af-adr-lint/src/rules/server_test_speed.rs";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enforcement {
    Off,
    Warn,
    Block,
}

pub const SERVER_TEST_SPEED_ENFORCEMENT: Enforcement = Enforcement::Warn;

const CRATES: &str = "server-rs/crates";
const SERVER_CRATE: &str = "server-rs/crates/af-desk-server";
const SUITE: &str = "server-rs/crates/af-desk-server/tests/suite/all.rs";
const RUNNER: &str = "tools/server-tests.sh";
const SELF_EXEC_FLAG: &str = "\"--exact\"";
const SELF_EXEC_REASON: &str = "자기 실행 파일을 --exact 로 다시 부름";
const SELF_EXEC_PLANNED: &str = "예정:";

fn violation(path: &str, line: usize, message: String) -> Violation {
    Violation {
        rule: SERVER_TEST_SPEED_RULE,
        path: path.to_string(),
        line,
        message,
    }
}

pub fn apply_server_test_speed_enforcement(
    enforcement: Enforcement,
    violations: &mut Vec<Violation>,
) -> Vec<Violation> {
    if enforcement == Enforcement::Block {
        return Vec::new();
    }
    let (warnings, rest): (Vec<_>, Vec<_>) = std::mem::take(violations)
        .into_iter()
        .partition(|v| v.rule == SERVER_TEST_SPEED_RULE);
    *violations = rest;
    match enforcement {
        Enforcement::Warn => warnings,
        _ => Vec::new(),
    }
}

pub fn check_server_test_speed_list_diff(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    let bootstrap = file_diffs.iter().any(|diff| {
        diff.status == FileStatus::Added
            && diff.new_path.as_deref() == Some(SERVER_TEST_SPEED_RULE_SOURCE)
    });
    for list in [SERVER_TEST_BINARIES_LIST, TEST_CARGO_CALLS_LIST] {
        for diff in file_diffs.iter().filter(|diff| {
            [&diff.old_path, &diff.new_path]
                .into_iter()
                .any(|path| path.as_deref() == Some(list))
        }) {
            let replaced = match diff.status {
                _ if diff.is_binary => Some("바이너리 diff로 바꿀 수 없습니다"),
                FileStatus::Deleted => Some("지울 수 없습니다"),
                FileStatus::Renamed => Some("이름을 바꿀 수 없습니다"),
                FileStatus::Added if !bootstrap => Some("다시 만들 수 없습니다"),
                FileStatus::Added => None,
                FileStatus::Modified => {
                    for (line, text) in diff.added_lines() {
                        violations.push(violation(
                            list,
                            line,
                            format!(
                                "목록은 줄어들기만 합니다. `{list}` {line}번째 줄 `{text}`를 지우세요"
                            ),
                        ));
                    }
                    None
                }
            };
            if let Some(why) = replaced {
                violations.push(violation(
                    list,
                    1,
                    format!("이 목록은 {why}. 파일을 그대로 두고 고친 항목의 줄만 지우세요"),
                ));
            }
        }
    }
}

pub fn check_server_test_speed_repo(repo_root: &Path, violations: &mut Vec<Violation>) {
    if [SUITE, SERVER_TEST_BINARIES_LIST, TEST_CARGO_CALLS_LIST]
        .iter()
        .all(|path| !repo_root.join(path).exists())
    {
        return;
    }
    check_test_binaries(repo_root, violations);
    check_cargo_calls(repo_root, violations);
}

fn read_list(
    repo_root: &Path,
    list: &str,
    violations: &mut Vec<Violation>,
) -> Option<BTreeMap<String, usize>> {
    let Ok(text) = fs::read_to_string(repo_root.join(list)) else {
        violations.push(violation(
            list,
            1,
            format!("목록 파일이 없습니다. 되돌리세요: git checkout HEAD -- {list}"),
        ));
        return None;
    };
    let mut entries = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let (path, reason) = line.split_once(' ').unwrap_or((line, ""));
        if reason.trim().is_empty() {
            violations.push(violation(
                list,
                index + 1,
                format!("이유가 없습니다. `{path}` 뒤에 한 칸 띄고 이유를 적으세요"),
            ));
        }
        entries.insert(path.to_string(), index + 1);
    }
    Some(entries)
}

#[derive(Default)]
struct TestSection {
    name: Option<String>,
    path: Option<String>,
    gated: bool,
}

fn test_sections(manifest: &str) -> Vec<TestSection> {
    let mut sections = Vec::new();
    let mut open: Option<TestSection> = None;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            sections.extend(open.take());
            open = (line == "[[test]]").then(TestSection::default);
        } else if let Some(section) = &mut open {
            if let Some(name) = quoted_value(line, "name") {
                section.name = Some(name);
            } else if let Some(path) = quoted_value(line, "path") {
                section.path = Some(path);
            } else if line.starts_with("required-features") {
                section.gated = true;
            }
        }
    }
    sections.extend(open);
    sections
}

fn test_dir_entries(repo_root: &Path) -> Vec<(String, bool)> {
    fs::read_dir(repo_root.join(SERVER_CRATE).join("tests"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path().is_dir(),
            )
        })
        .collect()
}

fn server_test_targets(repo_root: &Path) -> BTreeMap<String, bool> {
    let mut targets = BTreeMap::new();
    for (name, is_dir) in test_dir_entries(repo_root) {
        let rel = if is_dir {
            format!("tests/{name}/main.rs")
        } else {
            format!("tests/{name}")
        };
        let path = format!("{SERVER_CRATE}/{rel}");
        if path.ends_with(".rs") && repo_root.join(&path).is_file() {
            targets.insert(path, false);
        }
    }
    let manifest =
        fs::read_to_string(repo_root.join(SERVER_CRATE).join("Cargo.toml")).unwrap_or_default();
    for section in test_sections(&manifest) {
        let Some(rel) = section
            .path
            .or_else(|| section.name.map(|name| format!("tests/{name}.rs")))
        else {
            continue;
        };
        let path = format!("{SERVER_CRATE}/{}", rel.trim_start_matches("./"));
        if path != SUITE {
            targets.insert(path, section.gated);
        }
    }
    targets
}

fn merged_sources(suite: &str) -> BTreeMap<String, usize> {
    let lines: Vec<&str> = suite.lines().collect();
    lines
        .windows(2)
        .enumerate()
        .filter_map(|(index, pair)| {
            let rel = pair[0]
                .strip_prefix("#[path = \"../")?
                .strip_suffix("\"]")?;
            let name = pair[1].strip_prefix("mod ")?.strip_suffix(';')?;
            (rel.contains('/') || rel.strip_suffix(".rs") == Some(name))
                .then(|| (format!("{SERVER_CRATE}/tests/{rel}"), index + 1))
        })
        .collect()
}

fn top_level_name(path: &str) -> Option<&str> {
    path.strip_prefix(SERVER_CRATE)?
        .strip_prefix("/tests/")?
        .strip_suffix(".rs")
        .filter(|name| !name.contains('/'))
}

fn merge_advice(path: &str, suite: &str) -> String {
    let Some(name) = top_level_name(path) else {
        return format!(
            "`{path}`를 `{SERVER_CRATE}/tests/<이름>.rs`로 옮기고 `{SUITE}`에 `#[path = \"../<이름>.rs\"]`와 `mod <이름>;` 두 줄을 넣으세요"
        );
    };
    let line = merged_sources(suite)
        .iter()
        .filter(|(other, _)| top_level_name(other).is_some_and(|other| other > name))
        .map(|(_, line)| *line)
        .min()
        .unwrap_or_else(|| suite.lines().count() + 1);
    format!(
        "`{SUITE}` {line}번째 줄에 다음 두 줄을 넣으세요:\n#[path = \"../{name}.rs\"]\nmod {name};"
    )
}

fn self_exec_line(repo_root: &Path, path: &str) -> Option<usize> {
    let text = fs::read_to_string(repo_root.join(path)).ok()?;
    let index = text.lines().position(|l| l.contains(SELF_EXEC_FLAG))?;
    Some(index + 1)
}

fn planned_self_exec(repo_root: &Path) -> BTreeSet<String> {
    fs::read_to_string(repo_root.join(SERVER_TEST_BINARIES_LIST))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, reason)| reason.starts_with(SELF_EXEC_PLANNED))
        .map(|(path, _)| path.to_string())
        .collect()
}

fn check_test_binaries(repo_root: &Path, violations: &mut Vec<Violation>) {
    let list = SERVER_TEST_BINARIES_LIST;
    let Some(listed) = read_list(repo_root, list, violations) else {
        return;
    };
    let Ok(suite) = fs::read_to_string(repo_root.join(SUITE)) else {
        violations.push(violation(
            SUITE,
            1,
            format!("합친 시험 목록이 없습니다. 되돌리세요: git checkout HEAD -- {SUITE}"),
        ));
        return;
    };
    let merged = merged_sources(&suite);
    let targets = server_test_targets(repo_root);
    let next_line = listed.values().max().map_or(1, |line| line + 1);

    for (path, gated) in &targets {
        if merged.contains_key(path) || listed.contains_key(path) {
            continue;
        }
        let self_exec = self_exec_line(repo_root, path);
        let message = if self_exec.is_some() {
            format!(
                "`{path}`는 {SELF_EXEC_REASON}. `{SUITE}`에 합치면 0건이 통과로 보이니 넣지 마세요. 자기 자신을 다시 부르지 않게 고친 뒤 합치세요. 고칠 수 없으면 `{list}` {next_line}번째 줄에 다음 한 줄을 넣으세요(줄을 더하는 것은 경고 단계에서만 통과합니다):\n{path} {SELF_EXEC_REASON}"
            )
        } else if *gated {
            format!(
                "`{path}`는 required-features 때문에 따로 컴파일됩니다. `{SUITE}`의 시험은 `test-support` 기능만 켜고 빌드합니다. 다른 기능이 필요하면 합치지 마세요(합치면 0건이 통과로 보입니다). `{list}` {next_line}번째 줄에 다음 한 줄을 넣으세요(줄을 더하는 것은 경고 단계에서만 통과합니다):\n{path} required-features\n`test-support`만 필요하면 `[[test]]` 블록을 지우고, {}",
                merge_advice(path, &suite)
            )
        } else {
            format!(
                "`{path}`가 따로 컴파일돼 서버 전체 시험이 느려집니다. {}",
                merge_advice(path, &suite)
            )
        };
        violations.push(violation(path, self_exec.unwrap_or(1), message));
    }

    let planned = planned_self_exec(repo_root);
    for (path, line) in &listed {
        let why = match targets.get(path) {
            None => "이 시험 파일이 없습니다".to_string(),
            Some(_) if merged.contains_key(path) => format!("이미 `{SUITE}`에 합쳐져 있습니다"),
            Some(false) if !planned.contains(path) && self_exec_line(repo_root, path).is_none() => {
                format!(
                    "따로 둘 이유(--exact 재호출, required-features)가 없습니다. {}\n그리고 목록 줄을 지웁니다",
                    merge_advice(path, &suite)
                )
            }
            Some(_) => continue,
        };
        violations.push(violation(
            list,
            *line,
            format!("{why}. `{list}` {line}번째 줄 `{path}`를 지우세요"),
        ));
    }

    let mut compiled_together: BTreeSet<String> = merged.keys().cloned().collect();
    for (name, is_dir) in test_dir_entries(repo_root) {
        if !is_dir || name == "suite" {
            continue;
        }
        let dir = format!("{SERVER_CRATE}/tests/{name}");
        for entry in fs::read_dir(repo_root.join(&dir))
            .into_iter()
            .flatten()
            .flatten()
        {
            let file = entry.file_name().to_string_lossy().into_owned();
            if file.ends_with(".rs") {
                compiled_together.insert(format!("{dir}/{file}"));
            }
        }
    }
    for source in &compiled_together {
        let Some(at) = self_exec_line(repo_root, source) else {
            continue;
        };
        let advice = match merged.get(source) {
            Some(line) if top_level_name(source).is_some() => format!(
                "재호출을 없애거나, `{SUITE}` {line}번째 줄과 다음 줄을 지우고 `{list}` {next_line}번째 줄에 `{source} {SELF_EXEC_REASON}`을 넣으세요(줄을 더하는 것은 경고 단계에서만 통과합니다)"
            ),
            _ => "이 줄의 재호출을 없애세요".to_string(),
        };
        violations.push(violation(
            source,
            at,
            format!(
                "합친 실행 파일의 --exact 재호출은 0건이 통과로 보여 `{RUNNER}`가 멈춥니다. {advice}"
            ),
        ));
    }
}

fn asks_for_cargo(callee: &[TokenTree], arguments: TokenStream) -> bool {
    let Some(first) = arguments.into_iter().next().map(|token| token.to_string()) else {
        return false;
    };
    let words: Vec<String> = callee
        .iter()
        .rev()
        .take(4)
        .map(ToString::to_string)
        .collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match first.as_str() {
        "\"CARGO\"" => matches!(
            words.as_slice(),
            ["var" | "var_os", ..] | ["!", "env" | "option_env", ..]
        ),
        "\"cargo\"" => {
            matches!(words.as_slice(), ["new", ":", ":", program] if program.ends_with("Command"))
        }
        _ => false,
    }
}

fn cargo_call_line(stream: TokenStream) -> Option<usize> {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (index, token) in tokens.iter().enumerate() {
        let TokenTree::Group(group) = token else {
            continue;
        };
        if group.delimiter() == Delimiter::Parenthesis
            && asks_for_cargo(&tokens[..index], group.stream())
        {
            return Some(group.span().start().line);
        }
        if let Some(line) = cargo_call_line(group.stream()) {
            return Some(line);
        }
    }
    None
}

fn check_cargo_calls(repo_root: &Path, violations: &mut Vec<Violation>) {
    let list = TEST_CARGO_CALLS_LIST;
    let Some(listed) = read_list(repo_root, list, violations) else {
        return;
    };
    let mut files = Vec::new();
    for entry in fs::read_dir(repo_root.join(CRATES))
        .into_iter()
        .flatten()
        .flatten()
    {
        collect_rs_files(&entry.path().join("tests"), &|_| false, &mut files);
    }
    let mut calls = BTreeMap::new();
    for file in files {
        let path = file
            .strip_prefix(repo_root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        if !text.contains("\"cargo\"") && !text.contains("\"CARGO\"") {
            continue;
        }
        match TokenStream::from_str(&text) {
            Ok(stream) => {
                if let Some(line) = cargo_call_line(stream) {
                    calls.insert(path, line);
                }
            }
            Err(err) => violations.push(violation(
                &path,
                1,
                format!("cargo 호출이 있는지 읽을 수 없습니다: {err}"),
            )),
        }
    }

    let bins_line = fs::read_to_string(repo_root.join(RUNNER))
        .ok()
        .and_then(|text| text.lines().position(|l| l == "TEST_BINS=("))
        .map_or_else(String::new, |index| format!(" {}번째 줄", index + 1));
    for (path, line) in &calls {
        if listed.contains_key(path) {
            continue;
        }
        violations.push(violation(
            path,
            *line,
            format!(
                "시험 안에서 cargo 를 부르면 서버 전체 시험이 느려집니다. 이 줄의 호출을 지우세요. 같은 패키지의 실행 파일은 `env!(\"CARGO_BIN_EXE_<이름>\")`로 받습니다. 다른 패키지의 실행 파일은 `{RUNNER}`{bins_line} `TEST_BINS=(` 바로 다음 줄에 `\"<패키지> <실행파일> <환경 변수>\"`를 넣고, 시험은 그 환경 변수로 받습니다"
            ),
        ));
    }
    for (path, line) in &listed {
        if !calls.contains_key(path) {
            violations.push(violation(
                list,
                *line,
                format!("`{path}`에 cargo 호출이 없습니다. `{list}` {line}번째 줄을 지우세요"),
            ));
        }
    }
}
