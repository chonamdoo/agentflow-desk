use desk_protocol::{
    AccountAuthState, AccountQuotaSnapshot, HostCompatibility, HostDeploymentKind,
    ProfileIsolation, ProviderAccount, ProviderAccountAuthMode, ProviderAccountStatus,
    ProviderAccountWithStatus, ProviderDescriptorDto, ProviderInfo, ProviderRegistry,
    RateLimitWindow,
};
use gpui::{ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::provider_accounts_view::{
    ProviderAccountsViewState, render_provider_accounts_settings_with_search,
};
use crate::theme::ThemePalette;

const SOURCES: &[&str] = &["provider_accounts_view.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ProviderAccountsView, SOURCES;
    "typical", Typical, typical, || sv(&["Claude 업무", "Codex CLI"]), None;
    "empty", Empty, empty, || sv(&["등록된 프로바이더 계정이 없습니다."]), None;
    "dense", Dense, dense, || sv(&["Claude 업무", "AGY 보조", "Codex CLI"]), None;
    "error", Blocked, error, || sv(&["계정 목록을 불러오지 못했습니다."]), None;
    "auth-expired", Blocked, auth_expired, || sv(&["재로그인 필요", "다시 로그인"]), None;
    "long-text", LongText, long_text, || sv(&["매우긴프로바이더계정별칭-사내호환게이트웨이운영자용-01"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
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
                "codex",
                "Codex CLI",
                AccountAuthState::NeedsLogin,
                true,
                None,
            ),
        ],
        windows: vec![rate_win("claude", Some("a1"), "Claude 업무", 32.0)],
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
        resets_at: None,
        observed_at: "2026-12-06T00:00:00Z".into(),
        label: "5h".into(),
        stale: false,
    }
}
