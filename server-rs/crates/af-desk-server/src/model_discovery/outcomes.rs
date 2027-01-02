use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    BinaryFingerprint, CachedProviderModels, ensure_model_labels, strip_derived_model_traits,
};

pub const MAX_OMITTED_MODEL_SAMPLE_LEN: usize = 64;
pub const MAX_OMITTED_MODEL_SAMPLES_PER_REASON: usize = 3;
const MAX_OMITTED_SAMPLE_CHECKS_PER_REASON: usize = 16;
pub(crate) const MAX_DISCOVERY_VALID_MODELS: usize = 64;
pub(crate) const MAX_DISCOVERY_ITEMS: usize = 1024;
pub(crate) const MAX_DISCOVERY_LINES: usize = 4096;
pub(super) const MAX_DISCOVERY_STDERR_BYTES: usize = 64 * 1024;

const MODEL_PLACEHOLDER_PREFIX: &str = "MODEL_PLACEHOLDER_";

const RELATIVE_HOST_PATH_PREFIXES: &[&str] = &[
    "users/",
    "home/",
    "private/",
    "tmp/",
    "var/",
    "etc/",
    "opt/",
    "root/",
    "library/",
    "appdata/",
    "usr/",
    "bin/",
    "sbin/",
    "applications/",
    "system/",
    "volumes/",
    "dev/",
    "proc/",
    "sys/",
    "mnt/",
    "media/",
    "windows/",
    "srv/",
];

const LOGIN_REQUIRED_PHRASES: &[&str] = &[
    "auth_required",
    "login_required",
    "not_logged_in",
    "logged_out",
    "needs_login",
    "auth_expired",
    "token_expired",
    "not logged in",
    "not signed in",
    "not authenticated",
    "please authenticate",
    "logged out",
    "login required",
    "log in required",
    "sign in required",
    "sign-in required",
    "please log in",
    "please login",
    "please sign in",
    "authentication required",
    "authentication request",
    "authentication expired",
    "auth required",
    "auth expired",
    "auth failed",
    "auth error",
    "unauthorized",
    "unauthenticated",
    "token expired",
    "token has expired",
    "oauth token has expired",
    "refresh token expired",
    "refresh token revoked",
    "token_revoked",
    "invalid_grant",
    "re-authenticate",
    "reauthenticate",
    "session has expired",
    "session_expired",
    "credentials expired",
    "credentials not found",
    "no credentials",
    "cli login required",
    "no active login",
    "agy acp --login",
    "agy --login",
    "agy login",
    "agy auth login",
    "grok login",
];

const API_KEY_AUTH_PHRASES: &[&str] = &[
    "api key missing",
    "missing api key",
    "invalid api key",
    "invalid_api_key",
    "api key revoked",
    "incorrect api key",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OmittedModelReason {
    InvalidEntry,
    EmptyId,
    InvalidId,
    DuplicateId,
    UnsupportedModel,
    PolicyBlocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OmittedModelReasonSummary {
    pub reason: OmittedModelReason,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryFailureKind {
    AllOmitted,
    AuthRequired,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryFailure {
    AuthRequired,
    Timeout,
    CliMissing,
    AllOmitted,
    Unavailable,
}

impl DiscoveryFailure {
    pub fn message(self) -> &'static str {
        match self {
            Self::AuthRequired => "Authentication required",
            Self::Timeout => "Provider CLI timed out",
            Self::CliMissing => "Provider CLI unavailable",
            Self::AllOmitted => "All discovered models were filtered",
            Self::Unavailable => "Model discovery failed",
        }
    }

    pub(super) fn kind(self) -> DiscoveryFailureKind {
        match self {
            Self::AuthRequired => DiscoveryFailureKind::AuthRequired,
            Self::AllOmitted => DiscoveryFailureKind::AllOmitted,
            _ => DiscoveryFailureKind::Unavailable,
        }
    }

    pub(crate) fn classify(raw: impl AsRef<str>) -> Self {
        let raw = raw.as_ref();
        let lower = raw.to_ascii_lowercase();
        if LOGIN_REQUIRED_PHRASES
            .iter()
            .chain(API_KEY_AUTH_PHRASES)
            .any(|phrase| lower.contains(phrase))
            || lower
                .lines()
                .any(|line| line.contains("no active ") && line.contains(" subscription login"))
        {
            Self::AuthRequired
        } else if lower.contains("timed out") || lower.contains("timeout") {
            Self::Timeout
        } else if lower.contains("cli unavailable")
            || lower.contains("not installed")
            || lower.contains("command not found")
            || lower.contains("cli_missing")
        {
            Self::CliMissing
        } else {
            Self::Unavailable
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ReasonBucket {
    count: usize,
    checks: usize,
    samples: Vec<String>,
}

impl ReasonBucket {
    fn consider(&mut self, reason: OmittedModelReason, raw: &str) {
        if self.checks >= MAX_OMITTED_SAMPLE_CHECKS_PER_REASON
            || self.samples.len() >= MAX_OMITTED_MODEL_SAMPLES_PER_REASON
        {
            return;
        }
        match reason {
            OmittedModelReason::DuplicateId => {}
            OmittedModelReason::UnsupportedModel if raw == "default" => {}
            _ => return,
        }
        self.checks += 1;
        if let Some(sample) = sanitize_omitted_model_sample(raw)
            && !self.samples.contains(&sample)
        {
            self.samples.push(sample);
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OmittedModelCollector {
    counts: BTreeMap<OmittedModelReason, ReasonBucket>,
}

impl OmittedModelCollector {
    pub fn record(&mut self, reason: OmittedModelReason, raw_sample: Option<&str>) {
        let bucket = self.counts.entry(reason).or_default();
        bucket.count = bucket.count.saturating_add(1);
        if let Some(raw) = raw_sample {
            bucket.consider(reason, raw);
        }
    }

    pub fn record_many(&mut self, reason: OmittedModelReason, count: usize) {
        let bucket = self.counts.entry(reason).or_default();
        bucket.count = bucket.count.saturating_add(count);
    }

    fn add_summary(&mut self, summary: OmittedModelReasonSummary) {
        if summary.count == 0 {
            return;
        }
        self.record_many(summary.reason, summary.count);
        let bucket = self.counts.entry(summary.reason).or_default();
        for sample in summary
            .samples
            .iter()
            .take(MAX_OMITTED_SAMPLE_CHECKS_PER_REASON)
        {
            bucket.consider(summary.reason, sample);
        }
    }

    pub fn merge(&mut self, other: Self) {
        for summary in other.into_summaries() {
            self.add_summary(summary);
        }
    }

    pub fn total_omitted(&self) -> usize {
        self.counts
            .values()
            .fold(0usize, |acc, bucket| acc.saturating_add(bucket.count))
    }

    fn into_summaries(self) -> Vec<OmittedModelReasonSummary> {
        self.counts
            .into_iter()
            .filter(|(_, bucket)| bucket.count > 0)
            .map(|(reason, bucket)| OmittedModelReasonSummary {
                reason,
                count: bucket.count,
                samples: bucket.samples,
            })
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryBatch {
    pub models: Vec<Value>,
    pub omitted: OmittedModelCollector,
}

impl DiscoveryBatch {
    pub fn from_models(models: Vec<Value>) -> Self {
        Self {
            models,
            omitted: OmittedModelCollector::default(),
        }
    }
}

pub(crate) fn resolve_discovery_fallback(
    acp: Result<DiscoveryBatch, DiscoveryFailure>,
    cli: Result<DiscoveryBatch, DiscoveryFailure>,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    match cli {
        Ok(batch) if !batch.models.is_empty() => Ok(batch),
        _ if matches!(acp, Err(DiscoveryFailure::AuthRequired)) => {
            Err(DiscoveryFailure::AuthRequired)
        }
        Ok(batch) if batch.omitted.total_omitted() > 0 => Ok(batch),
        other => match acp {
            Ok(batch) if batch.omitted.total_omitted() > 0 => Ok(batch),
            _ => Err(other.err().unwrap_or(DiscoveryFailure::Unavailable)),
        },
    }
}

pub(crate) fn is_placeholder_model_key(value: &str) -> bool {
    value
        .trim()
        .get(..MODEL_PLACEHOLDER_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(MODEL_PLACEHOLDER_PREFIX))
}

fn is_windows_drive_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

fn is_path_like_token(value: &str) -> bool {
    if value.starts_with('/')
        || value.starts_with('\\')
        || value.starts_with('~')
        || value.contains('\\')
        || value.contains("..")
        || is_windows_drive_path(value)
    {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("file://") {
        return true;
    }
    let stripped = lower.strip_prefix("./").unwrap_or(&lower);
    if RELATIVE_HOST_PATH_PREFIXES
        .iter()
        .any(|prefix| stripped.starts_with(prefix))
    {
        return true;
    }
    [
        "/users/",
        "/home/",
        "/tmp/",
        "/var/",
        "/etc/",
        "/opt/",
        "/private/",
        "/root/",
        "/library/",
        "file://",
    ]
    .iter()
    .any(|prefix| lower.contains(prefix))
}

fn contains_secret_or_sensitive_marker(value: &str) -> bool {
    if value.contains('@')
        || value.contains("://")
        || value.contains("[REDACTED")
        || is_path_like_token(value)
    {
        return true;
    }
    let scan = af_redact::scan_secret_spans(value);
    if scan.fail_closed || !scan.spans.is_empty() {
        return true;
    }
    af_redact::redact_sensitive_text_untruncated(value) != value
}

fn has_sensitive_sample_word(lower: &str) -> bool {
    [
        "bearer",
        "authorization",
        "secret",
        "token",
        "password",
        "passwd",
        "api_key",
        "apikey",
        "api-key",
        "oauth",
        "jwt",
        "cookie",
        "credential",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn sanitize_omitted_model_sample(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.len() > MAX_OMITTED_MODEL_SAMPLE_LEN
        || !raw.starts_with(|c: char| c.is_ascii_alphanumeric())
        || raw.ends_with('.')
        || raw.contains("..")
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        || has_sensitive_sample_word(&raw.to_ascii_lowercase())
        || contains_secret_or_sensitive_marker(raw)
    {
        return None;
    }
    Some(raw.to_owned())
}

pub(crate) fn validate_discovered_model_id(
    raw: Option<&str>,
    seen: &mut HashSet<String>,
    omitted: &mut OmittedModelCollector,
) -> Option<String> {
    let Some(text) = raw else {
        omitted.record(OmittedModelReason::EmptyId, None);
        return None;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        omitted.record(OmittedModelReason::EmptyId, None);
        return None;
    }
    if is_placeholder_model_key(trimmed) {
        omitted.record(OmittedModelReason::UnsupportedModel, Some(trimmed));
        return None;
    }
    if !af_protocol::policy::is_valid_model_id(trimmed) {
        omitted.record(OmittedModelReason::InvalidId, Some(trimmed));
        return None;
    }
    if contains_secret_or_sensitive_marker(trimmed)
        || af_redact::strip_untrusted_control_and_bidi_chars(trimmed, false) != trimmed
    {
        omitted.record(OmittedModelReason::InvalidId, None);
        return None;
    }
    if !seen.insert(trimmed.to_string()) {
        omitted.record(OmittedModelReason::DuplicateId, Some(trimmed));
        return None;
    }
    Some(trimmed.to_string())
}

pub(super) fn finalize_discovery_batch(
    provider_id: String,
    fingerprint: BinaryFingerprint,
    fetched_at: String,
    batch: DiscoveryBatch,
) -> CachedProviderModels {
    let mut omitted = batch.omitted;
    let mut seen = HashSet::new();
    let mut valid = Vec::with_capacity(batch.models.len().min(MAX_DISCOVERY_VALID_MODELS));
    for model in batch.models {
        let Some(obj) = model.as_object() else {
            omitted.record(OmittedModelReason::InvalidEntry, None);
            continue;
        };
        let raw_id = obj.get("id").and_then(Value::as_str);
        if validate_discovered_model_id(raw_id, &mut seen, &mut omitted).is_none() {
            continue;
        }
        if valid.len() >= MAX_DISCOVERY_VALID_MODELS {
            omitted.record(OmittedModelReason::PolicyBlocked, None);
            continue;
        }
        valid.push(model);
    }
    let total_omitted = omitted.total_omitted();
    let summaries = omitted.into_summaries();
    let mut entry = CachedProviderModels {
        provider: provider_id,
        fingerprint,
        status: "live".to_string(),
        error: None,
        fetched_at: Some(fetched_at),
        models: strip_derived_model_traits(ensure_model_labels(valid)),
        omitted_model_count: Some(total_omitted),
        omitted_model_reasons: summaries,
        failure_kind: None,
    };
    entry.restrict_samples();
    if entry.models.is_empty() {
        entry.fail(DiscoveryFailure::AllOmitted);
    }
    entry
}

impl CachedProviderModels {
    fn restrict_samples(&mut self) {
        let ids: HashSet<_> = self
            .models
            .iter()
            .filter_map(|m| m.get("id")?.as_str())
            .collect();
        for item in &mut self.omitted_model_reasons {
            item.samples.retain(|sample| match item.reason {
                OmittedModelReason::DuplicateId => ids.contains(sample.as_str()),
                OmittedModelReason::UnsupportedModel => sample == "default",
                _ => false,
            });
        }
    }

    fn fail(&mut self, failure: DiscoveryFailure) {
        let failure = match failure {
            DiscoveryFailure::AllOmitted if self.omitted_model_count.unwrap_or_default() == 0 => {
                DiscoveryFailure::Unavailable
            }
            other => other,
        };
        self.status = "failed".to_string();
        self.models.clear();
        self.failure_kind = Some(failure.kind());
        self.error = Some(failure.message().to_owned());
        if failure != DiscoveryFailure::AllOmitted {
            self.omitted_model_count = None;
            self.omitted_model_reasons.clear();
        }
    }
}

pub(super) fn normalize_persisted_entry(mut entry: CachedProviderModels) -> CachedProviderModels {
    let raw = entry.error.take().unwrap_or_default();
    let inferred = DiscoveryFailure::classify(String::from_utf8_lossy(
        &raw.as_bytes()[..raw.len().min(MAX_DISCOVERY_STDERR_BYTES)],
    ));
    let mut collector = OmittedModelCollector::default();
    for item in entry.omitted_model_reasons.drain(..) {
        collector.add_summary(item);
    }
    let recomputed_total = collector.total_omitted();
    let summaries = collector.into_summaries();
    if !summaries.is_empty() || entry.omitted_model_count.is_some() {
        entry.omitted_model_count = Some(recomputed_total);
    }
    entry.omitted_model_reasons = summaries;
    if entry.status == "live" && !entry.models.is_empty() {
        entry.failure_kind = None;
    } else {
        let failure = match entry.failure_kind {
            Some(DiscoveryFailureKind::AuthRequired) => DiscoveryFailure::AuthRequired,
            _ if inferred == DiscoveryFailure::AuthRequired => inferred,
            Some(DiscoveryFailureKind::AllOmitted) => DiscoveryFailure::AllOmitted,
            _ => inferred,
        };
        entry.fail(failure);
    }
    entry.restrict_samples();
    entry
}
