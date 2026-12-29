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

use crate::bots_pane::LayoutProbe;
use crate::provider_accounts_view::{
    ProviderAccountsViewState, render_provider_accounts_settings_observed,
};
use crate::setup_view::{SetupViewState, render_setup_body_observed};
use crate::theme::{ThemeMode, ThemePalette, type_scale};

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
        error_message: Some("일시적인 네트워크 오류가 발생했습니다.".to_string()),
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
        error_message: Some("네트워크 연결이 불안정하거나 원격 서버 응답이 지연되어 상태 확인에 일부 오류가 발생했습니다.".to_string()),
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

fn measure_setup_scene(window: &mut Window, cx: &mut App) -> Result<usize, String> {
    let mut checked = 0usize;
    for (scenario, state) in sample_setup_states() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for width in [420.0_f32, 520.0, 720.0, 1080.0, 1280.0] {
                let probe: LayoutProbe = Arc::default();
                let scroll = ScrollHandle::new();
                let body = render_setup_body_observed(
                    &state,
                    &scroll,
                    palette,
                    |_| {},
                    Some(probe.clone()),
                );
                let mut root = div()
                    .w(px(width))
                    .h(px(860.0))
                    .flex()
                    .flex_col()
                    .child(body)
                    .into_any_element();
                root.prepaint_as_root(
                    point(px(0.0), px(0.0)),
                    size(
                        AvailableSpace::Definite(px(width)),
                        AvailableSpace::Definite(px(860.0)),
                    ),
                    window,
                    cx,
                );
                let map = probe.lock().expect("probe lock");
                let card = *map.get("setup-card-outer").ok_or_else(|| {
                    format!("{scenario}/{mode:?}@{width}: missing setup-card-outer")
                })?;
                let first = *map.get("setup-card-first-child").ok_or_else(|| {
                    format!("{scenario}/{mode:?}@{width}: missing setup-card-first-child")
                })?;
                let last = *map.get("setup-card-last-child").ok_or_else(|| {
                    format!("{scenario}/{mode:?}@{width}: missing setup-card-last-child")
                })?;

                let top_pad: f32 = (first.top() - card.top()).into();
                let bottom_pad: f32 = (card.bottom() - last.bottom()).into();
                if (top_pad - bottom_pad).abs() > 1.5 {
                    return Err(format!(
                        "{scenario}/{mode:?}@{width}: asymmetric card padding top={top_pad:.2} bottom={bottom_pad:.2}"
                    ));
                }

                let header_copy = *map
                    .get("setup-header-copy")
                    .ok_or("missing setup-header-copy")?;
                let header_refresh = *map
                    .get("setup-header-refresh")
                    .ok_or("missing setup-header-refresh")?;
                check_no_vertical_crush("setup-header-copy", header_copy)?;
                check_no_vertical_crush("setup-header-refresh", header_refresh)?;
                check_within("setup-header-copy", header_copy, card)?;
                check_within("setup-header-refresh", header_refresh, card)?;
                if intersects(header_copy, header_refresh) {
                    return Err(format!(
                        "{scenario}/{mode:?}@{width}: header copy and refresh button overlap"
                    ));
                }

                let specs = state.setup_tool_specs();
                let mut text_boxes = vec![header_copy];
                for (idx, spec) in specs.iter().enumerate() {
                    let (tk, bk, mck, mk, dk, dfk, dlk, ck, ak) = match idx {
                        0 => (
                            "setup-row-0-title",
                            "setup-row-0-badge",
                            "setup-row-0-meta-chip",
                            "setup-row-0-message",
                            "setup-row-0-details",
                            "setup-row-0-details-first",
                            "setup-row-0-details-last",
                            "setup-row-0-cmd",
                            "setup-row-0-actions",
                        ),
                        1 => (
                            "setup-row-1-title",
                            "setup-row-1-badge",
                            "setup-row-1-meta-chip",
                            "setup-row-1-message",
                            "setup-row-1-details",
                            "setup-row-1-details-first",
                            "setup-row-1-details-last",
                            "setup-row-1-cmd",
                            "setup-row-1-actions",
                        ),
                        2 => (
                            "setup-row-2-title",
                            "setup-row-2-badge",
                            "setup-row-2-meta-chip",
                            "setup-row-2-message",
                            "setup-row-2-details",
                            "setup-row-2-details-first",
                            "setup-row-2-details-last",
                            "setup-row-2-cmd",
                            "setup-row-2-actions",
                        ),
                        _ => (
                            "setup-row-3-title",
                            "setup-row-3-badge",
                            "setup-row-3-meta-chip",
                            "setup-row-3-message",
                            "setup-row-3-details",
                            "setup-row-3-details-first",
                            "setup-row-3-details-last",
                            "setup-row-3-cmd",
                            "setup-row-3-actions",
                        ),
                    };
                    let title = *map.get(tk).ok_or_else(|| format!("missing {tk}"))?;
                    let badge = *map.get(bk).ok_or_else(|| format!("missing {bk}"))?;
                    let msg = *map.get(mk).ok_or_else(|| format!("missing {mk}"))?;
                    let cmd = *map.get(ck).ok_or_else(|| format!("missing {ck}"))?;
                    let actions = *map.get(ak).ok_or_else(|| format!("missing {ak}"))?;

                    text_boxes.push(title);
                    text_boxes.push(cmd);

                    check_no_vertical_crush(tk, title)?;
                    check_no_vertical_crush(bk, badge)?;
                    check_no_vertical_crush(mk, msg)?;
                    check_no_vertical_crush(ck, cmd)?;
                    check_no_vertical_crush(ak, actions)?;
                    check_within(tk, title, card)?;
                    check_within(bk, badge, card)?;
                    check_within(mk, msg, card)?;
                    check_within(ck, cmd, card)?;
                    check_within(ak, actions, card)?;
                    if intersects(title, badge) {
                        return Err(format!("{scenario}/{mode:?}@{width}: {tk} overlaps {bk}"));
                    }
                    if intersects(cmd, actions) {
                        return Err(format!("{scenario}/{mode:?}@{width}: {ck} overlaps {ak}"));
                    }
                    if let Some(chip) = map.get(mck).copied() {
                        check_no_vertical_crush(mck, chip)?;
                        check_within(mck, chip, card)?;
                        if intersects(chip, badge) {
                            return Err(format!(
                                "{scenario}/{mode:?}@{width}: {mck} overlaps {bk}"
                            ));
                        }
                        if scenario == "ok_warning_error_korean_wrap" {
                            let cw: f32 = chip.size.width.into();
                            let ch: f32 = chip.size.height.into();
                            if idx == 0 {
                                if width >= 720.0 {
                                    if cw < 480.0 || ch > 22.0 {
                                        return Err(format!(
                                            "{scenario}/{mode:?}@{width}: {mck} prematurely clamped/wrapped at wide width ({cw:.1}x{ch:.1})"
                                        ));
                                    }
                                } else if cw < 280.0 || ch <= 20.0 {
                                    return Err(format!(
                                        "{scenario}/{mode:?}@{width}: {mck} failed to wrap cleanly at narrow width ({cw:.1}x{ch:.1})"
                                    ));
                                }
                            } else if idx == 1 && width >= 720.0 && (cw <= 220.0 || ch > 22.0) {
                                return Err(format!(
                                    "{scenario}/{mode:?}@{width}: {mck} prematurely clamped ({cw:.1}x{ch:.1})"
                                ));
                            }
                        }
                    }
                    let expects_details = state.expanded_details.contains(&spec.id)
                        && state
                            .status
                            .as_ref()
                            .and_then(|s| s.check_by_id(&spec.id))
                            .is_some_and(|c| c.detail.is_some() || !c.broken.is_empty());
                    if expects_details {
                        let details = *map
                            .get(dk)
                            .ok_or_else(|| format!("{scenario}/{mode:?}@{width}: missing {dk}"))?;
                        check_no_vertical_crush(dk, details)?;
                        check_within(dk, details, card)?;
                        let df = *map
                            .get(dfk)
                            .ok_or_else(|| format!("{scenario}/{mode:?}@{width}: missing {dfk}"))?;
                        let dl = *map
                            .get(dlk)
                            .ok_or_else(|| format!("{scenario}/{mode:?}@{width}: missing {dlk}"))?;
                        check_no_vertical_crush(dfk, df)?;
                        check_no_vertical_crush(dlk, dl)?;
                        check_within(dfk, df, details)?;
                        check_within(dlk, dl, details)?;
                    }
                }

                if state.error_message.is_some() {
                    let err_b = *map.get("setup-error-banner").ok_or_else(|| {
                        format!("{scenario}/{mode:?}@{width}: missing setup-error-banner")
                    })?;
                    check_no_vertical_crush("setup-error-banner", err_b)?;
                    check_within("setup-error-banner", err_b, card)?;
                }
                if state.notice_message.is_some() {
                    let notice_b = *map.get("setup-notice-banner").ok_or_else(|| {
                        format!("{scenario}/{mode:?}@{width}: missing setup-notice-banner")
                    })?;
                    check_no_vertical_crush("setup-notice-banner", notice_b)?;
                    check_within("setup-notice-banner", notice_b, card)?;
                }

                let footer_summary = *map
                    .get("setup-footer-summary")
                    .ok_or("missing setup-footer-summary")?;
                let footer_actions = *map
                    .get("setup-footer-actions")
                    .ok_or("missing setup-footer-actions")?;
                check_no_vertical_crush("setup-footer-summary", footer_summary)?;
                check_no_vertical_crush("setup-footer-actions", footer_actions)?;
                check_within("setup-footer-summary", footer_summary, card)?;
                check_within("setup-footer-actions", footer_actions, card)?;
                if intersects(footer_summary, footer_actions) {
                    return Err(format!(
                        "{scenario}/{mode:?}@{width}: footer summary overlaps actions"
                    ));
                }
                text_boxes.push(footer_summary);

                let card_w: f32 = card.size.width.into();
                let card_h: f32 = card.size.height.into();
                let card_top: f32 = card.top().into();
                let card_bottom: f32 = card.bottom().into();
                let last_bottom: f32 = last.bottom().into();
                let min_text_w = text_boxes
                    .iter()
                    .map(|b| f32::from(b.size.width))
                    .fold(f32::INFINITY, f32::min);
                let meta_w: f32 = map
                    .get("setup-row-0-meta-chip")
                    .map(|b| f32::from(b.size.width))
                    .unwrap_or(0.0);
                let msg0_h: f32 = map
                    .get("setup-row-0-message")
                    .map(|b| f32::from(b.size.height))
                    .unwrap_or(0.0);
                let details_w: f32 = map
                    .get("setup-row-1-details")
                    .or_else(|| map.get("setup-row-0-details"))
                    .map(|b| f32::from(b.size.width))
                    .unwrap_or(0.0);
                println!(
                    "setup_onboarding_layout {scenario}/{mode:?}@{width:.0}: card=[top={card_top:.1} bottom={card_bottom:.1} {card_w:.1}x{card_h:.1}] last_bottom={last_bottom:.1} pad_top={top_pad:.1} pad_bottom={bottom_pad:.1} delta={:.2} min_text_w={min_text_w:.1} meta_w={meta_w:.1} msg0_h={msg0_h:.1} details_w={details_w:.1}",
                    (top_pad - bottom_pad).abs()
                );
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
                            let single_line_max_h = type_scale::LH_XS3 * 1.8;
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

fn check_short_version_chip_single_line(
    context: &str,
    label: &str,
    chip: Bounds<Pixels>,
) -> Result<(), String> {
    let cw: f32 = chip.size.width.into();
    let ch: f32 = chip.size.height.into();
    let max_single_line_h = type_scale::LH_XS3 * 1.8;
    if ch > max_single_line_h {
        return Err(format!(
            "{context}: {label} wrapped past single-line height ({cw:.1}x{ch:.1}, max_h={max_single_line_h:.1})"
        ));
    }
    if cw < 32.0 || cw <= ch {
        return Err(format!(
            "{context}: {label} lacked horizontal width for short version ({cw:.1}x{ch:.1})"
        ));
    }
    Ok(())
}

fn unauthenticated_version_only_state() -> SetupViewState {
    let status = SetupStatusResponse {
        checked_at: Some("2026-12-21T10:00:00Z".to_string()),
        setup_completed: false,
        setup: None,
        ready: false,
        checks: vec![
            SetupCheck {
                id: "claude".to_string(),
                label: "Claude Code".to_string(),
                state: SetupCheckState::Missing,
                installed: true,
                version: Some("2.1.100".to_string()),
                executable_path: Some("/usr/local/bin/claude".to_string()),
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
                    command: "claude login".to_string(),
                    args: vec!["login".to_string()],
                    hint: None,
                    url: None,
                }),
                duration_ms: 24,
            },
            SetupCheck {
                id: "codex".to_string(),
                label: "Codex".to_string(),
                state: SetupCheckState::Missing,
                installed: true,
                version: Some("0.42.0".to_string()),
                executable_path: Some("/opt/homebrew/bin/codex".to_string()),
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
                    command: "codex login".to_string(),
                    args: vec!["login".to_string()],
                    hint: None,
                    url: None,
                }),
                duration_ms: 18,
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
                duration_ms: 5,
            },
        ],
        warnings: Vec::new(),
    };

    SetupViewState {
        registry: sample_registry(false),
        status: Some(status),
        ..Default::default()
    }
}

fn measure_unauthenticated_version_only(
    window: &mut Window,
    cx: &mut App,
) -> Result<usize, String> {
    let state = unauthenticated_version_only_state();
    let mut checked = 0usize;
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for width in [420.0_f32, 720.0, 1280.0] {
            let context = format!("unauthenticated_version_only/{mode:?}@{width:.0}");
            let probe: LayoutProbe = Arc::default();
            let scroll = ScrollHandle::new();
            let body =
                render_setup_body_observed(&state, &scroll, palette, |_| {}, Some(probe.clone()));
            let mut root = div()
                .w(px(width))
                .h(px(860.0))
                .flex()
                .flex_col()
                .child(body)
                .into_any_element();
            root.prepaint_as_root(
                point(px(0.0), px(0.0)),
                size(
                    AvailableSpace::Definite(px(width)),
                    AvailableSpace::Definite(px(860.0)),
                ),
                window,
                cx,
            );
            let map = probe.lock().expect("probe lock");
            let card = *map
                .get("setup-card-outer")
                .ok_or_else(|| format!("{context}: missing setup-card-outer"))?;

            for (chip_key, badge_key) in [
                ("setup-row-0-meta-chip", "setup-row-0-badge"),
                ("setup-row-1-meta-chip", "setup-row-1-badge"),
            ] {
                let chip = *map
                    .get(chip_key)
                    .ok_or_else(|| format!("{context}: missing {chip_key}"))?;
                let badge = *map
                    .get(badge_key)
                    .ok_or_else(|| format!("{context}: missing {badge_key}"))?;
                check_no_vertical_crush(chip_key, chip)?;
                check_within(chip_key, chip, card)?;
                if intersects(chip, badge) {
                    return Err(format!("{context}: {chip_key} overlaps {badge_key}"));
                }
                check_short_version_chip_single_line(&context, chip_key, chip)?;
            }

            let footer_summary = *map
                .get("setup-footer-summary")
                .ok_or_else(|| format!("{context}: missing setup-footer-summary"))?;
            let footer_actions = *map
                .get("setup-footer-actions")
                .ok_or_else(|| format!("{context}: missing setup-footer-actions"))?;
            check_no_vertical_crush("setup-footer-summary", footer_summary)?;
            check_no_vertical_crush("setup-footer-actions", footer_actions)?;
            check_within("setup-footer-summary", footer_summary, card)?;
            check_within("setup-footer-actions", footer_actions, card)?;
            if intersects(footer_summary, footer_actions) {
                return Err(format!("{context}: footer summary overlaps actions"));
            }

            let chip0 = map["setup-row-0-meta-chip"];
            let chip1 = map["setup-row-1-meta-chip"];
            let chip0_w: f32 = chip0.size.width.into();
            let chip0_h: f32 = chip0.size.height.into();
            let chip1_w: f32 = chip1.size.width.into();
            let chip1_h: f32 = chip1.size.height.into();
            println!(
                "setup_unauth_version_layout {context}: chip0={chip0_w:.1}x{chip0_h:.1} chip1={chip1_w:.1}x{chip1_h:.1}"
            );
            checked += 1;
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
                    let version_res = measure_unauthenticated_version_only(window, cx);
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
                    let version_checks = match version_res {
                        Ok(n) => n,
                        Err(err) => {
                            errors.push(format!("unauth_version={err}"));
                            0
                        }
                    };
                    if errors.is_empty() {
                        Ok((setup_checks, login_checks, version_checks))
                    } else {
                        Err(errors.join(" | "))
                    }
                }));
                match outcome {
                    Ok(Ok((setup_checks, login_checks, version_checks))) => {
                        println!(
                            "setup_onboarding_layout: passed ({setup_checks} setup + {login_checks} login-box + {version_checks} unauth-version CoreText/Taffy checks)"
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
