use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactoryThrottleReason {
    CostUnknown,
    CostReadFailed,
}

impl FactoryThrottleReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CostUnknown => "cost_unknown",
            Self::CostReadFailed => "cost_read_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryStartThrottle {
    pub reason: FactoryThrottleReason,
    pub detail: Option<String>,
}

impl FactoryStartThrottle {
    pub fn new(reason: FactoryThrottleReason, detail: &str) -> Self {
        let detail = detail.trim();
        Self {
            reason,
            detail: (!detail.is_empty()).then(|| detail.to_owned()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotCheckVerdict {
    LooksGood,
    Problem,
}

impl SpotCheckVerdict {
    pub fn validated_note(self, note: Option<&str>) -> Result<Option<&str>, &'static str> {
        let note = note.map(str::trim).filter(|text| !text.is_empty());
        if self == Self::Problem && note.is_none() {
            return Err("A problem verdict requires a non-empty note");
        }
        if note.is_some_and(|text| text.encode_utf16().count() > 4_000) {
            return Err("Spot-check note must not exceed 4000 characters");
        }
        Ok(note)
    }
}

pub fn pending_spot_check_sample(spot: &serde_json::Value) -> Option<&str> {
    if spot["state"] != "pending"
        || !spot["issue"].is_null()
        || !matches!(
            spot["reason"].as_str(),
            Some("sampled" | "untrusted_author" | "large_change")
        )
    {
        return None;
    }
    spot["sampledAt"].as_str().filter(|at| !at.is_empty())
}

#[derive(Debug, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case", deny_unknown_fields)]
pub enum SpotCheckDecision {
    LooksGood {
        #[serde(default)]
        note: String,
    },
    Problem {
        note: String,
        #[serde(rename = "fileIssue", default = "default_file_issue")]
        file_issue: bool,
    },
}

fn default_file_issue() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum FactorySpotCheckRequest {
    Web(SpotCheckDecision),
    Desktop {
        #[serde(alias = "outcome")]
        state: SpotCheckVerdict,
        note: Option<String>,
    },
}

impl FactorySpotCheckRequest {
    pub fn decision(&self) -> Result<(SpotCheckVerdict, Option<&str>, bool), &'static str> {
        let (verdict, note, file_issue) = match self {
            Self::Web(SpotCheckDecision::LooksGood { note }) => {
                (SpotCheckVerdict::LooksGood, Some(note.as_str()), false)
            }
            Self::Web(SpotCheckDecision::Problem { note, file_issue }) => {
                (SpotCheckVerdict::Problem, Some(note.as_str()), *file_issue)
            }
            Self::Desktop { state, note } => (*state, note.as_deref(), false),
        };
        Ok((verdict, verdict.validated_note(note)?, file_issue))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn desktop_spot_check_preserves_optional_approval_notes_and_never_auto_files() {
        for key in ["state", "outcome"] {
            let approval: FactorySpotCheckRequest =
                serde_json::from_value(json!({ (key): "looks_good", "note": null })).unwrap();
            assert_eq!(
                approval.decision(),
                Ok((SpotCheckVerdict::LooksGood, None, false))
            );
            let problem: FactorySpotCheckRequest =
                serde_json::from_value(json!({ (key): "problem", "note": "  retry failed  " }))
                    .unwrap();
            assert_eq!(
                problem.decision(),
                Ok((SpotCheckVerdict::Problem, Some("retry failed"), false))
            );
        }
    }

    #[test]
    fn start_throttle_preserves_the_wire_shape_for_each_reason() {
        for (throttle, wire) in [
            (
                FactoryStartThrottle::new(FactoryThrottleReason::CostUnknown, " usd_missing "),
                json!({ "reason": "cost_unknown", "detail": "usd_missing" }),
            ),
            (
                FactoryStartThrottle::new(FactoryThrottleReason::CostReadFailed, " "),
                json!({ "reason": "cost_read_failed", "detail": null }),
            ),
        ] {
            assert_eq!(serde_json::to_value(&throttle).unwrap(), wire);
            assert_eq!(
                serde_json::from_value::<FactoryStartThrottle>(wire).unwrap(),
                throttle
            );
        }
    }
}
