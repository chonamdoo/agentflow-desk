use std::path::Path;

use af_redact::{inspect_text_clean, redact_sensitive_text_untruncated};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const MAX_HILL_ROUNDS_CAP: u32 = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HillClimbRoundSummary {
    pub round_number: u32,
    pub candidate_label: String,
    pub incumbent_score: f64,
    pub candidate_score: f64,
    pub score_delta: f64,
    pub accepted: bool,
    pub reason: String,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HillClimbRunSummary {
    pub run_id: String,
    pub skill_id: String,
    pub skill_version: String,
    pub verdict: String,
    pub baseline_score: f64,
    pub best_score: f64,
    pub skill_lift: f64,
    pub rounds_executed: u32,
    pub max_rounds: u32,
    pub hard_max_rounds_cap: u32,
    pub cumulative_rounds_used: u32,
    pub paid_llm_calls: u32,
    pub benchmark_sha256: Option<String>,
    pub blind_ab_winner: Option<String>,
    pub requires_owner_approval_to_swap_pin: bool,
    pub updated_at: Option<String>,
    pub rounds: Vec<HillClimbRoundSummary>,
}

pub fn normalize_hill_climb_verdict(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "pass" => "PASS".to_string(),
        "escalate_step_back" => "ESCALATE_STEP_BACK".to_string(),
        "blocked_arch_or_ci_gap" | "blocked_arch_gap" => "BLOCKED_ARCH_GAP".to_string(),
        "benchmark_tampered" => "BENCHMARK_TAMPERED".to_string(),
        "budget_exceeded" => "BUDGET_EXCEEDED".to_string(),
        "improved" => "IMPROVED".to_string(),
        "discarded" => "DISCARDED".to_string(),
        _ => trimmed.to_string(),
    }
}

pub(crate) fn encode_clean_hill_climb_json<T: Serialize>(
    status: StatusCode,
    payload: &T,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    match serde_json::to_string(payload) {
        Ok(serialized) if inspect_text_clean(&serialized).is_ok() => {
            json_response_opts(status, payload, csp_host, skip_csp)
        }
        _ => json_error_opts(
            StatusCode::UNPROCESSABLE_ENTITY,
            "secret_redaction_failed",
            "Refused to return hill-climb summaries containing unredacted secrets.",
            csp_host,
            skip_csp,
        ),
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

pub(crate) fn redact_bound(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    truncate_chars(&redact_sensitive_text_untruncated(trimmed), max_chars)
}

fn round_score(val: f64) -> f64 {
    if !val.is_finite() {
        return 0.0;
    }
    (val * 10_000.0).round() / 10_000.0
}

pub(crate) fn parse_hill_climb_run_value(path: &Path, val: &Value) -> Option<HillClimbRunSummary> {
    let obj = val.as_object()?;
    let verdict = obj
        .get("verdict")
        .and_then(Value::as_str)
        .map(|s| normalize_hill_climb_verdict(&redact_bound(s, 64)))
        .filter(|s| !s.is_empty())?;
    let incumbent = obj.get("incumbent").and_then(Value::as_object);
    let baseline = obj.get("baseline").and_then(Value::as_object);
    let skill_id = incumbent
        .and_then(|m| m.get("skillId"))
        .or_else(|| obj.get("skillId"))
        .and_then(Value::as_str)
        .map(|s| redact_bound(s, 128))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown-skill");
            let clean = redact_bound(stem, 128);
            if clean.is_empty() {
                "unknown-skill".to_string()
            } else {
                clean
            }
        });
    let skill_version = incumbent
        .and_then(|m| m.get("skillVersion"))
        .or_else(|| obj.get("skillVersion"))
        .and_then(Value::as_str)
        .map(|s| redact_bound(s, 64))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "1.0.0".to_string());

    let baseline_score = round_score(
        obj.get("baselineScore")
            .or_else(|| baseline.and_then(|m| m.get("score")))
            .or_else(|| incumbent.and_then(|m| m.get("score")))
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
    );
    let best_score = round_score(
        obj.get("finalScore")
            .or_else(|| obj.get("bestScore"))
            .or_else(|| incumbent.and_then(|m| m.get("score")))
            .and_then(Value::as_f64)
            .unwrap_or(baseline_score),
    );
    let skill_lift = round_score(best_score - baseline_score);

    let max_rounds = obj
        .get("maxRounds")
        .and_then(Value::as_u64)
        .map(|v| {
            u32::try_from(v)
                .unwrap_or(u32::MAX)
                .clamp(1, MAX_HILL_ROUNDS_CAP)
        })
        .unwrap_or(MAX_HILL_ROUNDS_CAP);
    let rounds_executed = obj
        .get("roundsExecuted")
        .and_then(Value::as_u64)
        .map(|v| {
            u32::try_from(v)
                .unwrap_or(u32::MAX)
                .min(MAX_HILL_ROUNDS_CAP)
        })
        .unwrap_or(0);
    let cumulative_rounds_used = obj
        .get("cumulativeRoundsUsed")
        .and_then(Value::as_u64)
        .map(|v| u32::try_from(v).unwrap_or(u32::MAX))
        .unwrap_or(rounds_executed);
    let paid_llm_calls = obj
        .get("paidLlmCalls")
        .and_then(Value::as_u64)
        .map(|v| u32::try_from(v).unwrap_or(u32::MAX))
        .unwrap_or(0);
    let benchmark_sha256 = obj
        .get("benchmarkSha256")
        .and_then(Value::as_str)
        .map(|s| redact_bound(s, 80))
        .filter(|s| !s.is_empty());
    let blind_ab_winner = obj
        .get("blindAbWinner")
        .and_then(Value::as_str)
        .map(|s| redact_bound(s, 64))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if skill_lift > 0.0 {
                Some("candidate".to_string())
            } else {
                Some("incumbent".to_string())
            }
        });
    let updated_at = obj
        .get("generatedAt")
        .or_else(|| obj.get("updatedAt"))
        .and_then(Value::as_str)
        .map(|s| redact_bound(s, 64))
        .filter(|s| !s.is_empty());

    let mut rounds = Vec::new();
    if let Some(raw_rounds) = obj.get("rounds").and_then(Value::as_array) {
        for (idx, item) in raw_rounds
            .iter()
            .take(MAX_HILL_ROUNDS_CAP as usize)
            .enumerate()
        {
            let Some(r) = item.as_object() else {
                continue;
            };
            let round_number = r
                .get("round")
                .or_else(|| r.get("roundNumber"))
                .and_then(Value::as_u64)
                .map(|v| u32::try_from(v).unwrap_or(u32::MAX))
                .unwrap_or(u32::try_from(idx + 1).unwrap_or(u32::MAX));
            let candidate_label = r
                .get("description")
                .or_else(|| r.get("candidateLabel"))
                .and_then(Value::as_str)
                .map(|s| redact_bound(s, 120))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("candidate_round_{round_number}"));
            let inc_score = round_score(
                r.get("incumbentScoreBefore")
                    .or_else(|| r.get("incumbentScore"))
                    .and_then(Value::as_f64)
                    .unwrap_or(baseline_score),
            );
            let cand_score = round_score(
                r.get("candidateScore")
                    .or_else(|| r.get("candidate").and_then(|c| c.get("score")))
                    .and_then(Value::as_f64)
                    .unwrap_or(inc_score),
            );
            let accepted = r
                .get("accepted")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| {
                    r.get("decision")
                        .and_then(Value::as_str)
                        .is_some_and(|d| d.eq_ignore_ascii_case("keep"))
                });
            let reason = r
                .get("reason")
                .and_then(Value::as_str)
                .map(|s| redact_bound(s, 160))
                .unwrap_or_default();
            let estimated_cost_usd = round_score(
                r.get("estimatedCostUsd")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
            );
            rounds.push(HillClimbRoundSummary {
                round_number,
                candidate_label,
                incumbent_score: inc_score,
                candidate_score: cand_score,
                score_delta: round_score(cand_score - inc_score),
                accepted,
                reason,
                estimated_cost_usd,
            });
        }
    }

    let run_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| redact_bound(s, 96))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("hc-{skill_id}"));

    Some(HillClimbRunSummary {
        run_id,
        skill_id,
        skill_version,
        verdict,
        baseline_score,
        best_score,
        skill_lift,
        rounds_executed,
        max_rounds,
        hard_max_rounds_cap: MAX_HILL_ROUNDS_CAP,
        cumulative_rounds_used,
        paid_llm_calls,
        benchmark_sha256,
        blind_ab_winner,
        requires_owner_approval_to_swap_pin: true,
        updated_at,
        rounds,
    })
}
