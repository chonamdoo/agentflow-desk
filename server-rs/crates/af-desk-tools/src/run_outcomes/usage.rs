use std::collections::BTreeMap;

pub const HEADER: &str = "ts,sessionId,turnId,projectId,provider,model,role,inputTokens,outputTokens,cacheReadTokens,cacheWriteTokens,reasoningTokens,reportedCostUsd,costUsd,costSource,source,threadId,turnKind,apiRequestCount,lastContextTokens,cacheWrite5mTokens,cacheWrite1hTokens,idleGapMs,prefixSha256,peakContextTokens,startedAt";

pub const DROP_MIN_PREV_TOKENS: i64 = 10_000;
pub const DROP_CEILING_PERCENT: i64 = 65;
pub const IDLE_BUCKET_LABELS: [&str; 3] = ["<5m", "5m-<1h", ">=1h"];

const IDLE_5M_MS: i64 = 300_000;
const IDLE_1H_MS: i64 = 3_600_000;
const COMPACTION_KIND: &str = "compaction";

pub struct ThreadStats {
    pub thread_id: String,
    pub turns: usize,
    pub input_median: i64,
    pub input_p90: i64,
    pub cache_read: i64,
    pub cache_total: i64,
    pub compactions: usize,
    pub context_drops: usize,
    pub prefix_changes: usize,
    pub peak_context: Option<i64>,
    pub idle_cache_write: [i64; 3],
}

pub enum UsageOutcome {
    Table(Vec<ThreadStats>),
    Incomplete(String),
}

#[derive(Default)]
struct Acc {
    inputs: Vec<i64>,
    cache_read: i64,
    cache_total: i64,
    compactions: usize,
    context_drops: usize,
    prefix_changes: usize,
    peak_context: Option<i64>,
    idle_cache_write: [i64; 3],
    prev_context: Option<i64>,
    prev_prefix: Option<String>,
}

pub fn analyze(text: &str) -> UsageOutcome {
    let records = parse_csv(text);
    let Some((header, rows)) = records.split_first() else {
        return UsageOutcome::Incomplete("머리줄 없음".to_string());
    };
    if header.join(",") != HEADER {
        return UsageOutcome::Incomplete("머리줄 불일치".to_string());
    }
    let columns: Vec<&str> = HEADER.split(',').collect();
    let col = |name: &str| {
        columns
            .iter()
            .position(|c| *c == name)
            .unwrap_or(usize::MAX)
    };
    let (c_in, c_read, c_write) = (
        col("inputTokens"),
        col("cacheReadTokens"),
        col("cacheWriteTokens"),
    );
    let (c_thread, c_kind, c_last) = (col("threadId"), col("turnKind"), col("lastContextTokens"));
    let (c_idle, c_prefix, c_peak) = (
        col("idleGapMs"),
        col("prefixSha256"),
        col("peakContextTokens"),
    );

    let mut threads: BTreeMap<String, Acc> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let line = index + 2;
        if row.len() != columns.len() {
            return UsageOutcome::Incomplete(format!("{line}행 열 개수 {}", row.len()));
        }
        let int = |c: usize| row[c].parse::<i64>().ok();
        let (Some(input), Some(read), Some(write), Some(last)) =
            (int(c_in), int(c_read), int(c_write), int(c_last))
        else {
            return UsageOutcome::Incomplete(format!("{line}행 숫자 해석 실패"));
        };
        let optional = |c: usize| -> Result<Option<i64>, ()> {
            if row[c].is_empty() {
                Ok(None)
            } else {
                row[c].parse::<i64>().map(Some).map_err(|_| ())
            }
        };
        let (Ok(idle), Ok(peak)) = (optional(c_idle), optional(c_peak)) else {
            return UsageOutcome::Incomplete(format!("{line}행 숫자 해석 실패"));
        };
        let acc = threads.entry(row[c_thread].clone()).or_default();
        let turn_input = input + read + write;
        acc.inputs.push(turn_input);
        acc.cache_read += read;
        acc.cache_total += turn_input;
        if row[c_kind] == COMPACTION_KIND {
            acc.compactions += 1;
        }
        if last > 0 {
            if let Some(prev) = acc.prev_context
                && prev >= DROP_MIN_PREV_TOKENS
                && last.saturating_mul(100) <= prev.saturating_mul(DROP_CEILING_PERCENT)
            {
                acc.context_drops += 1;
            }
            acc.prev_context = Some(last);
        }
        let prefix = &row[c_prefix];
        if let Some(prev) = &acc.prev_prefix
            && !prefix.is_empty()
            && prev != prefix
        {
            acc.prefix_changes += 1;
        }
        if !prefix.is_empty() {
            acc.prev_prefix = Some(prefix.clone());
        }
        if let Some(peak) = peak {
            acc.peak_context = Some(acc.peak_context.map_or(peak, |p| p.max(peak)));
        }
        if let Some(gap) = idle {
            let bucket = if gap < IDLE_5M_MS {
                0
            } else if gap < IDLE_1H_MS {
                1
            } else {
                2
            };
            acc.idle_cache_write[bucket] += write;
        }
    }

    UsageOutcome::Table(
        threads
            .into_iter()
            .map(|(thread_id, mut acc)| {
                acc.inputs.sort_unstable();
                ThreadStats {
                    thread_id,
                    turns: acc.inputs.len(),
                    input_median: nearest_rank(&acc.inputs, 50),
                    input_p90: nearest_rank(&acc.inputs, 90),
                    cache_read: acc.cache_read,
                    cache_total: acc.cache_total,
                    compactions: acc.compactions,
                    context_drops: acc.context_drops,
                    prefix_changes: acc.prefix_changes,
                    peak_context: acc.peak_context,
                    idle_cache_write: acc.idle_cache_write,
                }
            })
            .collect(),
    )
}

fn nearest_rank(sorted: &[i64], percent: usize) -> i64 {
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted[rank - 1]
}

fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cell.push(ch);
            }
            continue;
        }
        match ch {
            '"' => quoted = true,
            ',' => record.push(std::mem::take(&mut cell)),
            '\r' => {}
            '\n' => {
                record.push(std::mem::take(&mut cell));
                if !(record.len() == 1 && record[0].is_empty()) {
                    records.push(std::mem::take(&mut record));
                } else {
                    record.clear();
                }
            }
            other => cell.push(other),
        }
    }
    if !cell.is_empty() || !record.is_empty() {
        record.push(cell);
        records.push(record);
    }
    records
}
