use std::sync::Arc;

use desk_protocol::{
    AccountAuthState, AccountQuotaSnapshot, HostCompatibility, ProfileIsolation, ProviderAccount,
    ProviderAccountAuthMode, ProviderAccountStatus, ProviderAccountWithStatus,
};
use gpui::{AppContext, IntoElement};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::model_picker::{ModelSelection, PickerModelOption, PickerProvider};
use crate::new_session_modal::{
    NEW_SESSION_SUBTITLE_KO, NewSessionModal, ProjectOption, format_conflict_feedback,
};

const SOURCES: &[&str] = &["new_session_modal.rs"];

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::NewSessionModal,
        state: "typical",
        class: StateClass::Typical,
        build: typical,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_typical),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::NewSessionModal,
        state: "empty",
        class: StateClass::Empty,
        build: empty,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_empty),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::NewSessionModal,
        state: "long-text",
        class: StateClass::LongText,
        build: long_text,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_long_text),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::NewSessionModal,
        state: "conflict-error",
        class: StateClass::Blocked,
        build: conflict_error,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_conflict_error),
        min_nodes: None,
    },
];

fn expected_typical() -> Vec<String> {
    vec![
        "새 작업 시작".to_string(),
        NEW_SESSION_SUBTITLE_KO.to_string(),
        "프로젝트: 데모 프로젝트".to_string(),
        "프로바이더: claude".to_string(),
        "계정: 자동(우선순위)".to_string(),
        "작업 시작".to_string(),
    ]
}

fn expected_empty() -> Vec<String> {
    vec![
        "새 작업 시작".to_string(),
        NEW_SESSION_SUBTITLE_KO.to_string(),
        "프로젝트: default home".to_string(),
        "프로바이더: auto".to_string(),
        "작업 시작".to_string(),
    ]
}

fn expected_long_text() -> Vec<String> {
    vec![
        "새 작업 시작".to_string(),
        NEW_SESSION_SUBTITLE_KO.to_string(),
        "프로젝트: 매우긴프로젝트이름테스트저장소-협업워크스페이스".to_string(),
        "작업 시작".to_string(),
    ]
}

fn expected_conflict_error() -> Vec<String> {
    vec![
        "새 작업 시작".to_string(),
        NEW_SESSION_SUBTITLE_KO.to_string(),
        format_conflict_feedback(
            "이미 진행 중인 작업이 있습니다",
            Some("sess-99"),
            Some("project_lock"),
        ),
        "작업 시작".to_string(),
    ]
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_modal(fx, |m| {
        m.state.sync_options(
            vec![
                ProjectOption {
                    id: "proj-1".to_string(),
                    name: "데모 프로젝트".to_string(),
                },
                ProjectOption {
                    id: "proj-2".to_string(),
                    name: "두 번째 저장소".to_string(),
                },
            ],
            vec!["claude".to_string(), "codex".to_string()],
        );
        m.state.sync_picker_providers(sample_picker_providers());
        m.state.sync_accounts(vec![sample_account()]);
        m.state.select_model(ModelSelection {
            provider: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
        });
        m.state
            .composer
            .replace_text_in_range(None, "새 작업 시작 요청을 작성합니다.");
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_modal(fx, |_| {})
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_modal(fx, |m| {
        m.state.sync_options(
            vec![ProjectOption {
                id: "proj-long".to_string(),
                name: "매우긴프로젝트이름테스트저장소-협업워크스페이스".to_string(),
            }],
            vec!["claude".to_string(), "codex".to_string()],
        );
        m.state
            .composer
            .replace_text_in_range(None, "첫 줄\n둘째 줄\n셋째 줄\n넷째 줄");
    })
}

fn conflict_error(fx: &mut FixtureCx) -> GalleryView {
    build_modal(fx, |m| {
        m.state.sync_options(
            vec![ProjectOption {
                id: "proj-1".to_string(),
                name: "데모 프로젝트".to_string(),
            }],
            vec!["claude".to_string()],
        );
        m.state.error_message = Some(format_conflict_feedback(
            "이미 진행 중인 작업이 있습니다",
            Some("sess-99"),
            Some("project_lock"),
        ));
    })
}

fn build_modal(fx: &mut FixtureCx, configure: fn(&mut NewSessionModal)) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut m = NewSessionModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        m.theme_mode = theme;
        configure(&mut m);
        m
    });
    Box::new(move || modal.clone().into_any_element())
}

fn sample_picker_providers() -> Vec<PickerProvider> {
    vec![
        PickerProvider {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            supports_effort: true,
            discovery_status: None,
            discovery_error: None,
            models: vec![
                PickerModelOption {
                    id: "opus".to_string(),
                    label: "Claude Opus".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                    default_effort: Some("medium".to_string()),
                    is_default: true,
                },
                PickerModelOption {
                    id: "sonnet".to_string(),
                    label: "Claude Sonnet".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string()],
                    default_effort: Some("medium".to_string()),
                    is_default: false,
                },
            ],
        },
        PickerProvider {
            id: "codex".to_string(),
            display_name: "Codex".to_string(),
            supports_effort: true,
            discovery_status: None,
            discovery_error: None,
            models: vec![PickerModelOption {
                id: "gpt-5.4".to_string(),
                label: "GPT-5.4".to_string(),
                resolved_id: None,
                description: None,
                efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                default_effort: Some("medium".to_string()),
                is_default: true,
            }],
        },
    ]
}

fn sample_account() -> ProviderAccountWithStatus {
    ProviderAccountWithStatus {
        account: ProviderAccount {
            id: "acc-claude-1".to_string(),
            provider_kind: "claude".to_string(),
            label: "기본 계정".to_string(),
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: ProfileIsolation::HostDefault,
            profile_dir: None,
            vault_secret_ref: None,
            endpoint_url: None,
            enabled: true,
            priority: 0,
            default_model: None,
            default_effort: None,
            created_at: "2026-12-06T00:00:00Z".to_string(),
            updated_at: "2026-12-06T00:00:00Z".to_string(),
            archived_at: None,
        },
        status: ProviderAccountStatus {
            account_id: "acc-claude-1".to_string(),
            auth_state: AccountAuthState::Ready,
            account_email: None,
            login_expires_at: None,
            quota_snapshot: AccountQuotaSnapshot {
                windows: Vec::new(),
                worst_remaining_percent: None,
                status: "ok".to_string(),
                resets_at: None,
            },
            cooldown_until: None,
            last_checked_at: None,
            host_compatibility: HostCompatibility::LocalAndCloud,
            error_message: None,
        },
    }
}
