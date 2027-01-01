use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use desk_protocol::{
    AccountLoginCommandResponse, BrokenExecutable, BrokenExecutableCode, ModelRefreshDto,
    ProviderCapabilitiesDto, ProviderDescriptorDto, ProviderRegistry, SetupCheck, SetupCheckState,
    SetupCommand, SetupStatusResponse,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, ScrollHandle, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};

use crate::provider_accounts_view::{
    ProviderAccountsViewState, render_provider_accounts_settings_observed,
};
use crate::setup_view::{SetupProject, SetupStep, SetupViewState, render_onboarding};
use crate::theme::{ThemeMode, ThemePalette, space};
use crate::ui_components::LayoutProbe;

fn intersects(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

fn check_no_vertical_crush(label: &str, bounds: Bounds<Pixels>) -> Result<(), String> {
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    if w < 28.0 && h > 44.0 {
        return Err(format!(
            "{label} suffered vertical crush: width={w:.1}px height={h:.1}px"
        ));
    }
    if w <= 1.0 || h <= 1.0 {
        return Err(format!(
            "{label} collapsed to zero/tiny bounds: width={w:.1}px height={h:.1}px"
        ));
    }
    Ok(())
}

fn check_within(
    label: &str,
    child: Bounds<Pixels>,
    container: Bounds<Pixels>,
) -> Result<(), String> {
    if child.left() < container.left() - px(1.0)
        || child.right() > container.right() + px(1.0)
        || child.top() < container.top() - px(1.0)
        || child.bottom() > container.bottom() + px(1.0)
    {
        return Err(format!(
            "{label} clipped outside container: child={child:?} container={container:?}"
        ));
    }
    Ok(())
}

fn sample_registry(include_fourth: bool) -> ProviderRegistry {
    let mut providers = vec![
        ProviderDescriptorDto {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            aliases: vec!["claude-code".to_string()],
            enabled: true,
            setup_label: "Claude Code".to_string(),
            setup_subtitle: "Anthropic 구독 CLI".to_string(),
            login_command: Some("claude login".to_string()),
            login_deferred_to_session: false,
            manual_refresh_only: false,
            model_refresh: ModelRefreshDto::Background,
            capabilities: ProviderCapabilitiesDto {
                reasoning_effort: true,
                routing_tools: false,
                auto_fallback: true,
                af_coding_delegation: true,
                read_only: true,
                ..Default::default()
            },
            cli_sync_supported: true,
            cli_sync_path: Some(".claude/CLAUDE.md".to_string()),
            config_root: Some("claude".to_string()),
            ..Default::default()
        },
        ProviderDescriptorDto {
            id: "codex".to_string(),
            display_name: "Codex".to_string(),
            aliases: Vec::new(),
            enabled: true,
            setup_label: "Codex".to_string(),
            setup_subtitle: "OpenAI 구독 CLI".to_string(),
            login_command: Some("codex login".to_string()),
            login_deferred_to_session: false,
            manual_refresh_only: false,
            model_refresh: ModelRefreshDto::Background,
            capabilities: ProviderCapabilitiesDto {
                reasoning_effort: true,
                routing_tools: false,
                auto_fallback: true,
                af_coding_delegation: true,
                read_only: true,
                ..Default::default()
            },
            cli_sync_supported: true,
            cli_sync_path: Some(".codex/AGENTS.md".to_string()),
            config_root: Some("codex".to_string()),
            ..Default::default()
        },
        ProviderDescriptorDto {
            id: "agy".to_string(),
            display_name: "Antigravity".to_string(),
            aliases: vec!["antigravity".to_string()],
            enabled: true,
            setup_label: "Antigravity (agy)".to_string(),
            setup_subtitle: "Antigravity 구독 CLI".to_string(),
            login_command: Some("agy acp --login".to_string()),
            login_deferred_to_session: true,
            manual_refresh_only: true,
            model_refresh: ModelRefreshDto::Manual,
            capabilities: ProviderCapabilitiesDto {
                reasoning_effort: false,
                routing_tools: true,
                auto_fallback: false,
                af_coding_delegation: false,
                read_only: false,
                ..Default::default()
            },
            cli_sync_supported: true,
            cli_sync_path: Some(".gemini/GEMINI.md".to_string()),
            config_root: None,
            ..Default::default()
        },
    ];
    if include_fourth {
        providers.push(ProviderDescriptorDto {
            id: "acme".to_string(),
            display_name: "Acme".to_string(),
            aliases: Vec::new(),
            enabled: true,
            setup_label: "Acme Agent".to_string(),
            setup_subtitle: "Acme 구독 CLI".to_string(),
            login_command: Some("agent login".to_string()),
            login_deferred_to_session: false,
            manual_refresh_only: false,
            model_refresh: ModelRefreshDto::Background,
            capabilities: ProviderCapabilitiesDto {
                reasoning_effort: false,
                routing_tools: false,
                auto_fallback: true,
                af_coding_delegation: false,
                read_only: true,
                ..Default::default()
            },
            cli_sync_supported: false,
            cli_sync_path: None,
            config_root: None,
            ..Default::default()
        });
    }
    ProviderRegistry::new(providers)
}

fn sample_setup_states() -> Vec<(&'static str, SetupViewState)> {
    let registry_three = sample_registry(false);
    let registry_four = sample_registry(true);

    let zero_providers = SetupViewState {
        registry: ProviderRegistry::default(),
        loading: false,
        ..Default::default()
    };

    let loading = SetupViewState {
        registry: registry_three.clone(),
        loading: true,
        ..Default::default()
    };

    let mixed_status = SetupStatusResponse {
        checked_at: Some("2026-12-01T11:00:00Z".to_string()),
        setup_completed: false,
        setup: None,
        ready: false,
        checks: vec![
            SetupCheck {
                id: "claude".to_string(),
                label: "Claude Code".to_string(),
                state: SetupCheckState::Missing,
                installed: true,
                version: Some("1.0.40".to_string()),
                executable_path: Some("/usr/local/bin/claude".to_string()),
                logged_in: Some(false),
                auth_method: None,
                account: None,
                login_expires_at: None,
                login_deferred_to_session: false,
                message: "설치됨 · 로그인이 필요합니다.".to_string(),
                detail: Some("claude auth status exited with code 1".to_string()),
                broken: Vec::new(),
                fix: Some(SetupCommand {
                    kind: "login".to_string(),
                    command: "claude login".to_string(),
                    args: vec!["login".to_string()],
                    hint: None,
                    url: None,
                }),
                duration_ms: 44,
            },
            SetupCheck {
                id: "codex".to_string(),
                label: "Codex".to_string(),
                state: SetupCheckState::Error,
                installed: false,
                version: None,
                executable_path: None,
                logged_in: None,
                auth_method: None,
                account: None,
                login_expires_at: None,
                login_deferred_to_session: false,
                message: "Codex가 설치되어 있지만 깨졌습니다: `/opt/homebrew/bin/codex` 없는 파일을 가리킵니다. 다시 설치하거나 남은 shim을 지우세요".to_string(),
                detail: None,
                broken: vec![BrokenExecutable {
                    path: "/opt/homebrew/bin/codex".to_string(),
                    code: Some(BrokenExecutableCode::DanglingLink),
                    reason: "없는 파일을 가리킵니다".to_string(),
                    target: Some("/missing/codex".to_string()),
                }],
                fix: Some(SetupCommand {
                    kind: "install".to_string(),
                    command: "npm install -g @openai/codex".to_string(),
                    args: Vec::new(),
                    hint: None,
                    url: None,
                }),
                duration_ms: 12,
            },
            SetupCheck {
                id: "agy".to_string(),
                label: "Antigravity (agy)".to_string(),
                state: SetupCheckState::Unknown,
                installed: true,
                version: None,
                executable_path: Some("/usr/local/bin/agy".to_string()),
                logged_in: None,
                auth_method: None,
                account: None,
                login_expires_at: None,
                login_deferred_to_session: true,
                message: "세션 시작 시 확인".to_string(),
                detail: None,
                broken: Vec::new(),
                fix: Some(SetupCommand {
                    kind: "login".to_string(),
                    command: "agy acp --login".to_string(),
                    args: vec!["acp".to_string(), "--login".to_string()],
                    hint: None,
                    url: None,
                }),
                duration_ms: 4,
            },
        ],
        warnings: Vec::new(),
    };

    let mixed = SetupViewState {
        registry: registry_three.clone(),
        status: Some(mixed_status.clone()),
        ..Default::default()
    };

    let mut expanded_set = HashSet::new();
    expanded_set.insert("claude".to_string());
    expanded_set.insert("codex".to_string());
    let expanded = SetupViewState {
        registry: registry_three.clone(),
        status: Some(mixed_status.clone()),
        expanded_details: expanded_set,
        notice_message: Some("터미널에서 `claude login` 명령을 열었습니다.".to_string()),
        status_error: Some("일시적인 네트워크 오류가 발생했습니다.".to_string()),
        ..Default::default()
    };

    let ok_warning_error_korean = SetupStatusResponse {
        checked_at: Some("2026-12-01T11:30:00Z".to_string()),
        setup_completed: false,
        setup: None,
        ready: true,
        checks: vec![
            SetupCheck {
                id: "claude".to_string(),
                label: "Claude Code".to_string(),
                state: SetupCheckState::Ok,
                installed: true,
                version: Some("2.14.99-enterprise-build.20261201".to_string()),
                executable_path: Some("/usr/local/bin/claude".to_string()),
                logged_in: Some(true),
                auth_method: Some("oauth".to_string()),
                account: Some("workspace-owner@very-long-enterprise-domain.example.com".to_string()),
                login_expires_at: None,
                login_deferred_to_session: false,
                message: "설치와 구독 계정 인증이 완료되어 바로 작업을 시작할 수 있습니다. 추가 CLI를 함께 연결해 두면 모델 전환과 자동 백업이 원활합니다.".to_string(),
                detail: None,
                broken: Vec::new(),
                fix: None,
                duration_ms: 28,
            },
            SetupCheck {
                id: "codex".to_string(),
                label: "Codex".to_string(),
                state: SetupCheckState::Warning,
                installed: true,
                version: Some("0.42.0-preview.3".to_string()),
                executable_path: Some("/opt/homebrew/bin/codex".to_string()),
                logged_in: Some(false),
                auth_method: None,
                account: Some("dev-team-primary@example.org".to_string()),
                login_expires_at: None,
                login_deferred_to_session: false,
                message: "기존 인증 토큰이 만료되었거나 권한 범위가 부족합니다. 터미널에서 다시 로그인한 뒤 상단의 다시 확인 버튼을 눌러 최신 상태를 반영해 주세요.".to_string(),
                detail: Some("codex auth status returned warning: token expired at 2026-11-30T23:59:59Z".to_string()),
                broken: Vec::new(),
                fix: Some(SetupCommand {
                    kind: "login".to_string(),
                    command: "codex login".to_string(),
                    args: vec!["login".to_string()],
                    hint: None,
                    url: None,
                }),
                duration_ms: 35,
            },
            SetupCheck {
                id: "agy".to_string(),
                label: "Antigravity (agy)".to_string(),
                state: SetupCheckState::Error,
                installed: true,
                version: Some("1.9.0".to_string()),
                executable_path: Some("/usr/local/bin/agy".to_string()),
                logged_in: Some(false),
                auth_method: None,
                account: None,
                login_expires_at: None,
                login_deferred_to_session: true,
                message: "실행 파일 확인 중 오류가 발생했습니다. 깨진 심볼릭 링크와 경로 권한을 확인한 뒤 다시 로그인 명령을 실행해 주세요.".to_string(),
                detail: Some("agy --version failed with exit status 127: dynamic library missing".to_string()),
                broken: vec![BrokenExecutable {
                    path: "/Users/example/bin/agy-broken-symlink-with-a-very-long-directory-name/agy".to_string(),
                    code: Some(BrokenExecutableCode::DanglingLink),
                    reason: "broken symlink".to_string(),
                    target: Some("/opt/missing/antigravity/bin/agy".to_string()),
                }],
                fix: Some(SetupCommand {
                    kind: "login".to_string(),
                    command: "agy acp --login".to_string(),
                    args: vec!["acp".to_string(), "--login".to_string()],
                    hint: None,
                    url: None,
                }),
                duration_ms: 19,
            },
        ],
        warnings: Vec::new(),
    };

    let mut korean_expanded_set = HashSet::new();
    korean_expanded_set.insert("codex".to_string());
    korean_expanded_set.insert("agy".to_string());
    let ok_warning_error_state = SetupViewState {
        registry: registry_three,
        status: Some(ok_warning_error_korean),
        expanded_details: korean_expanded_set,
        notice_message: Some("명령을 클립보드에 복사했습니다. 좁은 창에서도 안내 배너가 카드 경계를 넘지 않고 줄바꿈되는지 확인합니다.".to_string()),
        status_error: Some("네트워크 연결이 불안정하거나 원격 서버 응답이 지연되어 상태 확인에 일부 오류가 발생했습니다.".to_string()),
        ..Default::default()
    };

    let mut four_status = mixed_status;
    four_status.checks.push(SetupCheck {
        id: "acme".to_string(),
        label: "Acme Agent".to_string(),
        state: SetupCheckState::Missing,
        installed: true,
        version: Some("0.9.1".to_string()),
        executable_path: Some("/usr/local/bin/agent".to_string()),
        logged_in: Some(false),
        auth_method: None,
        account: None,
        login_expires_at: None,
        login_deferred_to_session: false,
        message: "설치됨 · 로그인이 필요합니다.".to_string(),
        detail: None,
        broken: Vec::new(),
        fix: Some(SetupCommand {
            kind: "login".to_string(),
            command: "agent login".to_string(),
            args: vec!["login".to_string()],
            hint: None,
            url: None,
        }),
        duration_ms: 15,
    });
    let four_providers = SetupViewState {
        registry: registry_four,
        status: Some(four_status),
        ..Default::default()
    };

    vec![
        ("zero_providers", zero_providers),
        ("loading", loading),
        ("mixed_with_agy_neutral", mixed),
        ("details_expanded", expanded),
        ("ok_warning_error_korean_wrap", ok_warning_error_state),
        ("four_providers", four_providers),
    ]
}

const WINDOWS: [(f32, f32); 4] = [
    (400.0, 380.0),
    (960.0, 720.0),
    (1440.0, 900.0),
    (1920.0, 1080.0),
];

fn onboarding_scenes() -> Vec<(&'static str, SetupViewState)> {
    let mut scenes = sample_setup_states();
    let project = SetupViewState {
        step: SetupStep::Project,
        ..Default::default()
    };
    scenes.push(("first_project", project.clone()));
    scenes.push((
        "existing_projects",
        SetupViewState {
            existing_projects: 3,
            reopened: true,
            ..project.clone()
        },
    ));
    let mut failed = SetupViewState {
        project: Some(SetupProject {
            id: Some("map".to_string()),
            name: "우리 동네 지도".to_string(),
            path: "/Users/dev/Projects/우리 동네 지도".to_string(),
        }),
        ..project
    };
    failed.fail_save("설정을 저장하지 못했습니다. 설정 저장만 다시 시도하세요.".to_string());
    scenes.push(("save_failed", failed));
    scenes
}

fn measure_setup_scene(window: &mut Window, cx: &mut App) -> Result<usize, String> {
    let mut checked = 0usize;
    for (scenario, state) in onboarding_scenes() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for (width, height) in WINDOWS {
                let context = format!("{scenario}/{mode:?}@{width}x{height}");
                let probe: LayoutProbe = Arc::default();
                let scroll = ScrollHandle::new();
                let mut root = div()
                    .w(px(width))
                    .h(px(height))
                    .child(render_onboarding(
                        &state,
                        &scroll,
                        size(px(width), px(height)),
                        ThemePalette::for_mode(mode),
                        |_| {},
                        Some(probe.clone()),
                    ))
                    .into_any_element();
                root.prepaint_as_root(
                    point(px(0.0), px(0.0)),
                    size(
                        AvailableSpace::Definite(px(width)),
                        AvailableSpace::Definite(px(height)),
                    ),
                    window,
                    cx,
                );
                let map = probe.lock().expect("probe lock");
                let get = |key: &str| {
                    map.get(key)
                        .copied()
                        .ok_or_else(|| format!("{context}: missing {key}"))
                };
                let frame = Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)));
                let footer = get("page-footer")?;
                let view = get("page-scroll")?;
                let column = get("page-column")?;
                check_within(&format!("{context} footer"), footer, frame)?;
                if view.size.height < px(120.0) || view.bottom() > footer.top() + px(1.0) {
                    return Err(format!("{context}: content {view:?} footer {footer:?}"));
                }
                for key in ["page-nav-start", "page-nav-end", "page-nav-primary"] {
                    let button = get(key)?;
                    check_within(&format!("{context} {key}"), button, footer)?;
                }
                let primary = get("page-nav-primary")?;
                check_no_vertical_crush(&format!("{context} primary"), primary)?;
                if intersects(primary, get("page-nav-end")?) {
                    return Err(format!("{context}: footer buttons overlap"));
                }
                if column.left() < px(0.0) || column.right() > px(width) {
                    return Err(format!("{context}: column overflows {column:?}"));
                }
                let content_height = column.size.height;
                if content_height + px(1.0) < view.size.height
                    && (column.center().y - view.center().y).abs() > px(space::S6U)
                {
                    return Err(format!(
                        "{context}: short content is not centered {column:?}"
                    ));
                }
                for key in [
                    "page-item-name",
                    "page-item-action",
                    "page-command-text",
                    "page-command-actions",
                ] {
                    if let Some(bounds) = map.get(key).copied() {
                        check_no_vertical_crush(&format!("{context} {key}"), bounds)?;
                        if bounds.left() < column.left() - px(1.0)
                            || bounds.right() > column.right() + px(1.0)
                        {
                            return Err(format!("{context}: {key} overflows {bounds:?}"));
                        }
                    }
                }
                checked += 1;
            }
        }
    }
    Ok(checked)
}

fn sample_login_box_states() -> Vec<(&'static str, ProviderAccountsViewState, bool, bool)> {
    let mut env = HashMap::new();
    env.insert(
        "CLAUDE_CONFIG_DIR".to_string(),
        "/tmp/profiles/claude-work".to_string(),
    );
    env.insert(
        "CODEX_HOME".to_string(),
        "/tmp/profiles/codex-work".to_string(),
    );
    env.insert("AGY_HOME".to_string(), "/tmp/profiles/agy-work".to_string());
    let env_keys = vec![
        "CLAUDE_CONFIG_DIR".to_string(),
        "CODEX_HOME".to_string(),
        "AGY_HOME".to_string(),
    ];

    let with_env_and_notice = ProviderAccountsViewState {
        login_command: Some(AccountLoginCommandResponse {
            account_id: "acct-claude-2".to_string(),
            command: "claude login".to_string(),
            argv: vec!["claude".to_string(), "login".to_string()],
            env_keys: env_keys.clone(),
            env: env.clone(),
            cwd: "/tmp".to_string(),
            profile_dir: "/tmp/profiles/claude-work".to_string(),
        }),
        login_command_notice: Some(
            "격리 프로필 로그인 명령을 클립보드에 복사했습니다.".to_string(),
        ),
        ..Default::default()
    };

    let with_env_no_notice = ProviderAccountsViewState {
        login_command: with_env_and_notice.login_command.clone(),
        login_command_notice: None,
        ..Default::default()
    };

    let no_env_with_notice = ProviderAccountsViewState {
        login_command: Some(AccountLoginCommandResponse {
            account_id: "acct-codex-1".to_string(),
            command: "codex login".to_string(),
            argv: vec!["codex".to_string(), "login".to_string()],
            env_keys: Vec::new(),
            env: HashMap::new(),
            cwd: "/tmp".to_string(),
            profile_dir: String::new(),
        }),
        login_command_notice: Some(
            "원격 연결에서는 서버 경로로 로컬 터미널을 열 수 없어 로그인 명령을 클립보드에 복사했습니다.".to_string(),
        ),
        ..Default::default()
    };

    let no_env_no_notice = ProviderAccountsViewState {
        login_command: no_env_with_notice.login_command.clone(),
        login_command_notice: None,
        ..Default::default()
    };

    vec![
        ("env_and_notice", with_env_and_notice, true, true),
        ("env_no_notice", with_env_no_notice, true, false),
        ("no_env_with_notice", no_env_with_notice, false, true),
        ("no_env_no_notice", no_env_no_notice, false, false),
    ]
}

fn measure_provider_login_box(window: &mut Window, cx: &mut App) -> Result<usize, String> {
    let mut checked = 0usize;
    for (scenario, state, has_env, has_notice) in sample_login_box_states() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for width in [360.0_f32, 420.0, 520.0, 1080.0] {
                let probe: LayoutProbe = Arc::default();
                let view = render_provider_accounts_settings_observed(
                    &state,
                    palette,
                    |_| {},
                    Some(probe.clone()),
                );
                let mut root = div()
                    .w(px(width))
                    .px(px(24.0))
                    .child(view)
                    .into_any_element();
                root.prepaint_as_root(
                    point(px(0.0), px(0.0)),
                    size(
                        AvailableSpace::Definite(px(width)),
                        AvailableSpace::MinContent,
                    ),
                    window,
                    cx,
                );
                let map = probe.lock().expect("probe lock");
                let outer = *map
                    .get("acct-login-box-outer")
                    .ok_or("missing acct-login-box-outer")?;
                let first = *map
                    .get("acct-login-box-first")
                    .ok_or("missing acct-login-box-first")?;
                let cmd_box = *map
                    .get("acct-login-box-cmd")
                    .ok_or("missing acct-login-box-cmd")?;
                let last = *map
                    .get("acct-login-box-last")
                    .ok_or("missing acct-login-box-last")?;
                let title = *map
                    .get("acct-login-header-title")
                    .ok_or("missing acct-login-header-title")?;
                let actions = *map
                    .get("acct-login-header-actions")
                    .ok_or("missing acct-login-header-actions")?;

                let top_pad: f32 = (first.top() - outer.top()).into();
                let bottom_pad: f32 = (outer.bottom() - last.bottom()).into();
                if (top_pad - bottom_pad).abs() > 1.5 {
                    return Err(format!(
                        "provider_login_box/{scenario}/{mode:?}@{width}: asymmetric padding top={top_pad:.2} bottom={bottom_pad:.2}"
                    ));
                }
                check_no_vertical_crush("acct-login-box-first", first)?;
                check_no_vertical_crush("acct-login-box-last", last)?;
                check_no_vertical_crush("acct-login-header-title", title)?;
                check_no_vertical_crush("acct-login-header-actions", actions)?;
                check_no_vertical_crush("acct-login-box-cmd", cmd_box)?;
                check_within("acct-login-box-first", first, outer)?;
                check_within("acct-login-box-last", last, outer)?;
                check_within("acct-login-header-title", title, outer)?;
                check_within("acct-login-header-actions", actions, outer)?;
                check_within("acct-login-box-cmd", cmd_box, outer)?;
                if intersects(title, actions) {
                    return Err(format!(
                        "provider_login_box/{scenario}/{mode:?}@{width}: title overlaps actions"
                    ));
                }
                if has_env {
                    let env_row = *map
                        .get("acct-login-env-row")
                        .ok_or_else(|| format!("provider_login_box/{scenario}/{mode:?}@{width}: missing acct-login-env-row"))?;
                    check_no_vertical_crush("acct-login-env-row", env_row)?;
                    check_within("acct-login-env-row", env_row, outer)?;
                    let env_label = *map
                        .get("acct-login-env-label")
                        .ok_or("missing acct-login-env-label")?;
                    check_no_vertical_crush("acct-login-env-label", env_label)?;
                    check_within("acct-login-env-label", env_label, outer)?;
                    for key in [
                        "acct-login-env-chip-0",
                        "acct-login-env-chip-1",
                        "acct-login-env-chip-2",
                    ] {
                        let chip = *map.get(key).ok_or_else(|| format!("missing {key}"))?;
                        check_no_vertical_crush(key, chip)?;
                        check_within(key, chip, outer)?;
                        if key == "acct-login-env-chip-1" {
                            let cw: f32 = chip.size.width.into();
                            let ch: f32 = chip.size.height.into();
                            let single_line_max_h = desk_ui_kit::theme::type_scale::LH_XS3 * 1.8;
                            if width >= 420.0 {
                                let fills_row = cw >= f32::from(env_row.size.width) - 1.0;
                                if cw < 270.0
                                    || ch > if fills_row { 48.0 } else { single_line_max_h }
                                {
                                    return Err(format!(
                                        "provider_login_box/{scenario}/{mode:?}@{width}: {key} prematurely clamped/wrapped ({cw:.1}x{ch:.1})"
                                    ));
                                }
                            } else if cw < 240.0 || ch <= single_line_max_h {
                                return Err(format!(
                                    "provider_login_box/{scenario}/{mode:?}@{width}: {key} truncated instead of wrapping cleanly at narrow width ({cw:.1}x{ch:.1})"
                                ));
                            }
                        }
                    }
                }
                if has_notice {
                    let notice = *map
                        .get("acct-login-notice")
                        .ok_or_else(|| format!("provider_login_box/{scenario}/{mode:?}@{width}: missing acct-login-notice"))?;
                    check_no_vertical_crush("acct-login-notice", notice)?;
                    check_within("acct-login-notice", notice, outer)?;
                }
                let outer_w: f32 = outer.size.width.into();
                let outer_h: f32 = outer.size.height.into();
                let title_w: f32 = title.size.width.into();
                let actions_w: f32 = actions.size.width.into();
                let cmd_w: f32 = cmd_box.size.width.into();
                let env_chip_max_w: f32 = [
                    "acct-login-env-chip-0",
                    "acct-login-env-chip-1",
                    "acct-login-env-chip-2",
                ]
                .iter()
                .filter_map(|k| map.get(k))
                .map(|b| f32::from(b.size.width))
                .fold(0.0_f32, f32::max);
                let notice_w: f32 = map
                    .get("acct-login-notice")
                    .map(|b| f32::from(b.size.width))
                    .unwrap_or(0.0);
                println!(
                    "provider_login_box_layout {scenario}/{mode:?}@{width:.0}: box={outer_w:.1}x{outer_h:.1} pad_top={top_pad:.1} pad_bottom={bottom_pad:.1} delta={:.2} title_w={title_w:.1} actions_w={actions_w:.1} cmd_w={cmd_w:.1} env_chip_max_w={env_chip_max_w:.1} notice_w={notice_w:.1}",
                    (top_pad - bottom_pad).abs()
                );
                checked += 1;
            }
        }
    }
    Ok(checked)
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    let login_res = measure_provider_login_box(window, cx);
                    let setup_res = measure_setup_scene(window, cx);
                    let mut errors = Vec::new();
                    let setup_checks = match setup_res {
                        Ok(n) => n,
                        Err(err) => {
                            errors.push(format!("setup={err}"));
                            0
                        }
                    };
                    let login_checks = match login_res {
                        Ok(n) => n,
                        Err(err) => {
                            errors.push(format!("login={err}"));
                            0
                        }
                    };
                    if errors.is_empty() {
                        Ok((setup_checks, login_checks))
                    } else {
                        Err(errors.join(" | "))
                    }
                }));
                match outcome {
                    Ok(Ok((setup_checks, login_checks))) => {
                        println!(
                            "setup_onboarding_layout: passed ({setup_checks} setup + {login_checks} login-box CoreText/Taffy checks)"
                        );
                        std::process::exit(0);
                    }
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during setup onboarding layout check");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

pub fn run() {
    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(860.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| ProbeRoot),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
