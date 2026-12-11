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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
