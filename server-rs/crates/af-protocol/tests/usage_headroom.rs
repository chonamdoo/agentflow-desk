use af_protocol::{
    HeadroomEligibility, HeadroomQueryMode, HeadroomReason, HeadroomState, LimitingWindowSummary,
    NewTaskHeadroom, NewTaskHeadroomQuery, NewTaskHeadroomSelection, ProviderHeadroomCandidate,
    RateLimitObservationSource, RateLimitWindowStatus, UsageHeadroomValidationError, UsageValidity,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
struct NamedFixtureCase {
    name: String,
    value: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UsageHeadroomFixture {
    valid_limiting_window_summaries: Vec<NamedFixtureCase>,
    invalid_limiting_window_summaries: Vec<NamedFixtureCase>,
    valid_headrooms: Vec<NamedFixtureCase>,
    invalid_headrooms: Vec<NamedFixtureCase>,
    valid_headroom_selections: Vec<NamedFixtureCase>,
    invalid_headroom_selections: Vec<NamedFixtureCase>,
}

fn load_fixture() -> UsageHeadroomFixture {
    let raw = include_str!("fixtures/usage_headroom.json");
    serde_json::from_str(raw).expect("parse usage_headroom.json fixture")
}

#[test]
fn shared_fixture_limiting_window_summaries_round_trip_and_validate() {
    let fixture = load_fixture();
    assert!(!fixture.valid_limiting_window_summaries.is_empty());
    for case in fixture.valid_limiting_window_summaries {
        let parsed: LimitingWindowSummary = serde_json::from_value(case.value.clone())
            .unwrap_or_else(|err| panic!("valid summary {} failed to parse: {err}", case.name));
        parsed
            .validate()
            .unwrap_or_else(|err| panic!("valid summary {} failed validation: {err}", case.name));
        let serialized = serde_json::to_value(&parsed)
            .unwrap_or_else(|err| panic!("valid summary {} failed to serialize: {err}", case.name));
        let reparsed: LimitingWindowSummary = serde_json::from_value(serialized)
            .unwrap_or_else(|err| panic!("valid summary {} failed to reparse: {err}", case.name));
        assert_eq!(reparsed, parsed, "round-trip mismatch for {}", case.name);
    }

    assert!(!fixture.invalid_limiting_window_summaries.is_empty());
    for case in fixture.invalid_limiting_window_summaries {
        let parsed = serde_json::from_value::<LimitingWindowSummary>(case.value);
        let rejected = match parsed {
            Ok(summary) => summary.validate().is_err(),
            Err(_) => true,
        };
        assert!(
            rejected,
            "invalid summary {} should have been rejected",
            case.name
        );
    }
}

#[test]
fn shared_fixture_headrooms_round_trip_and_validate() {
    let fixture = load_fixture();
    assert!(!fixture.valid_headrooms.is_empty());
    for case in fixture.valid_headrooms {
        let parsed: NewTaskHeadroom = serde_json::from_value(case.value.clone())
            .unwrap_or_else(|err| panic!("valid headroom {} failed to parse: {err}", case.name));
        parsed
            .validate()
            .unwrap_or_else(|err| panic!("valid headroom {} failed validation: {err}", case.name));
        let serialized = serde_json::to_value(&parsed).unwrap_or_else(|err| {
            panic!("valid headroom {} failed to serialize: {err}", case.name)
        });
        let reparsed: NewTaskHeadroom = serde_json::from_value(serialized)
            .unwrap_or_else(|err| panic!("valid headroom {} failed to reparse: {err}", case.name));
        assert_eq!(reparsed, parsed, "round-trip mismatch for {}", case.name);
    }

    assert!(!fixture.invalid_headrooms.is_empty());
    for case in fixture.invalid_headrooms {
        let parsed = serde_json::from_value::<NewTaskHeadroom>(case.value);
        let rejected = match parsed {
            Ok(headroom) => headroom.validate().is_err(),
            Err(_) => true,
        };
        assert!(
            rejected,
            "invalid headroom {} should have been rejected",
            case.name
        );
    }
}

#[test]
fn shared_fixture_headroom_selections_round_trip_and_reject_forbidden_fields() {
    let fixture = load_fixture();
    assert!(!fixture.valid_headroom_selections.is_empty());
    for case in fixture.valid_headroom_selections {
        let parsed: NewTaskHeadroomSelection = serde_json::from_value(case.value.clone())
            .unwrap_or_else(|err| panic!("valid selection {} failed to parse: {err}", case.name));
        parsed
            .validate()
            .unwrap_or_else(|err| panic!("valid selection {} failed validation: {err}", case.name));
        let serialized = serde_json::to_value(&parsed).unwrap_or_else(|err| {
            panic!("valid selection {} failed to serialize: {err}", case.name)
        });
        assert_eq!(serialized, case.value, "wire mismatch for {}", case.name);
    }

    assert!(!fixture.invalid_headroom_selections.is_empty());
    for case in fixture.invalid_headroom_selections {
        let parsed = serde_json::from_value::<NewTaskHeadroomSelection>(case.value);
        let rejected = match parsed {
            Ok(selection) => selection.validate().is_err(),
            Err(_) => true,
        };
        assert!(
            rejected,
            "invalid selection {} should have been rejected",
            case.name
        );
    }
}

#[test]
fn limiting_window_summary_uses_exact_camel_case_wire_keys_and_preserves_null_vs_zero() {
    let measured_zero = LimitingWindowSummary {
        limiting_window_id: Some("5h".to_string()),
        limiting_remaining_percent: Some(0.0),
        limiting_resets_at: Some("2026-12-22T18:00:00Z".to_string()),
        limiting_used_percent_at: Some("2026-12-22T17:42:00Z".to_string()),
        earliest_resets_at: Some("2026-12-22T18:00:00Z".to_string()),
        auth_generation: Some(1),
    };
    measured_zero.validate().expect("measured zero is valid");
    let zero_json = serde_json::to_value(&measured_zero).expect("serialize measured zero");
    assert_eq!(
        zero_json,
        json!({
            "limitingWindowId": "5h",
            "limitingRemainingPercent": 0.0,
            "limitingResetsAt": "2026-12-22T18:00:00Z",
            "limitingUsedPercentAt": "2026-12-22T17:42:00Z",
            "earliestResetsAt": "2026-12-22T18:00:00Z",
            "authGeneration": 1
        })
    );

    let unmeasured = LimitingWindowSummary::default();
    unmeasured.validate().expect("all-null summary is valid");
    let null_json = serde_json::to_value(&unmeasured).expect("serialize unmeasured");
    assert_eq!(
        null_json,
        json!({
            "limitingWindowId": null,
            "limitingRemainingPercent": null,
            "limitingResetsAt": null,
            "limitingUsedPercentAt": null,
            "earliestResetsAt": null,
            "authGeneration": null
        })
    );
    assert_ne!(
        zero_json.get("limitingRemainingPercent"),
        null_json.get("limitingRemainingPercent")
    );
}

#[test]
fn limiting_window_summary_rejects_non_finite_percentages() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.001, 100.001] {
        let summary = LimitingWindowSummary {
            limiting_window_id: Some("weekly".to_string()),
            limiting_remaining_percent: Some(bad),
            limiting_resets_at: None,
            limiting_used_percent_at: None,
            earliest_resets_at: None,
            auth_generation: Some(1),
        };
        assert_eq!(
            summary.validate(),
            Err(UsageHeadroomValidationError::InvalidPercent(
                "limitingRemainingPercent"
            ))
        );
    }
}

#[test]
fn closed_enums_serialize_as_expected_snake_case_strings() {
    assert_eq!(
        serde_json::to_value(UsageValidity::Fresh).expect("fresh"),
        json!("fresh")
    );
    assert_eq!(
        serde_json::to_value(UsageValidity::Stale).expect("stale"),
        json!("stale")
    );
    assert_eq!(
        serde_json::to_value(UsageValidity::Expired).expect("expired"),
        json!("expired")
    );
    assert_eq!(
        serde_json::to_value(UsageValidity::Unavailable).expect("unavailable"),
        json!("unavailable")
    );

    assert_eq!(
        serde_json::to_value(HeadroomEligibility::Eligible).expect("eligible"),
        json!("eligible")
    );
    assert_eq!(
        serde_json::to_value(HeadroomEligibility::Unknown).expect("unknown"),
        json!("unknown")
    );
    assert_eq!(
        serde_json::to_value(HeadroomEligibility::Blocked).expect("blocked"),
        json!("blocked")
    );

    assert_eq!(
        serde_json::to_value(HeadroomState::Recommended).expect("recommended"),
        json!("recommended")
    );
    assert_eq!(
        serde_json::to_value(HeadroomState::InsufficientData).expect("insufficient_data"),
        json!("insufficient_data")
    );
    assert_eq!(
        serde_json::to_value(HeadroomState::Tie).expect("tie"),
        json!("tie")
    );
    assert_eq!(
        serde_json::to_value(HeadroomState::Unavailable).expect("unavailable"),
        json!("unavailable")
    );

    assert_eq!(
        serde_json::to_value(RateLimitWindowStatus::Restricted).expect("restricted"),
        json!("restricted")
    );
    assert_eq!(
        serde_json::to_value(RateLimitObservationSource::OfficialCli).expect("official_cli"),
        json!("official_cli")
    );
    assert_eq!(
        serde_json::to_value(RateLimitObservationSource::LegacyUnverified)
            .expect("legacy_unverified"),
        json!("legacy_unverified")
    );
    assert_eq!(
        serde_json::to_value(HeadroomReason::AccountSelectionRequired)
            .expect("account_selection_required"),
        json!("account_selection_required")
    );
    assert_eq!(
        serde_json::to_value(HeadroomQueryMode::NewTask).expect("new_task"),
        json!("new_task")
    );
}

#[test]
fn headroom_query_serializes_in_camel_case_and_omits_absent_fields() {
    let query = NewTaskHeadroomQuery {
        headroom: Some(HeadroomQueryMode::NewTask),
        project_id: Some("project-1".to_string()),
    };
    let wire = serde_json::to_value(&query).expect("serialize query");
    assert_eq!(
        wire,
        json!({
            "headroom": "new_task",
            "projectId": "project-1"
        })
    );
    let parsed: NewTaskHeadroomQuery = serde_json::from_value(wire).expect("parse query");
    assert_eq!(parsed, query);

    let empty = NewTaskHeadroomQuery::default();
    assert_eq!(
        serde_json::to_value(&empty).expect("serialize empty query"),
        json!({})
    );
}

#[test]
fn candidate_validation_enforces_reason_and_reset_time_rules() {
    let eligible_with_reason = ProviderHeadroomCandidate {
        provider: "codex".to_string(),
        eligibility: HeadroomEligibility::Eligible,
        reason: Some(HeadroomReason::ManualOnly),
        limiting_window_id: Some("weekly".to_string()),
        limiting_remaining_percent: Some(60.0),
        limiting_resets_at: Some("2026-12-25T09:00:00Z".to_string()),
        limiting_used_percent_at: Some("2026-12-22T09:59:45Z".to_string()),
        validity: UsageValidity::Fresh,
    };
    assert_eq!(
        eligible_with_reason.validate(),
        Err(UsageHeadroomValidationError::EligibleCandidateHasReason)
    );

    let blocked_without_reason = ProviderHeadroomCandidate {
        provider: "agy".to_string(),
        eligibility: HeadroomEligibility::Blocked,
        reason: None,
        limiting_window_id: None,
        limiting_remaining_percent: None,
        limiting_resets_at: None,
        limiting_used_percent_at: None,
        validity: UsageValidity::Unavailable,
    };
    assert_eq!(
        blocked_without_reason.validate(),
        Err(UsageHeadroomValidationError::IneligibleCandidateMissingReason)
    );
}

#[test]
fn selection_rejects_snake_case_or_unknown_forbidden_keys() {
    let snake_case = json!({
        "provider": "codex",
        "limiting_window_id": "weekly",
        "limiting_used_percent_at": "2026-12-22T09:59:45Z",
        "auth_generation": 3,
        "evaluated_at": "2026-12-22T10:00:00Z"
    });
    assert!(serde_json::from_value::<NewTaskHeadroomSelection>(snake_case).is_err());

    let with_downgrade = json!({
        "provider": "codex",
        "limitingWindowId": "weekly",
        "limitingUsedPercentAt": "2026-12-22T09:59:45Z",
        "authGeneration": 3,
        "evaluatedAt": "2026-12-22T10:00:00Z",
        "autoDowngradeModelOnLimit": true
    });
    assert!(serde_json::from_value::<NewTaskHeadroomSelection>(with_downgrade).is_err());
}
