use std::collections::HashSet;

use desk_protocol::{
    BrokenExecutable, BrokenExecutableCode, ProviderDescriptorDto, ProviderRegistry, SetupCheck,
    SetupCheckState, SetupCommand, SetupStatusResponse, SetupWarning,
};
use gpui::{IntoElement, ScrollHandle};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::setup_view::{SetupViewState, render_setup_body};
use crate::theme::ThemePalette;

const SOURCES: &[&str] = &["setup_view.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SetupView, SOURCES;
    "typical", Typical, typical, || sv(&["다시 확인", "Claude Code", "Codex CLI"]), None;
    "empty", Empty, empty, || sv(&["다시 확인", "준비된 프로바이더 0개 · 지금 로그인하거나 나중에 설정에서 다시 열 수 있습니다."]), None;
    "loading", Busy, loading, || sv(&["확인 중…", "설치된 CLI 상태를 확인하고 있습니다. 지금 건너뛰고 나중에 설정해도 됩니다."]), None;
    "error", Blocked, error, || sv(&["다시 확인", "CLI 상태 점검에 실패했습니다."]), None;
    "long-text", LongText, long_text, || sv(&["다시 확인", "매우긴커스텀도구이름-사내인증게이트웨이CLI-01"]), None;
    "broken-install", Blocked, broken_install, || sv(&["깨진 설치", "터미널에서 설치", "[끊긴 링크] /Users/dev/.npm-global/bin/claude — 없는 파일을 가리킵니다 (/Users/dev/.npm-global/bin/../lib/node_modules/@anthropic-ai/claude-code/cli.js)", "준비 완료 · PATH 앞쪽에서 찾은 깨진 사본 1개를 건너뛰었습니다", "[실행 권한 없음] /opt/homebrew/bin/codex — 실행 권한이 없습니다"]), None;
);

fn broken_install(fx: &mut FixtureCx) -> GalleryView {
    let mut claude = check(
        "claude",
        "Claude Code",
        SetupCheckState::Error,
        false,
        None,
        "Claude Code가 설치되어 있지만 깨졌습니다: `/Users/dev/.npm-global/bin/claude` 없는 파일을 가리킵니다. 다시 설치하거나 남은 shim을 지우세요",
    );
    claude.broken = vec![BrokenExecutable {
        path: "/Users/dev/.npm-global/bin/claude".into(),
        code: Some(BrokenExecutableCode::DanglingLink),
        reason: "없는 파일을 가리킵니다".into(),
        target: Some(
            "/Users/dev/.npm-global/bin/../lib/node_modules/@anthropic-ai/claude-code/cli.js"
                .into(),
        ),
    }];
    claude.fix = Some(SetupCommand {
        kind: "install".into(),
        command: "npm install -g @anthropic-ai/claude-code".into(),
        args: Vec::new(),
        hint: None,
        url: None,
    });
    let mut codex = check(
        "codex",
        "Codex CLI",
        SetupCheckState::Ok,
        true,
        Some(true),
        "준비 완료",
    );
    codex.broken = vec![BrokenExecutable {
        path: "/opt/homebrew/bin/codex".into(),
        code: Some(BrokenExecutableCode::NotExecutable),
        reason: "실행 권한이 없습니다".into(),
        target: None,
    }];
    let mut state = SetupViewState {
        registry: sample_registry(),
        status: Some(SetupStatusResponse {
            checks: vec![claude, codex],
            ..Default::default()
        }),
        ..Default::default()
    };
    state.expanded_details.insert("claude".into());
    state.expanded_details.insert("codex".into());
    view_from_state(fx, state)
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let mut state = SetupViewState {
        registry: sample_registry(),
        status: Some(SetupStatusResponse {
            ready: true,
            checks: vec![
                check(
                    "claude",
                    "Claude Code",
                    SetupCheckState::Ok,
                    true,
                    Some(true),
                    "준비 완료",
                ),
                check(
                    "codex",
                    "Codex CLI",
                    SetupCheckState::Warning,
                    true,
                    Some(false),
                    "로그인이 필요합니다",
                ),
            ],
            ..Default::default()
        }),
        ..Default::default()
    };
    state.expanded_details.insert("codex".into());
    view_from_state(fx, state)
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    let state = SetupViewState {
        registry: sample_registry(),
        status: Some(SetupStatusResponse::default()),
        ..Default::default()
    };
    view_from_state(fx, state)
}

fn loading(fx: &mut FixtureCx) -> GalleryView {
    let state = SetupViewState {
        registry: sample_registry(),
        loading: true,
        ..Default::default()
    };
    view_from_state(fx, state)
}

fn error(fx: &mut FixtureCx) -> GalleryView {
    let state = SetupViewState {
        registry: sample_registry(),
        status: Some(SetupStatusResponse {
            checks: vec![check(
                "claude",
                "Claude Code",
                SetupCheckState::Error,
                false,
                None,
                "실행 파일 손상",
            )],
            warnings: vec![SetupWarning {
                id: "w-1".into(),
                message: "PATH에서 CLI 바이너리를 찾지 못했습니다.".into(),
            }],
            ..Default::default()
        }),
        error_message: Some("CLI 상태 점검에 실패했습니다.".into()),
        ..Default::default()
    };
    view_from_state(fx, state)
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let mut expanded = HashSet::new();
    expanded.insert("custom".into());
    let state = SetupViewState {
        registry: ProviderRegistry::new(vec![ProviderDescriptorDto {
            id: "custom".into(),
            display_name: "매우긴커스텀도구이름-사내인증게이트웨이CLI-01".into(),
            setup_label: "매우긴커스텀도구이름-사내인증게이트웨이CLI-01".into(),
            setup_subtitle:
                "https://auth.internal.example.com/cli/login 엔드포인트로 SSO 세션을 초기화합니다."
                    .into(),
            ..Default::default()
        }]),
        status: Some(SetupStatusResponse {
            checks: vec![SetupCheck {
                id: "custom".into(),
                label: "매우긴커스텀도구이름-사내인증게이트웨이CLI-01".into(),
                state: SetupCheckState::Ok,
                installed: true,
                version: Some("2.4.0-enterprise".into()),
                executable_path: Some(
                    "/usr/local/bin/very-long-internal-gateway-cli-binary".into(),
                ),
                logged_in: Some(true),
                auth_method: Some("sso".into()),
                account: Some("platform-oncall@internal.example.com".into()),
                login_expires_at: None,
                message: "정상 연결됨".into(),
                detail: Some("https://auth.internal.example.com/cli/status?env=prod-kr-01".into()),
                broken: Vec::new(),
                fix: Some(SetupCommand {
                    kind: "terminal".into(),
                    command: "af-gateway".into(),
                    args: vec!["login".into()],
                    hint: None,
                    url: None,
                }),
                login_deferred_to_session: false,
                duration_ms: 42,
            }],
            ..Default::default()
        }),
        expanded_details: expanded,
        ..Default::default()
    };
    view_from_state(fx, state)
}

fn view_from_state(fx: &mut FixtureCx, state: SetupViewState) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    Box::new(move || render_setup_body(&state, &scroll, palette, |_| {}).into_any_element())
}

fn sample_registry() -> ProviderRegistry {
    ProviderRegistry::new(vec![
        ProviderDescriptorDto {
            id: "claude".into(),
            display_name: "Claude".into(),
            setup_label: "Claude Code".into(),
            setup_subtitle: "Anthropic CLI".into(),
            ..Default::default()
        },
        ProviderDescriptorDto {
            id: "codex".into(),
            display_name: "Codex".into(),
            setup_label: "Codex CLI".into(),
            setup_subtitle: "OpenAI CLI".into(),
            ..Default::default()
        },
    ])
}

fn check(
    id: &str,
    label: &str,
    state: SetupCheckState,
    installed: bool,
    logged_in: Option<bool>,
    message: &str,
) -> SetupCheck {
    SetupCheck {
        id: id.into(),
        label: label.into(),
        state,
        installed,
        version: installed.then(|| "1.2.3".into()),
        executable_path: installed.then(|| format!("/usr/local/bin/{id}")),
        logged_in,
        auth_method: None,
        account: logged_in.filter(|v| *v).map(|_| "dev@agentflow.dev".into()),
        login_expires_at: None,
        message: message.into(),
        detail: None,
        broken: Vec::new(),
        fix: None,
        login_deferred_to_session: false,
        duration_ms: 15,
    }
}
