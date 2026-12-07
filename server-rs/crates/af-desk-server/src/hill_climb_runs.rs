use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use af_redact::{inspect_text_clean, redact_sensitive_text_untruncated, sha256_short_hex};
use bytes::Bytes;
use chrono::Utc;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::routes_batch1::parse_query_map;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const HILL_CLIMB_SUMMARY_SCHEMA_VERSION: &str = "hill-climb-summary/1";
pub const MAX_HILL_CLIMB_RUNS: usize = 50;
pub const MAX_HILL_ROUNDS_CAP: u32 = 3;

const MAX_HILL_CLIMB_FILE_BYTES: u64 = 512 * 1024;
const SKILL_EVAL_SUBDIR: &str = "skill-eval-loop";
const SKILL_EVAL_RUNS_SUBDIR: &str = "runs";
const SKILL_EVAL_LEDGER_FILE: &str = "rounds-ledger.json";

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HillClimbRunsResponse {
    pub schema_version: String,
    pub generated_at: String,
    pub hard_max_rounds_cap: u32,
    pub offline_layer_zero_default: bool,
    pub total_runs: usize,
    pub passing_runs: usize,
    pub escalated_runs: usize,
    pub runs: Vec<HillClimbRunSummary>,
}

pub struct HillClimbContext<'a> {
    pub data_dir: &'a Path,
    pub raw_query: Option<&'a str>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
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

fn is_escalated_or_halted_verdict(verdict: &str) -> bool {
    matches!(
        verdict,
        "ESCALATE_STEP_BACK" | "BLOCKED_ARCH_GAP" | "BENCHMARK_TAMPERED" | "BUDGET_EXCEEDED"
    )
}

pub async fn try_handle_hill_climb_runs(
    method: &Method,
    decoded_path: &str,
    ctx: &HillClimbContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    let clean = decoded_path.trim_end_matches('/');
    if clean != "/api/bots/hill-climb-runs" {
        return None;
    }
    if *method == Method::POST {
        return None;
    }
    if !matches!(*method, Method::GET | Method::HEAD) {
        return Some(json_error_opts(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "GET or POST is required for /api/bots/hill-climb-runs",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    let q = parse_query_map(ctx.raw_query);
    let limit = match parse_limit(q.get("limit").map(String::as_str)) {
        Ok(limit) => limit,
        Err(message) => {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_limit",
                &message,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    };

    let data_dir = ctx.data_dir.to_path_buf();
    let load_res =
        tokio::task::spawn_blocking(move || load_hill_climb_runs_with_totals(&data_dir, limit))
            .await
            .map_err(|err| err.to_string())
            .and_then(|inner| inner);

    let (runs, total_runs, passing_runs, escalated_runs) = match load_res {
        Ok(loaded) => loaded,
        Err(message) => {
            return Some(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "hill_climb_read_failed",
                &message,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    };

    let payload = HillClimbRunsResponse {
        schema_version: HILL_CLIMB_SUMMARY_SCHEMA_VERSION.to_string(),
        generated_at: Utc::now().to_rfc3339(),
        hard_max_rounds_cap: MAX_HILL_ROUNDS_CAP,
        offline_layer_zero_default: true,
        total_runs,
        passing_runs,
        escalated_runs,
        runs,
    };

    encode_clean_hill_climb_response(&payload, ctx.csp_host, ctx.skip_csp)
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

fn encode_clean_hill_climb_response(
    payload: &HillClimbRunsResponse,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Option<Response<Full<Bytes>>> {
    Some(encode_clean_hill_climb_json(
        StatusCode::OK,
        payload,
        csp_host,
        skip_csp,
    ))
}

fn parse_limit(raw: Option<&str>) -> Result<usize, String> {
    let Some(val) = raw else {
        return Ok(MAX_HILL_CLIMB_RUNS);
    };
    let trimmed = val.trim();
    let parsed = trimmed
        .parse::<usize>()
        .map_err(|_| "limit query parameter must be a positive integer.".to_string())?;
    if parsed == 0 || parsed > MAX_HILL_CLIMB_RUNS {
        return Err(format!(
            "limit must be between 1 and {MAX_HILL_CLIMB_RUNS}."
        ));
    }
    Ok(parsed)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn redact_bound(raw: &str, max_chars: usize) -> String {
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

fn load_hill_climb_runs_with_totals(
    data_dir: &Path,
    limit: usize,
) -> Result<(Vec<HillClimbRunSummary>, usize, usize, usize), String> {
    let eval_root = data_dir.join(SKILL_EVAL_SUBDIR);
    if !eval_root.exists() {
        return Ok((Vec::new(), 0, 0, 0));
    }

    let mut summaries = Vec::new();
    let runs_dir = eval_root.join(SKILL_EVAL_RUNS_SUBDIR);
    if runs_dir.is_dir() {
        let mut files: Vec<PathBuf> = fs::read_dir(&runs_dir)
            .map_err(|err| format!("Failed to list hill-climb runs: {err}"))?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
            .collect();
        files.sort();
        files.reverse();

        for file_path in files.into_iter().take(MAX_HILL_CLIMB_RUNS) {
            let Ok(meta) = fs::metadata(&file_path) else {
                continue;
            };
            if meta.len() > MAX_HILL_CLIMB_FILE_BYTES {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&file_path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if let Some(summary) = parse_hill_climb_run_value(&file_path, &val) {
                summaries.push(summary);
            }
        }
    }

    let ledger_path = eval_root.join(SKILL_EVAL_LEDGER_FILE);
    if ledger_path.is_file()
        && let Ok(meta) = fs::metadata(&ledger_path)
        && meta.len() <= MAX_HILL_CLIMB_FILE_BYTES
        && let Ok(raw) = fs::read_to_string(&ledger_path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
    {
        append_ledger_only_summaries(&val, &mut summaries);
    }

    let total_runs = summaries.len();
    let passing_runs = summaries.iter().filter(|r| r.verdict == "PASS").count();
    let escalated_runs = summaries
        .iter()
        .filter(|r| is_escalated_or_halted_verdict(&r.verdict))
        .count();

    summaries.truncate(limit);
    Ok((summaries, total_runs, passing_runs, escalated_runs))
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

fn append_ledger_only_summaries(val: &Value, summaries: &mut Vec<HillClimbRunSummary>) {
    let Some(entries) = val.get("entries").and_then(Value::as_object) else {
        return;
    };
    let existing_keys: BTreeSet<(String, Option<String>)> = summaries
        .iter()
        .map(|s| (s.skill_id.clone(), s.benchmark_sha256.clone()))
        .collect();
    for (raw_key, entry) in entries {
        if summaries.len() >= MAX_HILL_CLIMB_RUNS {
            break;
        }
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let skill_id = obj
            .get("skillId")
            .and_then(Value::as_str)
            .map(|s| redact_bound(s, 128))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| redact_bound(raw_key, 128));
        let benchmark_sha256 = obj
            .get("benchmarkSha256")
            .and_then(Value::as_str)
            .map(|s| redact_bound(s, 80))
            .filter(|s| !s.is_empty());
        if existing_keys.contains(&(skill_id.clone(), benchmark_sha256.clone())) {
            continue;
        }
        let rounds_used = obj
            .get("roundsUsed")
            .and_then(Value::as_u64)
            .map(|v| u32::try_from(v).unwrap_or(u32::MAX))
            .unwrap_or(0);
        let verdict = obj
            .get("lastVerdict")
            .and_then(Value::as_str)
            .map(|s| normalize_hill_climb_verdict(&redact_bound(s, 64)))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "UNKNOWN".to_string());
        let short_key = sha256_short_hex(raw_key.as_bytes());
        summaries.push(HillClimbRunSummary {
            run_id: format!("ledger-{short_key}"),
            skill_id,
            skill_version: "pinned".to_string(),
            verdict,
            baseline_score: 0.0,
            best_score: 0.0,
            skill_lift: 0.0,
            rounds_executed: rounds_used.min(MAX_HILL_ROUNDS_CAP),
            max_rounds: MAX_HILL_ROUNDS_CAP,
            hard_max_rounds_cap: MAX_HILL_ROUNDS_CAP,
            cumulative_rounds_used: rounds_used,
            paid_llm_calls: 0,
            benchmark_sha256,
            blind_ab_winner: None,
            requires_owner_approval_to_swap_pin: true,
            updated_at: None,
            rounds: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    #[tokio::test]
    async fn encode_clean_hill_climb_response_blocks_unredacted_secret_payload() {
        let dirty = HillClimbRunsResponse {
            schema_version: HILL_CLIMB_SUMMARY_SCHEMA_VERSION.to_string(),
            generated_at: "2026-12-03T06:00:00Z".to_string(),
            hard_max_rounds_cap: MAX_HILL_ROUNDS_CAP,
            offline_layer_zero_default: true,
            total_runs: 1,
            passing_runs: 0,
            escalated_runs: 0,
            runs: vec![HillClimbRunSummary {
                run_id: "dirty-run".to_string(),
                skill_id: "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
                skill_version: "1.0.0".to_string(),
                verdict: "PASS".to_string(),
                baseline_score: 0.5,
                best_score: 0.6,
                skill_lift: 0.1,
                rounds_executed: 1,
                max_rounds: 3,
                hard_max_rounds_cap: 3,
                cumulative_rounds_used: 1,
                paid_llm_calls: 0,
                benchmark_sha256: None,
                blind_ab_winner: None,
                requires_owner_approval_to_swap_pin: true,
                updated_at: None,
                rounds: Vec::new(),
            }],
        };
        let resp = encode_clean_hill_climb_response(&dirty, None, true).expect("response");
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let json: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(json["error"]["code"], "secret_redaction_failed");
    }
}
