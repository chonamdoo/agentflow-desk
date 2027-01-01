//! Policy keys (design §5 `policy.pinned` key set, §14.2 defaults, §16
//! `policy_envelope`).
//!
//! [`POLICY_KEYS`] is the full `policy.pinned` key set; the envelope in
//! `team.yaml` may name any of them (same shapes, closed) plus the envelope
//! blocks `skills`·`render`·`verify.stacks`·`require_gates`·`stacks`·
//! `override_max`. [`kit_defaults`] spells every key out, so a pin built from
//! it never leaves a defaulted policy off by omission. The optional controller
//! budget is absent until explicitly declared (§16.3).

use af_core::policy::{
    AttemptLimits, DecisionLimits, LeaderFf, Limits, ModelPolicy, PolicyFallback, ProviderRetry,
    RenderLimits, Subagents, VerifyLimits,
};
use serde_json::Value as J;

use crate::schema::{Cx, R, index, int_range, obj, one_of, positive, seq};
use crate::yaml::{Node, Value};

/// Every `policy.pinned` key (design §5).
pub const POLICY_KEYS: &[&str] = &[
    "max_attempts",
    "max_plan_revs",
    "review_rounds_max",
    "max_plan_submissions",
    "max_revisions",
    "max_revision_acks",
    "max_node_invocations",
    "provider_retry",
    "verify",
    "changed_paths_max",
    "max_schema_errors",
    "attempt",
    "render",
    "stale_run_days",
    "stale_lock_min_age_s",
    "model",
    "decisions",
    "subagents",
    "leader_ff",
    "controller_budget",
];

const ENVELOPE_ONLY: &[&str] = &[
    "skills",
    "require_gates",
    "stacks",
    "override_max",
    "detect",
];

/// `policy.detect.max_depth` bounds (§32.8: kit default 3, `--max-depth` ≤ 64).
pub const DETECT_MAX_DEPTH: u64 = 64;

/// Kinds of personal override a team declaration may allow (R15 D-P1).
pub const ALLOW_OVERRIDE: &[&str] = &["explicit", "local", "staging"];

/// Keys `af policy override` may raise, with their ceiling key (§6).
pub const OVERRIDE_MAX_KEYS: &[&str] = &[
    "provider_retry.max",
    "max_schema_errors",
    "decisions.max_total",
];

/// The kit's policy values (design §14.2·§10.1·§10.2; provisional values in §31).
pub fn kit_defaults() -> Limits {
    Limits {
        max_attempts: 3,
        max_plan_revs: 2,
        review_rounds_max: 3,
        max_plan_submissions: 5,
        max_revisions: 3,
        max_revision_acks: 2,
        max_node_invocations: None,
        provider_retry: ProviderRetry {
            max: 3,
            backoff_s: vec![30, 120, 600],
        },
        verify: VerifyLimits { rerun_on_fail: 1 },
        changed_paths_max: 4096,
        max_schema_errors: Some(10),
        attempt: Some(AttemptLimits {
            max_turns: 60,
            budget_usd: None,
        }),
        render: Some(RenderLimits { max_tokens: 8000 }),
        stale_run_days: Some(7),
        stale_lock_min_age_s: Some(30),
        model: Some(ModelPolicy {
            fallback: PolicyFallback::Forbid,
        }),
        // §35 2 (§31 잠정): two open at once, eight in all.
        decisions: Some(DecisionLimits {
            max_open: 2,
            max_total: 8,
        }),
        // G-P21 (§31 잠정): the current entry rule.
        subagents: Some(Subagents::ReadOnly),
        // §7.4·§21: the leader is never moved unless the team opts in.
        leader_ff: Some(LeaderFf::Never),
        controller_budget: None,
        max_parallel: None,
    }
}

/// The parts of a checked envelope later stages read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Envelope {
    pub allow_override: Vec<String>,
    pub json: J,
}

const U32: u64 = u32::MAX as u64;
const U64: u64 = i64::MAX as u64; // the largest integer the loader reads

/// `(minimum, maximum)` of each integer policy key: the maximum is the range
/// of its field in `af_core::policy::Limits`, the minimum its meaningful
/// floor (a limit of 0 attempts, rounds, tokens or days is not a policy).
pub fn int_bounds(key: &str) -> (u64, u64) {
    match key {
        "max_attempts"
        | "review_rounds_max"
        | "max_plan_submissions"
        | "changed_paths_max"
        | "stale_run_days"
        | "max_node_invocations"
        | "decisions.max_open"
        | "decisions.max_total" => (1, U32),
        "max_plan_revs"
        | "max_revisions"
        | "max_revision_acks"
        | "max_schema_errors"
        | "provider_retry.max"
        | "verify.rerun_on_fail" => (0, U32),
        "attempt.max_turns" | "render.max_tokens" => (1, U64),
        "provider_retry.backoff_s" | "stale_lock_min_age_s" => (0, U64),
        "override_max" => (1, U32),
        other => unreachable!("{other} is not an integer policy key"),
    }
}

fn bounded(cx: &Cx, node: &Node, path: &str, key: &str) -> R<u64> {
    let (min, max) = int_bounds(key);
    int_range(cx, node, path, min, max)
}

fn budget(cx: &Cx, node: &Node, path: &str) -> R<()> {
    match node.value {
        Value::Null => Ok(()),
        Value::Int(i) if i > 0 => Ok(()),
        Value::Float(f) if f > 0.0 && f.is_finite() => Ok(()),
        _ => Err(cx.err(node, path, "expected a positive number or null")),
    }
}

fn policy_key(cx: &Cx, key: &str, node: &Node, path: &str) -> R<()> {
    match key {
        "max_node_invocations" => {
            if node.value != Value::Null {
                bounded(cx, node, path, key)?;
            }
        }
        "provider_retry" => {
            let o = obj(cx, node, path, &["max", "backoff_s"])?;
            bounded(cx, o.req(cx, "max")?, &o.at("max"), "provider_retry.max")?;
            for (i, item) in seq(cx, o.req(cx, "backoff_s")?, &o.at("backoff_s"))?
                .iter()
                .enumerate()
            {
                bounded(
                    cx,
                    item,
                    &index(&o.at("backoff_s"), i),
                    "provider_retry.backoff_s",
                )?;
            }
        }
        "verify" => {
            let o = obj(cx, node, path, &["rerun_on_fail", "stacks"])?;
            if let Some(n) = o.get("rerun_on_fail") {
                bounded(cx, n, &o.at("rerun_on_fail"), "verify.rerun_on_fail")?;
            }
            if let Some(n) = o.get("stacks") {
                one_of(cx, n, &o.at("stacks"), &["all", "affected"])?;
            }
        }
        "attempt" => {
            let o = obj(cx, node, path, &["max_turns", "budget_usd"])?;
            bounded(
                cx,
                o.req(cx, "max_turns")?,
                &o.at("max_turns"),
                "attempt.max_turns",
            )?;
            budget(cx, o.req(cx, "budget_usd")?, &o.at("budget_usd"))?;
        }
        "render" => {
            let o = obj(cx, node, path, &["max_tokens"])?;
            bounded(
                cx,
                o.req(cx, "max_tokens")?,
                &o.at("max_tokens"),
                "render.max_tokens",
            )?;
        }
        "decisions" => {
            let o = obj(cx, node, path, &["max_open", "max_total"])?;
            for key in ["max_open", "max_total"] {
                bounded(cx, o.req(cx, key)?, &o.at(key), &format!("decisions.{key}"))?;
            }
        }
        "subagents" => {
            one_of(cx, node, path, &["on", "read_only", "off"])?;
        }
        "leader_ff" => {
            one_of(cx, node, path, &["never", "on_done"])?;
        }
        "controller_budget" => {
            let o = obj(cx, node, path, &["run_usd", "call_usd"])?;
            for key in ["run_usd", "call_usd"] {
                let n = o.req(cx, key)?;
                let amount = match n.value {
                    Value::Int(v) => v as f64,
                    Value::Float(v) => v,
                    _ => return Err(cx.err(n, &o.at(key), "expected a USD number")),
                };
                let valid =
                    af_core::budget::cap_micros(amount).is_some_and(|v| key == "run_usd" || v > 0);
                if !valid {
                    return Err(cx.err(
                        n,
                        &o.at(key),
                        "expected nonnegative run USD or at least one micro-USD per call",
                    ));
                }
            }
        }
        "model" => {
            let o = obj(cx, node, path, &["fallback"])?;
            one_of(cx, o.req(cx, "fallback")?, &o.at("fallback"), &["forbid"])?;
        }
        _ => {
            bounded(cx, node, path, key)?;
        }
    }
    Ok(())
}

/// Check `policy_envelope` (§16; R14 `skills`·`render`, R15 `verify`·
/// `require_gates`·`stacks`, v2.10 `override_max`).
pub fn envelope(cx: &Cx, node: &Node, path: &str) -> R<Envelope> {
    let allowed: Vec<&str> = POLICY_KEYS.iter().chain(ENVELOPE_ONLY).copied().collect();
    let o = obj(cx, node, path, &allowed)?;
    let mut allow_override = Vec::new();
    for entry in o.entries() {
        let p = o.at(&entry.key);
        let value = &entry.value;
        match entry.key.as_str() {
            "skills" => {
                let s = obj(cx, value, &p, &["max_bytes", "local_detach"])?;
                if let Some(n) = s.get("max_bytes") {
                    let m = obj(cx, n, &s.at("max_bytes"), &["per_skill", "per_node"])?;
                    for key in ["per_skill", "per_node"] {
                        if let Some(v) = m.get(key) {
                            positive(cx, v, &m.at(key))?;
                        }
                    }
                }
                if let Some(n) = s.get("local_detach") {
                    one_of(cx, n, &s.at("local_detach"), &["allow", "refuse"])?;
                }
            }
            "require_gates" => {
                one_of(cx, value, &p, &["warn", "refuse"])?;
            }
            "detect" => {
                let d = obj(cx, value, &p, &["max_depth"])?;
                if let Some(n) = d.get("max_depth") {
                    int_range(cx, n, &d.at("max_depth"), 0, DETECT_MAX_DEPTH)?;
                }
            }
            "stacks" => {
                let s = obj(cx, value, &p, &["allow_override"])?;
                if let Some(n) = s.get("allow_override") {
                    let lp = s.at("allow_override");
                    for (i, item) in seq(cx, n, &lp)?.iter().enumerate() {
                        let kind = one_of(cx, item, &index(&lp, i), ALLOW_OVERRIDE)?;
                        if allow_override.iter().any(|k| k == kind) {
                            return Err(cx.err(
                                item,
                                &index(&lp, i),
                                format_args!("duplicate '{kind}'"),
                            ));
                        }
                        allow_override.push(kind.to_owned());
                    }
                    af_core::sort::ord(&mut allow_override);
                }
            }
            "override_max" => {
                let m = obj(cx, value, &p, OVERRIDE_MAX_KEYS)?;
                for e in m.entries() {
                    bounded(cx, &e.value, &m.at(&e.key), "override_max")?;
                }
            }
            key => policy_key(cx, key, value, &p)?,
        }
    }
    Ok(Envelope {
        allow_override,
        json: node.to_json(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kit_defaults_spell_out_every_defaulted_key_without_enabling_a_budget() {
        let json = serde_json::to_value(kit_defaults()).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert!(kit_defaults().controller_budget.is_none());
        let mut want: Vec<_> = POLICY_KEYS
            .iter()
            .copied()
            .filter(|key| *key != "controller_budget")
            .collect();
        want.sort_unstable();
        assert_eq!(keys, want);
        let back: Limits = serde_json::from_value(json).unwrap();
        assert_eq!(back, kit_defaults());
    }

    #[test]
    fn kit_defaults_pass_the_envelope_bounds() {
        let bytes = serde_json::to_vec(&kit_defaults()).unwrap();
        let mut cx = Cx::new();
        let src = cx.add("defaults");
        let node = crate::yaml::load_json(&bytes, "defaults", src).unwrap();
        envelope(&cx, &node, "policy_envelope").unwrap();
    }

    #[test]
    fn the_pin_refuses_a_fallback_other_than_forbid() {
        let mut json = serde_json::to_value(kit_defaults()).unwrap();
        json["model"]["fallback"] = J::from("allow");
        assert!(serde_json::from_value::<Limits>(json).is_err());
    }
}
