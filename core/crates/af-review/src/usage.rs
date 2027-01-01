//! The reviewer's cost as its provider reports it (design §21 2026-10-29,
//! §16.2): never verdict evidence; explicit controller admission uses the
//! observed debit under §16.3.
//!
//! - Claude (`--output-format json`): stdout is one JSON object; its
//!   `result` string is the review text the verdict parser reads, and
//!   `total_cost_usd`·`usage`·`modelUsage` are the cost. Anything else is
//!   not a Claude envelope. Missing review text fails verdict parsing while
//!   independent usage observations remain available.
//! - Codex (text output): stderr ends with `tokens used` and the total on
//!   the next line (`1,798`); no USD under a subscription login.

use serde_json::Value;

/// A Claude reviewer's result envelope.
#[derive(Clone, Debug, PartialEq)]
pub struct ClaudeResult {
    pub text: Option<String>,
    pub usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    /// The one model of `modelUsage`, when exactly one is reported.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub subtype: Option<String>,
    pub is_error: bool,
}

impl ClaudeResult {
    pub fn limit_reason(&self) -> Option<&'static str> {
        match self.subtype.as_deref() {
            Some("error_max_turns") => Some("max_turns"),
            Some("error_max_budget_usd") => Some("max_budget_usd"),
            _ => None,
        }
    }
}

pub fn is_effort_token(value: &str) -> bool {
    matches!(
        value,
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
    )
}

/// The envelope of `claude -p --output-format json`, or `None` when stdout
/// is not one JSON object. Missing review text does not discard usage.
pub fn claude_json(stdout: &[u8]) -> Option<ClaudeResult> {
    let value: Value = serde_json::from_slice(stdout).ok()?;
    let object = value.as_object()?;
    let text = object
        .get("result")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let usage = object.get("usage");
    let tokens = |key: &str| usage.and_then(|u| u.get(key)).and_then(Value::as_u64);
    let models: Vec<&String> = object
        .get("modelUsage")
        .and_then(Value::as_object)
        .map(|m| m.keys().collect())
        .unwrap_or_default();
    Some(ClaudeResult {
        text,
        usd: object.get("total_cost_usd").and_then(Value::as_f64),
        input_tokens: tokens("input_tokens"),
        cache_creation_input_tokens: tokens("cache_creation_input_tokens"),
        cache_read_input_tokens: tokens("cache_read_input_tokens"),
        output_tokens: tokens("output_tokens"),
        model: (models.len() == 1).then(|| models[0].clone()),
        effort: object
            .get("effort")
            .and_then(Value::as_str)
            .filter(|s| is_effort_token(s))
            .map(str::to_owned),
        subtype: object
            .get("subtype")
            .and_then(Value::as_str)
            .map(str::to_owned),
        is_error: object
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Codex's reported total: the number on the line after the last
/// `tokens used` line of stderr (`1,798` → 1798).
pub fn codex_total_tokens(stderr: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().rposition(|l| l.trim() == "tokens used")?;
    let digits: String = lines
        .get(at + 1)?
        .trim()
        .chars()
        .filter(|c| *c != ',')
        .collect();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claude_envelope_yields_the_review_text_and_its_cost() {
        let out = br#"{"type":"result","subtype":"success","result":"ok\nverdict: approve\n","total_cost_usd":0.0412,"usage":{"input_tokens":12,"cache_creation_input_tokens":3000,"cache_read_input_tokens":9000,"output_tokens":400},"modelUsage":{"claude-opus-5-5":{}}}"#;
        let got = claude_json(out).unwrap();
        assert_eq!(got.text.as_deref(), Some("ok\nverdict: approve\n"));
        assert_eq!(got.usd, Some(0.0412));
        assert_eq!((got.input_tokens, got.output_tokens), (Some(12), Some(400)));
        assert_eq!(got.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(got.effort, None);
        let with_effort = claude_json(
            br#"{"type":"result","result":"ok","effort":"high","modelUsage":{"claude-opus-5-5":{}}}"#,
        )
        .unwrap();
        assert_eq!(with_effort.effort.as_deref(), Some("high"));
        for rejected in [
            br#"{"type":"result","effort":""}"#.as_slice(),
            br#"{"type":"result","effort":"HIGH"}"#,
            br#"{"type":"result","effort":"high mode"}"#,
            br#"{"type":"result","effort":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
            br#"{"type":"result","effort":"sk-ant-api03-abcdefghijkl"}"#,
        ] {
            assert_eq!(
                claude_json(rejected).unwrap().effort,
                None,
                "{}",
                String::from_utf8_lossy(rejected)
            );
        }
        // Text output, a JSON array and invalid UTF-8 are not envelopes.
        for bad in [&b"verdict: approve\n"[..], b"[]", b"\xff"] {
            assert_eq!(claude_json(bad), None);
        }
    }

    #[test]
    fn missing_review_text_does_not_discard_measured_cost() {
        let got =
            claude_json(br#"{"subtype":"error_max_budget_usd","total_cost_usd":0.7}"#).unwrap();
        assert_eq!(got.text, None);
        assert_eq!(got.usd, Some(0.7));
        assert_eq!(got.limit_reason(), Some("max_budget_usd"));
        let turns =
            claude_json(br#"{"subtype":"error_max_turns","result":"verdict: approve"}"#).unwrap();
        assert_eq!(turns.limit_reason(), Some("max_turns"));
        assert_eq!(claude_json(br#"{"is_error":true}"#).unwrap().usd, None);
    }

    #[test]
    fn the_codex_total_is_the_line_after_tokens_used() {
        assert_eq!(
            codex_total_tokens(b"codex\nHi\ntokens used\n1,798\n"),
            Some(1798)
        );
        assert_eq!(
            codex_total_tokens(b"tokens used\n12\ntokens used\n3,004\n"),
            Some(3004)
        );
        for bad in [&b"no total"[..], b"tokens used\n", b"tokens used\nmany\n"] {
            assert_eq!(codex_total_tokens(bad), None);
        }
    }
}
