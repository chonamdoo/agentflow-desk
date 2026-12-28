use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use af_protocol::{ImprovementInput, ImprovementSample};

use crate::improvement_collectors::backlog_signal::check_backlog;
use crate::improvement_collectors::coding_helpers::{
    binds_to_scoped_code_path, dedup_evidence_by_reference, is_non_blank_id,
};
use crate::improvement_collectors::coding_signals::{
    CodeFileContent, filter_artifact_files, normalize_error_signature, slugify,
};
use crate::improvement_collectors::scope_guard::ScopeGuard;
use crate::improvement_collectors::{
    BacklogItemRecord, CandidateScope, EffortLevel, EvidenceKind, EvidenceRef, EvidenceStrength,
    HistorySessionRecord, ImpactLevel, ImprovementScope, RawCandidate, RunOutcomeEntry,
    SignalFamily, SignalOutcome, SignalStatus, UsageEntryRecord,
};
use crate::run_outcomes::usage::{self, UsageOutcome};

pub const SIGNAL_PERFORMANCE: &str = "performance";
pub const SIGNAL_RECURRENCE: &str = "recurrence";
pub const SIGNAL_UNUSED_CODE: &str = "unused_code";
pub const SIGNAL_COST: &str = "cost";
pub const SIGNAL_BACKLOG: &str = "backlog";

pub struct AdditionalOutput {
    pub signals: Vec<SignalOutcome>,
    pub candidates: Vec<RawCandidate>,
    pub unverified_scope: Vec<String>,
    pub observed_general_run_ids: BTreeSet<String>,
    pub observed_coding_run_ids: BTreeSet<String>,
}

pub struct AdditionalInput<'a> {
    pub code_files: &'a [CodeFileContent],
    pub history_sessions: &'a [HistorySessionRecord],
    pub run_outcomes: &'a [RunOutcomeEntry],
    pub usage_entries: &'a [UsageEntryRecord],
    pub usage_csv: Option<&'a str>,
    pub backlog_items: &'a [BacklogItemRecord],
    pub validated_improvement: Option<&'a ImprovementInput>,
    pub as_of_ms: i64,
}

pub fn collect_additional_signals(
    guard: &ScopeGuard,
    input: &AdditionalInput<'_>,
) -> AdditionalOutput {
    let scoped_paths: BTreeSet<&str> = input
        .code_files
        .iter()
        .map(|f| f.rel_path.as_str())
        .collect();
    let mut signals = Vec::new();
    let mut candidates = Vec::new();
    let mut unverified_scope = Vec::new();
    let mut observed_general_run_ids = BTreeSet::new();
    let mut observed_coding_run_ids = BTreeSet::new();

    let (sig_perf, mut cand_perf, perf_note) = check_performance(
        guard,
        &scoped_paths,
        input,
        &mut observed_general_run_ids,
        &mut observed_coding_run_ids,
    );
    signals.push(sig_perf);
    candidates.append(&mut cand_perf);
    if let Some(note) = perf_note {
        unverified_scope.push(note);
    }

    let (sig_rec, mut cand_rec) = check_recurrence(
        guard,
        &scoped_paths,
        input.history_sessions,
        input.run_outcomes,
        &mut observed_general_run_ids,
        &mut observed_coding_run_ids,
    );
    signals.push(sig_rec);
    candidates.append(&mut cand_rec);

    if guard.allows_coding_signal() {
        let (sig_unused, mut cand_unused, unused_note) = check_unused_code(guard, input.code_files);
        signals.push(sig_unused);
        candidates.append(&mut cand_unused);
        if let Some(note) = unused_note {
            unverified_scope.push(note);
        }
    }

    let (sig_cost, mut cand_cost, cost_note) = check_cost(
        guard,
        &scoped_paths,
        &CostInput {
            usage_entries: input.usage_entries,
            usage_csv: input.usage_csv,
            run_outcomes: input.run_outcomes,
            history_sessions: input.history_sessions,
        },
        &mut observed_general_run_ids,
        &mut observed_coding_run_ids,
    );
    signals.push(sig_cost);
    candidates.append(&mut cand_cost);
    if let Some(note) = cost_note {
        unverified_scope.push(note);
    }

    let (sig_backlog, mut cand_backlog) = check_backlog(
        guard.scope(),
        input.backlog_items,
        input.as_of_ms,
        guard.limits().stale_backlog_days,
        &mut observed_general_run_ids,
        &mut observed_coding_run_ids,
    );
    signals.push(sig_backlog);
    candidates.append(&mut cand_backlog);

    AdditionalOutput {
        signals,
        candidates,
        unverified_scope,
        observed_general_run_ids,
        observed_coding_run_ids,
    }
}

struct LineLexState {
    block_comment_depth: usize,
    in_string: Option<u8>,
    raw_string_hashes: Option<usize>,
    single_quote_strings: bool,
    prev_line_allows_regex: bool,
    prev_line_ended_with_member_dot: bool,
}

fn is_js_like_path(rel_path: &str) -> bool {
    Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "js" | "ts" | "jsx" | "tsx" | "mjs" | "cjs"
            )
        })
}

impl LineLexState {
    fn new(single_quote_strings: bool) -> Self {
        Self {
            block_comment_depth: 0,
            in_string: None,
            raw_string_hashes: None,
            single_quote_strings,
            prev_line_allows_regex: true,
            prev_line_ended_with_member_dot: false,
        }
    }

    fn regex_allowed_before_slash(&self, out: &str) -> bool {
        if out.trim_end().is_empty() {
            self.prev_line_allows_regex
        } else if self.prev_line_ended_with_member_dot && is_single_ident_word(out) {
            false
        } else {
            can_precede_js_regex(out)
        }
    }

    fn scan_line(&mut self, line: &str) -> (String, isize, isize) {
        let bytes = line.as_bytes();
        let mut out = String::with_capacity(line.len());
        let mut open_braces = 0isize;
        let mut close_braces = 0isize;
        let mut i = 0usize;
        let mut line_continued = false;

        while i < bytes.len() {
            if let Some(hashes) = self.raw_string_hashes {
                if bytes[i] == b'"'
                    && bytes[i + 1..].len() >= hashes
                    && bytes[i + 1..i + 1 + hashes].iter().all(|b| *b == b'#')
                {
                    self.raw_string_hashes = None;
                    out.push(' ');
                    i += 1 + hashes;
                } else {
                    i += 1;
                }
                continue;
            }
            if let Some(delim) = self.in_string {
                if bytes[i] == b'\\' {
                    if i + 1 >= bytes.len() {
                        line_continued = true;
                    }
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if bytes[i] == delim {
                    self.in_string = None;
                    out.push('0');
                }
                i += 1;
                continue;
            }
            if self.block_comment_depth > 0 {
                if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    self.block_comment_depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    self.block_comment_depth -= 1;
                    if self.block_comment_depth == 0 {
                        out.push(' ');
                    }
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if bytes[i] == b'/' && i + 1 < bytes.len() {
                if bytes[i + 1] == b'/' {
                    break;
                }
                if bytes[i + 1] == b'*' {
                    self.block_comment_depth = 1;
                    i += 2;
                    continue;
                }
            }
            if self.single_quote_strings
                && bytes[i] == b'/'
                && self.regex_allowed_before_slash(&out)
                && let Some(end_idx) = js_regex_literal_end(bytes, i)
            {
                out.push('0');
                i = end_idx;
                continue;
            }
            if let Some(after_raw) = raw_string_start(bytes, i) {
                self.raw_string_hashes = Some(after_raw.0);
                i = after_raw.1;
                continue;
            }
            if bytes[i] == b'"' || bytes[i] == b'`' {
                self.in_string = Some(bytes[i]);
                i += 1;
                continue;
            }
            if self.single_quote_strings
                && bytes[i] == b'\''
                && has_matching_single_quote_or_continuation(bytes, i)
            {
                self.in_string = Some(b'\'');
                i += 1;
                continue;
            }
            if !self.single_quote_strings
                && bytes[i] == b'\''
                && let Some(end_idx) = char_literal_end(bytes, i)
            {
                out.push(' ');
                i = end_idx;
                continue;
            }
            if bytes[i] == b'{' {
                open_braces += 1;
                out.push('{');
                i += 1;
                continue;
            }
            if bytes[i] == b'}' {
                close_braces += 1;
                out.push('}');
                i += 1;
                continue;
            }
            if bytes[i].is_ascii() {
                out.push(bytes[i] as char);
                i += 1;
            } else {
                let ch = line[i..].chars().next().unwrap_or(' ');
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        if self.single_quote_strings
            && matches!(self.in_string, Some(b'\'') | Some(b'"'))
            && !line_continued
        {
            self.in_string = None;
        }
        if self.single_quote_strings && !out.trim_end().is_empty() {
            self.prev_line_allows_regex =
                if self.prev_line_ended_with_member_dot && is_single_ident_word(&out) {
                    false
                } else {
                    can_precede_js_regex(&out)
                };
            self.prev_line_ended_with_member_dot = ends_with_member_dot(&out);
        }
        (out, open_braces, close_braces)
    }
}

fn has_matching_single_quote_or_continuation(bytes: &[u8], start: usize) -> bool {
    let mut j = start + 1;
    while j < bytes.len() {
        if bytes[j] == b'\\' {
            if j + 1 >= bytes.len() {
                return true;
            }
            j += 2;
            continue;
        }
        if bytes[j] == b'\'' {
            return true;
        }
        j += 1;
    }
    false
}

fn ends_with_member_dot(s: &str) -> bool {
    let t = s.trim_ascii_end();
    t.ends_with('.') && !t.ends_with("..")
}

fn is_single_ident_word(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty()
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

fn can_precede_js_regex(code_so_far: &str) -> bool {
    let trimmed = code_so_far.trim_end();
    if trimmed.ends_with("=>") {
        return true;
    }
    let Some(last) = trimmed.as_bytes().last().copied() else {
        return false;
    };
    if matches!(
        last,
        b'=' | b'(' | b'[' | b',' | b':' | b';' | b'!' | b'&' | b'|' | b'?' | b'{' | b'~' | b'^'
    ) {
        return true;
    }
    let word_start = trimmed
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '$'))
        .map_or(0, |(idx, c)| idx + c.len_utf8());
    if ends_with_member_dot(&trimmed[..word_start]) {
        return false;
    }
    matches!(
        &trimmed[word_start..],
        "return"
            | "throw"
            | "case"
            | "in"
            | "of"
            | "typeof"
            | "void"
            | "delete"
            | "new"
            | "yield"
            | "await"
            | "else"
            | "do"
    )
}

fn js_regex_literal_end(bytes: &[u8], start: usize) -> Option<usize> {
    if start >= bytes.len() || bytes[start] != b'/' {
        return None;
    }
    let mut j = start + 1;
    if j >= bytes.len() || bytes[j] == b'/' || bytes[j] == b'*' {
        return None;
    }
    let mut in_class = false;
    while j < bytes.len() {
        let b = bytes[j];
        if b == b'\\' {
            j += 2;
            continue;
        }
        if b == b'[' {
            in_class = true;
            j += 1;
            continue;
        }
        if b == b']' {
            in_class = false;
            j += 1;
            continue;
        }
        if b == b'/' && !in_class {
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            return Some(j);
        }
        j += 1;
    }
    None
}

fn raw_string_start(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    let prev_is_ident = if i == 0 {
        false
    } else {
        bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'
    };
    let r_pos = if bytes[i] == b'r' && !prev_is_ident {
        i
    } else if bytes[i] == b'b' && !prev_is_ident && i + 1 < bytes.len() && bytes[i + 1] == b'r' {
        i + 1
    } else {
        return None;
    };
    let mut j = r_pos + 1;
    let mut hashes = 0usize;
    while j < bytes.len() && bytes[j] == b'#' {
        hashes += 1;
        j += 1;
    }
    if j < bytes.len() && bytes[j] == b'"' {
        Some((hashes, j + 1))
    } else {
        None
    }
}

fn char_literal_end(bytes: &[u8], start: usize) -> Option<usize> {
    if start + 2 >= bytes.len() {
        return None;
    }
    if bytes[start + 1] == b'\\' {
        let mut j = start + 2;
        if j < bytes.len() {
            j += 1;
        }
        while j < bytes.len() && j <= start + 12 {
            if bytes[j] == b'\'' {
                return Some(j + 1);
            }
            if bytes[j] == b'\n' || bytes[j] == b'\r' {
                return None;
            }
            j += 1;
        }
        return None;
    }
    if bytes[start + 1] != b'\'' && bytes[start + 2] == b'\'' {
        return Some(start + 3);
    }
    let s = std::str::from_utf8(&bytes[start + 1..]).ok()?;
    let ch = s.chars().next()?;
    let close = start + 1 + ch.len_utf8();
    if close < bytes.len() && bytes[close] == b'\'' {
        Some(close + 1)
    } else {
        None
    }
}

struct BlockTracker {
    active: bool,
    saw_open_brace: bool,
    depth: isize,
}

impl BlockTracker {
    fn new() -> Self {
        Self {
            active: false,
            saw_open_brace: false,
            depth: 0,
        }
    }

    fn reset(&mut self) {
        self.active = false;
        self.saw_open_brace = false;
        self.depth = 0;
    }

    fn step(
        &mut self,
        starts_header: bool,
        trimmed_code: &str,
        open_braces: isize,
        close_braces: isize,
    ) -> bool {
        if !self.active && starts_header {
            self.active = true;
            self.saw_open_brace = open_braces > 0;
            self.depth = open_braces - close_braces;
            let inside = self.saw_open_brace;
            if (self.saw_open_brace && self.depth <= 0)
                || (!self.saw_open_brace && trimmed_code.ends_with(';'))
            {
                self.reset();
            }
            return inside;
        }
        if self.active {
            if open_braces > 0 {
                self.saw_open_brace = true;
            }
            self.depth += open_braces - close_braces;
            let inside = self.saw_open_brace;
            if (self.saw_open_brace && self.depth <= 0)
                || (!self.saw_open_brace && trimmed_code.ends_with(';'))
            {
                self.reset();
            }
            return inside;
        }
        false
    }
}

fn check_performance(
    guard: &ScopeGuard,
    scoped_paths: &BTreeSet<&str>,
    input: &AdditionalInput<'_>,
    observed_general_run_ids: &mut BTreeSet<String>,
    observed_coding_run_ids: &mut BTreeSet<String>,
) -> (SignalOutcome, Vec<RawCandidate>, Option<String>) {
    let mut candidates = Vec::new();
    let mut metrics = BTreeMap::new();

    if !guard.allows_coding_signal() {
        let slow_ms = guard.limits().slow_wait_ms;
        let slow_refs: Vec<EvidenceRef> = input
            .history_sessions
            .iter()
            .filter(|s| is_non_blank_id(&s.session_id))
            .filter(|s| {
                observed_general_run_ids.insert(s.session_id.clone());
                s.duration_ms.is_some_and(|d| d >= slow_ms)
            })
            .map(|s| EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: s.session_id.clone(),
                detail: Some(format!("대기 시간 {}ms", s.duration_ms.unwrap_or(0))),
            })
            .collect();
        let unique_slow = dedup_evidence_by_reference(slow_refs);
        if !unique_slow.is_empty() {
            let count = unique_slow.len();
            candidates.push(RawCandidate {
                id: "general-slow-wait".to_string(),
                signal_key: SIGNAL_PERFORMANCE.to_string(),
                scope: CandidateScope::General,
                title: "대기 시간이 길어지는 요청을 나눠 보세요".to_string(),
                action_kind: "봇 지침 갱신안".to_string(),
                impact: ImpactLevel::Medium,
                recurrence_count: count,
                evidence_strength: EvidenceStrength::WorthExploring,
                effort: EffortLevel::Low,
                evidence: unique_slow.into_iter().take(6).collect(),
                summary: format!("기준 시간({slow_ms}ms)보다 오래 걸린 기록이 {count}건 있어요."),
                verification: "같은 유형의 요청을 다시 보낼 때 걸리는 시간을 비교합니다."
                    .to_string(),
                rollback: "지침을 원래대로 되돌리면 이전 방식으로 실행됩니다.".to_string(),
                refutation_note: "개별 기록 번호의 실제 대기 시간을 기준치와 대조했습니다."
                    .to_string(),
            });
        }
        metrics.insert(
            "slowWaitCount".to_string(),
            candidates
                .first()
                .map_or(0.0, |c| c.recurrence_count as f64),
        );
        let finding_count = candidates.first().map_or(0, |c| c.recurrence_count);
        let signal = SignalOutcome {
            key: SIGNAL_PERFORMANCE.to_string(),
            family: SignalFamily::Additional,
            scope: CandidateScope::General,
            status: SignalStatus::Ok,
            reason_code: None,
            finding_count,
            metrics,
            summary_ko: if finding_count == 0 {
                "유난히 느린 대기 패턴은 발견되지 않았어요.".to_string()
            } else {
                format!("오래 걸린 대기 기록 {finding_count}건을 확인했어요.")
            },
        };
        return (signal, candidates, None);
    }

    let mut blocking_refs = Vec::new();
    let mut n_plus_one_refs = Vec::new();
    let mut slow_tool_refs = Vec::new();
    let mut skipped_unbound = 0usize;

    for file in input.code_files {
        let mut lex = LineLexState::new(is_js_like_path(&file.rel_path));
        let mut async_block = BlockTracker::new();
        let mut loop_block = BlockTracker::new();

        for (idx, line) in file.text.lines().enumerate() {
            let (code_line, open_braces, close_braces) = lex.scan_line(line);
            let trimmed = code_line.trim();
            let line_no = idx + 1;
            let starts_async = trimmed.contains("async fn ") || trimmed.contains("async function ");
            let starts_loop = is_loop_header(trimmed);

            if async_block.step(starts_async, trimmed, open_braces, close_braces)
                && is_blocking_io_line(trimmed)
            {
                blocking_refs.push(EvidenceRef {
                    kind: EvidenceKind::FileLine,
                    reference: format!("{}:{line_no}", file.rel_path),
                    detail: Some("async 함수 내 블로킹 I/O 호출 의심".to_string()),
                });
            }
            if loop_block.step(starts_loop, trimmed, open_braces, close_braces)
                && is_loop_io_hotspot(trimmed)
            {
                n_plus_one_refs.push(EvidenceRef {
                    kind: EvidenceKind::FileLine,
                    reference: format!("{}:{line_no}", file.rel_path),
                    detail: Some("루프 내 I/O 또는 쿼리(N+1) 의심".to_string()),
                });
            }
        }
    }

    if let Some(imp) = input.validated_improvement {
        for sample in &imp.samples {
            match sample {
                ImprovementSample::Tools(tool)
                    if tool
                        .duration_ms
                        .is_some_and(|d| d >= guard.limits().slow_tool_ms) =>
                {
                    if !is_non_blank_id(&tool.turn_id) || !is_non_blank_id(&tool.call_id) {
                        continue;
                    }
                    if guard.scope() == ImprovementScope::Mixed
                        && !binds_to_scoped_code_path(
                            guard,
                            scoped_paths,
                            &[&tool.target, &tool.tool],
                        )
                    {
                        skipped_unbound += 1;
                        continue;
                    }
                    let ref_id = format!("{}:{}", tool.turn_id, tool.call_id);
                    observed_coding_run_ids.insert(ref_id.clone());
                    slow_tool_refs.push(EvidenceRef {
                        kind: EvidenceKind::RunId,
                        reference: ref_id,
                        detail: Some(format!(
                            "tool={}, durationMs={}",
                            tool.tool,
                            tool.duration_ms.unwrap_or(0)
                        )),
                    });
                }
                ImprovementSample::Compute(c) if c.cpu_busy_ratio.is_some_and(|r| r >= 0.85) => {
                    if !is_non_blank_id(&c.id) {
                        continue;
                    }
                    if guard.scope() == ImprovementScope::Mixed
                        && !binds_to_scoped_code_path(guard, scoped_paths, &[&c.target])
                    {
                        skipped_unbound += 1;
                        continue;
                    }
                    observed_coding_run_ids.insert(c.id.clone());
                    slow_tool_refs.push(EvidenceRef {
                        kind: EvidenceKind::RunId,
                        reference: c.id.clone(),
                        detail: Some(format!(
                            "cpuBusyRatio={:.2}",
                            c.cpu_busy_ratio.unwrap_or(0.0)
                        )),
                    });
                }
                _ => {}
            }
        }
    }

    let perf_note = if skipped_unbound > 0 {
        Some(format!(
            "codeScopeGlobs에 경로를 묶을 수 없는 성능 표본 {skipped_unbound}건 제외"
        ))
    } else {
        None
    };

    let total = blocking_refs.len() + n_plus_one_refs.len() + slow_tool_refs.len();
    if guard.scope() == ImprovementScope::Mixed && total == 0 && skipped_unbound > 0 {
        metrics.insert("skippedUnboundCount".to_string(), skipped_unbound as f64);
        let signal = SignalOutcome {
            key: SIGNAL_PERFORMANCE.to_string(),
            family: SignalFamily::Additional,
            scope: CandidateScope::Coding,
            status: SignalStatus::Skipped,
            reason_code: Some("code_scope_unbound".to_string()),
            finding_count: 0,
            metrics,
            summary_ko: "codeScopeGlobs 경로에 묶을 수 있는 성능 표본이 없어 건너뛰었어요."
                .to_string(),
        };
        return (signal, candidates, perf_note);
    }

    if total > 0 {
        let mut evidence = Vec::new();
        evidence.extend(blocking_refs.iter().take(3).cloned());
        evidence.extend(n_plus_one_refs.iter().take(3).cloned());
        evidence.extend(
            dedup_evidence_by_reference(slow_tool_refs.clone())
                .into_iter()
                .take(2),
        );
        candidates.push(RawCandidate {
            id: "coding-performance-hotspots".to_string(),
            signal_key: SIGNAL_PERFORMANCE.to_string(),
            scope: CandidateScope::Coding,
            title: "Theo #7: 블로킹 I/O·N+1·고지연 핫스팟 최적화".to_string(),
            action_kind: "delegate-af".to_string(),
            impact: if !n_plus_one_refs.is_empty() || !blocking_refs.is_empty() {
                ImpactLevel::High
            } else {
                ImpactLevel::Medium
            },
            recurrence_count: total,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Medium,
            evidence,
            summary: format!(
                "블로킹 I/O {}건, N+1 의심 {}건, 고지연 표본 {}건 확인",
                blocking_refs.len(),
                n_plus_one_refs.len(),
                slow_tool_refs.len()
            ),
            verification: "동일 입력 조건에서 전후 latency_ms 및 p95_ms를 비교합니다.".to_string(),
            rollback: "최적화 PR을 되돌려 기존 구현으로 복귀합니다.".to_string(),
            refutation_note: "코드 범위 실제 줄 번호와 고지연 측정 표본을 확인했습니다."
                .to_string(),
        });
    }

    metrics.insert("blockingIoCount".to_string(), blocking_refs.len() as f64);
    metrics.insert("nPlusOneCount".to_string(), n_plus_one_refs.len() as f64);
    metrics.insert(
        "slowToolSampleCount".to_string(),
        slow_tool_refs.len() as f64,
    );

    let signal = SignalOutcome {
        key: SIGNAL_PERFORMANCE.to_string(),
        family: SignalFamily::Additional,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: total,
        metrics,
        summary_ko: format!(
            "블로킹 I/O {}건, N+1 {}건, 고지연 표본 {}건 확인",
            blocking_refs.len(),
            n_plus_one_refs.len(),
            slow_tool_refs.len()
        ),
    };
    (signal, candidates, perf_note)
}

fn check_recurrence(
    guard: &ScopeGuard,
    scoped_paths: &BTreeSet<&str>,
    history_sessions: &[HistorySessionRecord],
    run_outcomes: &[RunOutcomeEntry],
    observed_general_run_ids: &mut BTreeSet<String>,
    observed_coding_run_ids: &mut BTreeSet<String>,
) -> (SignalOutcome, Vec<RawCandidate>) {
    let scope = guard.scope();
    let mut general_runs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut coding_runs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for session in history_sessions {
        if !is_non_blank_id(&session.session_id) {
            continue;
        }
        observed_general_run_ids.insert(session.session_id.clone());
        let status = session.status.to_ascii_lowercase();
        if !matches!(status.as_str(), "failed" | "stalled" | "aborted" | "error") {
            continue;
        }
        let Some(issue_key) = session
            .issue_key
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        let norm_key = normalize_error_signature(issue_key);
        if norm_key.is_empty() {
            continue;
        }
        general_runs
            .entry(norm_key)
            .or_default()
            .insert(session.session_id.clone());
    }

    if scope != ImprovementScope::General {
        for run in run_outcomes {
            if !is_non_blank_id(&run.run_id) {
                continue;
            }
            let sig_text = run.error_signature.as_deref().unwrap_or("");
            if scope == ImprovementScope::Mixed
                && !binds_to_scoped_code_path(guard, scoped_paths, &[sig_text, &run.category])
            {
                continue;
            }
            observed_coding_run_ids.insert(run.run_id.clone());
            let status = run.status.to_ascii_lowercase();
            if !matches!(status.as_str(), "failed" | "error" | "aborted" | "timeout") {
                continue;
            }
            let Some(sig) = run
                .error_signature
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            else {
                continue;
            };
            let norm_key = normalize_error_signature(sig);
            if norm_key.is_empty() {
                continue;
            }
            coding_runs
                .entry(norm_key)
                .or_default()
                .insert(run.run_id.clone());
        }
    }

    let mut candidates = Vec::new();
    let mut recurring_classes = 0usize;
    let mut max_distinct = 0usize;

    for (key, ids) in &general_runs {
        if ids.len() >= 2 {
            recurring_classes += 1;
            max_distinct = max_distinct.max(ids.len());
            let evidence: Vec<EvidenceRef> = ids
                .iter()
                .take(6)
                .map(|id| EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: id.clone(),
                    detail: Some(format!("반복 문제 '{key}'")),
                })
                .collect();
            candidates.push(RawCandidate {
                id: format!("general-recurrence-{}", slugify(key)),
                signal_key: SIGNAL_RECURRENCE.to_string(),
                scope: CandidateScope::General,
                title: "같은 문제가 서로 다른 작업에서 반복되고 있어요".to_string(),
                action_kind: "교훈 추가".to_string(),
                impact: if ids.len() >= 3 {
                    ImpactLevel::High
                } else {
                    ImpactLevel::Medium
                },
                recurrence_count: ids.len(),
                evidence_strength: EvidenceStrength::Strong,
                effort: EffortLevel::Low,
                evidence,
                summary: format!(
                    "서로 다른 작업 {}건에서 같은 문제가 다시 나타났어요.",
                    ids.len()
                ),
                verification:
                    "같은 유형의 작업을 다시 진행할 때 같은 문제가 줄어드는지 확인합니다."
                        .to_string(),
                rollback: "추가한 교훈 항목만 지우면 원래 상태로 돌아갑니다.".to_string(),
                refutation_note: "같은 실행 안의 재시도는 빼고 서로 다른 작업 번호만 셌습니다."
                    .to_string(),
            });
        }
    }

    for (key, ids) in &coding_runs {
        if ids.len() >= 2 {
            recurring_classes += 1;
            max_distinct = max_distinct.max(ids.len());
            let evidence: Vec<EvidenceRef> = ids
                .iter()
                .take(6)
                .map(|id| EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: id.clone(),
                    detail: Some(format!("반복 오류 '{key}'")),
                })
                .collect();
            candidates.push(RawCandidate {
                id: format!("coding-recurrence-{}", slugify(key)),
                signal_key: SIGNAL_RECURRENCE.to_string(),
                scope: CandidateScope::Coding,
                title: format!("반복 실패 클래스 '{key}' 재발 방지"),
                action_kind: "delegate-af".to_string(),
                impact: if ids.len() >= 3 {
                    ImpactLevel::High
                } else {
                    ImpactLevel::Medium
                },
                recurrence_count: ids.len(),
                evidence_strength: EvidenceStrength::Strong,
                effort: EffortLevel::Medium,
                evidence,
                summary: format!(
                    "서로 다른 실행 {}건에서 동일 오류({key})가 재현되었습니다.",
                    ids.len()
                ),
                verification: "재발 방지 시험 케이스를 추가하고 재실행으로 검증합니다.".to_string(),
                rollback: "변경 PR을 되돌려 복구합니다.".to_string(),
                refutation_note: "동일 실행의 재시도는 제외하고 고유 실행 ID만 집계했습니다."
                    .to_string(),
            });
        }
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("recurringClassCount".to_string(), recurring_classes as f64);
    metrics.insert("maxDistinctRunCount".to_string(), max_distinct as f64);

    let signal_scope = if scope == ImprovementScope::General {
        CandidateScope::General
    } else if !coding_runs.is_empty() {
        CandidateScope::Coding
    } else {
        CandidateScope::General
    };
    let signal = SignalOutcome {
        key: SIGNAL_RECURRENCE.to_string(),
        family: SignalFamily::Additional,
        scope: signal_scope,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: recurring_classes,
        metrics,
        summary_ko: if recurring_classes == 0 {
            "2건 이상 반복된 동일 문제는 없었어요.".to_string()
        } else {
            format!("서로 다른 실행에서 2건 이상 반복된 문제 {recurring_classes}건을 확인했어요.")
        },
    };
    (signal, candidates)
}

fn check_unused_code(
    guard: &ScopeGuard,
    code_files: &[CodeFileContent],
) -> (SignalOutcome, Vec<RawCandidate>, Option<String>) {
    let stale_artifacts = filter_artifact_files(guard);
    let mut refs = Vec::new();
    let mut dead_code_markers = 0usize;

    for artifact in &stale_artifacts {
        refs.push(EvidenceRef {
            kind: EvidenceKind::FileLine,
            reference: format!("{}:1", artifact.rel_path),
            detail: Some("임시·백업 잔여 파일".to_string()),
        });
    }

    for file in code_files {
        for (idx, line) in file.text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.contains("dead_code") && trimmed.starts_with("#[allow(") {
                dead_code_markers += 1;
                refs.push(EvidenceRef {
                    kind: EvidenceKind::FileLine,
                    reference: format!("{}:{}", file.rel_path, idx + 1),
                    detail: Some("dead_code 억제 지시자".to_string()),
                });
            }
        }
    }

    let total = stale_artifacts.len() + dead_code_markers;
    let mut candidates = Vec::new();
    if total > 0 {
        candidates.push(RawCandidate {
            id: "coding-unused-code-artifacts".to_string(),
            signal_key: SIGNAL_UNUSED_CODE.to_string(),
            scope: CandidateScope::Coding,
            title: "사용하지 않는 코드·잔여 파일 정리 후보".to_string(),
            action_kind: "delegate-af".to_string(),
            impact: ImpactLevel::Low,
            recurrence_count: total,
            evidence_strength: EvidenceStrength::WorthExploring,
            effort: EffortLevel::Low,
            evidence: refs.into_iter().take(6).collect(),
            summary: format!(
                "잔여 아티팩트 {}건, dead_code 억제 {}건 확인 (검사 파일 {}건)",
                stale_artifacts.len(),
                dead_code_markers,
                code_files.len()
            ),
            verification: "참조 0건을 재확인한 뒤 제거하고 빌드·시험을 통과시킵니다.".to_string(),
            rollback: "정리 PR을 되돌려 복원합니다.".to_string(),
            refutation_note: "허용된 코드 범위에서 실제 파일과 줄 번호를 확인했습니다.".to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("inspected".to_string(), code_files.len() as f64);
    metrics.insert(
        "staleArtifactCount".to_string(),
        stale_artifacts.len() as f64,
    );
    metrics.insert("deadCodeMarkerCount".to_string(), dead_code_markers as f64);
    metrics.insert(
        "unverified".to_string(),
        if guard.code_scope_globs().is_empty() {
            0.0
        } else {
            1.0
        },
    );

    let note = if guard.code_scope_globs().is_empty() {
        None
    } else {
        Some("unused_code 검사는 codeScopeGlobs 안의 파일만 대상으로 했습니다.".to_string())
    };

    let signal = SignalOutcome {
        key: SIGNAL_UNUSED_CODE.to_string(),
        family: SignalFamily::Additional,
        scope: CandidateScope::Coding,
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: total,
        metrics,
        summary_ko: format!(
            "잔여 파일 {}건, dead_code 억제 {}건 확인",
            stale_artifacts.len(),
            dead_code_markers
        ),
    };
    (signal, candidates, note)
}

struct CostInput<'a> {
    usage_entries: &'a [UsageEntryRecord],
    usage_csv: Option<&'a str>,
    run_outcomes: &'a [RunOutcomeEntry],
    history_sessions: &'a [HistorySessionRecord],
}

fn check_cost(
    guard: &ScopeGuard,
    scoped_paths: &BTreeSet<&str>,
    cost_input: &CostInput<'_>,
    observed_general_run_ids: &mut BTreeSet<String>,
    observed_coding_run_ids: &mut BTreeSet<String>,
) -> (SignalOutcome, Vec<RawCandidate>, Option<String>) {
    let usage_entries = cost_input.usage_entries;
    let usage_csv = cost_input.usage_csv;
    let run_outcomes = cost_input.run_outcomes;
    let history_sessions = cost_input.history_sessions;
    let scope = guard.scope();
    let is_general = scope == ImprovementScope::General;
    let mut waste_refs = Vec::new();
    let mut total_tokens = 0u64;
    let mut total_retries = 0usize;
    let mut total_cost_usd = 0.0f64;
    let mut has_cost_data = false;
    let mut context_drops = 0usize;
    let mut skipped_unbound = 0usize;
    let mut analyzed_count = 0usize;
    let mut csv_note = None;

    if let Some(raw_csv) = usage_csv {
        match usage::analyze(raw_csv) {
            UsageOutcome::Table(threads) => {
                for t in &threads {
                    if !is_non_blank_id(&t.thread_id) {
                        continue;
                    }
                    if is_general {
                        observed_general_run_ids.insert(t.thread_id.clone());
                    } else if scope == ImprovementScope::Mixed
                        && !binds_to_scoped_code_path(guard, scoped_paths, &[&t.thread_id])
                    {
                        skipped_unbound += 1;
                        continue;
                    } else {
                        observed_coding_run_ids.insert(t.thread_id.clone());
                    }
                    analyzed_count += 1;
                    total_tokens = total_tokens.saturating_add(t.cache_total.max(0) as u64);
                    context_drops += t.context_drops;
                    let low_cache_hit = t.cache_total >= 50_000
                        && t.cache_read.saturating_mul(100) < t.cache_total.saturating_mul(30);
                    if t.context_drops > 0 || low_cache_hit || t.input_p90 >= 100_000 {
                        let detail = if is_general {
                            format!(
                                "대화 {}회, 큰 입력 {}, 누락 {}회",
                                t.turns, t.input_p90, t.context_drops
                            )
                        } else {
                            format!(
                                "turns={}, p90={}, drops={}",
                                t.turns, t.input_p90, t.context_drops
                            )
                        };
                        waste_refs.push(EvidenceRef {
                            kind: EvidenceKind::RunId,
                            reference: t.thread_id.clone(),
                            detail: Some(detail),
                        });
                    }
                }
            }
            UsageOutcome::Incomplete(reason) => {
                csv_note = Some(format!("사용량 표를 완전히 읽지 못함: {reason}"));
            }
        }
    }

    for entry in usage_entries {
        if !is_non_blank_id(&entry.run_id) {
            continue;
        }
        if is_general {
            observed_general_run_ids.insert(entry.run_id.clone());
        } else if scope == ImprovementScope::Mixed
            && !binds_to_scoped_code_path(guard, scoped_paths, &[&entry.run_id])
        {
            skipped_unbound += 1;
            continue;
        } else {
            observed_coding_run_ids.insert(entry.run_id.clone());
        }
        analyzed_count += 1;
        let entry_tokens = entry.input_tokens.saturating_add(entry.output_tokens);
        total_tokens = total_tokens.saturating_add(entry_tokens);
        total_retries += entry.retries;
        if let Some(cost) = entry.cost_usd {
            has_cost_data = true;
            total_cost_usd += cost;
        }
        if entry_tokens >= 100_000 || entry.retries >= 2 {
            waste_refs.push(EvidenceRef {
                kind: EvidenceKind::RunId,
                reference: entry.run_id.clone(),
                detail: Some(format!("사용량 {entry_tokens}, 재시도 {}회", entry.retries)),
            });
        }
    }

    if is_general {
        for session in history_sessions {
            if !is_non_blank_id(&session.session_id) {
                continue;
            }
            observed_general_run_ids.insert(session.session_id.clone());
            analyzed_count += 1;
            total_retries += session.retry_count;
            if session.retry_count >= 2 {
                waste_refs.push(EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: session.session_id.clone(),
                    detail: Some(format!("재시도 {}회", session.retry_count)),
                });
            }
        }
    } else {
        for run in run_outcomes {
            if !is_non_blank_id(&run.run_id) {
                continue;
            }
            let sig_text = run.error_signature.as_deref().unwrap_or("");
            if scope == ImprovementScope::Mixed
                && !binds_to_scoped_code_path(guard, scoped_paths, &[sig_text, &run.category])
            {
                continue;
            }
            observed_coding_run_ids.insert(run.run_id.clone());
            analyzed_count += 1;
            total_retries += run.retries;
            if run.retries >= 2 {
                waste_refs.push(EvidenceRef {
                    kind: EvidenceKind::RunId,
                    reference: run.run_id.clone(),
                    detail: Some(format!("retries={}", run.retries)),
                });
            }
        }
    }

    let unique_waste = dedup_evidence_by_reference(waste_refs);
    let mut candidates = Vec::new();
    let distinct_waste = unique_waste.len();
    if distinct_waste > 0 {
        let title = if is_general {
            "반복 요청과 긴 대화로 사용량이 높아졌어요".to_string()
        } else {
            "고비용·반복 재시도 사용량 낭비 절감 후보".to_string()
        };
        let summary = if is_general {
            format!("재시도나 큰 사용량이 모인 기록이 {distinct_waste}건 있어요.")
        } else {
            format!(
                "고사용량·재시도 낭비 대상 {distinct_waste}건 (누적 토큰 {total_tokens}, 재시도 {total_retries}회)"
            )
        };
        candidates.push(RawCandidate {
            id: if is_general {
                "general-usage-waste".to_string()
            } else {
                "coding-cost-waste".to_string()
            },
            signal_key: SIGNAL_COST.to_string(),
            scope: if is_general {
                CandidateScope::General
            } else {
                CandidateScope::Coding
            },
            title,
            action_kind: if is_general {
                "봇 지침 갱신안".to_string()
            } else {
                "delegate-af".to_string()
            },
            impact: if distinct_waste >= 2 || total_retries >= 4 {
                ImpactLevel::High
            } else {
                ImpactLevel::Medium
            },
            recurrence_count: distinct_waste,
            evidence_strength: EvidenceStrength::Strong,
            effort: EffortLevel::Low,
            evidence: unique_waste.into_iter().take(6).collect(),
            summary,
            verification: if is_general {
                "같은 요청을 짧은 단위로 나눈 뒤 재시도 횟수가 줄어드는지 확인합니다.".to_string()
            } else {
                "동일 요청량 기준 토큰·재시도·비용 수치를 전후 비교합니다.".to_string()
            },
            rollback: "변경한 지침 또는 설정을 되돌려 복구합니다.".to_string(),
            refutation_note: "개별 기록 번호의 실제 사용량과 재시도 횟수를 확인했습니다."
                .to_string(),
        });
    }

    let mut metrics = BTreeMap::new();
    metrics.insert("totalTokens".to_string(), total_tokens as f64);
    metrics.insert("totalRetries".to_string(), total_retries as f64);
    metrics.insert("contextDrops".to_string(), context_drops as f64);
    if has_cost_data {
        metrics.insert("reportedCostUsd".to_string(), total_cost_usd);
    }

    let note = csv_note.or_else(|| {
        if skipped_unbound > 0 {
            Some(format!(
                "codeScopeGlobs에 경로를 묶을 수 없는 사용량 기록 {skipped_unbound}건 제외"
            ))
        } else if !has_cost_data && usage_entries.is_empty() && usage_csv.is_none() {
            Some("비용 자료 미제공(미확인)".to_string())
        } else {
            None
        }
    });

    if scope == ImprovementScope::Mixed && analyzed_count == 0 && skipped_unbound > 0 {
        metrics.insert("skippedUnboundCount".to_string(), skipped_unbound as f64);
        let signal = SignalOutcome {
            key: SIGNAL_COST.to_string(),
            family: SignalFamily::Additional,
            scope: CandidateScope::Coding,
            status: SignalStatus::Skipped,
            reason_code: Some("code_scope_unbound".to_string()),
            finding_count: 0,
            metrics,
            summary_ko: "codeScopeGlobs 경로에 묶을 수 있는 사용량 기록이 없어 건너뛰었어요."
                .to_string(),
        };
        return (signal, Vec::new(), note);
    }

    let signal = SignalOutcome {
        key: SIGNAL_COST.to_string(),
        family: SignalFamily::Additional,
        scope: if is_general {
            CandidateScope::General
        } else {
            CandidateScope::Coding
        },
        status: SignalStatus::Ok,
        reason_code: None,
        finding_count: distinct_waste,
        metrics,
        summary_ko: if distinct_waste == 0 {
            "높은 사용량이나 반복 재시도 낭비는 없었어요.".to_string()
        } else {
            format!("사용량·재시도 집중 기록 {distinct_waste}건을 확인했어요.")
        },
    };
    (signal, candidates, note)
}

fn is_blocking_io_line(trimmed: &str) -> bool {
    contains_path_boundary(trimmed, "std::fs::")
        || has_blocking_fs_call(trimmed, "fs::read_to_string(")
        || has_blocking_fs_call(trimmed, "fs::write(")
        || has_blocking_fs_call(trimmed, "fs::read_dir(")
        || contains_path_boundary(trimmed, "std::thread::sleep(")
        || contains_path_boundary(trimmed, "readFileSync(")
        || contains_path_boundary(trimmed, "writeFileSync(")
        || contains_path_boundary(trimmed, "execSync(")
}

fn contains_path_boundary(line: &str, needle: &str) -> bool {
    let bytes = line.as_bytes();
    if needle.is_empty() || needle.len() > bytes.len() {
        return false;
    }
    let mut start = 0usize;
    while let Some(rel_idx) = line[start..].find(needle) {
        let idx = start + rel_idx;
        let before_ok = if idx == 0 {
            true
        } else {
            let prev = line[..idx].chars().next_back().unwrap_or(' ');
            if prev.is_alphanumeric() || prev == '_' {
                false
            } else if prev == ':' {
                idx >= 2
                    && bytes[idx - 2] == b':'
                    && (idx == 2
                        || !line[..idx - 2]
                            .chars()
                            .next_back()
                            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':'))
            } else {
                true
            }
        };
        if before_ok {
            return true;
        }
        start = idx + needle.len();
    }
    false
}

fn has_blocking_fs_call(line: &str, call: &str) -> bool {
    let mut start = 0usize;
    while let Some(rel_idx) = line[start..].find(call) {
        let idx = start + rel_idx;
        let prefix = &line[..idx];
        let is_async_ns = prefix.ends_with("tokio::") || prefix.ends_with("async_std::");
        let prev_ok = idx == 0
            || !prefix
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':');
        if !is_async_ns && prev_ok {
            return true;
        }
        start = idx + call.len();
    }
    false
}

fn is_loop_header(trimmed: &str) -> bool {
    trimmed.starts_with("for ")
        || trimmed.starts_with("while ")
        || trimmed.starts_with("for(")
        || trimmed.starts_with("while(")
}

fn is_loop_io_hotspot(trimmed: &str) -> bool {
    trimmed.contains(".query(")
        || trimmed.contains(".execute(")
        || trimmed.contains("fetch(")
        || trimmed.contains("reqwest::")
        || trimmed.contains("sqlx::")
        || trimmed.contains(".read_to_string(")
}
