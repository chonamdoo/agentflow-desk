use af_desk_db::settings::{AccountFailoverSettingsData, normalize_provider_id};
use af_desk_db::{DeskDb, RateLimitWindowRecord, RecordRateLimitWindowInput};
use chrono::DateTime;
use serde_json::{Value, json};

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const ACCOUNT_LIMIT_FALLBACK_TTL_MS: i64 = 15 * 60 * 1_000;
pub const FAILOVER_TOAST_TITLE: &str = "사용 한도로 백업 계정으로 자동 전환했습니다";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverEndpointMeta {
    pub provider: String,
    pub account_id: Option<String>,
    pub account_label: Option<String>,
    pub model: Option<String>,
}

pub struct FailoverEventInput<'a> {
    pub scope: &'a str,
    pub reason: &'a str,
    pub from: &'a FailoverEndpointMeta,
    pub to: Option<&'a FailoverEndpointMeta>,
    pub resets_at: Option<&'a str>,
    pub target_id: &'a str,
    pub project_id: Option<&'a str>,
}

pub struct BotFailoverGateQuery<'a> {
    pub settings: &'a AccountFailoverSettingsData,
    pub from_provider: &'a str,
    pub from_account_id: Option<&'a str>,
    pub effective_from_account_id: Option<&'a str>,
    pub candidate_provider: &'a str,
    pub candidate_account_id: Option<&'a str>,
    pub candidate_auth_mode: Option<&'a str>,
    pub attempted_account_ids: &'a [String],
    pub attempted_subscription_providers: &'a [String],
    pub class_b_disabled: bool,
}

fn non_empty(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn norm_provider(raw: &str) -> String {
    normalize_provider_id(&raw.to_ascii_lowercase()).to_string()
}

pub fn is_class_b_account_failover_disabled() -> bool {
    std::env::var(CLASS_B_OFF_ENV).is_ok_and(|v| v.trim() == "1")
}

pub fn is_window_unexpired_limited(window: &RateLimitWindowRecord, now_ms: i64) -> bool {
    if !window.status.eq_ignore_ascii_case("limited") || window.stale {
        return false;
    }
    if let Some(raw) = non_empty(window.resets_at.as_deref())
        && let Ok(dt) = DateTime::parse_from_rfc3339(raw)
    {
        return dt.timestamp_millis() > now_ms;
    }
    window.window_id == "account"
        && DateTime::parse_from_rfc3339(window.observed_at.trim()).is_ok_and(|obs| {
            now_ms.saturating_sub(obs.timestamp_millis()) <= ACCOUNT_LIMIT_FALLBACK_TTL_MS
        })
}

pub fn is_account_rate_limited(
    windows: &[RateLimitWindowRecord],
    provider: &str,
    account_id: Option<&str>,
    now_ms: i64,
) -> bool {
    let norm = norm_provider(provider);
    let target = normalized_window_account_id(&norm, account_id);
    windows.iter().any(|w| {
        normalize_provider_id(&w.provider.to_ascii_lowercase()) == norm
            && w.account_id == target
            && is_window_unexpired_limited(w, now_ms)
    })
}

pub fn account_rate_limit_resets_at(
    windows: &[RateLimitWindowRecord],
    provider: &str,
    account_id: Option<&str>,
    now_ms: i64,
) -> Option<String> {
    let norm = norm_provider(provider);
    let target = normalized_window_account_id(&norm, account_id);
    let mut earliest: Option<String> = None;
    for w in windows {
        if normalize_provider_id(&w.provider.to_ascii_lowercase()) == norm
            && w.account_id == target
            && is_window_unexpired_limited(w, now_ms)
        {
            earliest = earliest_rfc3339(earliest.as_deref(), w.resets_at.as_deref());
        }
    }
    earliest
}

pub fn is_bot_failover_candidate_allowed(q: &BotFailoverGateQuery<'_>) -> bool {
    let (norm_from, norm_cand) = (
        norm_provider(q.from_provider),
        norm_provider(q.candidate_provider),
    );
    let cand_id = non_empty(q.candidate_account_id);
    if cand_id.is_some_and(|cid| q.attempted_account_ids.iter().any(|a| a == cid)) {
        return false;
    }
    if norm_from == norm_cand
        && same_account_ref(q.from_account_id, cand_id, q.effective_from_account_id)
    {
        return false;
    }
    let same_provider_hop = norm_from == norm_cand
        || q.attempted_subscription_providers
            .iter()
            .any(|p| normalize_provider_id(&p.to_ascii_lowercase()) == norm_cand);
    if !same_provider_hop || q.candidate_auth_mode == Some("api_key") {
        return true;
    }
    if q.class_b_disabled || !q.settings.is_auto_switch_enabled(&norm_cand) {
        return false;
    }
    q.settings.policy_for(&norm_cand).is_some_and(|policy| {
        cand_id.is_some_and(|cid| policy.backup_account_ids.iter().any(|id| id == cid))
    })
}

pub fn set_account_rate_limit(
    db: &DeskDb,
    provider: &str,
    account_id: Option<&str>,
    resets_at: Option<&str>,
    limited: bool,
    session_id: Option<&str>,
) {
    let norm = norm_provider(provider);
    let _ = db.upsert_rate_limit_window(RecordRateLimitWindowInput {
        account_id: normalized_window_account_id(&norm, account_id),
        provider: norm,
        window_id: "account".to_string(),
        status: if limited { "limited" } else { "ok" }.to_string(),
        used_percent: limited.then_some(100.0),
        resets_at: limited
            .then(|| non_empty(resets_at).map(str::to_string))
            .flatten(),
        observed_at: None,
        session_id: limited.then(|| session_id.map(str::to_string)).flatten(),
    });
}

pub fn extract_reset_hint(resets_at: Option<&str>, message: &str) -> Option<String> {
    non_empty(resets_at)
        .or_else(|| {
            message
                .split_once(" · resets ")
                .and_then(|(_, h)| non_empty(h.lines().next()))
        })
        .map(ToString::to_string)
}

pub fn earliest_rfc3339(a: Option<&str>, b: Option<&str>) -> Option<String> {
    let parse = |raw: Option<&str>| -> Option<(i64, String)> {
        let s = non_empty(raw)?;
        Some((
            DateTime::parse_from_rfc3339(s).ok()?.timestamp_millis(),
            s.to_string(),
        ))
    };
    match (parse(a), parse(b)) {
        (Some((ta, sa)), Some((tb, sb))) => Some(if ta <= tb { sa } else { sb }),
        (Some((_, s)), None) | (None, Some((_, s))) => Some(s),
        (None, None) => non_empty(a)
            .or_else(|| non_empty(b))
            .map(ToString::to_string),
    }
}

pub fn format_all_backups_limited_message(provider: &str, resets_at: Option<&str>) -> String {
    match non_empty(resets_at) {
        Some(reset) => format!(
            "{provider}에 설정한 백업 계정이 모두 사용 한도에 도달해 자동 전환을 멈췄습니다. 가장 이른 초기화 예정 시각은 {reset}입니다. 다른 프로바이더로 전환하거나 초기화 뒤 다시 시도해 주세요."
        ),
        None => format!(
            "{provider}에 설정한 백업 계정이 모두 사용 한도에 도달해 자동 전환을 멈췄습니다. 다른 프로바이더로 전환하거나 한도가 초기화된 뒤 다시 시도해 주세요."
        ),
    }
}

pub fn format_bot_same_provider_failover_summary(
    provider: &str,
    from_label: &str,
    to_label: &str,
) -> String {
    format!("{provider}({from_label}) 한도 도달로 {to_label} 계정으로 자동 전환")
}

pub fn build_failover_event_payload(input: &FailoverEventInput<'_>) -> Value {
    let from_name = endpoint_display_name(input.from);
    let (title, body) = match input.to {
        Some(to) => {
            let to_name = endpoint_display_name(to);
            let reset = non_empty(input.resets_at)
                .map(|r| format!(" (기존 계정 초기화 예정: {r})"))
                .unwrap_or_default();
            let to_target = if norm_provider(&input.from.provider) != norm_provider(&to.provider) {
                format!("{}의 {to_name} 계정으로", to.provider)
            } else {
                format!("{to_name} 계정으로")
            };
            (
                FAILOVER_TOAST_TITLE.to_string(),
                format!(
                    "{}의 {from_name} 계정이 사용 한도에 도달해 {to_target} 이어서 실행합니다.{reset} 설정에서 자동 전환을 끌 수 있습니다.",
                    input.from.provider
                ),
            )
        }
        None => (
            format!(
                "{} 백업 계정이 모두 사용 한도에 도달했습니다",
                input.from.provider
            ),
            format_all_backups_limited_message(&input.from.provider, input.resets_at),
        ),
    };
    let ep = |e: &FailoverEndpointMeta| {
        json!({
            "provider": e.provider, "accountId": e.account_id,
            "accountLabel": e.account_label, "model": e.model,
        })
    };
    json!({
        "scope": input.scope, "reason": input.reason,
        "from": ep(input.from), "to": input.to.map(ep),
        "resetsAt": input.resets_at, "targetId": input.target_id,
        "projectId": input.project_id, "title": title, "body": body,
    })
}

fn endpoint_display_name(endpoint: &FailoverEndpointMeta) -> &str {
    non_empty(endpoint.account_label.as_deref())
        .or_else(|| non_empty(endpoint.account_id.as_deref()))
        .unwrap_or(&endpoint.provider)
}

fn normalized_window_account_id(norm_provider: &str, account_id: Option<&str>) -> String {
    non_empty(account_id)
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("default:{norm_provider}"))
}

fn same_account_ref(from: Option<&str>, cand: Option<&str>, eff: Option<&str>) -> bool {
    match (cand, non_empty(from), non_empty(eff)) {
        (Some(a), Some(b), _) => a == b,
        (None, None, _) => true,
        (Some(a), None, e) | (None, Some(a), e) => e == Some(a),
    }
}

#[cfg(test)]
mod tests {
    use af_desk_db::settings::ProviderAccountFailoverPolicy;

    use super::*;

    fn mk_window(
        provider: &str,
        account_id: &str,
        window_id: &str,
        status: &str,
        resets_at: Option<&str>,
        observed_at: &str,
        stale: bool,
    ) -> RateLimitWindowRecord {
        RateLimitWindowRecord {
            account_id: account_id.to_string(),
            account_label: None,
            provider: provider.to_string(),
            window_id: window_id.to_string(),
            label: window_id.to_string(),
            status: status.to_string(),
            used_percent: Some(100.0),
            used_percent_at: None,
            resets_at: resets_at.map(str::to_string),
            observed_at: observed_at.to_string(),
            stale,
            session_id: None,
        }
    }

    #[test]
    fn bot_failover_gate_enforces_opt_in_allowlist_class_b_and_cross_hop_history() {
        let settings_off = AccountFailoverSettingsData::default();
        let default_off = BotFailoverGateQuery {
            settings: &settings_off,
            from_provider: "claude",
            from_account_id: Some("acc-c1"),
            effective_from_account_id: Some("acc-c1"),
            candidate_provider: "claude",
            candidate_account_id: Some("acc-c2"),
            candidate_auth_mode: Some("subscription_cli"),
            attempted_account_ids: &[],
            attempted_subscription_providers: &[],
            class_b_disabled: false,
        };
        assert!(!is_bot_failover_candidate_allowed(&default_off));

        let cross_provider = BotFailoverGateQuery {
            candidate_provider: "codex",
            candidate_account_id: Some("acc-x1"),
            class_b_disabled: true,
            ..default_off
        };
        assert!(is_bot_failover_candidate_allowed(&cross_provider));

        let attempted_providers = vec!["claude".to_string()];
        let cross_hop_bounce_off = BotFailoverGateQuery {
            from_provider: "codex",
            from_account_id: Some("acc-x1"),
            effective_from_account_id: Some("acc-x1"),
            candidate_provider: "claude",
            candidate_account_id: Some("acc-c2"),
            attempted_subscription_providers: &attempted_providers,
            ..default_off
        };
        assert!(!is_bot_failover_candidate_allowed(&cross_hop_bounce_off));

        let api_key_same_provider = BotFailoverGateQuery {
            candidate_auth_mode: Some("api_key"),
            ..default_off
        };
        assert!(is_bot_failover_candidate_allowed(&api_key_same_provider));

        let settings_on = AccountFailoverSettingsData {
            claude: ProviderAccountFailoverPolicy {
                auto_switch_on_limit: true,
                backup_account_ids: vec!["acc-c3".to_string()],
            },
            ..AccountFailoverSettingsData::default()
        };
        let opted_in_unlisted = BotFailoverGateQuery {
            settings: &settings_on,
            ..default_off
        };
        assert!(!is_bot_failover_candidate_allowed(&opted_in_unlisted));

        let opted_in_listed = BotFailoverGateQuery {
            settings: &settings_on,
            candidate_account_id: Some("acc-c3"),
            ..default_off
        };
        assert!(is_bot_failover_candidate_allowed(&opted_in_listed));

        let opted_in_class_b_off = BotFailoverGateQuery {
            class_b_disabled: true,
            ..opted_in_listed
        };
        assert!(!is_bot_failover_candidate_allowed(&opted_in_class_b_off));

        let implicit_same_account = BotFailoverGateQuery {
            from_account_id: None,
            effective_from_account_id: Some("acc-c3"),
            ..opted_in_listed
        };
        assert!(!is_bot_failover_candidate_allowed(&implicit_same_account));

        let already_attempted = vec!["acc-c3".to_string()];
        let re_attempted = BotFailoverGateQuery {
            attempted_account_ids: &already_attempted,
            ..opted_in_listed
        };
        assert!(!is_bot_failover_candidate_allowed(&re_attempted));

        let cross_hop_bounce_opted_in = BotFailoverGateQuery {
            settings: &settings_on,
            from_provider: "codex",
            from_account_id: Some("acc-x1"),
            effective_from_account_id: Some("acc-x1"),
            candidate_provider: "claude",
            candidate_account_id: Some("acc-c3"),
            attempted_subscription_providers: &attempted_providers,
            ..default_off
        };
        assert!(is_bot_failover_candidate_allowed(
            &cross_hop_bounce_opted_in
        ));
    }

    #[test]
    fn window_unexpired_limited_handles_rfc3339_ttl_and_stale() {
        let now_ms = DateTime::parse_from_rfc3339("2026-12-06T12:00:00Z")
            .unwrap()
            .timestamp_millis();

        assert!(is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "5h",
                "limited",
                Some("2026-12-06T12:30:00Z"),
                "2026-12-06T10:00:00Z",
                false,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "account",
                "limited",
                Some("2026-12-06T11:59:59Z"),
                "2026-12-06T11:59:00Z",
                false,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "5h",
                "limited",
                Some("2026-12-06T13:00:00Z"),
                "2026-12-06T11:55:00Z",
                true,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "5h",
                "ok",
                Some("2026-12-06T13:00:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
            now_ms
        ));
        assert!(is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "account",
                "limited",
                None,
                "2026-12-06T11:50:00Z",
                false,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "account",
                "limited",
                None,
                "2026-12-06T11:44:59Z",
                false,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "5h",
                "limited",
                None,
                "2026-12-06T11:59:00Z",
                false,
            ),
            now_ms
        ));

        let windows = vec![
            mk_window(
                "claude",
                "acc-c1",
                "weekly",
                "limited",
                Some("2026-12-07T00:00:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
            mk_window(
                "claude",
                "acc-c1",
                "5h",
                "limited",
                Some("2026-12-06T13:00:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
        ];
        assert_eq!(
            account_rate_limit_resets_at(&windows, "claude", Some("acc-c1"), now_ms).as_deref(),
            Some("2026-12-06T13:00:00Z")
        );
    }

    #[test]
    fn earliest_rfc3339_compares_timestamps_and_falls_back_gracefully() {
        assert_eq!(
            earliest_rfc3339(Some("2026-12-06T14:00:00Z"), Some("2026-12-06T13:00:00Z")).as_deref(),
            Some("2026-12-06T13:00:00Z")
        );
        assert_eq!(
            earliest_rfc3339(
                Some("2026-12-06T21:00:00+09:00"),
                Some("2026-12-06T13:00:00Z")
            )
            .as_deref(),
            Some("2026-12-06T21:00:00+09:00")
        );
        assert_eq!(
            earliest_rfc3339(Some("invalid-ts"), Some("2026-12-06T13:00:00Z")).as_deref(),
            Some("2026-12-06T13:00:00Z")
        );
        assert_eq!(
            earliest_rfc3339(Some("3am"), Some("4am")).as_deref(),
            Some("3am")
        );
        assert_eq!(earliest_rfc3339(Some("  "), None), None);
    }

    #[test]
    fn build_failover_event_payload_formats_same_provider_cross_provider_and_exhausted_copy() {
        let from_claude = FailoverEndpointMeta {
            provider: "claude".to_string(),
            account_id: Some("acc-c1".to_string()),
            account_label: Some("claude-1".to_string()),
            model: Some("claude-sonnet-5-5".to_string()),
        };
        let to_claude = FailoverEndpointMeta {
            provider: "claude".to_string(),
            account_id: Some("acc-c2".to_string()),
            account_label: Some("claude-2".to_string()),
            model: Some("claude-sonnet-5-5".to_string()),
        };
        let to_codex = FailoverEndpointMeta {
            provider: "codex".to_string(),
            account_id: Some("acc-x1".to_string()),
            account_label: Some("codex-1".to_string()),
            model: Some("gpt-6.2".to_string()),
        };

        let same_payload = build_failover_event_payload(&FailoverEventInput {
            scope: "bot",
            reason: "usage_limit_reached",
            from: &from_claude,
            to: Some(&to_claude),
            resets_at: Some("2099-01-01T00:00:00Z"),
            target_id: "bot-1",
            project_id: None,
        });
        assert_eq!(same_payload["title"], FAILOVER_TOAST_TITLE);
        let same_body = same_payload["body"].as_str().unwrap();
        assert!(same_body.contains(
            "claude의 claude-1 계정이 사용 한도에 도달해 claude-2 계정으로 이어서 실행합니다."
        ));
        assert!(same_body.contains("2099-01-01T00:00:00Z"));
        assert!(!same_body.contains("claude의 claude-2"));

        let cross_payload = build_failover_event_payload(&FailoverEventInput {
            scope: "bot",
            reason: "usage_limit_reached",
            from: &from_claude,
            to: Some(&to_codex),
            resets_at: None,
            target_id: "bot-1",
            project_id: Some("proj-1"),
        });
        let cross_body = cross_payload["body"].as_str().unwrap();
        assert!(cross_body.contains("claude의 claude-1 계정이 사용 한도에 도달해 codex의 codex-1 계정으로 이어서 실행합니다."));
        assert_eq!(cross_payload["projectId"], "proj-1");

        let exhausted_payload = build_failover_event_payload(&FailoverEventInput {
            scope: "bot",
            reason: "all_exhausted",
            from: &from_claude,
            to: None,
            resets_at: Some("2099-01-01T00:00:00Z"),
            target_id: "bot-exhaust",
            project_id: None,
        });
        assert!(exhausted_payload["to"].is_null());
        assert_eq!(
            exhausted_payload["title"],
            "claude 백업 계정이 모두 사용 한도에 도달했습니다"
        );
        assert!(
            exhausted_payload["body"]
                .as_str()
                .unwrap()
                .contains("2099-01-01T00:00:00Z")
        );
    }
}
