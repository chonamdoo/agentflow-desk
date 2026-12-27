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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryWorkerRefusal {
    pub provider: Option<String>,
    pub code: String,
    pub missing: Option<String>,
    pub message: String,
}

pub const SPOT_CHECK_NOTE_MAX: usize = 4_000;

pub const AUTO_MERGE_UNAVAILABLE_MESSAGE: &str = "Auto-merge is not available in this factory.";

pub const KNOWN_FACTORY_LIMIT_KEYS: [&str; 16] = [
    "maxConcurrentBuilds",
    "maxOpenPrs",
    "dailyBudgetUsd",
    "itemBudgetUsd",
    "consecutiveFailureLimit",
    "maxReviewableLines",
    "maxReviewableFiles",
    "maxFixAttempts",
    "protectedPaths",
    "trustedAuthors",
    "intakeBatchLimit",
    "ciGraceSeconds",
    "mainCiWatchSeconds",
    "autoMerge",
    "specApproval",
    "postMergeWatch",
];

pub const KNOWN_FACTORY_TUNING_KEYS: [&str; 2] = ["spotCheckPercent", "learnFromReviews"];

pub fn filter_known_factory_tuning_keys(raw: &serde_json::Value) -> serde_json::Value {
    let Some(map) = raw.as_object() else {
        return raw.clone();
    };
    serde_json::Value::Object(
        map.iter()
            .filter(|(key, _)| KNOWN_FACTORY_TUNING_KEYS.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

pub fn filter_known_factory_limit_keys(raw: &serde_json::Value) -> serde_json::Value {
    let Some(map) = raw.as_object() else {
        return raw.clone();
    };
    serde_json::Value::Object(
        map.iter()
            .filter(|(key, value)| {
                KNOWN_FACTORY_LIMIT_KEYS.contains(&key.as_str())
                    && !(key.as_str() == "autoMerge" && value.as_bool() == Some(true))
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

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
enum SpotCheckRequestShape {
    Web(SpotCheckDecision),
    Desktop {
        #[serde(alias = "outcome")]
        state: SpotCheckVerdict,
        note: Option<String>,
    },
}

#[derive(Debug)]
pub struct FactorySpotCheckRequest(SpotCheckRequestShape);

struct UniqueKeyObject;

impl<'de> serde::de::Visitor<'de> for UniqueKeyObject {
    type Value = serde_json::Map<String, serde_json::Value>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a spot-check object")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut body = serde_json::Map::new();
        while let Some((key, value)) = map.next_entry::<String, serde_json::Value>()? {
            if body.contains_key(&key) {
                return Err(serde::de::Error::custom(format!("duplicate field `{key}`")));
            }
            body.insert(key, value);
        }
        Ok(body)
    }
}

impl<'de> Deserialize<'de> for FactorySpotCheckRequest {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let body = deserializer.deserialize_map(UniqueKeyObject)?;
        Self::try_from(body).map_err(serde::de::Error::custom)
    }
}

impl TryFrom<serde_json::Map<String, serde_json::Value>> for FactorySpotCheckRequest {
    type Error = String;

    fn try_from(body: serde_json::Map<String, serde_json::Value>) -> Result<Self, Self::Error> {
        if let Some(key) = ["verdict", "state", "outcome"]
            .into_iter()
            .find(|key| body.get(*key).is_some_and(|value| !value.is_string()))
        {
            return Err(format!("{key} must be a string"));
        }
        serde_json::from_value(serde_json::Value::Object(body))
            .map(Self)
            .map_err(|err| err.to_string())
    }
}

impl FactorySpotCheckRequest {
    pub fn decision(&self) -> Result<(SpotCheckVerdict, Option<&str>, bool), &'static str> {
        let (verdict, note, file_issue) = match &self.0 {
            SpotCheckRequestShape::Web(SpotCheckDecision::LooksGood { note }) => {
                (SpotCheckVerdict::LooksGood, Some(note.as_str()), false)
            }
            SpotCheckRequestShape::Web(SpotCheckDecision::Problem { note, file_issue }) => {
                (SpotCheckVerdict::Problem, Some(note.as_str()), *file_issue)
            }
            SpotCheckRequestShape::Desktop { state, note } => (*state, note.as_deref(), false),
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
    fn numeric_or_non_object_spot_check_requests_are_rejected_before_storage() {
        for body in [
            json!({ "verdict": 0 }),
            json!({ "verdict": 1, "note": "x" }),
            json!({ "verdict": 1, "note": "x", "fileIssue": true }),
            json!({ "state": 0 }),
            json!({ "outcome": 1, "note": "x" }),
            json!({ "verdict": null }),
            json!({ "verdict": ["problem"], "note": "x" }),
            json!({ "verdict": "problem", "state": "looks_good", "note": "x" }),
            json!("problem"),
            json!(["problem", "x"]),
            json!(null),
            json!(1),
        ] {
            assert!(
                serde_json::from_value::<FactorySpotCheckRequest>(body.clone()).is_err(),
                "accepted {body}"
            );
        }
    }

    #[test]
    fn repeated_keys_in_raw_json_are_rejected_instead_of_keeping_the_last_value() {
        for raw in [
            r#"{"verdict":"problem","verdict":"looks_good","note":"bug"}"#,
            r#"{"verdict":"looks_good","verdict":"problem","note":"bug","fileIssue":true}"#,
            r#"{"verdict":"problem","note":"first","note":"second"}"#,
            r#"{"state":"problem","state":"looks_good","note":"bug"}"#,
            r#"{"verdict":"problem","note":"bug","fileIssue":false,"fileIssue":true}"#,
        ] {
            assert!(
                serde_json::from_str::<FactorySpotCheckRequest>(raw).is_err(),
                "accepted {raw}"
            );
        }
        let single: FactorySpotCheckRequest =
            serde_json::from_str(r#"{"verdict":"problem","note":"bug","fileIssue":false}"#)
                .unwrap();
        assert_eq!(
            single.decision(),
            Ok((SpotCheckVerdict::Problem, Some("bug"), false))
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

    #[test]
    fn filter_known_factory_limit_keys_strips_unknown_and_auto_merge_true() {
        let filtered = filter_known_factory_limit_keys(&json!({
            "dailyBudgetUsd": 25.0,
            "maxConcurrentBuilds": 2,
            "maxConcurrent": 9,
            "watchTimeoutMin": 45,
            "autoMerge": true
        }));
        assert_eq!(
            filtered,
            json!({
                "dailyBudgetUsd": 25.0,
                "maxConcurrentBuilds": 2
            })
        );
        assert_eq!(
            filter_known_factory_limit_keys(&json!({
                "dailyBudgetUsd": 10.0,
                "autoMerge": false
            })),
            json!({
                "dailyBudgetUsd": 10.0,
                "autoMerge": false
            })
        );
        for non_object in [json!(null), json!("bad"), json!([1, 2])] {
            assert_eq!(filter_known_factory_limit_keys(&non_object), non_object);
        }
    }

    #[test]
    fn filter_known_factory_tuning_keys_keeps_only_known_keys() {
        let filtered = filter_known_factory_tuning_keys(&json!({
            "spotCheckPercent": 25,
            "learnFromReviews": false,
            "watchTimeoutMin": 45,
            "maxOpenPrs": 3
        }));
        assert_eq!(
            filtered,
            json!({
                "spotCheckPercent": 25,
                "learnFromReviews": false
            })
        );
        for non_object in [json!(null), json!("bad"), json!([1, 2])] {
            assert_eq!(filter_known_factory_tuning_keys(&non_object), non_object);
        }
    }
}
