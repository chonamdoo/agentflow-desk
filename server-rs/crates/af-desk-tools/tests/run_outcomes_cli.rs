use std::path::PathBuf;
use std::process::{Command, Output};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run_outcomes")
}

fn run(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_af-desk-tools"))
        .arg("run-outcomes")
        .args(args)
        .output()
        .expect("spawn af-desk-tools")
}

fn path(relative: &str) -> String {
    fixtures().join(relative).display().to_string()
}

fn flag(name: &str, value: String) -> [String; 2] {
    [name.to_string(), value]
}

fn runs_args() -> Vec<String> {
    let mut args = Vec::new();
    args.extend(flag("--board", path("runs/board.json")));
    let events = [
        ("p1/done-ok", "p1_done-ok.jsonl"),
        ("p1/user-abort", "p1_user-abort.jsonl"),
        ("p1/hold-abort", "p1_hold-abort.jsonl"),
        ("p1/legacy-abort", "p1_legacy-abort.jsonl"),
        ("p1/blocked-takeover", "p1_blocked-takeover.jsonl"),
        ("p1/host-run", "p1_host-run.jsonl"),
        ("p1/paged", "p1_paged.1.jsonl"),
        ("p1/paged", "p1_paged.2.jsonl"),
        ("p1/seq-gap", "p1_seq-gap.jsonl"),
        ("p1/merged-unreviewed", "p1_merged-unreviewed.jsonl"),
        ("p1/rule-violation", "p1_rule-violation.jsonl"),
        ("p2/no-abort-record", "p2_no-abort-record.jsonl"),
    ];
    for (key, file) in events {
        args.extend(flag(
            "--events",
            format!("{key}={}", path(&format!("runs/events/{file}"))),
        ));
    }
    for name in ["done-ok", "observe-pass-live", "rule-violation"] {
        args.extend(flag(
            "--summary",
            format!("p1/{name}={}", path(&format!("runs/summary_{name}.json"))),
        ));
    }
    args
}

fn expected(name: &str) -> String {
    std::fs::read_to_string(path(&format!("expected/{name}"))).expect("expected report")
}

fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).expect("utf8 stdout")
}

#[test]
fn run_classification_report_matches_expected_bytes() {
    let out = run(&runs_args());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout(&out), expected("runs.txt"));
}

#[test]
fn all_observe_gates_pass_but_desired_not_done_is_not_completed() {
    let mut args = Vec::new();
    args.extend(flag("--board", path("gate_pass/board.json")));
    args.extend(flag(
        "--summary",
        format!("p1/gate-live={}", path("gate_pass/summary_gate-live.json")),
    ));
    args.extend(flag(
        "--summary",
        format!("p1/gate-done={}", path("gate_pass/summary_gate-done.json")),
    ));
    args.extend(flag(
        "--events",
        format!("p1/gate-done={}", path("gate_pass/events_gate-done.jsonl")),
    ));
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), expected("gate_pass.txt"));
}

#[test]
fn context_efficiency_table_matches_expected_bytes() {
    let out = run(&flag("--usage", path("context/usage.csv")));
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout(&out), expected("context.txt"));
}

#[test]
fn mismatched_usage_header_reports_input_incomplete_and_fails() {
    let mut args = runs_args();
    args.extend(flag("--usage", path("context/usage_bad_header.csv")));
    let out = run(&args);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), expected("bad_header.txt"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("입력 불완전"));
}

#[test]
fn usage_errors_exit_two() {
    assert_eq!(run(&[]).status.code(), Some(2));
    assert_eq!(
        run(&flag("--events", "p1/x=missing".to_string()))
            .status
            .code(),
        Some(2)
    );
    let mut args = Vec::new();
    args.extend(flag("--board", path("gate_pass/board.json")));
    args.extend(flag(
        "--summary",
        format!("p1/unknown={}", path("gate_pass/summary_gate-live.json")),
    ));
    assert_eq!(run(&args).status.code(), Some(2));
}
