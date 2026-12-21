use af_protocol::{
    HeadroomEligibility, HeadroomQueryMode, HeadroomReason, HeadroomState, LimitingWindowSummary,
    NewTaskHeadroom, NewTaskHeadroomQuery, NewTaskHeadroomSelection, ProviderHeadroomCandidate,
    RateLimitObservationSource, RateLimitWindowStatus, UsageHeadroomValidationError, UsageValidity,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
struct ValidFixtureCase {
    name: String,
    value: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvalidFixtureCase {
    name: String,
    expected_error: String,
    value: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UsageHeadroomFixture {
    valid_limiting_window_summaries: Vec<ValidFixtureCase>,
    invalid_limiting_window_summaries: Vec<InvalidFixtureCase>,
    valid_headrooms: Vec<ValidFixtureCase>,
    invalid_headrooms: Vec<InvalidFixtureCase>,
    valid_headroom_selections: Vec<ValidFixtureCase>,
    invalid_headroom_selections: Vec<InvalidFixtureCase>,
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
        let actual_code = match serde_json::from_value::<LimitingWindowSummary>(case.value) {
            Ok(summary) => summary
                .validate()
                .expect_err(&format!(
                    "invalid summary {} should have failed validation",
                    case.name
                ))
                .code(),
            Err(_) => "deserialize_error",
        };
        assert_eq!(
            actual_code, case.expected_error,
            "unexpected error code for invalid summary {}",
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
        let actual_code = match serde_json::from_value::<NewTaskHeadroom>(case.value) {
            Ok(headroom) => headroom
                .validate()
                .expect_err(&format!(
                    "invalid headroom {} should have failed validation",
                    case.name
                ))
                .code(),
            Err(_) => "deserialize_error",
        };
        assert_eq!(
            actual_code, case.expected_error,
            "unexpected error code for invalid headroom {}",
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
        let actual_code = match serde_json::from_value::<NewTaskHeadroomSelection>(case.value) {
            Ok(selection) => selection
                .validate()
                .expect_err(&format!(
                    "invalid selection {} should have failed validation",
                    case.name
                ))
                .code(),
            Err(_) => "deserialize_error",
        };
        assert_eq!(
            actual_code, case.expected_error,
            "unexpected error code for invalid selection {}",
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
fn closed_enums_round_trip_all_variants_and_reject_unknown_values() {
    let window_statuses = [
        (RateLimitWindowStatus::Ok, "ok"),
        (RateLimitWindowStatus::Warning, "warning"),
        (RateLimitWindowStatus::Limited, "limited"),
        (RateLimitWindowStatus::Restricted, "restricted"),
        (RateLimitWindowStatus::Stale, "stale"),
        (RateLimitWindowStatus::Expired, "expired"),
        (RateLimitWindowStatus::Unknown, "unknown"),
    ];
    for (variant, expected) in window_statuses {
        let wire = serde_json::to_value(variant).expect("serialize status");
        assert_eq!(wire, json!(expected));
        let parsed: RateLimitWindowStatus = serde_json::from_value(wire).expect("parse status");
        assert_eq!(parsed, variant);
    }
    assert!(serde_json::from_value::<RateLimitWindowStatus>(json!("exhausted")).is_err());

    let observation_sources = [
        (RateLimitObservationSource::OfficialCli, "official_cli"),
        (
            RateLimitObservationSource::RateLimitHeader,
            "rate_limit_header",
        ),
        (RateLimitObservationSource::Synthetic, "synthetic"),
        (
            RateLimitObservationSource::LegacyUnverified,
            "legacy_unverified",
        ),
    ];
    for (variant, expected) in observation_sources {
        let wire = serde_json::to_value(variant).expect("serialize source");
        assert_eq!(wire, json!(expected));
        let parsed: RateLimitObservationSource =
            serde_json::from_value(wire).expect("parse source");
        assert_eq!(parsed, variant);
    }
    assert!(serde_json::from_value::<RateLimitObservationSource>(json!("scraped")).is_err());

    let validities = [
        (UsageValidity::Fresh, "fresh"),
        (UsageValidity::Stale, "stale"),
        (UsageValidity::Expired, "expired"),
        (UsageValidity::Unavailable, "unavailable"),
    ];
    for (variant, expected) in validities {
        let wire = serde_json::to_value(variant).expect("serialize validity");
        assert_eq!(wire, json!(expected));
        let parsed: UsageValidity = serde_json::from_value(wire).expect("parse validity");
        assert_eq!(parsed, variant);
    }
    assert!(serde_json::from_value::<UsageValidity>(json!("cached")).is_err());

    let eligibilities = [
        (HeadroomEligibility::Eligible, "eligible"),
        (HeadroomEligibility::Unknown, "unknown"),
        (HeadroomEligibility::Blocked, "blocked"),
    ];
    for (variant, expected) in eligibilities {
        let wire = serde_json::to_value(variant).expect("serialize eligibility");
        assert_eq!(wire, json!(expected));
        let parsed: HeadroomEligibility = serde_json::from_value(wire).expect("parse eligibility");
        assert_eq!(parsed, variant);
    }
    assert!(serde_json::from_value::<HeadroomEligibility>(json!("preferred")).is_err());

    let states = [
        (HeadroomState::Recommended, "recommended"),
        (HeadroomState::InsufficientData, "insufficient_data"),
        (HeadroomState::Tie, "tie"),
        (HeadroomState::Unavailable, "unavailable"),
    ];
    for (variant, expected) in states {
        let wire = serde_json::to_value(variant).expect("serialize state");
        assert_eq!(wire, json!(expected));
        let parsed: HeadroomState = serde_json::from_value(wire).expect("parse state");
        assert_eq!(parsed, variant);
    }
    assert!(serde_json::from_value::<HeadroomState>(json!("auto_switched")).is_err());

    let reasons = [
        (HeadroomReason::ProviderDisabled, "provider_disabled"),
        (HeadroomReason::NotSubscriptionCli, "not_subscription_cli"),
        (HeadroomReason::NotTracked, "not_tracked"),
        (
            HeadroomReason::AccountSelectionRequired,
            "account_selection_required",
        ),
        (HeadroomReason::AccountUnavailable, "account_unavailable"),
        (HeadroomReason::IdentityUnverified, "identity_unverified"),
        (HeadroomReason::LoginRequired, "login_required"),
        (
            HeadroomReason::AuthGenerationMismatch,
            "auth_generation_mismatch",
        ),
        (
            HeadroomReason::UnverifiedObservationSource,
            "unverified_observation_source",
        ),
        (HeadroomReason::UsageUnavailable, "usage_unavailable"),
        (HeadroomReason::UsageStale, "usage_stale"),
        (HeadroomReason::UsageExpired, "usage_expired"),
        (HeadroomReason::MissingResetTime, "missing_reset_time"),
        (HeadroomReason::MissingMeasuredAt, "missing_measured_at"),
        (HeadroomReason::Exhausted, "exhausted"),
        (HeadroomReason::ModelScopeUnknown, "model_scope_unknown"),
        (HeadroomReason::ManualOnly, "manual_only"),
    ];
    for (variant, expected) in reasons {
        let wire = serde_json::to_value(variant).expect("serialize reason");
        assert_eq!(wire, json!(expected));
        let parsed: HeadroomReason = serde_json::from_value(wire).expect("parse reason");
        assert_eq!(parsed, variant);
    }
    assert!(serde_json::from_value::<HeadroomReason>(json!("unknown_reason")).is_err());

    assert_eq!(
        serde_json::to_value(HeadroomQueryMode::NewTask).expect("new_task"),
        json!("new_task")
    );
    assert!(serde_json::from_value::<HeadroomQueryMode>(json!("failover")).is_err());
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
fn candidate_validation_enforces_reason_reset_time_and_auth_generation_rules() {
    let eligible_with_reason = ProviderHeadroomCandidate {
        provider: "codex".to_string(),
        eligibility: HeadroomEligibility::Eligible,
        reason: Some(HeadroomReason::ManualOnly),
        limiting_window_id: Some("weekly".to_string()),
        limiting_remaining_percent: Some(60.0),
        limiting_resets_at: Some("2026-12-25T09:00:00Z".to_string()),
        limiting_used_percent_at: Some("2026-12-22T09:59:45Z".to_string()),
        earliest_resets_at: Some("2026-12-22T14:00:00Z".to_string()),
        auth_generation: Some(2),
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
        earliest_resets_at: None,
        auth_generation: None,
        validity: UsageValidity::Unavailable,
    };
    assert_eq!(
        blocked_without_reason.validate(),
        Err(UsageHeadroomValidationError::IneligibleCandidateMissingReason)
    );

    let negative_generation = ProviderHeadroomCandidate {
        provider: "agy".to_string(),
        eligibility: HeadroomEligibility::Blocked,
        reason: Some(HeadroomReason::IdentityUnverified),
        limiting_window_id: None,
        limiting_remaining_percent: None,
        limiting_resets_at: None,
        limiting_used_percent_at: None,
        earliest_resets_at: None,
        auth_generation: Some(-1),
        validity: UsageValidity::Unavailable,
    };
    assert_eq!(
        negative_generation.validate(),
        Err(UsageHeadroomValidationError::InvalidAuthGeneration(
            "authGeneration"
        ))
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
