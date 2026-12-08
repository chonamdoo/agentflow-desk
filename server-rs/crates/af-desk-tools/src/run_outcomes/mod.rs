mod classify;
mod usage;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;

use classify::{Board, Class, Events, Outcome};
use serde_json::Value;
use usage::{DROP_PERCENT, IDLE_BUCKET_LABELS, ThreadStats, UsageOutcome};

const USAGE: &str = "Usage: af-desk-tools run-outcomes [--board <file>] [--summary <project>/<run>=<file>]... [--events <project>/<run>=<file>]... [--usage <file>]";

#[derive(Default)]
struct Options {
    board: Option<String>,
    summaries: BTreeMap<String, String>,
    events: BTreeMap<String, Vec<String>>,
    usage: Option<String>,
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let options = match parse_args(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            let _ = writeln!(stdout, "{USAGE}");
            return 0;
        }
        Err(message) => {
            let _ = writeln!(stderr, "ERROR: {message}");
            let _ = writeln!(stderr, "{USAGE}");
            return 2;
        }
    };
    match build_report(&options) {
        Ok((report, complete)) => {
            let _ = stdout.write_all(report.as_bytes());
            if complete {
                0
            } else {
                let _ = writeln!(stderr, "ERROR: 입력 불완전: 사용량 CSV를 읽지 못했다");
                1
            }
        }
        Err(message) => {
            let _ = writeln!(stderr, "ERROR: {message}");
            2
        }
    }
}

fn parse_args(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        if flag == "-h" || flag == "--help" {
            return Ok(None);
        }
        let value = args
            .get(i + 1)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("{flag} 값이 필요하다"))?;
        match flag {
            "--board" => options.board = Some(value.clone()),
            "--usage" => options.usage = Some(value.clone()),
            "--summary" | "--events" => {
                let (key, path) = value
                    .split_once('=')
                    .filter(|(k, p)| k.contains('/') && !p.is_empty())
                    .ok_or_else(|| format!("{flag}는 <project>/<run>=<file> 형식이다"))?;
                if flag == "--summary" {
                    options.summaries.insert(key.to_string(), path.to_string());
                } else {
                    options
                        .events
                        .entry(key.to_string())
                        .or_default()
                        .push(path.to_string());
                }
            }
            other => return Err(format!("알 수 없는 인자: {other}")),
        }
        i += 2;
    }
    if options.board.is_none() && options.usage.is_none() {
        return Err("--board와 --usage 가운데 하나는 필요하다".to_string());
    }
    Ok(Some(options))
}

fn read_file(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn build_report(options: &Options) -> Result<(String, bool), String> {
    let mut out = String::from("run-outcomes report\n");
    let mut complete = true;
    if let Some(path) = &options.board {
        let board = classify::parse_board(&read_file(path)?)?;
        for key in options.summaries.keys().chain(options.events.keys()) {
            if !board.runs.contains_key(key) {
                return Err(format!("board에 없는 run: {key}"));
            }
        }
        write_runs(&mut out, &board, options)?;
    }
    if let Some(path) = &options.usage {
        match usage::analyze(&read_file(path)?) {
            UsageOutcome::Table(threads) => write_context(&mut out, &threads),
            UsageOutcome::Incomplete(reason) => {
                complete = false;
                let _ = writeln!(out, "\n== 문맥 효율 (스레드별) ==");
                let _ = writeln!(out, "입력 불완전: {reason}");
            }
        }
    }
    Ok((out, complete))
}

fn write_runs(out: &mut String, board: &Board, options: &Options) -> Result<(), String> {
    let mut outcomes: Vec<(&String, Outcome)> = Vec::new();
    let mut events_by_run: BTreeMap<&String, Events> = BTreeMap::new();
    for (key, run) in &board.runs {
        let events = match options.events.get(key) {
            Some(paths) => {
                let texts = paths
                    .iter()
                    .map(|p| read_file(p))
                    .collect::<Result<Vec<_>, _>>()?;
                Some(classify::parse_events(&texts))
            }
            None => None,
        };
        let observed_fail = match options.summaries.get(key) {
            Some(path) => {
                let summary: Value = serde_json::from_str(&read_file(path)?)
                    .map_err(|e| format!("{path}: summary JSON: {e}"))?;
                classify::last_observed_failed(&summary)
            }
            None => false,
        };
        let merged = board.merged.get(key).copied().unwrap_or(false);
        let outcome = classify::classify(run, merged, events.as_ref(), observed_fail);
        if outcome.class.is_terminal()
            && let Some(events) = events
        {
            events_by_run.insert(key, events);
        }
        outcomes.push((key, outcome));
    }

    let terminal = outcomes
        .iter()
        .filter(|(_, o)| o.class.is_terminal())
        .count();
    let _ = writeln!(out, "\n== run 분류 ==");
    let _ = writeln!(
        out,
        "run {}건 (끝 상태 분모 {terminal}건, 분모 밖 {}건)",
        outcomes.len(),
        outcomes.len() - terminal
    );
    let _ = writeln!(out, "| 순서 | 분류 | 건수 |\n|---|---|---|");
    for class in Class::ALL {
        let count = outcomes.iter().filter(|(_, o)| o.class == class).count();
        let _ = writeln!(out, "| {} | {} | {count} |", class.number(), class.label());
        let mut subs: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, o) in outcomes.iter().filter(|(_, o)| o.class == class) {
            if o.sub != "-" {
                *subs.entry(o.sub.as_str()).or_default() += 1;
            }
        }
        for (sub, n) in subs {
            let _ = writeln!(out, "| {} | ↳ {sub} | {n} |", class.number());
        }
    }
    let mismatched = outcomes
        .iter()
        .filter(|(_, o)| o.class == Class::InProgress && o.detail != "-")
        .count();
    let _ = writeln!(out, "pr.merged 어긋남: {mismatched}건");

    let _ = writeln!(out, "\n| run | 분류 | 세부 |\n|---|---|---|");
    for (key, o) in &outcomes {
        let _ = writeln!(
            out,
            "| {key} | {} {} | {} |",
            o.class.number(),
            o.class.label(),
            o.detail
        );
    }

    let count_class = |c: Class| outcomes.iter().filter(|(_, o)| o.class == c).count();
    let user_aborts = outcomes
        .iter()
        .filter(|(_, o)| o.class == Class::Aborted && o.sub == "user")
        .count();
    let outside = outcomes
        .iter()
        .filter(|(_, o)| o.class.is_terminal() && o.desk_outside_worker)
        .count();
    let _ = writeln!(out, "\n== 지표 ==");
    let _ = writeln!(
        out,
        "완료 비율: {}",
        ratio(count_class(Class::Completed), terminal)
    );
    let _ = writeln!(out, "사람 중단 비율: {}", ratio(user_aborts, terminal));
    let _ = writeln!(out, "Desk 밖 워커 비율: {}", ratio(outside, terminal));
    let _ = writeln!(
        out,
        "미검증 병합 수: {}",
        count_class(Class::UnreviewedMerge)
    );
    let refused: Vec<&str> = board
        .requests
        .iter()
        .filter_map(|(_, r)| r.refused.as_deref())
        .collect();
    let _ = writeln!(
        out,
        "시작 거부 수: {} (요청 {}건, run 분모와 분리)",
        refused.len(),
        board.requests.len()
    );

    write_distribution(
        out,
        "run.blocked.reason",
        events_by_run
            .values()
            .flat_map(|e| e.blocked_reasons.iter()),
    );
    write_distribution(
        out,
        "attempt.reserved.cause",
        events_by_run.values().flat_map(|e| e.attempt_causes.iter()),
    );
    write_distribution(
        out,
        "requests[].state",
        board.requests.iter().map(|(_, r)| &r.state),
    );
    write_distribution(out, "requests[].refused", refused.iter().copied());
    Ok(())
}

fn write_distribution<'a, S: AsRef<str> + 'a>(
    out: &mut String,
    title: &str,
    values: impl Iterator<Item = S>,
) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for value in values {
        *counts.entry(value.as_ref().to_string()).or_default() += 1;
    }
    let _ = writeln!(out, "\n{title} 분포");
    if counts.is_empty() {
        let _ = writeln!(out, "(없음)");
        return;
    }
    let _ = writeln!(out, "| 값 | 건수 |\n|---|---|");
    for (value, n) in counts {
        let _ = writeln!(out, "| {value} | {n} |");
    }
}

fn ratio(numerator: usize, denominator: usize) -> String {
    if denominator == 0 {
        return format!("{numerator}/{denominator}");
    }
    format!(
        "{numerator}/{denominator} ({})",
        percent(numerator as i64, denominator as i64)
    )
}

fn percent(numerator: i64, denominator: i64) -> String {
    let permille =
        (i128::from(numerator) * 1000 + i128::from(denominator) / 2) / i128::from(denominator);
    format!("{}.{}%", permille / 10, permille % 10)
}

fn write_context(out: &mut String, threads: &[ThreadStats]) {
    let _ = writeln!(out, "\n== 문맥 효율 (스레드별) ==");
    let _ = writeln!(
        out,
        "턴당 입력 = inputTokens+cacheReadTokens+cacheWriteTokens, 백분위는 nearest-rank. 문맥 급감 기준 {DROP_PERCENT}% 초과. 프리픽스는 비어 있지 않은 이웃 값만 비교."
    );
    let _ = write!(
        out,
        "| threadId | 턴 | 입력 중앙값 | 입력 p90 | 캐시 적중 | 컴팩션 | 문맥 급감 | 프리픽스 교체 | 문맥 정점"
    );
    for label in IDLE_BUCKET_LABELS {
        let _ = write!(out, " | 유휴 {label} 캐시 재기록");
    }
    let _ = writeln!(out, " |");
    let _ = writeln!(out, "|{}", "---|".repeat(9 + IDLE_BUCKET_LABELS.len()));
    for t in threads {
        let hit = if t.cache_total == 0 {
            "-".to_string()
        } else {
            percent(t.cache_read, t.cache_total)
        };
        let peak = t.peak_context.map_or("-".to_string(), |p| p.to_string());
        let id = if t.thread_id.is_empty() {
            "(빈 값)"
        } else {
            &t.thread_id
        };
        let _ = write!(
            out,
            "| {id} | {} | {} | {} | {hit} | {} | {} | {} | {peak}",
            t.turns, t.input_median, t.input_p90, t.compactions, t.context_drops, t.prefix_changes
        );
        for v in t.idle_cache_write {
            let _ = write!(out, " | {v}");
        }
        let _ = writeln!(out, " |");
    }
    let _ = writeln!(
        out,
        "표본 관문(끝난 run 30건 또는 14일 가운데 늦은 쪽) 전에는 차단·승격의 근거가 아니다."
    );
}
