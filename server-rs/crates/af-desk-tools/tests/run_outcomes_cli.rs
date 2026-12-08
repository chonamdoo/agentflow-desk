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
    let single = [
        "done-ok",
        "user-abort",
        "hold-abort",
        "agent-abort",
        "blocked-takeover",
        "host-run",
        "seq-gap",
        "merged-unreviewed",
        "rule-violation",
        "fail-unreviewed",
        "merged-aborted",
        "first-seq-4",
        "empty-events",
        "no-run-done",
    ];
    for name in single {
        args.extend(flag(
            "--events",
            format!(
                "p1/{name}={}",
                path(&format!("runs/events/p1_{name}.jsonl"))
            ),
        ));
    }
    for (key, file) in [
        ("p1/paged", "p1_paged.1"),
        ("p1/paged", "p1_paged.2"),
        ("p1/page-gap", "p1_page-gap.1"),
        ("p1/page-gap", "p1_page-gap.2"),
        ("p2/no-abort-record", "p2_no-abort-record"),
    ] {
        args.extend(flag(
            "--events",
            format!("{key}={}", path(&format!("runs/events/{file}.jsonl"))),
        ));
    }
    for name in [
        "done-ok",
        "rule-violation",
        "fail-unreviewed",
        "observe-pass-live",
    ] {
        args.extend(flag(
            "--summary",
            format!("p1/{name}={}", path(&format!("runs/summary_{name}.json"))),
        ));
    }
    for name in ["done-ok", "host-run", "blocked-takeover", "user-abort"] {
        args.extend(flag(
            "--cost",
            format!("p1/{name}={}", path(&format!("runs/cost/p1_{name}.json"))),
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
fn after_seq_accepts_a_continuation_page_that_starts_late() {
    let mut args = runs_args();
    args.extend(flag("--after-seq", "p1/first-seq-4=3".to_string()));
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("| p1/first-seq-4 | 6 완료 | - | - |"));
}

#[test]
fn bad_arguments_and_inputs_exit_two() {
    assert_eq!(run(&[]).status.code(), Some(2));
    assert_eq!(
        run(&flag("--events", "p1/x=missing".to_string()))
            .status
            .code(),
        Some(2)
    );
    let usage = path("context/usage.csv");
    for orphan in [
        flag("--events", format!("p1/x={usage}")),
        flag("--summary", format!("p1/x={usage}")),
        flag("--cost", format!("p1/x={usage}")),
    ] {
        let mut args: Vec<String> = flag("--usage", usage.clone()).to_vec();
        args.extend(orphan);
        assert_eq!(run(&args).status.code(), Some(2), "{args:?}");
    }
    let board = path("gate_pass/board.json");
    let live = path("gate_pass/summary_gate-live.json");
    let with_board = |extra: Vec<String>| {
        let mut args: Vec<String> = flag("--board", board.clone()).to_vec();
        args.extend(extra);
        run(&args).status.code()
    };
    assert_eq!(
        with_board(flag("--summary", format!("p1/unknown={live}")).to_vec()),
        Some(2)
    );
    let duplicate = [
        flag("--summary", format!("p1/gate-live={live}")),
        flag("--summary", format!("p1/gate-live={live}")),
    ]
    .concat();
    assert_eq!(with_board(duplicate), Some(2));
    assert_eq!(
        with_board(flag("--cost", format!("p1/gate-live={live}")).to_vec()),
        Some(2)
    );
    assert_eq!(
        with_board(flag("--summary", format!("p1/gate-live={board}")).to_vec()),
        Some(2)
    );
}
