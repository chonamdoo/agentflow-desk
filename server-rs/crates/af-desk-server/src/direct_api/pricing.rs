use af_desk_db::direct_api_ledger::{CacheWriteByTtl, SHORT_CONTEXT_MAX_INPUT_TOKENS};
use std::collections::BTreeMap;

use af_desk_db::{
    DIRECT_API_PRICING_UNAVAILABLE, DeskDb, DirectApiCallLedger, DirectApiTokenRates,
    DirectApiTokenUsage,
};

use super::types::{DirectApiError, DirectApiRuntime};

const IMPLICIT_TOOL_OVERHEAD_TOKENS: i64 = 256;

pub trait DirectApiPricingCatalog: Send + Sync {
    fn lookup_rates(&self, runtime: DirectApiRuntime, model: &str) -> Option<DirectApiTokenRates>;

    fn has_verified_rates(&self, runtime: DirectApiRuntime) -> bool;
}

#[derive(Default)]
pub struct StaticDirectApiPricingCatalog {
    pub(super) entries: BTreeMap<(&'static str, String), DirectApiTokenRates>,
}

impl StaticDirectApiPricingCatalog {
    pub fn default_verified() -> Self {
        [
            (
                DirectApiRuntime::AnthropicMessages,
                "claude-haiku-4-5".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 1_000_000,
                    cache_read_micro_usd_per_m: 100_000,
                    cache_write_micro_usd_per_m: 1_250_000,
                    cache_write_micro_usd_per_m_by_ttl: None,
                    output_micro_usd_per_m: 5_000_000,
                    reasoning_micro_usd_per_m: 5_000_000,
                },
            ),
            (
                DirectApiRuntime::AnthropicMessages,
                "claude-sonnet-4-6".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 3_000_000,
                    cache_read_micro_usd_per_m: 300_000,
                    cache_write_micro_usd_per_m: 3_750_000,
                    cache_write_micro_usd_per_m_by_ttl: None,
                    output_micro_usd_per_m: 15_000_000,
                    reasoning_micro_usd_per_m: 15_000_000,
                },
            ),
            (
                DirectApiRuntime::AnthropicMessages,
                "claude-opus-4-6".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 5_000_000,
                    cache_read_micro_usd_per_m: 500_000,
                    cache_write_micro_usd_per_m: 6_250_000,
                    cache_write_micro_usd_per_m_by_ttl: None,
                    output_micro_usd_per_m: 25_000_000,
                    reasoning_micro_usd_per_m: 25_000_000,
                },
            ),
            (
                DirectApiRuntime::OpenaiResponses,
                "gpt-5".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 1_250_000,
                    cache_read_micro_usd_per_m: 125_000,
                    cache_write_micro_usd_per_m: 1_250_000,
                    cache_write_micro_usd_per_m_by_ttl: None,
                    output_micro_usd_per_m: 10_000_000,
                    reasoning_micro_usd_per_m: 10_000_000,
                },
            ),
            (
                DirectApiRuntime::OpenaiResponses,
                "gpt-5-mini".to_string(),
                DirectApiTokenRates {
                    rate_revision: 2,
                    input_micro_usd_per_m: 250_000,
                    cache_read_micro_usd_per_m: 25_000,
                    cache_write_micro_usd_per_m: 250_000,
                    cache_write_micro_usd_per_m_by_ttl: None,
                    output_micro_usd_per_m: 2_000_000,
                    reasoning_micro_usd_per_m: 2_000_000,
                },
            ),
            (
                DirectApiRuntime::OpenaiResponses,
                "gpt-5.4-nano".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 200_000,
                    cache_read_micro_usd_per_m: 20_000,
                    cache_write_micro_usd_per_m: 200_000,
                    cache_write_micro_usd_per_m_by_ttl: None,
                    output_micro_usd_per_m: 1_250_000,
                    reasoning_micro_usd_per_m: 1_250_000,
                },
            ),
            (
                DirectApiRuntime::OpenaiResponses,
                "gpt-5.4-mini".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 750_000,
                    cache_read_micro_usd_per_m: 75_000,
                    cache_write_micro_usd_per_m: 750_000,
                    cache_write_micro_usd_per_m_by_ttl: None,
                    output_micro_usd_per_m: 4_500_000,
                    reasoning_micro_usd_per_m: 4_500_000,
                },
            ),
            (
                DirectApiRuntime::OpenaiResponses,
                "gpt-5.6-sol".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 5_000_000,
                    cache_read_micro_usd_per_m: 500_000,
                    cache_write_micro_usd_per_m: 0,
                    cache_write_micro_usd_per_m_by_ttl: Some(CacheWriteByTtl {
                        ttl_30m: 6_250_000,
                        ttl_12h: 12_500_000,
                    }),
                    output_micro_usd_per_m: 30_000_000,
                    reasoning_micro_usd_per_m: 30_000_000,
                },
            ),
            (
                DirectApiRuntime::OpenaiResponses,
                "gpt-5.6-terra".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 2_000_000,
                    cache_read_micro_usd_per_m: 200_000,
                    cache_write_micro_usd_per_m: 0,
                    cache_write_micro_usd_per_m_by_ttl: Some(CacheWriteByTtl {
                        ttl_30m: 2_500_000,
                        ttl_12h: 5_000_000,
                    }),
                    output_micro_usd_per_m: 12_000_000,
                    reasoning_micro_usd_per_m: 12_000_000,
                },
            ),
            (
                DirectApiRuntime::OpenaiResponses,
                "gpt-5.6-luna".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 200_000,
                    cache_read_micro_usd_per_m: 20_000,
                    cache_write_micro_usd_per_m: 0,
                    cache_write_micro_usd_per_m_by_ttl: Some(CacheWriteByTtl {
                        ttl_30m: 250_000,
                        ttl_12h: 500_000,
                    }),
                    output_micro_usd_per_m: 1_200_000,
                    reasoning_micro_usd_per_m: 1_200_000,
                },
            ),
            (
                DirectApiRuntime::GoogleGenerateContent,
                "gemini-2.5-flash".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 300_000,
                    cache_read_micro_usd_per_m: 30_000,
                    cache_write_micro_usd_per_m: 300_000,
                    cache_write_micro_usd_per_m_by_ttl: None,
                    output_micro_usd_per_m: 2_500_000,
                    reasoning_micro_usd_per_m: 2_500_000,
                },
            ),
            (
                DirectApiRuntime::GoogleGenerateContent,
                "gemini-3.5-flash-lite".to_string(),
                DirectApiTokenRates {
                    rate_revision: 1,
                    input_micro_usd_per_m: 300_000,
                    cache_read_micro_usd_per_m: 30_000,
                    cache_write_micro_usd_per_m: 300_000,
                    cache_write_micro_usd_per_m_by_ttl: None,
                    output_micro_usd_per_m: 2_500_000,
                    reasoning_micro_usd_per_m: 2_500_000,
                },
            ),
        ]
        .into_iter()
        .collect()
    }
}

impl FromIterator<(DirectApiRuntime, String, DirectApiTokenRates)>
    for StaticDirectApiPricingCatalog
{
    fn from_iter<T: IntoIterator<Item = (DirectApiRuntime, String, DirectApiTokenRates)>>(
        iter: T,
    ) -> Self {
        let mut entries = BTreeMap::new();
        for (runtime, model, rates) in iter {
            entries.insert((runtime.as_str(), model), rates);
        }
        Self { entries }
    }
}

impl DirectApiPricingCatalog for StaticDirectApiPricingCatalog {
    fn lookup_rates(&self, runtime: DirectApiRuntime, model: &str) -> Option<DirectApiTokenRates> {
        self.entries
            .get(&(runtime.as_str(), model.to_string()))
            .copied()
    }

    fn has_verified_rates(&self, runtime: DirectApiRuntime) -> bool {
        let target = runtime.as_str();
        self.entries.iter().any(|((rt, model), rates)| {
            *rt == target
                && !model.trim().is_empty()
                && validate_model_rates(runtime, model, rates).is_ok()
        })
    }
}

pub fn pricing_unavailable(message: impl Into<String>) -> DirectApiError {
    DirectApiError::new(DIRECT_API_PRICING_UNAVAILABLE, 503, message)
}

pub fn lookup_verified_rates(
    catalog: &dyn DirectApiPricingCatalog,
    runtime: DirectApiRuntime,
    model: &str,
) -> Result<DirectApiTokenRates, DirectApiError> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err(pricing_unavailable(
            "No verified pricing rates for runtime/model",
        ));
    }
    let rates = catalog
        .lookup_rates(runtime, trimmed)
        .ok_or_else(|| pricing_unavailable("No verified pricing rates for runtime/model"))?;
    validate_model_rates(runtime, trimmed, &rates)?;
    Ok(rates)
}

fn validate_model_rates(
    runtime: DirectApiRuntime,
    model: &str,
    rates: &DirectApiTokenRates,
) -> Result<(), DirectApiError> {
    if runtime == DirectApiRuntime::OpenaiResponses
        && let Some(version) = model
            .trim()
            .strip_prefix("gpt-")
            .and_then(|s| s.split('-').next())
        && let (major, minor) = version.split_once('.').unwrap_or((version, "0"))
        && let (Ok(major), Ok(minor)) = (major.parse::<u32>(), minor.parse::<u32>())
        && (major, minor) >= (5, 6)
        && rates.cache_write_micro_usd_per_m_by_ttl.is_none()
    {
        return Err(pricing_unavailable(
            "missing cache write rates by retention",
        ));
    }
    validate_rates(rates)
}

pub(crate) fn validate_rates(rates: &DirectApiTokenRates) -> Result<(), DirectApiError> {
    if let Some(prices) = rates.cache_write_micro_usd_per_m_by_ttl
        && (prices.ttl_30m <= 0 || prices.ttl_12h <= 0)
    {
        return Err(pricing_unavailable("cache write rates must be positive"));
    }
    if rates.rate_revision <= 0 {
        return Err(pricing_unavailable("rate_revision must be positive"));
    }
    if rates.input_micro_usd_per_m <= 0 {
        return Err(pricing_unavailable("input rate must be positive"));
    }
    if rates.output_micro_usd_per_m <= 0 {
        return Err(pricing_unavailable("output rate must be positive"));
    }
    for (rate, label) in [
        (rates.cache_read_micro_usd_per_m, "cache_read"),
        (rates.cache_write_micro_usd_per_m, "cache_write"),
        (rates.reasoning_micro_usd_per_m, "reasoning"),
    ] {
        if rate < 0 {
            return Err(pricing_unavailable(format!(
                "{label} rate must be non-negative"
            )));
        }
    }
    Ok(())
}

pub(crate) fn compute_max_reservation_micro_usd(
    request_body_bytes: usize,
    explicit_max_input_tokens: Option<i64>,
    max_output_tokens: u32,
    rates: &DirectApiTokenRates,
) -> Result<i64, DirectApiError> {
    validate_rates(rates)?;
    if max_output_tokens == 0 {
        return Err(pricing_unavailable("max_output_tokens must be positive"));
    }
    let max_input_tokens = match explicit_max_input_tokens {
        Some(limit) if limit > 0 => {
            let body_len = i64::try_from(request_body_bytes)
                .map_err(|_| pricing_unavailable("request body size overflowed i64"))?;
            if body_len > limit {
                return Err(pricing_unavailable(
                    "request body exceeds declared max_input_tokens bound",
                ));
            }
            limit
        }
        Some(_) => {
            return Err(pricing_unavailable("max_input_tokens must be positive"));
        }
        None => {
            let body_len = i64::try_from(request_body_bytes)
                .map_err(|_| pricing_unavailable("request body size overflowed i64"))?;
            body_len
                .max(1)
                .checked_add(IMPLICIT_TOOL_OVERHEAD_TOKENS)
                .ok_or_else(|| pricing_unavailable("implicit input token bound overflowed i64"))?
        }
    };
    let mut worst_input_rate = rates
        .input_micro_usd_per_m
        .max(rates.cache_read_micro_usd_per_m)
        .max(rates.cache_write_micro_usd_per_m);
    if let Some(prices) = rates.cache_write_micro_usd_per_m_by_ttl {
        if max_input_tokens > SHORT_CONTEXT_MAX_INPUT_TOKENS {
            return Err(pricing_unavailable("long context pricing unavailable"));
        }
        worst_input_rate = worst_input_rate.max(prices.ttl_30m).max(prices.ttl_12h);
    }
    let worst_output_rate = rates
        .output_micro_usd_per_m
        .max(rates.reasoning_micro_usd_per_m);
    let worst_rates = DirectApiTokenRates {
        rate_revision: rates.rate_revision,
        input_micro_usd_per_m: worst_input_rate,
        cache_read_micro_usd_per_m: 0,
        cache_write_micro_usd_per_m: 0,
        cache_write_micro_usd_per_m_by_ttl: None,
        output_micro_usd_per_m: worst_output_rate,
        reasoning_micro_usd_per_m: 0,
    };
    let ceiling_usage = DirectApiTokenUsage {
        input_tokens: max_input_tokens,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        cache_write_tokens_by_ttl: None,
        output_tokens: i64::from(max_output_tokens),
        reasoning_tokens: 0,
    };
    let ceiling = DeskDb::compute_direct_api_charge_micro_usd(&ceiling_usage, &worst_rates)
        .map_err(DirectApiError::from_db)?;
    if ceiling <= 0 {
        return Err(pricing_unavailable(
            "computed direct API reservation ceiling must be positive",
        ));
    }
    Ok(ceiling)
}
