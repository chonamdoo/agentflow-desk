//! Policy keys (design §5 `policy.pinned` key set, §14.2 defaults, §16
//! `policy_envelope`).
//!
//! [`POLICY_KEYS`] is the full `policy.pinned` key set; the envelope in
//! `team.yaml` may name any of them (same shapes, closed) plus the envelope
//! blocks `skills`·`render`·`verify.stacks`·`require_gates`·`stacks`·
//! `override_max`. [`kit_defaults`] spells every key out, so a pin built from
//! it never leaves a policy off by omission.

use af_core::policy::{
    AttemptLimits, Limits, ModelPolicy, PolicyFallback, ProviderRetry, RenderLimits, VerifyLimits,
};
use serde_json::Value as J;

use crate::schema::{Cx, R, index, obj, one_of, positive, seq, uint};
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
];

const ENVELOPE_ONLY: &[&str] = &["skills", "require_gates", "stacks", "override_max"];

/// Kinds of personal override a team declaration may allow (R15 D-P1).
pub const ALLOW_OVERRIDE: &[&str] = &["explicit", "local", "staging"];

/// Keys `af policy override` may raise, with their ceiling key (§6).
pub const OVERRIDE_MAX_KEYS: &[&str] = &["provider_retry.max", "max_schema_errors"];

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
    }
}

/// The parts of a checked envelope later stages read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Envelope {
    pub allow_override: Vec<String>,
    pub json: J,
}

fn number_or_null(cx: &Cx, node: &Node, path: &str) -> R<()> {
    match node.value {
        Value::Null => Ok(()),
        Value::Int(i) if i >= 0 => Ok(()),
        Value::Float(f) if f >= 0.0 => Ok(()),
        _ => Err(cx.err(node, path, "expected a non-negative number or null")),
    }
}

fn policy_key(cx: &Cx, key: &str, node: &Node, path: &str) -> R<()> {
    match key {
        "max_node_invocations" => {
            if node.value != Value::Null {
                uint(cx, node, path)?;
            }
        }
        "provider_retry" => {
            let o = obj(cx, node, path, &["max", "backoff_s"])?;
            uint(cx, o.req(cx, "max")?, &o.at("max"))?;
            for (i, item) in seq(cx, o.req(cx, "backoff_s")?, &o.at("backoff_s"))?
                .iter()
                .enumerate()
            {
                uint(cx, item, &index(&o.at("backoff_s"), i))?;
            }
        }
        "verify" => {
            let o = obj(cx, node, path, &["rerun_on_fail", "stacks"])?;
            if let Some(n) = o.get("rerun_on_fail") {
                uint(cx, n, &o.at("rerun_on_fail"))?;
            }
            if let Some(n) = o.get("stacks") {
                one_of(cx, n, &o.at("stacks"), &["all", "affected"])?;
            }
        }
        "attempt" => {
            let o = obj(cx, node, path, &["max_turns", "budget_usd"])?;
            positive(cx, o.req(cx, "max_turns")?, &o.at("max_turns"))?;
            number_or_null(cx, o.req(cx, "budget_usd")?, &o.at("budget_usd"))?;
        }
        "render" => {
            let o = obj(cx, node, path, &["max_tokens"])?;
            positive(cx, o.req(cx, "max_tokens")?, &o.at("max_tokens"))?;
        }
        "model" => {
            let o = obj(cx, node, path, &["fallback"])?;
            one_of(cx, o.req(cx, "fallback")?, &o.at("fallback"), &["forbid"])?;
        }
        _ => {
            uint(cx, node, path)?;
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
                }
            }
            "override_max" => {
                let m = obj(cx, value, &p, OVERRIDE_MAX_KEYS)?;
                for e in m.entries() {
                    uint(cx, &e.value, &m.at(&e.key))?;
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
    fn kit_defaults_spell_out_every_pinned_key() {
        let json = serde_json::to_value(kit_defaults()).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        let mut want = POLICY_KEYS.to_vec();
        want.sort_unstable();
        assert_eq!(keys, want);
        let back: Limits = serde_json::from_value(json).unwrap();
        assert_eq!(back, kit_defaults());
    }

    #[test]
    fn the_pin_refuses_a_fallback_other_than_forbid() {
        let mut json = serde_json::to_value(kit_defaults()).unwrap();
        json["model"]["fallback"] = J::from("allow");
        assert!(serde_json::from_value::<Limits>(json).is_err());
    }
}
