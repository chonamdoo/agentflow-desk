use serde_json::{Value, json};

use crate::client::DeskClient;
use crate::error::DeskError;
use crate::usage::{UsageBudget, UsageSettingsResponse};

#[derive(Debug, Clone, PartialEq)]
pub enum UsageSettingsEdit {
    AddBudget(UsageBudget),
    RemoveBudget { id: String },
    SetBudgetEnabled { id: String, enabled: bool },
    SetRateLimitWarnPercent { shown: Option<i64>, percent: i64 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum UsageEditOutcome {
    Saved(UsageSettingsResponse),
    RateLimitWarnChanged(UsageSettingsResponse),
    BudgetGone(UsageSettingsResponse),
}

type Refusal = fn(UsageSettingsResponse) -> UsageEditOutcome;

fn budgets(settings: &mut Value) -> Result<&mut Vec<Value>, DeskError> {
    if settings["budgets"].is_null() {
        settings["budgets"] = json!([]);
    }
    settings["budgets"]
        .as_array_mut()
        .ok_or_else(|| DeskError::Protocol("usage budgets must be an array".to_string()))
}

fn shown_rate(settings: &Value) -> Result<i64, DeskError> {
    let shown: UsageSettingsResponse =
        serde_json::from_value(json!({ "settings": settings.clone() }))?;
    Ok(shown.settings.rate_limit_warn_percent)
}

impl UsageSettingsEdit {
    fn apply(&self, settings: &mut Value) -> Result<Option<Refusal>, DeskError> {
        match self {
            Self::AddBudget(budget) => budgets(settings)?.push(serde_json::to_value(budget)?),
            Self::RemoveBudget { id } => {
                budgets(settings)?.retain(|budget| budget["id"] != id.as_str());
            }
            Self::SetBudgetEnabled { id, enabled } => {
                let budget = budgets(settings)?
                    .iter_mut()
                    .find(|budget| budget["id"] == id.as_str());
                let Some(budget) = budget else {
                    return Ok(Some(UsageEditOutcome::BudgetGone));
                };
                budget["enabled"] = json!(enabled);
            }
            Self::SetRateLimitWarnPercent { shown, percent } => {
                let now = shown_rate(settings)?;
                if shown.is_some_and(|shown| shown != now) && now != *percent {
                    return Ok(Some(UsageEditOutcome::RateLimitWarnChanged));
                }
                settings["rateLimitWarnPercent"] = json!(percent);
            }
        }
        Ok(None)
    }
}

impl DeskClient {
    pub async fn edit_usage_settings(
        &self,
        edits: &[UsageSettingsEdit],
    ) -> Result<UsageEditOutcome, DeskError> {
        let latest: Value = self.get_json("api/usage/settings").await?;
        let mut settings = latest["settings"].clone();
        if !settings.is_object() {
            return Err(DeskError::Protocol(
                "usage settings missing from response".to_string(),
            ));
        }
        for edit in edits {
            if let Some(refusal) = edit.apply(&mut settings)? {
                return Ok(refusal(serde_json::from_value(latest)?));
            }
        }
        if settings == latest["settings"] {
            return Ok(UsageEditOutcome::Saved(serde_json::from_value(latest)?));
        }
        self.put_usage_settings(&settings)
            .await
            .map(UsageEditOutcome::Saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored() -> Value {
        json!({
            "timezone": "America/New_York",
            "rateLimitWarnPercent": 70,
            "budgets": [
                {"id": "kept", "period": "monthly", "limitUsd": 40.5, "enabled": true, "later": 1},
                {"id": "gone", "period": "daily", "limitUsd": 1, "enabled": false}
            ],
            "prices": [{"provider": "not-known-yet", "model": "m", "inputPerMTok": 1.25, "later": 2}],
            "later": {"kept": true}
        })
    }

    #[test]
    fn an_edit_changes_only_its_own_value() {
        let rate = |shown, percent| UsageSettingsEdit::SetRateLimitWarnPercent { shown, percent };
        let budget = UsageBudget {
            id: "new".into(),
            ..UsageBudget::default()
        };
        for (edit, path, value) in [
            (rate(Some(70), 90), "/rateLimitWarnPercent", json!(90)),
            (rate(None, 90), "/rateLimitWarnPercent", json!(90)),
            (
                UsageSettingsEdit::SetBudgetEnabled {
                    id: "kept".into(),
                    enabled: false,
                },
                "/budgets/0/enabled",
                json!(false),
            ),
            (
                UsageSettingsEdit::RemoveBudget { id: "gone".into() },
                "/budgets",
                json!([stored()["budgets"][0]]),
            ),
            (
                UsageSettingsEdit::AddBudget(budget.clone()),
                "/budgets",
                json!([stored()["budgets"][0], stored()["budgets"][1], budget]),
            ),
        ] {
            let mut settings = stored();
            assert!(edit.apply(&mut settings).expect("edit").is_none());
            let mut expected = stored();
            *expected.pointer_mut(path).expect("edited value") = value;
            assert_eq!(settings, expected, "{edit:?}");
        }
    }

    #[test]
    fn an_edit_does_not_overwrite_what_changed_elsewhere() {
        for (edit, expected) in [
            (
                UsageSettingsEdit::SetRateLimitWarnPercent {
                    shown: Some(85),
                    percent: 90,
                },
                UsageEditOutcome::RateLimitWarnChanged as Refusal,
            ),
            (
                UsageSettingsEdit::SetBudgetEnabled {
                    id: "deleted elsewhere".into(),
                    enabled: true,
                },
                UsageEditOutcome::BudgetGone as Refusal,
            ),
        ] {
            let mut settings = stored();
            let refusal = edit.apply(&mut settings).expect("edit").expect("refusal");
            let latest = UsageSettingsResponse::default();
            assert_eq!(refusal(latest.clone()), expected(latest));
            assert_eq!(settings, stored());
        }
    }
}
