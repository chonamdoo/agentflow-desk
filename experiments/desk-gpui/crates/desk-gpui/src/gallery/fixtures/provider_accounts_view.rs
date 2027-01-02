use std::collections::BTreeMap;

use desk_protocol::{
    AccountAuthState, AccountQuotaSnapshot, HostCompatibility, HostDeploymentKind,
    ProfileIsolation, ProviderAccount, ProviderAccountAuthMode, ProviderAccountCapabilities,
    ProviderAccountStatus, ProviderAccountWithStatus, ProviderCliAutoUpdateStatus,
    ProviderCliPostUpdateCheck, ProviderCliPostUpdateCheckStatus, ProviderCliUpdateCheckStatus,
    ProviderCliUpdateOutcome, ProviderCliUpdateOutcomeDetail, ProviderCliUpdateRecord,
    ProviderCliUpdateState, ProviderCliUpdateStatus, ProviderDescriptorDto, ProviderInfo,
    ProviderRegistry, RateLimitWindow,
};
use gpui::{IntoElement, ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::provider_accounts_view::{
    AccountImpactActionMode, AccountImpactDialogState, ProviderAccountsViewState,
    StatusBarQuotaMeter, render_provider_accounts_settings_with_search,
};
use crate::theme::ThemePalette;
use crate::ui_components::nara::NaraDisplayLang;

const SOURCES: &[&str] = &[
    "provider_accounts_view.rs",
    "provider_cli_update_view.rs",
    "subscription_rail.rs",
];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ProviderAccountsView, SOURCES;
    "typical", Typical, typical, || sv(&["Claude 업무", "Codex CLI"]), None;
    "empty", Empty, empty, || sv(&["등록된 프로바이더 계정이 없습니다."]), None;
    "dense", Dense, dense, || sv(&["Claude 업무", "AGY 보조", "Codex CLI"]), None;
    "error", Blocked, error, || sv(&["계정 목록을 불러오지 못했습니다."]), None;
    "disconnect-error", Blocked, disconnect_error, || sv(&["이 앱에서 계정 연결을 해제할까요?", "영향 범위를 다시 확인해 주세요.", "취소"]), None;
    "auth-expired", Blocked, auth_expired, || sv(&["재로그인 필요", "다시 로그인"]), None;
    "long-text", LongText, long_text, || sv(&["매우긴프로바이더계정별칭-사내호환게이트웨이운영자용-01"]), None;
    "subscription-rail", Dense, subscription_rail, || sv(&["73%", "0%", "—"]), None;
    "cli-update", Typical, cli_update, || sv(&["CLI 업데이트", "새 판 확인 불가", "이 프로바이더를 쓰는 af 프로젝트는 재설치가 필요합니다"]), None;
    "cli-update-tab", Typical, cli_update_tab, || sv(&["제공자 CLI 업데이트", "자동 업데이트", "설치 후 기능 확인 (버전 판정과 분리)"]), None;
    "cli-update-tab-english", Typical, cli_update_tab_english, || sv(&["Provider CLI updates", "!hangul"]), None;
    "billing-inactive", Typical, billing_inactive, || sv(&["결제 중단", "결제 중단 · 자동 전환에서 제외됨 · 남은 계정으로 실행", "구독 약관 허용 범위 내에서 소유자 본인 계정만 자동 전환합니다", "15% 남음"]), None;
    "billing-inactive-off", Typical, billing_inactive_off, || sv(&["결제 중단", "결제 중단 · 자동 전환 꺼짐 · 다른 계정을 직접 선택하세요", "구독 약관 허용 범위 내에서 소유자 본인 계정만 자동 전환합니다"]), None;
);

fn typical_state() -> ProviderAccountsViewState {
    ProviderAccountsViewState {
        registry: sample_registry(),
        installed_providers: installed(),
        accounts: vec![
            acct(
                "a1",
                "claude",
                "Claude 업무",
                AccountAuthState::Ready,
                true,
                Some("dev@agentflow.dev"),
            ),
            acct(
                "a2",
                "codex",
                "Codex CLI",
                AccountAuthState::NeedsLogin,
                true,
                None,
            ),
        ],
        windows: vec![rate_win("claude", Some("a1"), "Claude 업무", 32.0)],
        ..Default::default()
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    view_from_state(fx, typical_state(), "")
}

fn disconnect_error(fx: &mut FixtureCx) -> GalleryView {
    let state = ProviderAccountsViewState {
        accounts_collapsed: true,
        pending_impact: Some(AccountImpactDialogState {
            request: 2,
            account_id: "a1".into(),
            mode: AccountImpactActionMode::Disconnect,
            loading: false,
            submitting: false,
            impact: None,
            error: Some("영향 범위를 다시 확인해 주세요.".into()),
        }),
        ..typical_state()
    };
    view_from_state(fx, state, "")
}

fn subscription_rail(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let palette = ThemePalette::for_mode(theme);
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let meters = [("claude", Some(73)), ("codex", Some(0)), ("agy", None)];
        let rail = div().flex().gap(px(crate::theme::space::S2U)).children(
            meters
                .into_iter()
                .enumerate()
                .map(|(index, (kind, remaining))| {
                    let meter = StatusBarQuotaMeter {
                        provider_kind: kind.into(),
                        label: kind.into(),
                        remaining_percent: remaining,
                        is_limited: remaining == Some(0),
                        ..Default::default()
                    };
                    crate::subscription_rail::compact_meter(
                        index,
                        &meter,
                        palette,
                        NaraDisplayLang::Ko,
                    )
                    .into_any_element()
                }),
        );
        centered_scroll("gallery-subscription-rail", &scroll, theme, rail)
    })
}

fn cli_update(fx: &mut FixtureCx) -> GalleryView {
    let mut cli_updates = BTreeMap::new();
    cli_updates.insert(
        "claude".to_string(),
        ProviderCliUpdateStatus {
            provider: "claude".to_string(),
            installed: true,
            current_version: Some("2.0.0".to_string()),
            latest_version: None,
            new_version_available: None,
            check_status: None,
            latest_published_at: None,
            checked_at: None,
            install_method: None,
            executable_path: None,
            state: ProviderCliUpdateState::Idle,
            last_update: Some(ProviderCliUpdateRecord {
                started_at: "2026-12-12T00:00:00Z".to_string(),
                finished_at: "2026-12-12T00:00:05Z".to_string(),
                trigger: None,
                target_version: None,
                outcome: ProviderCliUpdateOutcome::Updated,
                outcome_detail: None,
                failure_class: None,
                before_version: Some("1.0.0".to_string()),
                after_version: Some("2.0.0".to_string()),
                exit_code: Some(0),
                detail: String::new(),
            }),
            af_reinstall_needed: true,
            af_reinstall_roots: Some(vec!["/tmp/demo-repo".to_string()]),
            auto_update: None,
            post_update_check: None,
        },
    );
    let state = ProviderAccountsViewState {
        registry: sample_registry(),
        installed_providers: installed(),
        cli_update_available: true,
        cli_updates,
        ..Default::default()
    };
    view_from_state(fx, state, "")
}

fn cli_update_tab(fx: &mut FixtureCx) -> GalleryView {
    cli_update_tab_in(fx, NaraDisplayLang::Ko)
}

fn cli_update_tab_english(fx: &mut FixtureCx) -> GalleryView {
    cli_update_tab_in(fx, NaraDisplayLang::En)
}

fn cli_update_tab_in(fx: &mut FixtureCx, lang: NaraDisplayLang) -> GalleryView {
    let mut cli_updates = BTreeMap::new();
    cli_updates.insert(
        "codex".to_string(),
        ProviderCliUpdateStatus {
            provider: "codex".to_string(),
            installed: true,
            current_version: Some("0.179.0".to_string()),
            latest_version: Some("0.180.0".to_string()),
            new_version_available: Some(true),
            check_status: Some(ProviderCliUpdateCheckStatus::UpdateAvailable),
            latest_published_at: Some("2026-12-19T00:00:00Z".to_string()),
            checked_at: Some("2026-12-20T01:00:00Z".to_string()),
            install_method: Some("native".to_string()),
            executable_path: Some("/usr/local/bin/codex".to_string()),
            state: ProviderCliUpdateState::Idle,
            last_update: Some(ProviderCliUpdateRecord {
                started_at: "2026-12-19T00:00:00Z".to_string(),
                finished_at: "2026-12-19T00:00:06Z".to_string(),
                trigger: Some(desk_protocol::ProviderCliUpdateTrigger::Manual),
                target_version: Some("0.179.0".to_string()),
                outcome: ProviderCliUpdateOutcome::Updated,
                outcome_detail: Some(ProviderCliUpdateOutcomeDetail::Upgraded),
                failure_class: None,
                before_version: Some("0.178.0".to_string()),
                after_version: Some("0.179.0".to_string()),
                exit_code: Some(0),
                detail: String::new(),
            }),
            af_reinstall_needed: false,
            af_reinstall_roots: Some(Vec::new()),
            auto_update: Some(ProviderCliAutoUpdateStatus {
                enabled: true,
                effective_enabled: true,
                eligible: false,
                defer_reason: Some("release_soak_pending".to_string()),
                next_eligible_at: Some("2026-12-20T00:00:00Z".to_string()),
                retry_count: 0,
                max_retries: 1,
                auto_paused_reason: None,
            }),
            post_update_check: Some(ProviderCliPostUpdateCheck {
                status: ProviderCliPostUpdateCheckStatus::Degraded,
                issues: vec!["mcp: reconnect required".to_string()],
            }),
        },
    );
    let account_capabilities_by_provider = BTreeMap::from([(
        "codex".to_string(),
        ProviderAccountCapabilities {
            official_login: true,
            identity_verification: true,
            isolated_multi_profile: true,
            individual_logout: true,
            concurrent_multi_account: true,
            per_account_usage_source: true,
            latest_version_check: true,
            opt_in_auto_update: true,
        },
    )]);
    let state = ProviderAccountsViewState {
        registry: sample_registry(),
        installed_providers: installed(),
        active_tab: crate::provider_accounts_view::ProviderSettingsTab::CliUpdates,
        display_lang: lang,
        cli_update_available: true,
        cli_auto_update_available: true,
        cli_updates,
        account_capabilities_by_provider,
        ..Default::default()
    };
    view_from_state(fx, state, "")
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    let state = ProviderAccountsViewState {
        registry: sample_registry(),
        ..Default::default()
    };
    view_from_state(fx, state, "")
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let state = ProviderAccountsViewState {
        registry: sample_registry(),
        installed_providers: installed(),
        accounts: vec![
            acct(
                "a1",
                "claude",
                "Claude 업무",
                AccountAuthState::Ready,
                true,
                Some("dev@agentflow.dev"),
            ),
            acct(
                "a2",
                "agy",
                "AGY 보조",
                AccountAuthState::Ready,
                true,
                Some("alt@agentflow.dev"),
            ),
            acct(
                "a3",
                "codex",
                "Codex CLI",
                AccountAuthState::Expiring,
                true,
                Some("codex@agentflow.dev"),
            ),
            acct(
                "a4",
                "gemini",
                "Gemini 비활성",
                AccountAuthState::Error,
                false,
                None,
            ),
        ],
        windows: vec![
            rate_win("claude", Some("a1"), "Claude 업무", 88.0),
            rate_win("agy", Some("a2"), "AGY 보조", 24.0),
        ],
        ..Default::default()
    };
    view_from_state(fx, state, "")
}

fn error(fx: &mut FixtureCx) -> GalleryView {
    let state = ProviderAccountsViewState {
        registry: sample_registry(),
        host_kind: HostDeploymentKind::CloudVm,
        error_message: Some("계정 목록을 불러오지 못했습니다.".into()),
        ..Default::default()
    };
    view_from_state(fx, state, "")
}

fn auth_expired(fx: &mut FixtureCx) -> GalleryView {
    let mut state = ProviderAccountsViewState {
        registry: sample_registry(),
        installed_providers: installed(),
        accounts: vec![acct(
            "a1",
            "claude",
            "Claude 업무",
            AccountAuthState::Ready,
            true,
            Some("dev@agentflow.dev"),
        )],
        ..Default::default()
    };
    state.mark_provider_auth_expired("claude");
    view_from_state(fx, state, "")
}

fn supported_account_caps() -> BTreeMap<String, ProviderAccountCapabilities> {
    BTreeMap::from([(
        "claude".to_string(),
        ProviderAccountCapabilities {
            official_login: true,
            identity_verification: true,
            isolated_multi_profile: true,
            individual_logout: false,
            concurrent_multi_account: false,
            per_account_usage_source: false,
            latest_version_check: false,
            opt_in_auto_update: false,
        },
    )])
}

fn billing_inactive(fx: &mut FixtureCx) -> GalleryView {
    let mut inactive = acct(
        "a-bill",
        "claude",
        "Claude 결제중단",
        AccountAuthState::Ready,
        true,
        None,
    );
    inactive.status.failure_class = Some("billing_inactive".into());
    let usable = acct(
        "a-ok",
        "claude",
        "Claude 활성",
        AccountAuthState::Ready,
        true,
        None,
    );
    let mut state = ProviderAccountsViewState {
        registry: sample_registry(),
        installed_providers: installed(),
        accounts: vec![inactive, usable],
        account_capabilities_by_provider: supported_account_caps(),
        ..Default::default()
    };
    state.sync_from_settings(&serde_json::json!({
        "providers": {
            "accountFailover": {
                "claude": {
                    "ownerAutoRotate": true,
                    "proactiveSwitchRemainingPct": 15
                }
            }
        }
    }));
    view_from_state(fx, state, "")
}

fn billing_inactive_off(fx: &mut FixtureCx) -> GalleryView {
    let mut inactive = acct(
        "a-bill",
        "claude",
        "Claude 결제중단",
        AccountAuthState::Ready,
        true,
        None,
    );
    inactive.status.failure_class = Some("billing_inactive".into());
    let usable = acct(
        "a-ok",
        "claude",
        "Claude 활성",
        AccountAuthState::Ready,
        true,
        None,
    );
    let state = ProviderAccountsViewState {
        registry: sample_registry(),
        installed_providers: installed(),
        accounts: vec![inactive, usable],
        account_capabilities_by_provider: supported_account_caps(),
        ..Default::default()
    };
    view_from_state(fx, state, "")
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let mut long_acct = acct(
        "a-long",
        "claude",
        "매우긴프로바이더계정별칭-사내호환게이트웨이운영자용-01",
        AccountAuthState::Ready,
        true,
        Some("very-long-operator-account@platform-engineering.internal.example.com"),
    );
    long_acct.account.endpoint_url =
        Some("https://llm-gateway.internal.example.com/v1/workspaces/team-alpha".into());
    let state = ProviderAccountsViewState {
        registry: sample_registry(),
        installed_providers: installed(),
        accounts: vec![long_acct],
        ..Default::default()
    };
    view_from_state(fx, state, "")
}

fn view_from_state(
    fx: &mut FixtureCx,
    state: ProviderAccountsViewState,
    query: &str,
) -> GalleryView {
    let theme = fx.theme;
    let palette = ThemePalette::for_mode(theme);
    let query = query.to_string();
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let card =
            render_provider_accounts_settings_with_search(&state, &query, palette, |_| {}, |_| {});
        centered_scroll(
            "gallery-provider-accounts-scroll",
            &scroll,
            theme,
            div().w_full().max_w(px(760.0)).child(card),
        )
    })
}

fn sample_registry() -> ProviderRegistry {
    ProviderRegistry::new(
        [
            ("claude", "Claude"),
            ("codex", "Codex"),
            ("agy", "Antigravity"),
            ("gemini", "Gemini"),
        ]
        .into_iter()
        .map(|(id, name)| ProviderDescriptorDto {
            id: id.into(),
            display_name: name.into(),
            ..Default::default()
        })
        .collect(),
    )
}

fn installed() -> Vec<ProviderInfo> {
    ["claude", "codex", "agy"]
        .into_iter()
        .map(|id| ProviderInfo {
            id: id.into(),
            display_name: id.into(),
            capabilities: Default::default(),
            models: Vec::new(),
            dropped_models: None,
        })
        .collect()
}

fn acct(
    id: &str,
    kind: &str,
    label: &str,
    auth_state: AccountAuthState,
    enabled: bool,
    email: Option<&str>,
) -> ProviderAccountWithStatus {
    ProviderAccountWithStatus {
        account: ProviderAccount {
            id: id.into(),
            provider_kind: kind.into(),
            label: label.into(),
            default_display_number: None,
            display_alias: None,
            auth_generation: None,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: ProfileIsolation::IsolatedDir,
            profile_dir: Some(format!("/tmp/synthetic/{id}")),
            vault_secret_ref: None,
            endpoint_url: None,
            enabled,
            priority: 0,
            default_model: Some(format!("{kind}-default")),
            default_effort: None,
            created_at: "2026-12-06T00:00:00Z".into(),
            updated_at: "2026-12-06T00:00:00Z".into(),
            archived_at: None,
        },
        status: ProviderAccountStatus {
            account_id: id.into(),
            auth_state,
            account_email: email.map(str::to_string),
            login_expires_at: None,
            quota_snapshot: AccountQuotaSnapshot {
                windows: Vec::new(),
                worst_remaining_percent: Some(50.0),
                status: "ok".into(),
                resets_at: None,
            },
            cooldown_until: None,
            last_checked_at: None,
            host_compatibility: HostCompatibility::LocalOnly,
            error_message: (auth_state == AccountAuthState::Error).then(|| "인증 만료".into()),
            verification_state: None,
            isolation_status: None,
            identity_source: None,
            identity_subject: None,
            identity_org: None,
            auth_generation: None,
            failure_class: None,
            usage: None,
        },
    }
}

fn rate_win(provider: &str, account_id: Option<&str>, label: &str, used: f64) -> RateLimitWindow {
    RateLimitWindow {
        provider: provider.into(),
        account_id: account_id.map(str::to_string),
        account_label: Some(label.into()),
        window_id: "5h".into(),
        status: "ok".into(),
        used_percent: Some(used),
        used_percent_at: None,
        resets_at: None,
        window_minutes: None,
        observed_at: "2026-12-06T00:00:00Z".into(),
        label: "5h".into(),
        stale: false,
        ..Default::default()
    }
}
