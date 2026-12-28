#![forbid(unsafe_code)]

use af_desk_db::RateLimitWindowRecord;
use af_protocol::policy::normalize_provider_key;
use af_protocol::review_policy::{
    DEFAULT_ACCOUNT_ID, ReviewCandidate, ReviewCandidateAccessState, ReviewCandidateBillingMode,
    ReviewCandidateProbe, ReviewCandidateRuntimeSignal, ReviewFallbackTrigger, ReviewFloor,
    ReviewPolicy, ReviewPolicyError, ReviewPolicyErrorCode, ReviewQuotaTelemetryState,
    ReviewQuotaWindow, ReviewSlot, ReviewSupportCatalog, RoundSlotAssignment,
    SlotReviewerSelection, SlotReviewerSelectionInput, canonical_account_key,
    catalog_models_equivalent, classify_quota_window_id, parse_quota_window_status,
    select_slot_reviewer_candidate,
};
use chrono::DateTime;
use serde_json::Value;

#[derive(Debug, Clone, Default)]
struct ReviewUnitQuotaHint {
    provider: String,
    usable: Option<bool>,
    logged_in: Option<bool>,
    credential: Option<String>,
    telemetry: ReviewQuotaTelemetryState,
}

#[derive(Debug, Clone, Default)]
struct ReviewCandidateLiveOverride {
    provider: String,
    account_id: String,
    model: Option<String>,
    access: Option<ReviewCandidateAccessState>,
    billing_mode: Option<ReviewCandidateBillingMode>,
    telemetry: Option<ReviewQuotaTelemetryState>,
    signal: Option<ReviewCandidateRuntimeSignal>,
    resolved_model: Option<String>,
}

struct DbReviewSlotSelectionInput<'a> {
    policy: &'a ReviewPolicy,
    slot_id: &'a str,
    floor: ReviewFloor,
    min_approvals: u8,
    catalog: &'a ReviewSupportCatalog,
    accounts: &'a [Value],
    unit_hints: &'a [ReviewUnitQuotaHint],
    live_overrides: &'a [ReviewCandidateLiveOverride],
    db_windows: &'a [RateLimitWindowRecord],
    attempted_candidates: &'a [ReviewCandidate],
    other_slot_assignments: &'a [RoundSlotAssignment],
    trigger: ReviewFallbackTrigger,
    now_ms: i64,
    max_cache_age_ms: i64,
}

fn parse_rfc3339_millis(raw: Option<&str>) -> (Option<i64>, Option<String>, bool) {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, None, false);
    };
    match DateTime::parse_from_rfc3339(trimmed) {
        Ok(dt) => (
            Some(dt.timestamp_millis()),
            Some(trimmed.to_string()),
            false,
        ),
        Err(_) => (None, Some(trimmed.to_string()), true),
    }
}

fn convert_db_rate_limit_window(record: &RateLimitWindowRecord) -> ReviewQuotaWindow {
    let provider = normalize_provider_key(&record.provider);
    let (kind, model_scope) = classify_quota_window_id(&record.window_id, None);
    let status = parse_quota_window_status(&record.status);
    let (resets_at_ms, resets_at_raw, resets_at_invalid) =
        parse_rfc3339_millis(record.resets_at.as_deref());
    let (observed_at_ms, _, _) = parse_rfc3339_millis(Some(record.observed_at.as_str()));

    ReviewQuotaWindow {
        provider,
        account_id: record.account_id.trim().to_string(),
        window_id: record.window_id.trim().to_string(),
        kind,
        model_scope,
        status,
        resets_at_ms,
        resets_at_raw,
        resets_at_invalid,
        observed_at_ms,
        stale: record.stale,
    }
}

fn convert_db_rate_limit_windows(records: &[RateLimitWindowRecord]) -> Vec<ReviewQuotaWindow> {
    records.iter().map(convert_db_rate_limit_window).collect()
}

fn find_db_account<'a>(
    accounts: &'a [Value],
    provider: &str,
    account_id: &str,
) -> Option<&'a Value> {
    let target_key = canonical_account_key(provider, account_id);
    accounts.iter().find(|acc| {
        let Some(acc_provider) = acc
            .get("providerKind")
            .or_else(|| acc.get("provider"))
            .and_then(Value::as_str)
        else {
            return false;
        };
        let Some(acc_id) = acc.get("id").and_then(Value::as_str) else {
            return false;
        };
        canonical_account_key(acc_provider, acc_id) == target_key
    })
}

fn is_archived_field(val: Option<&Value>) -> bool {
    match val {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Bool(b)) => *b,
        Some(_) => true,
    }
}

fn is_db_account_inactive(acc: &Value) -> bool {
    let disabled = acc.get("enabled").and_then(Value::as_bool) == Some(false);
    let archived =
        is_archived_field(acc.get("archivedAt")) || is_archived_field(acc.get("archived_at"));
    disabled || archived
}

fn resolve_candidate_billing_mode(
    accounts: &[Value],
    provider: &str,
    account_id: &str,
    unit_credential: Option<&str>,
) -> ReviewCandidateBillingMode {
    if let Some(acc) = find_db_account(accounts, provider, account_id) {
        return acc
            .get("authMode")
            .or_else(|| acc.get("auth_mode"))
            .and_then(Value::as_str)
            .map(ReviewCandidateBillingMode::from_auth_mode)
            .unwrap_or(ReviewCandidateBillingMode::Unknown);
    }

    if canonical_account_key(provider, account_id).1 == DEFAULT_ACCOUNT_ID {
        return unit_credential
            .map(ReviewCandidateBillingMode::from_auth_mode)
            .unwrap_or(ReviewCandidateBillingMode::Unknown);
    }

    ReviewCandidateBillingMode::Unknown
}

fn resolve_candidate_access_state(
    accounts: &[Value],
    provider: &str,
    account_id: &str,
    unit_usable: Option<bool>,
    unit_logged_in: Option<bool>,
) -> ReviewCandidateAccessState {
    if let Some(acc) = find_db_account(accounts, provider, account_id) {
        if is_db_account_inactive(acc) {
            return ReviewCandidateAccessState::Revoked;
        }
        if unit_logged_in == Some(false) {
            return ReviewCandidateAccessState::Revoked;
        }
        if unit_usable == Some(false) {
            return ReviewCandidateAccessState::Unknown;
        }
        if unit_logged_in == Some(true) || unit_usable == Some(true) {
            return ReviewCandidateAccessState::Active;
        }
        return ReviewCandidateAccessState::Unknown;
    }

    if canonical_account_key(provider, account_id).1 == DEFAULT_ACCOUNT_ID {
        if unit_logged_in == Some(false) {
            return ReviewCandidateAccessState::Revoked;
        }
        if unit_logged_in == Some(true) && unit_usable != Some(false) {
            return ReviewCandidateAccessState::Active;
        }
    }

    ReviewCandidateAccessState::Unknown
}

fn find_unit_hint<'a>(
    unit_hints: &'a [ReviewUnitQuotaHint],
    provider: &str,
) -> Option<&'a ReviewUnitQuotaHint> {
    let norm = normalize_provider_key(provider);
    unit_hints
        .iter()
        .find(|hint| normalize_provider_key(&hint.provider) == norm)
}

fn find_live_override<'a>(
    overrides: &'a [ReviewCandidateLiveOverride],
    candidate: &ReviewCandidate,
    catalog: &ReviewSupportCatalog,
) -> Option<&'a ReviewCandidateLiveOverride> {
    let target_key = canonical_account_key(&candidate.provider, &candidate.account_id);
    let cand_model = candidate
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut alias_match: Option<&'a ReviewCandidateLiveOverride> = None;
    let mut account_fallback: Option<&'a ReviewCandidateLiveOverride> = None;
    for ov in overrides {
        if canonical_account_key(&ov.provider, &ov.account_id) != target_key {
            continue;
        }
        let ov_model = ov.model.as_deref().map(str::trim).filter(|s| !s.is_empty());
        match (cand_model, ov_model) {
            (Some(cm), Some(om)) if cm.eq_ignore_ascii_case(om) => return Some(ov),
            (Some(cm), Some(om))
                if catalog_models_equivalent(catalog, &candidate.provider, cm, om) =>
            {
                if alias_match.is_none() {
                    alias_match = Some(ov);
                }
            }
            (_, None) if account_fallback.is_none() => {
                account_fallback = Some(ov);
            }
            _ => {}
        }
    }
    alias_match.or(account_fallback)
}

fn build_probe_for_candidate(
    candidate: &ReviewCandidate,
    catalog: &ReviewSupportCatalog,
    accounts: &[Value],
    unit_hints: &[ReviewUnitQuotaHint],
    live_overrides: &[ReviewCandidateLiveOverride],
) -> ReviewCandidateProbe {
    let provider = normalize_provider_key(&candidate.provider);
    let account_id = candidate.account_id.trim().to_string();
    let hint = find_unit_hint(unit_hints, &provider);
    let live = find_live_override(live_overrides, candidate, catalog);
    let db_account = find_db_account(accounts, &provider, &account_id);
    let db_inactive = db_account.is_some_and(is_db_account_inactive);

    let db_billing = resolve_candidate_billing_mode(
        accounts,
        &provider,
        &account_id,
        hint.and_then(|h| h.credential.as_deref()),
    );
    let billing_mode = if db_billing != ReviewCandidateBillingMode::Unknown {
        db_billing
    } else {
        live.and_then(|o| o.billing_mode)
            .unwrap_or(ReviewCandidateBillingMode::Unknown)
    };

    let base_access = resolve_candidate_access_state(
        accounts,
        &provider,
        &account_id,
        hint.and_then(|h| h.usable),
        hint.and_then(|h| h.logged_in),
    );
    let access = if db_inactive {
        ReviewCandidateAccessState::Revoked
    } else {
        live.and_then(|o| o.access).unwrap_or(base_access)
    };

    let telemetry = live
        .and_then(|o| o.telemetry)
        .or_else(|| hint.map(|h| h.telemetry))
        .unwrap_or(ReviewQuotaTelemetryState::Supported);

    let signal = live
        .and_then(|o| o.signal.clone())
        .unwrap_or(ReviewCandidateRuntimeSignal::Ok);

    let resolved_model = live.and_then(|o| o.resolved_model.clone());

    ReviewCandidateProbe {
        provider,
        account_id,
        model: candidate.model.clone(),
        access,
        billing_mode,
        telemetry,
        signal,
        resolved_model,
    }
}

fn build_slot_candidate_probes(
    slot: &ReviewSlot,
    catalog: &ReviewSupportCatalog,
    accounts: &[Value],
    unit_hints: &[ReviewUnitQuotaHint],
    live_overrides: &[ReviewCandidateLiveOverride],
) -> Vec<ReviewCandidateProbe> {
    let mut probes = Vec::with_capacity(1 + slot.backups.len());
    probes.push(build_probe_for_candidate(
        &slot.primary,
        catalog,
        accounts,
        unit_hints,
        live_overrides,
    ));
    for backup in &slot.backups {
        probes.push(build_probe_for_candidate(
            backup,
            catalog,
            accounts,
            unit_hints,
            live_overrides,
        ));
    }
    probes
}

fn select_review_slot_candidate_from_db(
    input: &DbReviewSlotSelectionInput<'_>,
) -> Result<SlotReviewerSelection, ReviewPolicyError> {
    let target_slot_id = input.slot_id.trim();
    let Some(slot) = input
        .policy
        .slots
        .iter()
        .find(|s| s.id.trim() == target_slot_id)
    else {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidSlotId,
            format!("Review slot '{target_slot_id}' not found in policy"),
        ));
    };

    let windows = convert_db_rate_limit_windows(input.db_windows);
    let probes = build_slot_candidate_probes(
        slot,
        input.catalog,
        input.accounts,
        input.unit_hints,
        input.live_overrides,
    );

    Ok(select_slot_reviewer_candidate(
        &SlotReviewerSelectionInput {
            slot,
            floor: input.floor,
            min_approvals: input.min_approvals,
            total_policy_slots: input.policy.slots.len(),
            catalog: input.catalog,
            probes: &probes,
            windows: &windows,
            attempted_candidates: input.attempted_candidates,
            other_slot_assignments: input.other_slot_assignments,
            trigger: input.trigger.clone(),
            now_ms: input.now_ms,
            max_cache_age_ms: input.max_cache_age_ms,
        },
    ))
}

mod tests {
    use super::*;
    use af_desk_db::settings::{AccountFailoverSettingsData, ProviderAccountFailoverPolicy};
    use af_desk_db::{DeskDb, RecordRateLimitWindowInput};
    use af_desk_server::account_failover::{
        BackupSelectionOutcome, BackupSelectionRequest, BotFailoverGateQuery,
        is_account_rate_limited, is_bot_failover_candidate_allowed, select_next_backup_account,
    };
    use af_desk_server::capability::{ProbeCtx, snapshot_value};
    use af_protocol::review_policy::{
        BackupSkipReason, DEFAULT_QUOTA_CACHE_MAX_AGE_MS, ReviewModelSupport,
        ReviewProviderSupport, ReviewQuotaHoldReason, SlotReviewerDecision,
    };
    use chrono::{TimeZone, Utc};
    use serde_json::json;

    fn iso(ms: i64) -> String {
        DateTime::<Utc>::from_timestamp_millis(ms)
            .unwrap_or_else(|| Utc.timestamp_millis_opt(0).unwrap())
            .to_rfc3339()
    }

    fn catalog_all() -> ReviewSupportCatalog {
        ReviewSupportCatalog {
            providers: vec![
                ReviewProviderSupport {
                    provider: "claude".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec![
                        "acc-c1".to_string(),
                        "acc-c2".to_string(),
                        "acc-desk-only".to_string(),
                        "acc-c-api".to_string(),
                    ],
                    models: vec![
                        ReviewModelSupport {
                            id: "claude-opus-5-5".to_string(),
                            resolved_id: Some("claude-opus-5-5-202612".to_string()),
                            efforts: Some(vec!["medium".to_string(), "high".to_string()]),
                        },
                        ReviewModelSupport {
                            id: "claude-sonnet-4-6".to_string(),
                            resolved_id: None,
                            efforts: Some(vec!["medium".to_string(), "high".to_string()]),
                        },
                    ],
                    enforce_model_catalog: true,
                },
                ReviewProviderSupport {
                    provider: "codex".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec![
                        "acc-x1".to_string(),
                        "acc-x2".to_string(),
                        "acc-x-api".to_string(),
                    ],
                    models: vec![ReviewModelSupport {
                        id: "gpt-6-3-astra".to_string(),
                        resolved_id: None,
                        efforts: Some(vec!["medium".to_string(), "high".to_string()]),
                    }],
                    enforce_model_catalog: true,
                },
                ReviewProviderSupport {
                    provider: "agy".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec!["acc-g1".to_string()],
                    models: vec![ReviewModelSupport {
                        id: "gemini-4-neon".to_string(),
                        resolved_id: None,
                        efforts: Some(vec!["high".to_string()]),
                    }],
                    enforce_model_catalog: true,
                },
            ],
            allow_agy_review: true,
            runner_parallel_cap: 3,
        }
    }

    fn default_unit_hints() -> Vec<ReviewUnitQuotaHint> {
        vec![
            ReviewUnitQuotaHint {
                provider: "claude".to_string(),
                usable: Some(true),
                logged_in: Some(true),
                credential: Some("host_session".to_string()),
                telemetry: ReviewQuotaTelemetryState::Supported,
            },
            ReviewUnitQuotaHint {
                provider: "codex".to_string(),
                usable: Some(true),
                logged_in: Some(true),
                credential: Some("seeded_login".to_string()),
                telemetry: ReviewQuotaTelemetryState::Supported,
            },
            ReviewUnitQuotaHint {
                provider: "agy".to_string(),
                usable: Some(true),
                logged_in: Some(true),
                credential: Some("host_session".to_string()),
                telemetry: ReviewQuotaTelemetryState::Supported,
            },
        ]
    }

    fn seed_accounts(db: &DeskDb) -> Vec<Value> {
        let entries = [
            ("acc-c1", "claude", "Claude 1", "subscription_cli"),
            ("acc-c2", "claude", "Claude 2", "subscription_cli"),
            ("acc-desk-only", "claude", "Desk Backup", "subscription_cli"),
            ("acc-c-api", "claude", "Claude Paid API", "api_key"),
            ("acc-x1", "codex", "Codex 1", "subscription_cli"),
            ("acc-x2", "codex", "Codex 2", "subscription_cli"),
            ("acc-x-api", "codex", "Codex Paid API", "api_key"),
            ("acc-g1", "agy", "Agy 1", "subscription_cli"),
        ];
        for (id, provider_kind, label, auth_mode) in entries {
            db.create_provider_account(&json!({
                "id": id,
                "providerKind": provider_kind,
                "label": label,
                "authMode": auth_mode,
                "enabled": true,
                "profileIsolation": if auth_mode == "api_key" { "host_default" } else { "isolated_dir" },
                "profileDir": if auth_mode == "api_key" { Value::Null } else { json!(format!("profiles/{id}")) },
                "vaultSecretRef": if auth_mode == "api_key" { json!(format!("vault:{id}")) } else { Value::Null }
            }))
            .expect("seed account");
        }
        db.list_provider_accounts().expect("list accounts")
    }

    #[test]
    fn review_quota_never_repurposes_desk_turn_failover_authority() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        let accounts = seed_accounts(&db);
        let now_ms = 1_765_000_000_000i64;
        let reset_ms = now_ms + 3_600_000;

        db.upsert_rate_limit_window(RecordRateLimitWindowInput {
            account_id: "acc-c1".to_string(),
            provider: "claude".to_string(),
            window_id: "weekly-opus".to_string(),
            status: "limited".to_string(),
            used_percent: Some(100.0),
            resets_at: Some(iso(reset_ms)),
            window_minutes: None,
            observed_at: Some(iso(now_ms - 1_000)),
            session_id: None,
        })
        .expect("upsert opus window");

        let windows = vec![RateLimitWindowRecord {
            account_id: "acc-c1".to_string(),
            account_label: Some("Claude 1".to_string()),
            provider: "claude".to_string(),
            window_id: "weekly-opus".to_string(),
            label: "Weekly (Opus)".to_string(),
            status: "limited".to_string(),
            used_percent: Some(100.0),
            used_percent_at: Some(iso(now_ms - 1_000)),
            resets_at: Some(iso(reset_ms)),
            window_minutes: None,
            observed_at: iso(now_ms - 1_000),
            stale: false,
            session_id: None,
        }];

        let desk_settings = AccountFailoverSettingsData::with_policy(
            "claude",
            ProviderAccountFailoverPolicy {
                auto_switch_on_limit: true,
                backup_account_ids: vec!["acc-desk-only".to_string()],
                auto_downgrade_model_on_limit: true,
                fallback_models: vec!["claude-sonnet-4-6".to_string()],
                ..ProviderAccountFailoverPolicy::default()
            },
        );

        let desk_backup = select_next_backup_account(&BackupSelectionRequest {
            provider: "claude",
            provider_capabilities:
                af_desk_server::account_failover::provider_account_capabilities_for("claude"),
            settings: &desk_settings,
            accounts: &accounts,
            windows: &windows,
            current_account_id: Some("acc-c1"),
            attempted_account_ids: &[],
            now_ms,
            class_b_disabled: false,
        });
        assert!(
            matches!(desk_backup, BackupSelectionOutcome::OptInDisabled),
            "Desk turn failover is unconditionally disabled: {desk_backup:?}"
        );

        assert!(
            !is_bot_failover_candidate_allowed(&BotFailoverGateQuery {
                settings: &desk_settings,
                provider_capabilities:
                    af_desk_server::account_failover::provider_account_capabilities_for("claude"),
                from_provider: "claude",
                from_account_id: Some("acc-c1"),
                effective_from_account_id: Some("acc-c1"),
                candidate_provider: "claude",
                candidate_account_id: Some("acc-desk-only"),
                candidate_auth_mode: Some("subscription_cli"),
                candidate_enabled: true,
                candidate_verification_state: Some("verified"),
                candidate_isolation_status: Some("isolated_verified"),
                candidate_failure_class: None,
                attempted_account_ids: &[],
                attempted_subscription_providers: &[],
                class_b_disabled: false,
            }),
            "Desk turn failover gate must unconditionally block auto-rotation"
        );

        let policy_without_backups = ReviewPolicy {
            revision: Some("rev-1".to_string()),
            parallel: true,
            max_rounds: 3,
            slots: vec![ReviewSlot {
                id: "slot-a".to_string(),
                primary: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![],
            }],
        };

        let review_sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
            policy: &policy_without_backups,
            slot_id: "slot-a",
            floor: ReviewFloor::Single,
            min_approvals: 1,
            catalog: &catalog_all(),
            accounts: &accounts,
            unit_hints: &default_unit_hints(),
            live_overrides: &[],
            db_windows: &windows,
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        })
        .expect("select");

        assert_eq!(
            review_sel.decision,
            SlotReviewerDecision::Hold {
                reason: ReviewQuotaHoldReason::AllCandidatesExhausted
            }
        );
        let ev = review_sel.recheck_evidence.expect("evidence");
        assert_eq!(ev.earliest_recheck_at_ms, Some(reset_ms));
        assert!(!ev.recheck_confirms_availability);

        let policy_with_explicit_backup = ReviewPolicy {
            revision: Some("rev-2".to_string()),
            parallel: true,
            max_rounds: 3,
            slots: vec![ReviewSlot {
                id: "slot-a".to_string(),
                primary: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![
                    ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c-api".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                    ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c2".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                ],
            }],
        };

        let explicit_sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
            policy: &policy_with_explicit_backup,
            slot_id: "slot-a",
            floor: ReviewFloor::Single,
            min_approvals: 1,
            catalog: &catalog_all(),
            accounts: &accounts,
            unit_hints: &default_unit_hints(),
            live_overrides: &[],
            db_windows: &windows,
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        })
        .expect("select explicit");

        assert_eq!(
            explicit_sel.skipped_backups[0].reason,
            BackupSkipReason::UnauthorizedPaidSwitch
        );
        assert_eq!(
            explicit_sel.decision,
            SlotReviewerDecision::UseBackup {
                backup_index: 1,
                candidate: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c2".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
            }
        );
    }

    #[test]
    fn db_expired_stale_and_missing_reset_windows_hold_unlike_desk_failover() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        let accounts = seed_accounts(&db);
        let now_ms = 1_765_000_000_000i64;

        let expired_at_exact_reset = RateLimitWindowRecord {
            account_id: "acc-c1".to_string(),
            account_label: Some("Claude 1".to_string()),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            label: "5-hour window".to_string(),
            status: "expired".to_string(),
            used_percent: Some(100.0),
            used_percent_at: Some(iso(now_ms - 5_000)),
            resets_at: Some(iso(now_ms)),
            window_minutes: None,
            observed_at: iso(now_ms - 5_000),
            stale: true,
            session_id: None,
        };
        assert!(
            !is_account_rate_limited(
                std::slice::from_ref(&expired_at_exact_reset),
                "claude",
                Some("acc-c1"),
                now_ms
            ),
            "Desk account_failover treats expired/stale window as not limited"
        );

        let policy = ReviewPolicy {
            revision: Some("rev-3".to_string()),
            parallel: true,
            max_rounds: 3,
            slots: vec![
                ReviewSlot {
                    id: "slot-a".to_string(),
                    primary: ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c1".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                    backups: vec![ReviewCandidate {
                        provider: "agy".to_string(),
                        account_id: "acc-g1".to_string(),
                        model: Some("gemini-4-neon".to_string()),
                        effort: Some("high".to_string()),
                    }],
                },
                ReviewSlot {
                    id: "slot-b".to_string(),
                    primary: ReviewCandidate {
                        provider: "codex".to_string(),
                        account_id: "acc-x1".to_string(),
                        model: Some("gpt-6-3-astra".to_string()),
                        effort: Some("high".to_string()),
                    },
                    backups: vec![],
                },
            ],
        };

        let expired_sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
            policy: &policy,
            slot_id: "slot-a",
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            catalog: &catalog_all(),
            accounts: &accounts,
            unit_hints: &default_unit_hints(),
            live_overrides: &[],
            db_windows: &[expired_at_exact_reset],
            attempted_candidates: &[],
            other_slot_assignments: &[RoundSlotAssignment {
                slot_id: "slot-b".to_string(),
                provider: "codex".to_string(),
                account_id: "acc-x1".to_string(),
            }],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        })
        .expect("select expired");
        assert_eq!(
            expired_sel.decision,
            SlotReviewerDecision::Hold {
                reason: ReviewQuotaHoldReason::ResetRecheckRequired
            }
        );
        assert!(expired_sel.skipped_backups.is_empty());

        let missing_reset_5h = RateLimitWindowRecord {
            account_id: "acc-c1".to_string(),
            account_label: Some("Claude 1".to_string()),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            label: "5-hour window".to_string(),
            status: "limited".to_string(),
            used_percent: Some(100.0),
            used_percent_at: Some(iso(now_ms - 1_000)),
            resets_at: None,
            window_minutes: None,
            observed_at: iso(now_ms - 1_000),
            stale: false,
            session_id: None,
        };
        assert!(
            !is_account_rate_limited(
                std::slice::from_ref(&missing_reset_5h),
                "claude",
                Some("acc-c1"),
                now_ms
            ),
            "Desk account_failover ignores 5h limited window without resets_at"
        );

        let missing_sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
            policy: &policy,
            slot_id: "slot-a",
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            catalog: &catalog_all(),
            accounts: &accounts,
            unit_hints: &default_unit_hints(),
            live_overrides: &[],
            db_windows: &[missing_reset_5h],
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        })
        .expect("select missing reset");
        assert_eq!(
            missing_sel.decision,
            SlotReviewerDecision::Hold {
                reason: ReviewQuotaHoldReason::MissingResetTime
            }
        );

        let signal_429_sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
            policy: &policy,
            slot_id: "slot-a",
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            catalog: &catalog_all(),
            accounts: &accounts,
            unit_hints: &default_unit_hints(),
            live_overrides: &[ReviewCandidateLiveOverride {
                provider: "claude".to_string(),
                account_id: "acc-c1".to_string(),
                model: None,
                access: Some(ReviewCandidateAccessState::Active),
                billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                telemetry: None,
                signal: Some(ReviewCandidateRuntimeSignal::RateLimited429 {
                    retry_after_ms: Some(now_ms + 15_000),
                }),
                resolved_model: None,
            }],
            db_windows: &[],
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        })
        .expect("select 429");
        assert_eq!(
            signal_429_sel.decision,
            SlotReviewerDecision::Hold {
                reason: ReviewQuotaHoldReason::RateLimited429
            }
        );
        assert_eq!(
            signal_429_sel
                .recheck_evidence
                .expect("429 evidence")
                .earliest_recheck_at_ms,
            Some(now_ms + 15_000)
        );
    }

    #[test]
    fn af_parallel_review_capability_remains_disabled() {
        let snap = snapshot_value(&ProbeCtx::default());
        assert_eq!(
            snap["items"]["af.parallel_review"],
            json!({ "state": "unavailable", "reason": "disabled" }),
            "af.parallel_review must remain disabled during RP2: {snap}"
        );
    }

    #[test]
    fn default_provider_prefixed_account_id_canonicalizes_for_override_and_inactive_db() {
        let now_ms = 1_765_000_000_000i64;
        let mut catalog = catalog_all();
        for p in &mut catalog.providers {
            p.allowed_accounts.push("default".to_string());
        }

        let accounts = vec![json!({
            "id": "default:agy",
            "providerKind": "agy",
            "label": "Default Agy",
            "authMode": "subscription_cli",
            "enabled": false
        })];

        assert_eq!(
            resolve_candidate_billing_mode(&[], "claude", "default:claude", Some("host_session")),
            ReviewCandidateBillingMode::Subscription
        );
        assert_eq!(
            resolve_candidate_access_state(&[], "claude", "default:claude", Some(true), Some(true)),
            ReviewCandidateAccessState::Active
        );
        assert_eq!(
            resolve_candidate_access_state(&accounts, "agy", "default", Some(true), Some(true)),
            ReviewCandidateAccessState::Revoked
        );

        let claude_default_policy = ReviewPolicy {
            revision: Some("rev-def-1".to_string()),
            parallel: false,
            max_rounds: 2,
            slots: vec![ReviewSlot {
                id: "slot-default-claude".to_string(),
                primary: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "default".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![ReviewCandidate {
                    provider: "codex".to_string(),
                    account_id: "default".to_string(),
                    model: Some("gpt-6-3-astra".to_string()),
                    effort: Some("high".to_string()),
                }],
            }],
        };

        let override_sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
            policy: &claude_default_policy,
            slot_id: "slot-default-claude",
            floor: ReviewFloor::Single,
            min_approvals: 1,
            catalog: &catalog,
            accounts: &[],
            unit_hints: &default_unit_hints(),
            live_overrides: &[ReviewCandidateLiveOverride {
                provider: "claude".to_string(),
                account_id: "default:claude".to_string(),
                model: None,
                access: Some(ReviewCandidateAccessState::Active),
                billing_mode: None,
                telemetry: None,
                signal: Some(ReviewCandidateRuntimeSignal::RateLimited429 {
                    retry_after_ms: Some(now_ms + 10_000),
                }),
                resolved_model: None,
            }],
            db_windows: &[],
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        })
        .expect("select default claude override");
        assert_eq!(
            override_sel.decision,
            SlotReviewerDecision::Hold {
                reason: ReviewQuotaHoldReason::RateLimited429
            }
        );

        let agy_default_policy = ReviewPolicy {
            revision: Some("rev-def-2".to_string()),
            parallel: false,
            max_rounds: 2,
            slots: vec![ReviewSlot {
                id: "slot-default-agy".to_string(),
                primary: ReviewCandidate {
                    provider: "agy".to_string(),
                    account_id: "default".to_string(),
                    model: Some("gemini-4-neon".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![ReviewCandidate {
                    provider: "codex".to_string(),
                    account_id: "default".to_string(),
                    model: Some("gpt-6-3-astra".to_string()),
                    effort: Some("high".to_string()),
                }],
            }],
        };

        let agy_sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
            policy: &agy_default_policy,
            slot_id: "slot-default-agy",
            floor: ReviewFloor::Single,
            min_approvals: 1,
            catalog: &catalog,
            accounts: &accounts,
            unit_hints: &default_unit_hints(),
            live_overrides: &[ReviewCandidateLiveOverride {
                provider: "agy".to_string(),
                account_id: "default".to_string(),
                model: None,
                access: Some(ReviewCandidateAccessState::Active),
                billing_mode: None,
                telemetry: None,
                signal: None,
                resolved_model: None,
            }],
            db_windows: &[],
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        })
        .expect("select inactive default agy");
        assert_eq!(
            agy_sel.decision,
            SlotReviewerDecision::UseBackup {
                backup_index: 0,
                candidate: ReviewCandidate {
                    provider: "codex".to_string(),
                    account_id: "default".to_string(),
                    model: Some("gpt-6-3-astra".to_string()),
                    effort: Some("high".to_string()),
                },
            }
        );
    }

    #[test]
    fn inactive_db_account_preserves_billing_mode_for_entitlement_fallback_and_blocks_spoofing() {
        let now_ms = 1_765_000_000_000i64;
        let accounts = vec![
            json!({
                "id": "acc-c1",
                "providerKind": "claude",
                "label": "Claude 1 Disabled",
                "authMode": "subscription_cli",
                "enabled": false
            }),
            json!({
                "id": "acc-c-api",
                "providerKind": "claude",
                "label": "Claude API Disabled",
                "authMode": "api_key",
                "enabled": false
            }),
            json!({
                "id": "acc-c2",
                "providerKind": "claude",
                "label": "Claude 2 Active",
                "authMode": "subscription_cli",
                "enabled": true
            }),
        ];

        assert_eq!(
            resolve_candidate_billing_mode(&accounts, "claude", "acc-c1", None),
            ReviewCandidateBillingMode::Subscription
        );
        assert_eq!(
            resolve_candidate_billing_mode(&accounts, "claude", "acc-c-api", None),
            ReviewCandidateBillingMode::PaidApi
        );

        let policy = ReviewPolicy {
            revision: Some("rev-inact-1".to_string()),
            parallel: false,
            max_rounds: 2,
            slots: vec![ReviewSlot {
                id: "slot-a".to_string(),
                primary: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![
                    ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c-api".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                    ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c2".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                ],
            }],
        };

        let sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
            policy: &policy,
            slot_id: "slot-a",
            floor: ReviewFloor::Single,
            min_approvals: 1,
            catalog: &catalog_all(),
            accounts: &accounts,
            unit_hints: &default_unit_hints(),
            live_overrides: &[ReviewCandidateLiveOverride {
                provider: "claude".to_string(),
                account_id: "acc-c-api".to_string(),
                model: None,
                access: Some(ReviewCandidateAccessState::Active),
                billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                telemetry: None,
                signal: None,
                resolved_model: None,
            }],
            db_windows: &[],
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        })
        .expect("select after inactive primary");

        assert_eq!(
            sel.skipped_backups[0].reason,
            BackupSkipReason::UnauthorizedPaidSwitch
        );
        assert_eq!(
            sel.decision,
            SlotReviewerDecision::UseBackup {
                backup_index: 1,
                candidate: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c2".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
            }
        );
    }

    #[test]
    fn unit_unusable_prevents_active_and_archived_at_variants_are_consistent() {
        let accounts = vec![
            json!({
                "id": "acc-c1",
                "providerKind": "claude",
                "authMode": "subscription_cli",
                "enabled": true,
                "archivedAt": "   "
            }),
            json!({
                "id": "acc-c2",
                "providerKind": "claude",
                "authMode": "subscription_cli",
                "enabled": true,
                "archived_at": "2026-12-13T00:00:00Z"
            }),
        ];

        assert_eq!(
            resolve_candidate_access_state(&accounts, "claude", "acc-c1", Some(true), Some(true)),
            ReviewCandidateAccessState::Active
        );
        assert_eq!(
            resolve_candidate_access_state(&accounts, "claude", "acc-c1", Some(false), Some(true)),
            ReviewCandidateAccessState::Unknown
        );
        assert_eq!(
            resolve_candidate_access_state(&accounts, "claude", "acc-c2", Some(true), Some(true)),
            ReviewCandidateAccessState::Revoked
        );
    }

    #[test]
    fn live_override_and_db_windows_match_catalog_model_aliases_bidirectionally() {
        let now_ms = 1_760_000_000_000i64;
        let catalog = catalog_all();
        let accounts = vec![
            json!({
                "id": "acc-c1",
                "providerKind": "claude",
                "authMode": "subscription_cli",
                "enabled": true
            }),
            json!({
                "id": "acc-c2",
                "providerKind": "claude",
                "authMode": "subscription_cli",
                "enabled": true
            }),
        ];

        for (cand_model, ov_model) in [
            ("claude-opus-5-5", "claude-opus-5-5-202612"),
            ("claude-opus-5-5-202612", "claude-opus-5-5"),
            ("claude-opus-5-5", "CLAUDE-OPUS-5-5-202612"),
            ("claude-opus-5-5-202612", "CLAUDE-OPUS-5-5"),
        ] {
            let policy = ReviewPolicy {
                revision: Some("rev-alias-override".to_string()),
                parallel: false,
                max_rounds: 2,
                slots: vec![ReviewSlot {
                    id: "slot-a".to_string(),
                    primary: ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c1".to_string(),
                        model: Some(cand_model.to_string()),
                        effort: Some("high".to_string()),
                    },
                    backups: vec![ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c2".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    }],
                }],
            };

            let sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
                policy: &policy,
                slot_id: "slot-a",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                catalog: &catalog,
                accounts: &accounts,
                unit_hints: &default_unit_hints(),
                live_overrides: &[ReviewCandidateLiveOverride {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some(ov_model.to_string()),
                    access: None,
                    billing_mode: None,
                    telemetry: None,
                    signal: Some(ReviewCandidateRuntimeSignal::RateLimited429 {
                        retry_after_ms: None,
                    }),
                    resolved_model: None,
                }],
                db_windows: &[],
                attempted_candidates: &[],
                other_slot_assignments: &[],
                trigger: ReviewFallbackTrigger::Initial,
                now_ms,
                max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
            })
            .expect("select with model alias override");

            assert_eq!(
                sel.decision,
                SlotReviewerDecision::Hold {
                    reason: ReviewQuotaHoldReason::RateLimited429,
                },
                "live_override {ov_model} must match candidate {cand_model}"
            );
        }

        let reset_ms = now_ms + 3_600_000;
        for (cand_model, db_window_id) in [
            ("claude-opus-5-5", "model:claude-opus-5-5-202612"),
            ("claude-opus-5-5-202612", "model:claude-opus-5-5"),
        ] {
            let policy = ReviewPolicy {
                revision: Some("rev-alias-db-window".to_string()),
                parallel: false,
                max_rounds: 2,
                slots: vec![ReviewSlot {
                    id: "slot-a".to_string(),
                    primary: ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c1".to_string(),
                        model: Some(cand_model.to_string()),
                        effort: Some("high".to_string()),
                    },
                    backups: vec![ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c2".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    }],
                }],
            };

            let db_window = RateLimitWindowRecord {
                account_id: "acc-c1".to_string(),
                account_label: Some("Claude 1".to_string()),
                provider: "claude".to_string(),
                window_id: db_window_id.to_string(),
                label: "Model scoped".to_string(),
                status: "limited".to_string(),
                used_percent: Some(100.0),
                used_percent_at: Some(iso(now_ms - 1_000)),
                resets_at: Some(iso(reset_ms)),
                window_minutes: None,
                observed_at: iso(now_ms - 1_000),
                stale: false,
                session_id: None,
            };

            let sel = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
                policy: &policy,
                slot_id: "slot-a",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                catalog: &catalog,
                accounts: &accounts,
                unit_hints: &default_unit_hints(),
                live_overrides: &[],
                db_windows: &[db_window],
                attempted_candidates: &[],
                other_slot_assignments: &[],
                trigger: ReviewFallbackTrigger::Initial,
                now_ms,
                max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
            })
            .expect("select with db model alias window");

            assert_eq!(
                sel.decision,
                SlotReviewerDecision::UseBackup {
                    backup_index: 0,
                    candidate: ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c2".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                },
                "db window {db_window_id} must match candidate {cand_model}"
            );
        }

        let policy_resolved = ReviewPolicy {
            revision: Some("rev-alias-contrast".to_string()),
            parallel: false,
            max_rounds: 2,
            slots: vec![ReviewSlot {
                id: "slot-a".to_string(),
                primary: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5-202612".to_string()),
                    effort: Some("high".to_string()),
                },
                backups: vec![ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c2".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                }],
            }],
        };

        let sel_contrast = select_review_slot_candidate_from_db(&DbReviewSlotSelectionInput {
            policy: &policy_resolved,
            slot_id: "slot-a",
            floor: ReviewFloor::Single,
            min_approvals: 1,
            catalog: &catalog,
            accounts: &accounts,
            unit_hints: &default_unit_hints(),
            live_overrides: &[
                ReviewCandidateLiveOverride {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-sonnet-4-6".to_string()),
                    access: None,
                    billing_mode: None,
                    telemetry: None,
                    signal: Some(ReviewCandidateRuntimeSignal::RateLimited429 {
                        retry_after_ms: None,
                    }),
                    resolved_model: None,
                },
                ReviewCandidateLiveOverride {
                    provider: "claude".to_string(),
                    account_id: "acc-c2".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    access: None,
                    billing_mode: None,
                    telemetry: None,
                    signal: Some(ReviewCandidateRuntimeSignal::RateLimited429 {
                        retry_after_ms: None,
                    }),
                    resolved_model: None,
                },
            ],
            db_windows: &[],
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        })
        .expect("select contrast");

        assert_eq!(
            sel_contrast.decision,
            SlotReviewerDecision::UsePrimary {
                candidate: ReviewCandidate {
                    provider: "claude".to_string(),
                    account_id: "acc-c1".to_string(),
                    model: Some("claude-opus-5-5-202612".to_string()),
                    effort: Some("high".to_string()),
                },
            }
        );
    }
}
