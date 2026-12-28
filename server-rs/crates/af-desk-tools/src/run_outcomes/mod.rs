pub mod classify;
pub mod improvement;
pub mod usage;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;

use classify::{Board, Class, CostEvidence, Inputs, Outcome, SummaryEvidence};
use serde_json::Value;
use usage::{
    DROP_CEILING_PERCENT, DROP_MIN_PREV_TOKENS, IDLE_BUCKET_LABELS, ThreadStats, UsageOutcome,
};

const USAGE: &str = "Usage: af-desk-tools run-outcomes [--board <file>] [--summary <project>/<run>=<file>] [--events <project>/<run>=<file>]... [--after-seq <project>/<run>=<n>] [--cost <project>/<run>=<file>] [--usage <file>] | --improvement <before.json> [--compare <after.json>]";

#[derive(Default)]
struct Options {
    board: Option<String>,
    summaries: BTreeMap<String, String>,
    events: BTreeMap<String, Vec<String>>,
    after_seq: BTreeMap<String, u64>,
    costs: BTreeMap<String, String>,
    usage: Option<String>,
    improvement: Option<String>,
    compare: Option<String>,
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
    if let Some(path) = options.improvement.as_deref() {
        let result = match options.compare.as_deref() {
            Some(after_path) => improvement::run_compare_files(path, after_path),
            None => improvement::run_file(path),
        };
        return match result {
            Ok(result) => {
                let _ = stdout.write_all(result.json_line.as_bytes());
                result.exit_code
            }
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: {err}");
                2
            }
        };
    }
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
            "--board" => {
                if options.board.replace(value.clone()).is_some() {
                    return Err("--board: duplicate_flag".to_string());
                }
            }
            "--usage" => {
                if options.usage.replace(value.clone()).is_some() {
                    return Err("--usage: duplicate_flag".to_string());
                }
            }
            "--improvement" => {
                if options.improvement.replace(value.clone()).is_some() {
                    return Err("--improvement: duplicate_flag".to_string());
                }
            }
            "--compare" => {
                if options.compare.replace(value.clone()).is_some() {
                    return Err("--compare: duplicate_flag".to_string());
                }
            }
            "--summary" | "--events" | "--cost" | "--after-seq" => {
                let (key, rest) = value
                    .split_once('=')
                    .filter(|(k, p)| k.contains('/') && !p.is_empty())
                    .ok_or_else(|| format!("{flag}는 <project>/<run>=<값> 형식이다"))?;
                insert_keyed(&mut options, flag, key, rest)?;
            }
            other => return Err(format!("알 수 없는 인자: {other}")),
        }
        i += 2;
    }
    let per_run = !options.summaries.is_empty()
        || !options.events.is_empty()
        || !options.costs.is_empty()
        || !options.after_seq.is_empty();
    let has_legacy = options.board.is_some() || options.usage.is_some() || per_run;
    if options.compare.is_some() && options.improvement.is_none() {
        return Err("--compare: missing_improvement".to_string());
    }
    if options.improvement.is_some() {
        if has_legacy {
            return Err("--improvement: conflicting_flag".to_string());
        }
        return Ok(Some(options));
    }
    if options.board.is_none() && options.usage.is_none() {
        return Err("--board와 --usage 가운데 하나는 필요하다".to_string());
    }
    if per_run && options.board.is_none() {
        return Err("--summary, --events, --cost, --after-seq는 --board와 함께 쓴다".to_string());
    }
    if let Some(key) = options
        .after_seq
        .keys()
        .find(|k| !options.events.contains_key(*k))
    {
        return Err(format!("--after-seq {key}에 맞는 --events가 없다"));
    }
    Ok(Some(options))
}

fn insert_keyed(options: &mut Options, flag: &str, key: &str, rest: &str) -> Result<(), String> {
    let duplicate = || format!("{flag} 키가 겹친다: {key}");
    match flag {
        "--events" => options
            .events
            .entry(key.to_string())
            .or_default()
            .push(rest.to_string()),
        "--summary" => {
            if options
                .summaries
                .insert(key.to_string(), rest.to_string())
                .is_some()
            {
                return Err(duplicate());
            }
        }
        "--cost" => {
            if options
                .costs
                .insert(key.to_string(), rest.to_string())
                .is_some()
            {
                return Err(duplicate());
            }
        }
        _ => {
            let n = rest
                .parse::<u64>()
                .ok()
                .filter(|n| *n < u64::MAX)
                .ok_or_else(|| format!("--after-seq 값은 u64::MAX 미만의 정수다: {rest}"))?;
            if options.after_seq.insert(key.to_string(), n).is_some() {
                return Err(duplicate());
            }
        }
    }
    Ok(())
}

fn read_file(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn build_report(options: &Options) -> Result<(String, bool), String> {
    let mut out = String::from("run-outcomes report\n");
    let mut complete = true;
    if let Some(path) = &options.board {
        let board = classify::parse_board(&read_file(path)?)?;
        let keys = options
            .summaries
            .keys()
            .chain(options.events.keys())
            .chain(options.costs.keys());
        for key in keys {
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
    for (key, run) in &board.runs {
        let run_id = key.split_once('/').map_or(key.as_str(), |(_, r)| r);
        let events = match options.events.get(key) {
            Some(paths) => {
                let pages = paths
                    .iter()
                    .map(|p| read_file(p).map(|text| (p.clone(), text)))
                    .collect::<Result<Vec<_>, _>>()?;
                let after = options.after_seq.get(key).copied().unwrap_or(0);
                Some(classify::parse_events(&pages, after, run_id))
            }
            None => None,
        };
        let mut input_problem = None;
        let observed_fail = match options.summaries.get(key) {
            Some(path) => {
                let summary: Value = serde_json::from_str(&read_file(path)?)
                    .map_err(|e| format!("{path}: summary JSON: {e}"))?;
                match classify::read_summary(&summary, run_id)
                    .map_err(|e| format!("{path}: {e}"))?
                {
                    SummaryEvidence::ObservedFail(fail) => fail,
                    SummaryEvidence::Mispaired(problem) => {
                        input_problem.get_or_insert(problem);
                        false
                    }
                }
            }
            None => false,
        };
        let host_only = match options.costs.get(key) {
            Some(path) => match classify::parse_cost(&read_file(path)?, run_id)
                .map_err(|e| format!("{path}: {e}"))?
            {
                CostEvidence::HostOnly(host) => Some(host),
                CostEvidence::Empty => None,
                CostEvidence::Mispaired(problem) => {
                    input_problem.get_or_insert(problem);
                    None
                }
            },
            None => None,
        };
        let inputs = Inputs {
            merged: board.merged.get(key).copied().unwrap_or(false),
            events: events.as_ref(),
            observed_fail,
            host_only,
            input_problem,
        };
        outcomes.push((key, classify::classify(run, &inputs)));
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
    let mismatched = outcomes.iter().filter(|(_, o)| o.merged_mismatch).count();
    let _ = writeln!(out, "pr.merged 어긋남: {mismatched}건");

    let _ = writeln!(out, "\n| run | 분류 | 세부 | 워커 |\n|---|---|---|---|");
    for (key, o) in &outcomes {
        let worker = match o.host_only {
            Some(true) => "host",
            Some(false) => "desk",
            None => "-",
        };
        let _ = writeln!(
            out,
            "| {key} | {} {} | {} | {worker} |",
            o.class.number(),
            o.class.label(),
            o.detail
        );
    }

    let count_class = |c: Class| outcomes.iter().filter(|(_, o)| o.class == c).count();
    let with_cost: Vec<&Outcome> = outcomes
        .iter()
        .map(|(_, o)| o)
        .filter(|o| o.class.is_terminal() && o.host_only.is_some())
        .collect();
    let outside = with_cost
        .iter()
        .filter(|o| o.host_only == Some(true))
        .count();
    let _ = writeln!(out, "\n== 지표 ==");
    let _ = writeln!(
        out,
        "완료 비율: {}",
        ratio(count_class(Class::Completed), terminal)
    );
    let _ = writeln!(out, "사람 중단 비율: - (af-events/1에 중단 원인 없음)");
    let _ = writeln!(
        out,
        "Nara 밖 워커 비율(cost.call kind가 전부 host, 비용 파일이 있는 끝 상태 run 기준): {} (비용 파일 없음 {}건)",
        ratio(outside, with_cost.len()),
        terminal - with_cost.len()
    );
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
        "턴당 입력 = inputTokens+cacheReadTokens+cacheWriteTokens, 백분위는 nearest-rank. 문맥 급감: 직전 {DROP_MIN_PREV_TOKENS} 이상이고 현재가 0 초과이며 직전의 {DROP_CEILING_PERCENT}% 이하(ADR-0022 감지기와 같은 규칙, 0은 미측정이라 건너뜀). 프리픽스는 비어 있지 않은 이웃 값만 비교."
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
        let _ = write!(
            out,
            "| {} | {} | {} | {} | {hit} | {} | {} | {} | {peak}",
            t.thread_id,
            t.turns,
            t.input_median,
            t.input_p90,
            t.compactions,
            t.context_drops,
            t.prefix_changes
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
