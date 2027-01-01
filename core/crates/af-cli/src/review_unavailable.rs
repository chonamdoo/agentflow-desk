use af_core::ledger::Record;
use af_core::record::{Payload, ReviewVerdict};
use af_core::taxonomy::ProviderCategory;
use af_host::collect::ProviderObservation;
use af_review::launch;
use af_sandbox::Outcome;
use serde::{Deserialize, Serialize};

use crate::review_excerpt::{REDACTED, clean};
use crate::store::RunDir;

const MAX_BYTES: usize = 4096;
const DENIED: [&str; 4] = [
    "EPERM",
    "EACCES",
    "operation not permitted",
    "permission denied",
];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    NotAuthenticated,
    AccessDenied,
    LaunchRefused,
    TimedOut,
    Signaled,
    OutputWithheld,
    OutputTruncated,
    Exited,
    LeftProcesses,
    NoVerdict,
}

impl Cause {
    fn name(self) -> &'static str {
        match self {
            Cause::NotAuthenticated => "not_authenticated",
            Cause::AccessDenied => "access_denied",
            Cause::LaunchRefused => "launch_refused",
            Cause::TimedOut => "timed_out",
            Cause::Signaled => "signaled",
            Cause::OutputWithheld => "output_withheld",
            Cause::OutputTruncated => "output_truncated",
            Cause::Exited => "exited",
            Cause::LeftProcesses => "left_processes",
            Cause::NoVerdict => "no_verdict",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Diagnosis {
    pub reviewer: String,
    pub cause: Cause,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub evidence: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Login {
    Missing,
    Reached,
    Unclear,
}

impl Login {
    pub fn of(outage: Option<&ProviderObservation>) -> Self {
        match outage {
            Some(seen) if !seen.observed_from.provider_reported() => Self::Unclear,
            Some(seen) => match seen.category {
                ProviderCategory::Auth => Self::Missing,
                ProviderCategory::Unknown => Self::Unclear,
                _ => Self::Reached,
            },
            None => Self::Unclear,
        }
    }
}

pub struct Observed<'a> {
    pub outcome: Option<&'a Outcome>,
    pub refusal: Option<&'static str>,
    pub login: Login,
    pub leaked: bool,
    pub secrets: &'a [String],
}

pub fn ended_cleanly(o: &Outcome) -> bool {
    o.exit_code == Some(0)
        && o.signal.is_none()
        && !o.timed_out
        && !o.unreaped
        && !o.escaped
        && !o.output_truncated
        && o.spawn_errno.is_none()
}

pub fn login_secrets(auth_json: &[u8]) -> Vec<String> {
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(auth_json) else {
        return Vec::new();
    };
    let tokens = doc["tokens"].as_object().into_iter().flatten();
    tokens
        .map(|(_, value)| value)
        .chain([&doc["OPENAI_API_KEY"]])
        .filter_map(serde_json::Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn line_with(bytes: &[u8], signature: &str) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .find(|line| {
            line.to_ascii_lowercase()
                .contains(&signature.to_ascii_lowercase())
        })
        .map(|line| line.trim().to_owned())
}

fn redacted(line: &str, secrets: &[String]) -> String {
    let printable: String = line.chars().filter(|c| !c.is_control()).collect();
    if secrets
        .iter()
        .any(|s| launch::holds_secret(printable.as_bytes(), s.as_bytes()))
    {
        REDACTED.to_owned()
    } else {
        clean(&printable)
    }
}

pub fn diagnose(reviewer: &str, observed: &Observed<'_>) -> Diagnosis {
    let of = |cause, evidence: Option<String>| Diagnosis {
        reviewer: reviewer.to_owned(),
        cause,
        exit_code: observed.outcome.and_then(|o| o.exit_code),
        signal: observed.outcome.and_then(|o| o.signal),
        evidence: evidence.map(|line| redacted(&line, observed.secrets)),
    };
    let Some(o) = observed.outcome else {
        return of(Cause::LaunchRefused, observed.refusal.map(str::to_owned));
    };
    let clean = ended_cleanly(o);
    let not_authenticated = match observed.login {
        Login::Missing => true,
        Login::Reached => false,
        Login::Unclear => !clean && launch::unauthenticated(reviewer, &o.stdout, &o.stderr),
    };
    if not_authenticated {
        return of(Cause::NotAuthenticated, None);
    }
    if observed.leaked {
        return of(Cause::OutputWithheld, None);
    }
    if clean {
        return of(Cause::NoVerdict, None);
    }
    if let Some(errno) = o.spawn_errno {
        return of(Cause::LaunchRefused, Some(format!("errno {errno}")));
    }
    if o.timed_out {
        return of(Cause::TimedOut, None);
    }
    if o.output_truncated {
        return of(Cause::OutputTruncated, None);
    }
    if o.exit_code == Some(0) {
        return of(Cause::LeftProcesses, None);
    }
    if let Some(line) = DENIED.iter().find_map(|s| line_with(&o.stderr, s)) {
        return of(Cause::AccessDenied, Some(line));
    }
    if let Some(line) = DENIED.iter().find_map(|s| line_with(&o.stdout, s)) {
        let is_error = ["EPERM", "EACCES", "Error"]
            .iter()
            .any(|prefix| line.starts_with(prefix));
        return of(Cause::AccessDenied, is_error.then_some(line));
    }
    if o.signal.is_some() {
        return of(Cause::Signaled, None);
    }
    of(Cause::Exited, None)
}

impl Diagnosis {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).unwrap_or_default();
        out.push(b'\n');
        out
    }

    pub fn summary(&self) -> String {
        let mut out = format!("{} ({}", self.reviewer, self.cause.name());
        if let Some(code) = self.exit_code {
            out.push_str(&format!(", exit {code}"));
        }
        if let Some(signal) = self.signal {
            out.push_str(&format!(", signal {signal}"));
        }
        out.push(')');
        if let Some(evidence) = &self.evidence {
            out.push_str(&format!(": {evidence}"));
        }
        if self.cause == Cause::NotAuthenticated {
            out.push_str(&format!(
                ": reviewers run in an isolated HOME without login files; set {} in the environment `af continue` runs in",
                launch::auth_env(&self.reviewer).join(" or ")
            ));
        }
        out
    }
}

pub fn file_name(seq: u64) -> String {
    format!("{seq}.unavailable.json")
}

pub fn detail(dir: &RunDir, records: &[Record]) -> Option<String> {
    let mut seen: Vec<&str> = Vec::new();
    let mut sha: Option<&str> = None;
    let mut out: Vec<String> = Vec::new();
    for record in records.iter().rev() {
        let Payload::EvidenceReview(review) = &record.payload else {
            continue;
        };
        if *sha.get_or_insert(review.sha.as_str()) != review.sha {
            break;
        }
        if seen.contains(&review.reviewer.as_str()) {
            continue;
        }
        seen.push(&review.reviewer);
        if review.verdict != ReviewVerdict::Unavailable {
            continue;
        }
        let kept = dir
            .read_in_bounded("review", &file_name(record.seq), MAX_BYTES)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Diagnosis>(&bytes).ok())
            .filter(|d| d.reviewer == review.reviewer);
        out.push(kept.map_or_else(|| review.reviewer.clone(), |d| d.summary()));
    }
    out.reverse();
    (!out.is_empty()).then(|| format!("reviewers without a verdict — {}", out.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(code: i32, stdout: &str, stderr: &str) -> Outcome {
        Outcome {
            exit_code: Some(code),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
            ..Outcome::default()
        }
    }

    fn diagnosis(outcome: &Outcome, secrets: &[String]) -> Diagnosis {
        diagnose(
            "claude",
            &Observed {
                outcome: Some(outcome),
                refusal: None,
                login: Login::Unclear,
                leaked: false,
                secrets,
            },
        )
    }

    #[test]
    fn each_failure_names_its_own_cause() {
        let denied = "EPERM: operation not permitted, open '/tmp/claude-501'";
        let d = diagnosis(&ended(1, "", denied), &[]);
        assert_eq!(
            (d.cause, d.evidence.as_deref()),
            (Cause::AccessDenied, Some(denied))
        );
        let d = diagnosis(&ended(1, "Not logged in · Please run /login", ""), &[]);
        assert_eq!(d.cause, Cause::NotAuthenticated);
        assert!(d.summary().contains("CLAUDE_CODE_OAUTH_TOKEN"));
        let d = diagnosis(&ended(3, "some review text", ""), &[]);
        assert_eq!((d.cause, d.evidence), (Cause::Exited, None));
        for (escaped, unreaped) in [(true, false), (false, true)] {
            let left = Outcome {
                escaped,
                unreaped,
                ..ended(0, "a review of permission denied", "")
            };
            assert_eq!(diagnosis(&left, &[]).cause, Cause::LeftProcesses);
        }
        assert_eq!(
            diagnosis(&ended(0, "Not logged in", ""), &[]).cause,
            Cause::NoVerdict
        );
    }

    #[test]
    fn a_credential_in_the_evidence_line_is_redacted() {
        let secret = "plain-value-the-shape-check-does-not-know".to_owned();
        let line = format!("EPERM: cannot use {secret}");
        let d = diagnosis(&ended(1, "", &line), std::slice::from_ref(&secret));
        assert_eq!(d.evidence.as_deref(), Some(REDACTED));
        assert!(!String::from_utf8(d.bytes()).unwrap().contains(&secret));
    }

    #[test]
    fn the_tokens_of_a_copied_login_are_secrets() {
        let auth = br#"{"auth_mode":"chatgpt","OPENAI_API_KEY":null,"tokens":{"access_token":"at","refresh_token":"rt"}}"#;
        assert_eq!(login_secrets(auth), ["at", "rt"]);
    }
}
