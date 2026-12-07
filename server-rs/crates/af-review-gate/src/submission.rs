use std::fmt;

use af_arch_lint::glob::normalize_posix_path;
use serde::{Deserialize, Serialize};

use crate::sha256_hex;
use crate::tier::EscalationRequest;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewerRef {
    pub provider: String,
    pub model: String,
    pub session: String,
}

impl ReviewerRef {
    pub fn corroboration_key(&self) -> (String, String) {
        (
            normalize_provider(&self.provider),
            normalize_model_family(&self.model),
        )
    }
}

pub fn normalize_provider(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "claude" | "anthropic" | "claude-code" | "claude_code" => "anthropic".to_string(),
        "codex" | "openai" | "openai-codex" | "openai_codex" => "openai".to_string(),
        "agy" | "antigravity" | "google" | "gemini" | "vertex" | "vertex-ai" | "vertex_ai" => {
            "google".to_string()
        }
        _ => trimmed,
    }
}

fn has_digit_suffix(tok: &str, prefix: &str) -> bool {
    tok.strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty() && rest.as_bytes()[0].is_ascii_digit())
}

pub fn normalize_model_family(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }
    let tail = trimmed
        .rsplit('/')
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or(trimmed.as_str());
    let tokens: Vec<&str> = tail
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .collect();
    if tokens.is_empty() {
        return String::new();
    }

    if let Some(canonical) = tokens.iter().find_map(|&tok| match tok {
        "claude" | "opus" | "sonnet" | "haiku" => Some("claude"),
        "gpt" => Some("gpt"),
        "codex" => Some("codex"),
        "gemini" => Some("gemini"),
        "llama" => Some("llama"),
        "qwen" => Some("qwen"),
        "deepseek" => Some("deepseek"),
        "mistral" | "codestral" | "mixtral" => Some("mistral"),
        "grok" => Some("grok"),
        "glm" => Some("glm"),
        "kimi" | "moonshot" => Some("kimi"),
        "minimax" => Some("minimax"),
        "nova" => Some("nova"),
        "sonar" => Some("perplexity"),
        _ if tok.starts_with('o')
            && tok.len() >= 2
            && tok[1..].bytes().all(|b| b.is_ascii_digit()) =>
        {
            Some("openai-o")
        }
        _ if tok.starts_with("gpt")
            && tok.len() > 3
            && tok[3..].bytes().all(|b| b.is_ascii_digit() || b == b'o') =>
        {
            Some("gpt")
        }
        _ if has_digit_suffix(tok, "claude")
            || has_digit_suffix(tok, "opus")
            || has_digit_suffix(tok, "sonnet")
            || has_digit_suffix(tok, "haiku") =>
        {
            Some("claude")
        }
        _ if has_digit_suffix(tok, "gemini") => Some("gemini"),
        _ if has_digit_suffix(tok, "llama") => Some("llama"),
        _ if has_digit_suffix(tok, "qwen") => Some("qwen"),
        _ if has_digit_suffix(tok, "deepseek") => Some("deepseek"),
        _ if has_digit_suffix(tok, "grok") => Some("grok"),
        _ if has_digit_suffix(tok, "glm") => Some("glm"),
        _ => None,
    }) {
        return canonical.to_string();
    }

    let stripped: Vec<&str> = tokens
        .iter()
        .copied()
        .filter(|tok| !is_model_variant_tag(tok))
        .collect();
    if stripped.is_empty() {
        tokens.join("-")
    } else {
        stripped.join("-")
    }
}

fn is_model_variant_tag(tok: &str) -> bool {
    if matches!(
        tok,
        "low"
            | "medium"
            | "med"
            | "high"
            | "xhigh"
            | "minimal"
            | "none"
            | "max"
            | "fast"
            | "thinking"
            | "reasoning"
            | "effort"
            | "mini"
            | "nano"
            | "pro"
            | "flash"
            | "lite"
            | "turbo"
            | "preview"
            | "latest"
            | "exp"
            | "experimental"
            | "standard"
            | "std"
            | "plus"
            | "ultra"
    ) {
        return true;
    }
    if tok.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    tok.starts_with('v') && tok.len() >= 2 && tok[1..].bytes().all(|b| b.is_ascii_digit())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Approve,
    RequestChanges,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ClaimState {
    Reviewed,
    Skipped {
        #[serde(default)]
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageClaim {
    pub path: String,
    pub state: ClaimState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Blocking,
    Major,
    Minor,
    PreExisting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    #[default]
    Defect,
    Style,
    Diagnostic,
    Cleanup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lens {
    #[default]
    Bug,
    Security,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    New,
    Old,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub severity: Severity,
    #[serde(default)]
    pub kind: FindingKind,
    #[serde(default)]
    pub lens: Lens,
    pub path: Option<String>,
    pub line: Option<u32>,
    #[serde(default)]
    pub side: Side,
    pub snippet: Option<String>,
    pub class: Option<String>,
    pub message: String,
}

impl Finding {
    pub fn is_blocking_severity(&self) -> bool {
        matches!(self.severity, Severity::Blocking | Severity::Major)
    }

    pub fn blocks_unresolved_approval(&self) -> bool {
        self.is_blocking_severity() || self.lens == Lens::Security
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingState {
    Open,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingOutcome {
    Fixed,
    ReviewerWrong,
    Intentional,
    NotWorthFixing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingAge {
    #[default]
    NewSinceLastReview,
    PresentAtFirstReview,
    PreExisting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FindingCloser {
    Diff { head: String },
    ReviewerAccepted { round: u8 },
    Human { record_ref: String },
    Author,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingResponse {
    pub finding_id: String,
    pub accepted: bool,
    pub outcome: Option<FindingOutcome>,
    pub reason_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingRecord {
    pub finding_id: String,
    pub path: Option<String>,
    pub severity: Severity,
    #[serde(default)]
    pub kind: FindingKind,
    #[serde(default)]
    pub lens: Lens,
    pub first_round: u8,
    #[serde(default)]
    pub age: FindingAge,
    #[serde(default)]
    pub corroborated_by: u8,
    pub state: FindingState,
    pub outcome: Option<FindingOutcome>,
    pub closed_by: Option<FindingCloser>,
    pub reason_sha256: Option<String>,
    pub repeats: u8,
}

impl FindingRecord {
    pub fn requires_closer_approval(&self) -> bool {
        matches!(self.severity, Severity::Blocking | Severity::Major) || self.lens == Lens::Security
    }

    pub fn blocks_approval_when_open(&self) -> bool {
        self.state == FindingState::Open && self.requires_closer_approval()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewSubmission {
    pub reviewer: ReviewerRef,
    pub head_sha: String,
    pub round: u8,
    pub verdict: Verdict,
    #[serde(default)]
    pub coverage: Vec<CoverageClaim>,
    #[serde(default)]
    pub findings: Vec<Finding>,
    #[serde(default)]
    pub responses: Vec<FindingResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalate: Option<EscalationRequest>,
    #[serde(default)]
    pub requested_at: Option<String>,
    #[serde(default)]
    pub submitted_at: Option<String>,
    #[serde(default)]
    pub raw_sha256: String,
}

impl ReviewSubmission {
    pub fn canonical_sha256(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        sha256_hex(&bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmissionParseError {
    InvalidJson(String),
    MissingField(&'static str),
    InvalidFormat(String),
}

impl fmt::Display for SubmissionParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson(msg) => write!(f, "invalid submission JSON: {msg}"),
            Self::MissingField(field) => write!(f, "missing required submission field: {field}"),
            Self::InvalidFormat(msg) => write!(f, "invalid submission format: {msg}"),
        }
    }
}

impl std::error::Error for SubmissionParseError {}

pub fn parse_submission_json(raw: &str) -> Result<ReviewSubmission, SubmissionParseError> {
    let mut sub: ReviewSubmission = serde_json::from_str(raw)
        .map_err(|err| SubmissionParseError::InvalidJson(err.to_string()))?;

    if sub.reviewer.provider.trim().is_empty() {
        return Err(SubmissionParseError::MissingField("reviewer.provider"));
    }
    if sub.reviewer.model.trim().is_empty() {
        return Err(SubmissionParseError::MissingField("reviewer.model"));
    }
    if sub.head_sha.trim().is_empty() {
        return Err(SubmissionParseError::MissingField("head_sha"));
    }
    if sub.round == 0 {
        return Err(SubmissionParseError::InvalidFormat(
            "round must be >= 1".to_string(),
        ));
    }

    for claim in &mut sub.coverage {
        claim.path = normalize_posix_path(&claim.path);
    }
    for finding in &mut sub.findings {
        if let Some(path) = finding.path.as_deref() {
            let norm = normalize_posix_path(path);
            finding.path = if norm.is_empty() { None } else { Some(norm) };
        }
    }
    if sub.raw_sha256.trim().is_empty() {
        sub.raw_sha256 = sha256_hex(raw.as_bytes());
    }

    Ok(sub)
}

pub fn normalize_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn compute_finding_id(finding: &Finding) -> String {
    let path = finding
        .path
        .as_deref()
        .map(normalize_posix_path)
        .unwrap_or_default();
    let class = finding.class.as_deref().unwrap_or("").trim();
    let anchor = finding
        .snippet
        .as_deref()
        .map(normalize_whitespace)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let first_line = finding.message.lines().next().unwrap_or("");
            normalize_whitespace(first_line)
        });
    let payload = format!("{path}\0{class}\0{anchor}");
    sha256_hex(payload.as_bytes())
}

pub mod text_fallback {
    use super::*;

    pub fn parse_review_md_text(
        raw: &str,
        reviewer: ReviewerRef,
        head_sha: &str,
        round: u8,
    ) -> Result<ReviewSubmission, SubmissionParseError> {
        if head_sha.trim().is_empty() {
            return Err(SubmissionParseError::MissingField("head_sha"));
        }
        if round == 0 {
            return Err(SubmissionParseError::InvalidFormat(
                "round must be >= 1".to_string(),
            ));
        }

        let mut saw_summary_header = false;
        let mut header_blocking_or_major = 0usize;
        let mut explicit_verdict: Option<Verdict> = None;
        let mut coverage = Vec::new();
        let mut findings = Vec::new();

        for raw_line in raw.lines() {
            let line = strip_markdown_decorations(raw_line);
            if line.is_empty() {
                continue;
            }

            if let Some((b, m, _minor)) = parse_severity_summary_line(&line) {
                saw_summary_header = true;
                header_blocking_or_major =
                    header_blocking_or_major.saturating_add(b).saturating_add(m);
                continue;
            }

            if let Some(verdict) = parse_verdict_line(&line) {
                explicit_verdict = Some(verdict);
                continue;
            }

            if let Some(claim) = parse_coverage_line(&line) {
                coverage.push(claim);
                continue;
            }

            if let Some(finding) = parse_finding_line(&line) {
                findings.push(finding);
            }
        }

        if !saw_summary_header
            && explicit_verdict.is_none()
            && coverage.is_empty()
            && findings.is_empty()
        {
            return Err(SubmissionParseError::InvalidFormat(
                "no structured REVIEW.md summary, coverage, or findings detected".to_string(),
            ));
        }

        let has_blocking_finding = findings.iter().any(Finding::blocks_unresolved_approval);
        let verdict = if explicit_verdict == Some(Verdict::RequestChanges)
            || header_blocking_or_major > 0
            || has_blocking_finding
        {
            Verdict::RequestChanges
        } else if explicit_verdict == Some(Verdict::Approve)
            || (saw_summary_header && header_blocking_or_major == 0)
        {
            Verdict::Approve
        } else {
            return Err(SubmissionParseError::InvalidFormat(
                "missing explicit verdict or zero-blocker severity summary in REVIEW.md text"
                    .to_string(),
            ));
        };

        Ok(ReviewSubmission {
            reviewer,
            head_sha: head_sha.to_string(),
            round,
            verdict,
            coverage,
            findings,
            responses: Vec::new(),
            escalate: None,
            requested_at: None,
            submitted_at: None,
            raw_sha256: sha256_hex(raw.as_bytes()),
        })
    }

    fn strip_markdown_decorations(raw: &str) -> String {
        let mut s = raw.trim();
        loop {
            let before = s;
            s = s.trim_start_matches('#').trim_start();
            if let Some(rest) = s
                .strip_prefix("- ")
                .or_else(|| s.strip_prefix("* "))
                .or_else(|| s.strip_prefix("+ "))
                .or_else(|| s.strip_prefix("> "))
            {
                s = rest.trim_start();
            } else if let Some(rest) = strip_ordered_list_prefix(s) {
                s = rest.trim_start();
            }
            if ((s.starts_with("**") && s.ends_with("**"))
                || (s.starts_with("__") && s.ends_with("__")))
                && s.len() >= 4
            {
                s = s[2..s.len() - 2].trim();
            } else if s.starts_with('`') && s.ends_with('`') && s.len() >= 2 {
                s = s[1..s.len() - 1].trim();
            }
            if s == before {
                break;
            }
        }
        s.to_string()
    }

    fn strip_ordered_list_prefix(s: &str) -> Option<&str> {
        let bytes = s.as_bytes();
        let mut idx = 0usize;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx == 0 || idx + 1 >= bytes.len() {
            return None;
        }
        if (bytes[idx] == b'.' || bytes[idx] == b')') && bytes[idx + 1].is_ascii_whitespace() {
            Some(&s[idx + 2..])
        } else {
            None
        }
    }

    fn parse_severity_summary_line(line: &str) -> Option<(usize, usize, usize)> {
        let cleaned = line.replace("**", "").replace('`', "");
        if !cleaned.contains("BLOCKING:")
            || !cleaned.contains("MAJOR:")
            || !cleaned.contains("MINOR:")
        {
            return None;
        }
        let mut blocking = None;
        let mut major = None;
        let mut minor = None;
        for part in cleaned.split('|') {
            let trimmed = part.trim();
            if let Some(rest) = trimmed.strip_prefix("BLOCKING:") {
                blocking = parse_leading_usize(rest);
            } else if let Some(rest) = trimmed.strip_prefix("MAJOR:") {
                major = parse_leading_usize(rest);
            } else if let Some(rest) = trimmed.strip_prefix("MINOR:") {
                minor = parse_leading_usize(rest);
            }
        }
        Some((blocking?, major?, minor?))
    }

    fn parse_leading_usize(raw: &str) -> Option<usize> {
        let token = raw.split_whitespace().next()?;
        token
            .trim_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .ok()
    }

    fn parse_verdict_line(line: &str) -> Option<Verdict> {
        let cleaned = line.replace("**", "").replace('`', "");
        let lower = cleaned.to_ascii_lowercase();
        let rest = lower.strip_prefix("verdict:")?.trim();
        match rest {
            "approve" | "approved" => Some(Verdict::Approve),
            "request_changes" | "request changes" | "changes_requested" => {
                Some(Verdict::RequestChanges)
            }
            _ => None,
        }
    }

    fn parse_coverage_line(line: &str) -> Option<CoverageClaim> {
        let rest = line
            .strip_prefix("coverage:")
            .or_else(|| line.strip_prefix("COVERAGE:"))?
            .trim();
        if let Some(path) = rest.strip_prefix("reviewed ") {
            let norm = normalize_posix_path(path.trim().trim_matches('`'));
            if norm.is_empty() {
                return None;
            }
            return Some(CoverageClaim {
                path: norm,
                state: ClaimState::Reviewed,
            });
        }
        if let Some(after_skip) = rest.strip_prefix("skipped ") {
            let trimmed = after_skip.trim();
            let (raw_path, reason) = match trimmed.split_once(char::is_whitespace) {
                Some((p, r)) => (p.trim_matches('`'), r.trim().to_string()),
                None => (trimmed.trim_matches('`'), String::new()),
            };
            let norm = normalize_posix_path(raw_path);
            if norm.is_empty() {
                return None;
            }
            return Some(CoverageClaim {
                path: norm,
                state: ClaimState::Skipped { reason },
            });
        }
        None
    }

    fn parse_finding_line(line: &str) -> Option<Finding> {
        let cleaned = line.replace("**", "");
        let (severity, after_sev) = parse_severity_prefix(cleaned.trim())?;
        let rest = after_sev.trim();
        let (path, line_no, message) = parse_location_and_message(rest);

        Some(Finding {
            severity,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            path,
            line: line_no,
            side: Side::New,
            snippet: None,
            class: None,
            message,
        })
    }

    fn parse_severity_prefix(text: &str) -> Option<(Severity, &str)> {
        let prefixes: [(&str, Severity); 8] = [
            ("[BLOCKING]", Severity::Blocking),
            ("[MAJOR]", Severity::Major),
            ("[MINOR]", Severity::Minor),
            ("[Pre-existing]", Severity::PreExisting),
            ("[PRE-EXISTING]", Severity::PreExisting),
            ("BLOCKING:", Severity::Blocking),
            ("MAJOR:", Severity::Major),
            ("MINOR:", Severity::Minor),
        ];
        for (prefix, severity) in prefixes {
            if let Some(rest) = text.strip_prefix(prefix) {
                return Some((severity, rest));
            }
        }
        None
    }

    fn parse_location_and_message(rest: &str) -> (Option<String>, Option<u32>, String) {
        let Some((token, tail)) = rest.split_once(char::is_whitespace) else {
            return (None, None, rest.to_string());
        };
        let cleaned_token = token.trim_matches(|c| c == '`' || c == ':' || c == ',');
        if let Some((raw_path, raw_line)) = cleaned_token.rsplit_once(':')
            && let Ok(line_no) = raw_line.parse::<u32>()
            && !raw_path.is_empty()
        {
            let norm_path = normalize_posix_path(raw_path);
            let msg = tail
                .trim()
                .trim_start_matches('-')
                .trim_start_matches(':')
                .trim()
                .to_string();
            return (
                if norm_path.is_empty() {
                    None
                } else {
                    Some(norm_path)
                },
                Some(line_no),
                msg,
            );
        }
        (None, None, rest.to_string())
    }
}
