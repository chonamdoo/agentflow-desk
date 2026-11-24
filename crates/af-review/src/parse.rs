//! The reviewer output contract (design §9; v1 `review_evidence` text
//! contract kept — product-gaps G-P5 "reviewer verdict는 기존 텍스트 계약
//! 유지").
//!
//! A line is the verdict line when, outside every code fence, it is exactly
//! `verdict: approve` or `verdict: request-changes` (a trailing `\r` and
//! trailing blanks are not part of the line; a leading byte-order mark on the
//! first line is not either). Exactly one such line must exist (#389: two
//! lines — even equal ones — are unreadable; the parser is never relaxed).
//! Indented, listed, emphasised, capitalised or suffixed variants are prose
//! (#28). An unfenced `<key>: fail` line (`key` = `[a-z][a-z0-9-]*`) turns an
//! approve into request-changes (#34). Output that is not UTF-8 or holds a
//! NUL byte is unreadable (#206). Fences follow CommonMark: an opening run
//! of three or more backticks or tildes (after at most three spaces) is
//! closed only by a run of the same character at least as long with nothing
//! after it; an unclosed fence runs to the end.

/// What a reviewer's output says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Approve,
    RequestChanges,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindingSeverity {
    MustFix,
    ShouldFix,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub id: String,
    pub severity: FindingSeverity,
    pub path: String,
    pub line: u64,
    pub message: String,
    pub snippet: Option<String>,
}

/// Why an output is unreadable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    InvalidUtf8,
    Binary,
    NoVerdict,
    MultipleVerdicts,
    /// A fence- or verdict-shaped line that needs non-ASCII whitespace or a
    /// non-ASCII lookalike to read as one (fail-closed, PR 12 review P1-4).
    Ambiguous,
}

impl Unreadable {
    pub fn name(self) -> &'static str {
        match self {
            Unreadable::InvalidUtf8 => "invalid_utf8",
            Unreadable::Binary => "binary",
            Unreadable::NoVerdict => "no_verdict",
            Unreadable::MultipleVerdicts => "multiple_verdicts",
            Unreadable::Ambiguous => "ambiguous",
        }
    }
}

/// The judgement of one output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub verdict: Result<Verdict, Unreadable>,
    /// The unfenced `<key>: fail` markers, in order.
    pub fail_markers: Vec<String>,
    pub findings: Vec<Finding>,
    pub coverage: Vec<crate::diff_index::CoverageEntry>,
    pub contradiction_overridden: bool,
}

fn fence_run(line: &str) -> Option<(u8, usize)> {
    let indent = line.bytes().take_while(|b| *b == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line.as_bytes()[indent..];
    let ch = *rest.first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let n = rest.iter().take_while(|b| **b == ch).count();
    if n < 3 {
        return None;
    }
    // A backtick fence's info string may not contain a backtick.
    if ch == b'`' && rest[n..].contains(&b'`') {
        return None;
    }
    Some((ch, n))
}

fn closes(line: &str, open: (u8, usize)) -> bool {
    let Some((ch, n)) = fence_run(line) else {
        return false;
    };
    let indent = line.bytes().take_while(|b| *b == b' ').count();
    ch == open.0 && n >= open.1 && line[indent + n..].bytes().all(|b| b == b' ' || b == b'\t')
}

/// A line that reads as a fence or a verdict only through non-ASCII
/// whitespace, or a verdict-shaped line carrying non-ASCII characters.
fn ambiguous(line: &str, fenced: bool) -> bool {
    if line.is_ascii() {
        return false;
    }
    let spaced: String = line
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let t = spaced.trim();
    if t.starts_with("```") || t.starts_with("~~~") {
        return true;
    }
    !fenced && t.to_lowercase().starts_with("verdict")
}

fn is_marker_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn parse_finding_line(line: &str) -> Option<Finding> {
    let mut parts = line.splitn(4, [' ', '\t']);
    let id = parts.next()?.trim();
    if !id.starts_with('F') || id.len() < 2 || !id[1..].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let rest_after_id = line[id.len()..].trim_start_matches([' ', '\t']);
    let mut tokens = rest_after_id.split_whitespace();
    let sev_tok = tokens.next()?;
    let severity = match sev_tok {
        "must-fix" => FindingSeverity::MustFix,
        "should-fix" => FindingSeverity::ShouldFix,
        "note" => FindingSeverity::Note,
        _ => return None,
    };
    let rest_after_sev = rest_after_id[sev_tok.len()..].trim_start_matches([' ', '\t']);
    let loc_tok = rest_after_sev.split_whitespace().next()?;
    let cleaned_loc = loc_tok
        .trim_matches('`')
        .trim_end_matches([',', ';', ':', ')']);
    let (raw_path, raw_line) = cleaned_loc.rsplit_once(':')?;
    let line_num: u64 = raw_line.parse().ok()?;
    if line_num == 0 || raw_path.is_empty() {
        return None;
    }
    let message = rest_after_sev[loc_tok.len()..]
        .trim_start_matches([' ', '\t', '—', '-', ':'])
        .trim()
        .to_owned();
    Some(Finding {
        id: id.to_owned(),
        severity,
        path: raw_path.to_owned(),
        line: line_num,
        message,
        snippet: None,
    })
}

fn parse_coverage_line(line: &str) -> Option<crate::diff_index::CoverageEntry> {
    let rest = line
        .strip_prefix("coverage:")?
        .trim_start_matches([' ', '\t']);
    let (status, tail) = if let Some(after) = rest.strip_prefix("reviewed")
        && after.starts_with([' ', '\t'])
    {
        (
            crate::diff_index::CoverageStatus::Reviewed,
            after.trim_start_matches([' ', '\t']),
        )
    } else if let Some(after) = rest.strip_prefix("skipped")
        && after.starts_with([' ', '\t'])
    {
        (
            crate::diff_index::CoverageStatus::Skipped,
            after.trim_start_matches([' ', '\t']),
        )
    } else {
        return None;
    };
    let path_tok = tail.split_whitespace().next()?;
    let path = path_tok.trim_matches('`').trim_end_matches([',', ';']);
    if path.is_empty() {
        return None;
    }
    let reason = tail[path_tok.len()..]
        .trim_start_matches([' ', '\t', '—', '-', ':'])
        .trim();
    Some(crate::diff_index::CoverageEntry {
        status,
        path: path.to_owned(),
        reason: (!reason.is_empty()).then(|| reason.to_owned()),
    })
}

/// Judge one reviewer output.
pub fn parse(output: &[u8]) -> Parsed {
    let unreadable = |why| Parsed {
        verdict: Err(why),
        fail_markers: Vec::new(),
        findings: Vec::new(),
        coverage: Vec::new(),
        contradiction_overridden: false,
    };
    let Ok(text) = core::str::from_utf8(output) else {
        return unreadable(Unreadable::InvalidUtf8);
    };
    if text.contains('\0') {
        return unreadable(Unreadable::Binary);
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut fence: Option<(u8, usize)> = None;
    let mut verdicts: Vec<Verdict> = Vec::new();
    let mut fail_markers = Vec::new();
    let mut findings: Vec<Finding> = Vec::new();
    let mut coverage: Vec<crate::diff_index::CoverageEntry> = Vec::new();
    let mut expect_snippet = false;
    let mut active_snippet_fence: Option<Vec<String>> = None;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if ambiguous(line, fence.is_some()) {
            return unreadable(Unreadable::Ambiguous);
        }
        if let Some(open) = fence {
            if closes(line, open) {
                fence = None;
                if let Some(buf) = active_snippet_fence.take()
                    && let Some(last) = findings.last_mut()
                    && last.snippet.is_none()
                {
                    let joined = buf.join("\n");
                    if !joined.trim().is_empty() {
                        last.snippet = Some(joined);
                    }
                }
            } else if let Some(buf) = active_snippet_fence.as_mut() {
                buf.push(line.to_owned());
            }
            continue;
        }
        if let Some(open) = fence_run(line) {
            fence = Some(open);
            if expect_snippet {
                active_snippet_fence = Some(Vec::new());
                expect_snippet = false;
            }
            continue;
        }
        let line = line.trim_end_matches([' ', '\t']);
        match line {
            "verdict: approve" => {
                verdicts.push(Verdict::Approve);
                expect_snippet = false;
            }
            "verdict: request-changes" => {
                verdicts.push(Verdict::RequestChanges);
                expect_snippet = false;
            }
            _ => {
                if let Some(key) = line.strip_suffix(": fail")
                    && key != "verdict"
                    && is_marker_key(key)
                {
                    fail_markers.push(key.to_owned());
                    expect_snippet = false;
                } else if let Some(finding) = parse_finding_line(line) {
                    findings.push(finding);
                    expect_snippet = true;
                } else if let Some(entry) = parse_coverage_line(line) {
                    coverage.push(entry);
                    expect_snippet = false;
                } else if expect_snippet
                    && let Some(snip) = line.trim_start().strip_prefix("snippet:")
                {
                    if let Some(last) = findings.last_mut()
                        && last.snippet.is_none()
                    {
                        let trimmed = snip.trim().trim_matches('`');
                        if !trimmed.is_empty() {
                            last.snippet = Some(trimmed.to_owned());
                        }
                    }
                    expect_snippet = false;
                } else if !line.trim().is_empty() {
                    expect_snippet = false;
                }
            }
        }
    }
    let has_must_fix = findings
        .iter()
        .any(|f| f.severity == FindingSeverity::MustFix);
    let mut contradiction_overridden = false;
    let verdict = match verdicts.as_slice() {
        [] => Err(Unreadable::NoVerdict),
        [one] => {
            if *one == Verdict::Approve && has_must_fix {
                contradiction_overridden = true;
                Ok(Verdict::RequestChanges)
            } else if fail_markers.is_empty() {
                Ok(*one)
            } else {
                Ok(Verdict::RequestChanges)
            }
        }
        _ => Err(Unreadable::MultipleVerdicts),
    };
    Parsed {
        verdict,
        fail_markers,
        findings,
        coverage,
        contradiction_overridden,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Result<Verdict, Unreadable> {
        parse(text.as_bytes()).verdict
    }

    #[test]
    fn exactly_one_unfenced_verdict_line_decides() {
        assert_eq!(v("verdict: approve\n"), Ok(Verdict::Approve));
        assert_eq!(
            v("x\nverdict: request-changes\n"),
            Ok(Verdict::RequestChanges)
        );
        assert_eq!(
            v("verdict: approve\nverdict: approve\n"),
            Err(Unreadable::MultipleVerdicts)
        );
        assert_eq!(
            v("```\nverdict: approve\n```\n"),
            Err(Unreadable::NoVerdict)
        );
        assert_eq!(
            v("```\nverdict: request-changes\n```\nverdict: approve\n"),
            Ok(Verdict::Approve)
        );
        for prose in [
            "  verdict: approve",
            "- verdict: approve",
            "**verdict: approve**",
            "verdict: approved",
            "Verdict: Approve",
            "an example is verdict: approve.",
        ] {
            assert_eq!(v(prose), Err(Unreadable::NoVerdict), "{prose}");
        }
    }

    #[test]
    fn fail_marker_overrides_approve_only_outside_fences() {
        assert_eq!(
            v("dependency-rule: fail\nverdict: approve\n"),
            Ok(Verdict::RequestChanges)
        );
        assert_eq!(
            v("~~~\ndependency-rule: fail\n~~~\nverdict: approve\n"),
            Ok(Verdict::Approve)
        );
        // A marker never makes an unreadable output readable.
        assert_eq!(v("dependency-rule: fail\n"), Err(Unreadable::NoVerdict));
    }

    #[test]
    fn non_ascii_whitespace_and_lookalikes_fail_closed() {
        for text in [
            "```\nx\n```\u{2003}\nverdict: approve\n",
            "\u{a0}```\nverdict: request-changes\n\u{a0}```\nverdict: approve\n",
            "verdict:\u{a0}approve\n",
            "verdict: \u{430}pprove\nverdict: approve\n",
        ] {
            assert_eq!(v(text), Err(Unreadable::Ambiguous), "{text:?}");
        }
        // Non-ASCII prose is fine.
        assert_eq!(
            v("Ünïcode prose — fine.\nverdict: approve\n"),
            Ok(Verdict::Approve)
        );
    }

    #[test]
    fn bytes_that_are_not_text_fail_closed() {
        assert_eq!(
            parse(b"\xff\nverdict: approve\n").verdict,
            Err(Unreadable::InvalidUtf8)
        );
        assert_eq!(
            parse(b"verdict: approve\n\0").verdict,
            Err(Unreadable::Binary)
        );
    }

    #[test]
    fn fences_close_only_with_a_long_enough_run_of_the_same_character() {
        assert_eq!(
            v("````\n```\nverdict: request-changes\n```\n````\nverdict: approve\n"),
            Ok(Verdict::Approve)
        );
        assert_eq!(v("```\nverdict: approve\n"), Err(Unreadable::NoVerdict));
        assert_eq!(v("~~~\n```\n~~~\nverdict: approve"), Ok(Verdict::Approve));
    }

    /// The golden corpus `evals/review-parser/` (G-P4): every output reads as
    /// `expected.json` says.
    #[test]
    fn the_golden_corpus_reads_as_expected() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/review-parser");
        let expected = std::fs::read_to_string(dir.join("expected.json")).expect("expected.json");
        let mut n = 0;
        for line in expected.lines() {
            let Some((name, verdict)) = line.trim().trim_end_matches(',').split_once(": ") else {
                continue;
            };
            let name = name.trim_matches('"');
            let verdict = verdict.trim_matches('"');
            let bytes = std::fs::read(dir.join(format!("{name}.txt"))).expect(name);
            let got = match parse(&bytes).verdict {
                Ok(Verdict::Approve) => "approve",
                Ok(Verdict::RequestChanges) => "request-changes",
                Err(_) => "unavailable",
            };
            assert_eq!(got, verdict, "{name}");
            n += 1;
        }
        assert!(n >= 20, "{n}");
    }

    #[test]
    fn must_fix_finding_overrides_approve_fail_closed() {
        let out = parse(b"F1 must-fix src/auth.rs:42 -- unwrap on user token\nverdict: approve\n");
        assert_eq!(out.verdict, Ok(Verdict::RequestChanges));
        assert!(out.contradiction_overridden);
        assert_eq!(out.findings.len(), 1);
        assert_eq!(out.findings[0].id, "F1");
        assert_eq!(out.findings[0].severity, FindingSeverity::MustFix);
        assert_eq!(out.findings[0].path, "src/auth.rs");
        assert_eq!(out.findings[0].line, 42);
    }

    #[test]
    fn should_fix_and_note_do_not_override_approve() {
        let out = parse(
            b"F1 should-fix src/a.rs:10 -- naming\nF2 note src/b.rs:5 -- minor\nverdict: approve\n",
        );
        assert_eq!(out.verdict, Ok(Verdict::Approve));
        assert!(!out.contradiction_overridden);
        assert_eq!(out.findings.len(), 2);
    }

    #[test]
    fn fenced_findings_and_coverage_are_ignored_while_snippets_and_coverage_parse() {
        let text = concat!(
            "```\n",
            "F1 must-fix src/fake.rs:1 -- inside fence\n",
            "coverage: reviewed src/fake.rs\n",
            "```\n",
            "F2 should-fix `src/real.rs:12` — check error path\n",
            "```rust\n",
            "let x = foo()?;\n",
            "```\n",
            "F3 note src/other.rs:7 -- check default\n",
            "snippet: let y = 0;\n",
            "coverage: reviewed src/real.rs\n",
            "coverage: skipped src/other.rs — generated fixture\n",
            "verdict: approve\n",
        );
        let out = parse(text.as_bytes());
        assert_eq!(out.verdict, Ok(Verdict::Approve));
        assert!(!out.contradiction_overridden);
        assert_eq!(out.findings.len(), 2);
        assert_eq!(out.findings[0].path, "src/real.rs");
        assert_eq!(out.findings[0].snippet.as_deref(), Some("let x = foo()?;"));
        assert_eq!(out.findings[1].snippet.as_deref(), Some("let y = 0;"));
        assert_eq!(out.coverage.len(), 2);
        assert_eq!(
            out.coverage[0].status,
            crate::diff_index::CoverageStatus::Reviewed
        );
        assert_eq!(out.coverage[0].path, "src/real.rs");
        assert_eq!(
            out.coverage[1].status,
            crate::diff_index::CoverageStatus::Skipped
        );
        assert_eq!(out.coverage[1].path, "src/other.rs");
        assert_eq!(out.coverage[1].reason.as_deref(), Some("generated fixture"));
    }
}
