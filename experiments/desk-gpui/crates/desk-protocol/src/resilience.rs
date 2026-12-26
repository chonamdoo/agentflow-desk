//! Request fingerprinting, prompt cache break classification, retry-after parsing,
//! SplitMix64 jittered backoff, and transport vs SSE timeout configuration.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::digest::sha256_hex;
use crate::error::DeskError;

const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(300);

/// SHA-256 fingerprints of the four prompt-cache-relevant request sections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestFingerprints {
    pub model_hash: String,
    pub system_hash: String,
    pub tools_hash: String,
    pub messages_hash: String,
}

impl RequestFingerprints {
    /// Computes SHA-256 fingerprints from serialized `model`, `system`, `tools`, and `messages` payloads.
    pub fn from_parts(model: &str, system: &str, tools: &str, messages: &str) -> Self {
        Self {
            model_hash: sha256_hex(model.as_bytes()),
            system_hash: sha256_hex(system.as_bytes()),
            tools_hash: sha256_hex(tools.as_bytes()),
            messages_hash: sha256_hex(messages.as_bytes()),
        }
    }

    /// Computes SHA-256 fingerprints from JSON values for `system`, `tools`, and `messages`.
    pub fn from_json_values(
        model: &str,
        system: &Value,
        tools: &Value,
        messages: &Value,
    ) -> Result<Self, DeskError> {
        let system_json = serde_json::to_string(system)?;
        let tools_json = serde_json::to_string(tools)?;
        let messages_json = serde_json::to_string(messages)?;
        Ok(Self::from_parts(
            model,
            &system_json,
            &tools_json,
            &messages_json,
        ))
    }

    /// Compares two fingerprint sets and returns which sections changed.
    pub fn diff_sections(&self, other: &Self) -> Vec<CacheSection> {
        let mut changed = Vec::new();
        if self.model_hash != other.model_hash {
            changed.push(CacheSection::Model);
        }
        if self.system_hash != other.system_hash {
            changed.push(CacheSection::System);
        }
        if self.tools_hash != other.tools_hash {
            changed.push(CacheSection::Tools);
        }
        if self.messages_hash != other.messages_hash {
            changed.push(CacheSection::Messages);
        }
        changed
    }
}

/// Request section contributing to prompt cache prefix identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheSection {
    Model,
    System,
    Tools,
    Messages,
}

/// Token usage counters reported for a single model turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheUsage {
    pub input_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cache_read_input_tokens: u64,
}

/// Classification of a prompt cache turn relative to the prior request baseline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum CacheClassification {
    ColdStart,
    CacheHit,
    ExpectedInvalidation { changed_sections: Vec<CacheSection> },
    TtlExpired,
    UnexpectedCacheBreak,
}

/// Recorded observation produced by [`PromptCacheMonitor::observe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheObservation {
    pub classification: CacheClassification,
    pub fingerprints: RequestFingerprints,
    pub elapsed: Duration,
}

/// Tracks consecutive request fingerprints and classifies prompt cache hits vs invalidations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptCacheMonitor {
    ttl: Duration,
    last_fingerprints: Option<RequestFingerprints>,
    total_observations: u64,
    cache_hits: u64,
    expected_invalidations: u64,
    ttl_expirations: u64,
    unexpected_breaks: u64,
}

impl Default for PromptCacheMonitor {
    fn default() -> Self {
        Self::new(DEFAULT_CACHE_TTL)
    }
}

impl PromptCacheMonitor {
    /// Creates a monitor using the given prompt cache TTL window.
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            last_fingerprints: None,
            total_observations: 0,
            cache_hits: 0,
            expected_invalidations: 0,
            ttl_expirations: 0,
            unexpected_breaks: 0,
        }
    }

    /// Classifies a turn against the prior fingerprint baseline.
    pub fn observe(
        &mut self,
        fingerprints: RequestFingerprints,
        usage: CacheUsage,
        elapsed: Duration,
    ) -> CacheObservation {
        self.observe_with_rewrite(fingerprints, usage, elapsed, false)
    }

    /// Classifies a turn, marking an intentional message rewrite (such as compaction) as expected.
    pub fn observe_with_rewrite(
        &mut self,
        fingerprints: RequestFingerprints,
        usage: CacheUsage,
        elapsed: Duration,
        expected_messages_rewrite: bool,
    ) -> CacheObservation {
        self.total_observations += 1;

        let classification = match self.last_fingerprints.as_ref() {
            None => CacheClassification::ColdStart,
            Some(_prev) if usage.cache_read_input_tokens > 0 => {
                self.cache_hits += 1;
                CacheClassification::CacheHit
            }
            Some(prev) => {
                let mut prefix_changes = Vec::new();
                if prev.model_hash != fingerprints.model_hash {
                    prefix_changes.push(CacheSection::Model);
                }
                if prev.system_hash != fingerprints.system_hash {
                    prefix_changes.push(CacheSection::System);
                }
                if prev.tools_hash != fingerprints.tools_hash {
                    prefix_changes.push(CacheSection::Tools);
                }
                if expected_messages_rewrite && prev.messages_hash != fingerprints.messages_hash {
                    prefix_changes.push(CacheSection::Messages);
                }

                if !prefix_changes.is_empty() {
                    self.expected_invalidations += 1;
                    CacheClassification::ExpectedInvalidation {
                        changed_sections: prefix_changes,
                    }
                } else if elapsed >= self.ttl {
                    self.ttl_expirations += 1;
                    CacheClassification::TtlExpired
                } else {
                    self.unexpected_breaks += 1;
                    CacheClassification::UnexpectedCacheBreak
                }
            }
        };

        self.last_fingerprints = Some(fingerprints.clone());

        CacheObservation {
            classification,
            fingerprints,
            elapsed,
        }
    }

    /// Returns the most recently observed request fingerprints, if any.
    pub fn last_fingerprints(&self) -> Option<&RequestFingerprints> {
        self.last_fingerprints.as_ref()
    }

    /// Returns cumulative observation count.
    pub fn total_observations(&self) -> u64 {
        self.total_observations
    }

    /// Returns cumulative cache hits.
    pub fn cache_hits(&self) -> u64 {
        self.cache_hits
    }

    /// Returns cumulative expected invalidations.
    pub fn expected_invalidations(&self) -> u64 {
        self.expected_invalidations
    }

    /// Returns cumulative TTL expirations.
    pub fn ttl_expirations(&self) -> u64 {
        self.ttl_expirations
    }

    /// Returns cumulative unexpected cache breaks.
    pub fn unexpected_breaks(&self) -> u64 {
        self.unexpected_breaks
    }
}

/// Parses an HTTP `Retry-After` header (seconds or IMF-fixdate) relative to wall-clock time.
pub fn parse_retry_after(header_value: &str) -> Option<Duration> {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    parse_retry_after_at(header_value, now_secs)
}

/// Parses an HTTP `Retry-After` header (seconds or IMF-fixdate) relative to `now_unix_secs`.
pub fn parse_retry_after_at(header_value: &str, now_unix_secs: u64) -> Option<Duration> {
    let trimmed = header_value.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }

    if let Ok(secs_f64) = trimmed.parse::<f64>() {
        if secs_f64.is_finite() && secs_f64 >= 0.0 && secs_f64 <= (u64::MAX as f64) {
            return Some(Duration::from_secs_f64(secs_f64));
        }
        return None;
    }

    let target_unix_secs = parse_imf_fixdate(trimmed)?;
    Some(Duration::from_secs(
        target_unix_secs.saturating_sub(now_unix_secs),
    ))
}

fn parse_imf_fixdate(raw: &str) -> Option<u64> {
    let (_dow, rest) = raw.split_once(',')?;
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() != 5 || !parts[4].eq_ignore_ascii_case("GMT") {
        return None;
    }
    let day: u32 = parts[0].parse().ok()?;
    let month = parse_month_abbrev(parts[1])?;
    let year: i64 = parts[2].parse().ok()?;
    if year < 1970 || !(1..=31).contains(&day) {
        return None;
    }

    let mut time_parts = parts[3].split(':');
    let hour: u64 = time_parts.next()?.parse().ok()?;
    let min: u64 = time_parts.next()?.parse().ok()?;
    let sec: u64 = time_parts.next()?.parse().ok()?;
    if time_parts.next().is_some() || hour > 23 || min > 59 || sec > 60 {
        return None;
    }

    let days = days_from_civil(year, month, day)?;
    if days < 0 {
        return None;
    }
    let date_secs = (days as u64).checked_mul(86_400)?;
    date_secs.checked_add(hour * 3_600 + min * 60 + sec)
}

fn parse_month_abbrev(month: &str) -> Option<u32> {
    match month {
        "Jan" => Some(1),
        "Feb" => Some(2),
        "Mar" => Some(3),
        "Apr" => Some(4),
        "May" => Some(5),
        "Jun" => Some(6),
        "Jul" => Some(7),
        "Aug" => Some(8),
        "Sep" => Some(9),
        "Oct" => Some(10),
        "Nov" => Some(11),
        "Dec" => Some(12),
        _ => None,
    }
}

fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    let m = i64::from(month);
    let d = i64::from(day);
    let y = year - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Advances and mixes a 64-bit state using the SplitMix64 generator.
pub fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Computes deterministic SplitMix64 equal-jittered exponential backoff clamped to `[exp/2, exp] <= max`.
pub fn jittered_backoff_for_attempt(
    attempt: u32,
    base: Duration,
    max: Duration,
    seed: u64,
) -> Duration {
    if base.is_zero() || max.is_zero() {
        return Duration::ZERO;
    }

    let shift = attempt.min(31);
    let exp = base.saturating_mul(1u32 << shift).min(max);
    let exp_nanos = exp.as_nanos();
    let half_nanos = exp_nanos / 2;
    let span_nanos = exp_nanos - half_nanos;
    if span_nanos == 0 {
        return exp;
    }

    let mut state = seed
        ^ (u64::from(attempt)
            .wrapping_add(1)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mixed = u128::from(splitmix64(&mut state));
    let jitter_nanos = mixed % (span_nanos + 1);
    let total_nanos = half_nanos + jitter_nanos;
    let secs = (total_nanos / 1_000_000_000) as u64;
    let subsec_nanos = (total_nanos % 1_000_000_000) as u32;
    Duration::new(secs, subsec_nanos).min(max)
}

/// Separates short transport connect/handshake timeouts from long-lived SSE stream idle timeouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeoutConfig {
    pub connect_timeout: Duration,
    pub handshake_timeout: Duration,
    pub sse_stream_timeout: Duration,
}

impl Default for TimeoutConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            handshake_timeout: Duration::from_secs(15),
            sse_stream_timeout: Duration::from_secs(120),
        }
    }
}

impl TimeoutConfig {
    /// Creates a [`TimeoutConfig`] with explicit connect, handshake, and SSE stream durations.
    pub const fn new(
        connect_timeout: Duration,
        handshake_timeout: Duration,
        sse_stream_timeout: Duration,
    ) -> Self {
        Self {
            connect_timeout,
            handshake_timeout,
            sse_stream_timeout,
        }
    }

    /// Returns a fast timeout preset suitable for loopback health probes.
    pub const fn for_health_probe() -> Self {
        Self {
            connect_timeout: Duration::from_secs(2),
            handshake_timeout: Duration::from_secs(2),
            sse_stream_timeout: Duration::from_secs(2),
        }
    }

    /// Validates that all configured timeouts are non-zero and SSE timeout is not shorter than handshake.
    pub fn validate(&self) -> Result<(), DeskError> {
        if self.connect_timeout.is_zero() {
            return Err(DeskError::InvalidConfig(
                "connect_timeout must be greater than zero".to_string(),
            ));
        }
        if self.handshake_timeout.is_zero() {
            return Err(DeskError::InvalidConfig(
                "handshake_timeout must be greater than zero".to_string(),
            ));
        }
        if self.sse_stream_timeout.is_zero() {
            return Err(DeskError::InvalidConfig(
                "sse_stream_timeout must be greater than zero".to_string(),
            ));
        }
        if self.sse_stream_timeout < self.handshake_timeout {
            return Err(DeskError::InvalidConfig(
                "sse_stream_timeout must be >= handshake_timeout".to_string(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_cache_monitor_classifies_hit_expected_ttl_and_unexpected_break() {
        let mut monitor = PromptCacheMonitor::new(Duration::from_secs(300));

        let fp1 = RequestFingerprints::from_parts("claude-3-7", "sys-v1", "tools-v1", "msg-1");
        let obs1 = monitor.observe(fp1.clone(), CacheUsage::default(), Duration::ZERO);
        assert_eq!(obs1.classification, CacheClassification::ColdStart);

        let fp2 = RequestFingerprints::from_parts("claude-3-7", "sys-v1", "tools-v1", "msg-1+2");
        let obs2 = monitor.observe(
            fp2.clone(),
            CacheUsage {
                input_tokens: 100,
                cache_creation_input_tokens: 0,
                cache_read_input_tokens: 900,
            },
            Duration::from_secs(12),
        );
        assert_eq!(obs2.classification, CacheClassification::CacheHit);

        let fp3 = RequestFingerprints::from_parts("claude-3-7", "sys-v2", "tools-v2", "msg-1+2");
        let obs3 = monitor.observe(fp3.clone(), CacheUsage::default(), Duration::from_secs(15));
        assert_eq!(
            obs3.classification,
            CacheClassification::ExpectedInvalidation {
                changed_sections: vec![CacheSection::System, CacheSection::Tools],
            }
        );

        let fp4 = RequestFingerprints::from_parts("claude-3-7", "sys-v2", "tools-v2", "msg-1+2+3");
        let obs4 = monitor.observe(fp4.clone(), CacheUsage::default(), Duration::from_secs(305));
        assert_eq!(obs4.classification, CacheClassification::TtlExpired);

        let fp5 =
            RequestFingerprints::from_parts("claude-3-7", "sys-v2", "tools-v2", "msg-1+2+3+4");
        let obs5 = monitor.observe(fp5.clone(), CacheUsage::default(), Duration::from_secs(8));
        assert_eq!(
            obs5.classification,
            CacheClassification::UnexpectedCacheBreak
        );

        let fp6 = RequestFingerprints::from_parts("claude-3-7", "sys-v2", "tools-v2", "compacted");
        let obs6 =
            monitor.observe_with_rewrite(fp6, CacheUsage::default(), Duration::from_secs(5), true);
        assert_eq!(
            obs6.classification,
            CacheClassification::ExpectedInvalidation {
                changed_sections: vec![CacheSection::Messages],
            }
        );

        assert_eq!(monitor.total_observations(), 6);
        assert_eq!(monitor.cache_hits(), 1);
        assert_eq!(monitor.expected_invalidations(), 2);
        assert_eq!(monitor.ttl_expirations(), 1);
        assert_eq!(monitor.unexpected_breaks(), 1);
    }

    #[test]
    fn parse_retry_after_handles_seconds_floats_and_imf_fixdate() {
        assert_eq!(
            parse_retry_after_at("5", 1000),
            Some(Duration::from_secs(5))
        );
        assert_eq!(parse_retry_after_at(" 0 ", 1000), Some(Duration::ZERO));
        assert_eq!(
            parse_retry_after_at("1.5", 1000),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(parse_retry_after_at("-3", 1000), None);
        assert_eq!(parse_retry_after_at("NaN", 1000), None);
        assert_eq!(parse_retry_after_at("inf", 1000), None);
        assert_eq!(parse_retry_after_at("   ", 1000), None);

        // 2015-10-21 07:28:00 GMT == unix 1445412480
        assert_eq!(
            parse_retry_after_at("Wed, 21 Oct 2015 07:28:00 GMT", 1_445_412_450),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            parse_retry_after_at("Wed, 21 Oct 2015 07:28:00 GMT", 1_445_412_500),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn splitmix64_jittered_backoff_is_deterministic_and_bounded() {
        let base = Duration::from_millis(250);
        let max = Duration::from_secs(10);

        let d0_a = jittered_backoff_for_attempt(0, base, max, 42);
        let d0_b = jittered_backoff_for_attempt(0, base, max, 42);
        assert_eq!(d0_a, d0_b);
        assert!(d0_a >= Duration::from_millis(125) && d0_a <= Duration::from_millis(250));

        let d3 = jittered_backoff_for_attempt(3, base, max, 42);
        assert!(d3 >= Duration::from_secs(1) && d3 <= Duration::from_secs(2));

        let d20 = jittered_backoff_for_attempt(20, base, max, 42);
        assert!(d20 >= Duration::from_secs(5) && d20 <= max);

        let d_other_seed = jittered_backoff_for_attempt(20, base, max, 999);
        assert_ne!(d20, d_other_seed);

        assert_eq!(
            jittered_backoff_for_attempt(2, Duration::ZERO, max, 1),
            Duration::ZERO
        );
        assert_eq!(
            jittered_backoff_for_attempt(2, base, Duration::ZERO, 1),
            Duration::ZERO
        );
    }

    #[test]
    fn timeout_config_validates_connect_handshake_and_sse_boundaries() {
        let defaults = TimeoutConfig::default();
        assert!(defaults.validate().is_ok());
        assert!(defaults.sse_stream_timeout > defaults.handshake_timeout);
        assert!(TimeoutConfig::for_health_probe().validate().is_ok());

        let invalid = TimeoutConfig::new(
            Duration::from_secs(5),
            Duration::from_secs(20),
            Duration::from_secs(10),
        );
        assert!(invalid.validate().is_err());

        let zero_connect = TimeoutConfig::new(
            Duration::ZERO,
            Duration::from_secs(5),
            Duration::from_secs(10),
        );
        assert!(zero_connect.validate().is_err());
    }
}
