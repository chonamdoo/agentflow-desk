#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::Violation;
use af_adr_lint::diff::parse_unified_diff;
use af_adr_lint::rules::{
    Enforcement, SERVER_TEST_BINARIES_LIST, SERVER_TEST_SPEED_ENFORCEMENT, SERVER_TEST_SPEED_RULE,
    SERVER_TEST_SPEED_RULE_SOURCE, TEST_CARGO_CALLS_LIST, apply_server_test_speed_enforcement,
    check_server_test_speed_list_diff, check_server_test_speed_repo,
};

const CRATE: &str = "server-rs/crates/af-desk-server";
const SUITE: &str = "server-rs/crates/af-desk-server/tests/suite/all.rs";
const MANIFEST: &str = "[package]\nname = \"af-desk-server\"\n\n[[test]]\nname = \"gated\"\nrequired-features = [\"extra\"]\n\n[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\ntest = false\n";
const PLAIN: &str = "#[test]\nfn a() {}\n";
const SELF_EXEC: &str =
    "#[test]\nfn a() {\n    child([\"a\", \"--exact\"]);\n}\nfn child(_: [&str; 2]) {}\n";

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempRepo(PathBuf);

impl TempRepo {
    fn new() -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("test-speed-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        let repo = Self(path);
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.email", "t@example.com"]);
        repo.git(&["config", "user.name", "t"]);
        repo.server("Cargo.toml", MANIFEST);
        repo.server("tests/alpha.rs", PLAIN);
        repo.server(
            "tests/builds.rs",
            "#[test]\nfn b() {\n    std::process::Command::new(\"cargo\");\n}\n",
        );
        repo.server("tests/omega.rs", PLAIN);
        repo.server("tests/solo.rs", SELF_EXEC);
        repo.server("tests/gated.rs", PLAIN);
        repo.write(
            SUITE,
            "#[path = \"../common/help.rs\"]\nmod support;\n\n#[path = \"../alpha.rs\"]\nmod alpha;\n#[path = \"../builds.rs\"]\nmod builds;\n#[path = \"../omega.rs\"]\nmod omega;\n",
        );
        repo.server("tests/common/help.rs", "pub fn help() {}\n");
        repo.write(
            "tools/server-tests.sh",
            "#!/bin/sh\nTEST_BINS=(\n  \"af-x x AF_X_BIN\"\n)\n",
        );
        repo.write(
            SERVER_TEST_BINARIES_LIST,
            &format!("{CRATE}/tests/gated.rs feature\n{CRATE}/tests/solo.rs exact\n"),
        );
        repo.write(
            TEST_CARGO_CALLS_LIST,
            &format!("{CRATE}/tests/builds.rs builds\n"),
        );
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "base"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.0)
            .output()
            .expect("git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).expect("git output")
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, content).expect("write");
    }

    fn server(&self, rel: &str, content: &str) {
        self.write(&format!("{CRATE}/{rel}"), content);
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).expect("read")
    }

    fn append(&self, rel: &str, content: &str) {
        let text = self.read(rel) + content;
        self.write(rel, &text);
    }

    fn findings(&self) -> Vec<Violation> {
        let mut findings = Vec::new();
        check_server_test_speed_repo(&self.0, &mut findings);
        findings
    }

    fn only_finding(&self) -> Violation {
        let findings = self.findings();
        assert_eq!(findings.len(), 1, "{findings:#?}");
        findings.into_iter().next().expect("one finding")
    }

    fn staged_list_findings(&self) -> Vec<Violation> {
        self.git(&["add", "-A"]);
        let diff = self.git(&["diff", "--cached", "-M"]);
        let mut findings = Vec::new();
        check_server_test_speed_list_diff(&parse_unified_diff(&diff), &mut findings);
        findings
    }

    fn lint(&self, mode: &[&str]) -> (Option<i32>, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_af-adr-lint"))
            .args(mode)
            .arg("--repo-root")
            .arg(&self.0)
            .output()
            .expect("run af-adr-lint");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn follow_two_line_advice(repo: &TempRepo, message: &str) {
    let number: usize = message
        .split_once(&format!("`{SUITE}` "))
        .and_then(|(_, rest)| rest.split_once("번째 줄에"))
        .and_then(|(number, _)| number.parse().ok())
        .expect("line number in the advice");
    let added: Vec<&str> = message
        .lines()
        .filter(|line| line.starts_with("#[path = ") || line.starts_with("mod "))
        .collect();
    assert_eq!(added.len(), 2, "{message}");
    let suite = repo.read(SUITE);
    let mut lines: Vec<&str> = suite.lines().collect();
    lines.splice(number - 1..number - 1, added);
    repo.write(SUITE, &(lines.join("\n") + "\n"));
}

#[test]
fn the_current_repository_passes_under_the_current_enforcement() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut violations = Vec::new();
    check_server_test_speed_repo(&repo_root, &mut violations);
    apply_server_test_speed_enforcement(SERVER_TEST_SPEED_ENFORCEMENT, &mut violations);
    let rendered: Vec<String> = violations.iter().map(ToString::to_string).collect();
    assert!(rendered.is_empty(), "{}", rendered.join("\n"));
}

#[test]
fn a_consistent_repository_has_no_findings() {
    let findings = TempRepo::new().findings();
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn a_new_test_file_is_told_the_two_lines_and_where_they_go() {
    for (name, line) in [("beta", 6), ("zeta", 10)] {
        let repo = TempRepo::new();
        repo.server(&format!("tests/{name}.rs"), PLAIN);
        let finding = repo.only_finding();
        assert_eq!(finding.rule, SERVER_TEST_SPEED_RULE);
        assert_eq!(finding.path, format!("{CRATE}/tests/{name}.rs"));
        assert!(
            finding.message.contains(&format!(
                "`{SUITE}` {line}번째 줄에 다음 두 줄을 넣으세요:\n#[path = \"../{name}.rs\"]\nmod {name};"
            )),
            "{}",
            finding.message
        );
        follow_two_line_advice(&repo, &finding.message);
        assert!(repo.findings().is_empty(), "{:#?}", repo.findings());
    }
}

#[test]
fn a_module_under_another_name_does_not_count_as_merged() {
    let repo = TempRepo::new();
    repo.server("tests/beta.rs", PLAIN);
    repo.append(SUITE, "#[path = \"../beta.rs\"]\nmod other;\n");
    assert_eq!(repo.only_finding().path, format!("{CRATE}/tests/beta.rs"));
}

#[test]
fn a_new_self_executing_file_is_told_not_to_merge() {
    let repo = TempRepo::new();
    repo.server("tests/again.rs", SELF_EXEC);
    let finding = repo.only_finding();
    assert_eq!(finding.line, 3);
    assert!(
        finding.message.contains("넣지 마세요"),
        "{}",
        finding.message
    );
    assert!(!finding.message.contains("#[path"), "{}", finding.message);
    assert!(
        finding.message.contains(&format!(
            "`{SERVER_TEST_BINARIES_LIST}` 3번째 줄에 다음 한 줄을"
        )),
        "{}",
        finding.message
    );
}

#[test]
fn new_gated_nested_and_custom_path_targets_are_findings() {
    let gated = TempRepo::new();
    gated.server("tests/beta.rs", PLAIN);
    gated.append(
        &format!("{CRATE}/Cargo.toml"),
        "\n[[test]]\nname = \"beta\"\nrequired-features = [\"extra\"]\n",
    );
    let message = gated.only_finding().message;
    assert!(message.contains("합치지 마세요"), "{message}");
    assert!(
        message.contains(&format!("\n{CRATE}/tests/beta.rs required-features\n")),
        "{message}"
    );
    assert!(
        message.contains("#[path = \"../beta.rs\"]\nmod beta;"),
        "{message}"
    );

    let nested = TempRepo::new();
    nested.server("tests/beta/main.rs", PLAIN);
    assert_eq!(
        nested.only_finding().path,
        format!("{CRATE}/tests/beta/main.rs")
    );

    let custom = TempRepo::new();
    custom.server("checks/beta.rs", PLAIN);
    custom.append(
        &format!("{CRATE}/Cargo.toml"),
        "\n[[test]]\nname = \"beta\"\npath = \"checks/beta.rs\"\n",
    );
    assert_eq!(
        custom.only_finding().path,
        format!("{CRATE}/checks/beta.rs")
    );
}

#[test]
fn stale_binary_list_lines_are_findings() {
    let gone = TempRepo::new();
    fs::remove_file(gone.0.join(CRATE).join("tests/solo.rs")).expect("remove");

    let merged = TempRepo::new();
    merged.server("tests/solo.rs", PLAIN);
    merged.append(SUITE, "#[path = \"../solo.rs\"]\nmod solo;\n");

    let without_reason = TempRepo::new();
    without_reason.server("tests/solo.rs", PLAIN);

    for (repo, why) in [
        (gone, "시험 파일이 없습니다"),
        (merged, "이미"),
        (without_reason, "따로 둘 이유"),
    ] {
        let finding = repo.only_finding();
        assert_eq!(finding.path, SERVER_TEST_BINARIES_LIST);
        assert_eq!(finding.line, 2);
        assert!(finding.message.contains(why), "{}", finding.message);
    }
}

#[test]
fn a_planned_self_exec_line_is_kept_until_the_file_is_merged() {
    let planned = TempRepo::new();
    planned.server("tests/solo.rs", PLAIN);
    planned.write(
        SERVER_TEST_BINARIES_LIST,
        &format!("{CRATE}/tests/gated.rs feature\n{CRATE}/tests/solo.rs 예정: exact\n"),
    );
    assert_eq!(planned.findings().len(), 0);

    planned.append(SUITE, "#[path = \"../solo.rs\"]\nmod solo;\n");
    let finding = planned.only_finding();
    assert!(finding.message.contains("이미"), "{}", finding.message);
}

#[test]
fn a_merged_file_or_helper_that_executes_itself_again_is_a_finding() {
    let merged = TempRepo::new();
    merged.server("tests/alpha.rs", SELF_EXEC);
    let finding = merged.only_finding();
    assert_eq!(finding.path, format!("{CRATE}/tests/alpha.rs"));
    assert_eq!(finding.line, 3);
    assert!(
        finding
            .message
            .contains(&format!("`{SUITE}` 4번째 줄과 다음 줄을 지우고")),
        "{}",
        finding.message
    );

    let helper = TempRepo::new();
    helper.server("tests/common/help.rs", SELF_EXEC);
    let finding = helper.only_finding();
    assert_eq!(finding.path, format!("{CRATE}/tests/common/help.rs"));
}

#[test]
fn every_spelling_of_a_cargo_call_is_a_finding() {
    for call in [
        "Command::new(\"cargo\")",
        "tokio::process::Command::new(\"cargo\")",
        "StdCommand::new(\n        \"cargo\",\n    )",
        "assert!(Command::new(\"cargo\").status().is_ok())",
        "Command::new(env!(\"CARGO\"))",
        "option_env!(\"CARGO\")",
        "std::env::var(\"CARGO\")",
        "std::env::var_os(\"CARGO\")",
    ] {
        let repo = TempRepo::new();
        repo.write(
            "server-rs/crates/af-x/tests/support/deep.rs",
            &format!("fn call() {{\n    {call};\n}}\n"),
        );
        let finding = repo.only_finding();
        assert_eq!(finding.path, "server-rs/crates/af-x/tests/support/deep.rs");
        assert_eq!(finding.line, 2, "{call}");
        assert!(
            finding
                .message
                .contains("`tools/server-tests.sh` 2번째 줄 `TEST_BINS=(`"),
            "{}",
            finding.message
        );
    }
}

#[test]
fn text_that_only_looks_like_a_cargo_call_passes() {
    let repo = TempRepo::new();
    repo.write(
        "server-rs/crates/af-x/tests/looks.rs",
        "fn looks(dir: &std::path::Path, options: &Value) {\n    json!({\"cargo\": 1, \"runner\": \"cargo\"});\n    dir.join(\"cargo\");\n    options[\"cargo\"].clone();\n    Command::new(\"cargo-nextest\");\n    run(\"cargo test\");\n    env!(\"CARGO_MANIFEST_DIR\");\n    let text = r#\"Command::new(\"cargo\")\"#;\n}\n",
    );
    let findings = repo.findings();
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn a_cargo_list_line_without_a_call_is_a_finding() {
    let repo = TempRepo::new();
    repo.server("tests/builds.rs", PLAIN);
    let finding = repo.only_finding();
    assert_eq!(finding.path, TEST_CARGO_CALLS_LIST);
    assert_eq!(finding.line, 1);
}

#[test]
fn a_missing_list_or_reason_is_a_finding() {
    for list in [SERVER_TEST_BINARIES_LIST, TEST_CARGO_CALLS_LIST] {
        let repo = TempRepo::new();
        fs::remove_file(repo.0.join(list)).expect("remove list");
        assert_eq!(repo.only_finding().path, list);
    }
    let repo = TempRepo::new();
    repo.write(TEST_CARGO_CALLS_LIST, &format!("{CRATE}/tests/builds.rs\n"));
    assert!(repo.only_finding().message.contains("이유가 없습니다"));
}

#[test]
fn a_list_may_lose_lines_but_not_gain_delete_or_move() {
    for list in [SERVER_TEST_BINARIES_LIST, TEST_CARGO_CALLS_LIST] {
        let grown = TempRepo::new();
        let next = grown.read(list).lines().count() + 1;
        grown.append(list, "server-rs/crates/af-x/tests/new.rs why\n");
        let findings = grown.staged_list_findings();
        assert_eq!(findings.len(), 1, "{findings:#?}");
        assert_eq!((findings[0].path.as_str(), findings[0].line), (list, next));

        let shrunk = TempRepo::new();
        shrunk.write(list, "");
        assert!(shrunk.staged_list_findings().is_empty());

        let deleted = TempRepo::new();
        fs::remove_file(deleted.0.join(list)).expect("remove list");
        assert_eq!(deleted.staged_list_findings().len(), 1);

        let moved = TempRepo::new();
        moved.git(&["mv", list, "tools/moved.txt"]);
        assert_eq!(moved.staged_list_findings().len(), 1);

        let recreated = TempRepo::new();
        recreated.git(&["rm", "-q", list]);
        recreated.git(&["commit", "-q", "-m", "drop"]);
        recreated.write(list, "server-rs/crates/af-x/tests/new.rs why\n");
        assert_eq!(recreated.staged_list_findings().len(), 1);
        recreated.write(SERVER_TEST_SPEED_RULE_SOURCE, "pub fn rule() {}\n");
        assert!(recreated.staged_list_findings().is_empty());
    }
}

#[test]
fn one_value_decides_between_silence_warning_and_failure() {
    let finding = |rule: &'static str| Violation {
        path: "p".to_string(),
        line: 1,
        rule,
        message: "m".to_string(),
    };
    let mixed = vec![finding("other"), finding(SERVER_TEST_SPEED_RULE)];
    for (enforcement, kept, warned) in [
        (Enforcement::Off, 1, 0),
        (Enforcement::Warn, 1, 1),
        (Enforcement::Block, 2, 0),
    ] {
        let mut violations = mixed.clone();
        let warnings = apply_server_test_speed_enforcement(enforcement, &mut violations);
        assert_eq!((violations.len(), warnings.len()), (kept, warned));
        assert!(violations.contains(&finding("other")));
    }
}

#[test]
fn the_command_reports_findings_from_every_run_mode() {
    let blocks = SERVER_TEST_SPEED_ENFORCEMENT == Enforcement::Block;
    let exit = Some(i32::from(blocks));
    let reported = |stderr: &str, expected: &str| {
        assert_eq!(
            stderr.contains(expected),
            SERVER_TEST_SPEED_ENFORCEMENT != Enforcement::Off,
            "{stderr}"
        );
    };

    let repo = TempRepo::new();
    repo.server("tests/beta.rs", PLAIN);
    repo.git(&["add", "-A"]);
    for mode in [&["--staged"][..], &["--base", "HEAD"]] {
        let (code, stderr) = repo.lint(mode);
        assert_eq!(code, exit, "{mode:?}: {stderr}");
        reported(&stderr, "mod beta;");
    }
    let (_, stderr) = repo.lint(&["--check-repo-guards", "--repo-guards-base", "HEAD"]);
    reported(&stderr, "mod beta;");

    let grown = TempRepo::new();
    grown.append(
        TEST_CARGO_CALLS_LIST,
        &format!("{CRATE}/tests/builds.rs again\n"),
    );
    grown.git(&["add", "-A"]);
    let (code, stderr) = grown.lint(&["--staged"]);
    assert_eq!(code, exit, "{stderr}");
    reported(&stderr, "목록은 줄어들기만 합니다");
}
