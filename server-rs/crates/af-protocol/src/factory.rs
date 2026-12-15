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

pub const SPOT_CHECK_NOTE_MAX: usize = 4_000;

pub fn is_spot_check_blank_char(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '\u{FEFF}' | '\u{180E}' | '\u{200B}' | '\u{2060}')
}

pub fn normalize_spot_check_note(note: Option<&str>) -> Option<&str> {
    note.map(|raw| raw.trim_matches(is_spot_check_blank_char))
        .filter(|trimmed| !trimmed.is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotCheckVerdict {
    LooksGood,
    Problem,
}

impl SpotCheckVerdict {
    pub fn validated_note(self, note: Option<&str>) -> Result<Option<&str>, &'static str> {
        let normalized = normalize_spot_check_note(note);
        if self == Self::Problem && normalized.is_none() {
            return Err("A problem verdict requires a non-empty note");
        }
        if normalized.is_some_and(|text| text.encode_utf16().count() > SPOT_CHECK_NOTE_MAX) {
            return Err("Spot-check note must not exceed 4000 characters");
        }
        Ok(normalized)
    }
}

pub fn pending_spot_check_sample(spot: &serde_json::Value) -> Option<&str> {
    if !spot.is_object()
        || spot["state"] != "pending"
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
    fn blank_and_bom_notes_are_rejected_for_problem_and_cleared_for_looks_good() {
        for blank in [
            "",
            "   \t\r\n",
            "\u{FEFF}",
            "\u{FEFF} \t\n\u{00A0}\u{3000}\u{FEFF}",
            "\u{200B}\u{2060}\u{180E}",
        ] {
            let web_problem: FactorySpotCheckRequest =
                serde_json::from_value(json!({ "verdict": "problem", "note": blank })).unwrap();
            assert!(web_problem.decision().is_err(), "web problem: {blank:?}");

            let desktop_problem: FactorySpotCheckRequest =
                serde_json::from_value(json!({ "state": "problem", "note": blank })).unwrap();
            assert!(
                desktop_problem.decision().is_err(),
                "desktop problem: {blank:?}"
            );

            let web_ok: FactorySpotCheckRequest =
                serde_json::from_value(json!({ "verdict": "looks_good", "note": blank })).unwrap();
            assert_eq!(
                web_ok.decision(),
                Ok((SpotCheckVerdict::LooksGood, None, false))
            );
        }

        let trimmed: FactorySpotCheckRequest = serde_json::from_value(json!({
            "verdict": "problem",
            "note": "\u{FEFF}  retry fails  \u{200B}\u{FEFF}",
            "fileIssue": false
        }))
        .unwrap();
        assert_eq!(
            trimmed.decision(),
            Ok((SpotCheckVerdict::Problem, Some("retry fails"), false))
        );
    }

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
