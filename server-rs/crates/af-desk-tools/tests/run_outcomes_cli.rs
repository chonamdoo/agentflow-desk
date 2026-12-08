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

const RUNS: [&str; 27] = [
    "p1/done-ok",
    "p1/user-abort",
    "p1/hold-abort",
    "p1/agent-abort",
    "p1/abort-pending",
    "p1/blocked-takeover",
    "p1/host-run",
    "p1/paged",
    "p1/seq-gap",
    "p1/no-events",
    "p1/merged-unreviewed",
    "p1/blocked-live",
    "p1/live-working",
    "p1/rule-violation",
    "p1/fail-unreviewed",
    "p1/merged-aborted",
    "p1/first-seq-4",
    "p1/empty-events",
    "p1/page-gap",
    "p1/no-run-done",
    "p1/mispaired-events",
    "p1/mispaired-cost",
    "p1/mispaired-summary",
    "p1/cost-empty",
    "p1/bad-cost-call",
    "p1/mispaired-cost-single",
    "p2/no-abort-record",
];

fn key(name: &str) -> String {
    let index = RUNS.iter().position(|r| *r == name).expect("known run");
    let (project, _) = name.split_once('/').expect("project/run");
    format!("{project}/0192f3a4-5b6c-7000-8000-{:012}", index + 1)
}

fn file_name(name: &str) -> String {
    name.replace('/', "_")
}

fn runs_args() -> Vec<String> {
    let mut args = Vec::new();
    args.extend(flag("--board", path("runs/board.json")));
    let single = [
        "p1/done-ok",
        "p1/user-abort",
        "p1/hold-abort",
        "p1/agent-abort",
        "p1/blocked-takeover",
        "p1/host-run",
        "p1/seq-gap",
        "p1/merged-unreviewed",
        "p1/rule-violation",
        "p1/fail-unreviewed",
        "p1/merged-aborted",
        "p1/first-seq-4",
        "p1/empty-events",
        "p1/no-run-done",
        "p1/mispaired-events",
        "p1/mispaired-cost",
        "p1/mispaired-summary",
        "p1/cost-empty",
        "p1/bad-cost-call",
        "p1/mispaired-cost-single",
        "p2/no-abort-record",
    ];
    for name in single {
        args.extend(flag(
            "--events",
            format!(
                "{}={}",
                key(name),
                path(&format!("runs/events/{}.jsonl", file_name(name)))
            ),
        ));
    }
    for (name, file) in [
        ("p1/paged", "p1_paged.1"),
        ("p1/paged", "p1_paged.2"),
        ("p1/page-gap", "p1_page-gap.1"),
        ("p1/page-gap", "p1_page-gap.2"),
    ] {
        args.extend(flag(
            "--events",
            format!(
                "{}={}",
                key(name),
                path(&format!("runs/events/{file}.jsonl"))
            ),
        ));
    }
    for name in [
        "p1/done-ok",
        "p1/rule-violation",
        "p1/fail-unreviewed",
        "p1/mispaired-summary",
    ] {
        args.extend(flag(
            "--summary",
            format!(
                "{}={}",
                key(name),
                path(&format!("runs/summary_{}.json", &name[3..]))
            ),
        ));
    }
    for name in [
        "p1/done-ok",
        "p1/blocked-takeover",
        "p1/user-abort",
        "p1/cost-empty",
        "p1/bad-cost-call",
        "p1/mispaired-cost-single",
    ] {
        args.extend(flag(
            "--cost",
            format!(
                "{}={}",
                key(name),
                path(&format!("runs/cost/{}.json", file_name(name)))
            ),
        ));
    }
    for name in ["p1/host-run", "p1/mispaired-cost"] {
        args.extend(flag(
            "--cost",
            format!("{}={}", key(name), path("runs/cost/since_multi.json")),
        ));
    }
    args
}

const GATE_LIVE: &str = "p1/0192f3a4-5b6c-7000-8000-000000000901";
const GATE_ABORTED: &str = "p1/0192f3a4-5b6c-7000-8000-000000000902";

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
        format!("{GATE_ABORTED}={}", path("gate_pass/summary_aborted.json")),
    ));
    args.extend(flag(
        "--events",
        format!("{GATE_ABORTED}={}", path("gate_pass/events_aborted.jsonl")),
    ));
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0));
    let report = stdout(&out);
    assert!(report.contains(&format!("| {GATE_ABORTED} | 3 중단 |")));
    assert!(report.contains(&format!("| {GATE_LIVE} | 1 진행 중 |")));
    assert_eq!(report, expected("gate_pass.txt"));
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
    args.extend(flag("--after-seq", format!("{}=3", key("p1/first-seq-4"))));
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains(&format!("| {} | 6 완료 | - | - |", key("p1/first-seq-4"))));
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
    let live = path("gate_pass/summary_aborted.json");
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
        flag("--summary", format!("{GATE_ABORTED}={live}")),
        flag("--summary", format!("{GATE_ABORTED}={live}")),
    ]
    .concat();
    assert_eq!(with_board(duplicate), Some(2));
    assert_eq!(
        with_board(flag("--cost", format!("{GATE_ABORTED}={live}")).to_vec()),
        Some(2)
    );
    assert_eq!(
        with_board(flag("--summary", format!("{GATE_ABORTED}={board}")).to_vec()),
        Some(2)
    );
    let events = path("gate_pass/events_aborted.jsonl");
    let overflow = [
        flag("--events", format!("{GATE_ABORTED}={events}")),
        flag("--after-seq", format!("{GATE_ABORTED}={}", u64::MAX)),
    ]
    .concat();
    assert_eq!(with_board(overflow), Some(2));
}

#[test]
fn seq_overflow_in_an_event_line_is_input_incomplete_not_a_panic() {
    let dir = std::env::temp_dir().join(format!("af-run-outcomes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let events = dir.join("overflow.jsonl");
    let run_id = "0192f3a4-5b6c-7000-8000-000000000902";
    let line = format!(
        "{{\"schema\":\"af-events/1\",\"name\":\"run.created\",\"attributes\":{{\"agent_flow.run_id\":\"{run_id}\",\"agent_flow.seq\":{}}}}}\n",
        u64::MAX
    );
    std::fs::write(&events, line).expect("write events");
    let mut args = Vec::new();
    args.extend(flag("--board", path("gate_pass/board.json")));
    args.extend(flag(
        "--events",
        format!("{GATE_ABORTED}={}", events.display()),
    ));
    args.extend(flag(
        "--after-seq",
        format!("{GATE_ABORTED}={}", u64::MAX - 1),
    ));
    let out = run(&args);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("seq 범위 초과"));
}
