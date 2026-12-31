use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use clap::Parser;
use desk_protocol::{
    BrokenExecutable, BrokenExecutableCode, ProviderDescriptorDto, ProviderRegistry, SetupCheck,
    SetupCheckState, SetupCommand, SetupStatusResponse,
};
use gpui::{AppContext, Context, Entity, IntoElement, Render, ScrollHandle, Window, px, size};

use super::{rt, sv};
use crate::backend::BackendController;
use crate::cli::Args;
use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::setup_view::{SetupProject, SetupStep, SetupViewState, render_onboarding};
use crate::theme::{ThemeMode, ThemePalette, dim};
use crate::{BenchTracker, CenterMode, ConnectionMode, DeskApp};

const SOURCES: &[&str] = &["setup_view.rs", "ui_components/page.rs"];
const WINDOW_SOURCES: &[&str] = &["onboarding.rs", "setup_view.rs", "ui_components/page.rs"];

macro_rules! setup_entries {
    ($($st:literal, $cls:ident, $src:expr, $b:expr, $e:expr;)*) => {
        &[$(GalleryEntry {
            screen: ScreenId::SetupView,
            state: $st,
            class: StateClass::$cls,
            build: $b,
            viewports: ViewportSet::DEFAULT,
            themes: ThemeSet::DEFAULT,
            sources: $src,
            expect: Some($e),
            min_nodes: None,
        }),*]
    };
}

pub const ENTRIES: &[GalleryEntry] = setup_entries!(
    "typical", Typical, SOURCES, typical, || sv(&["사용할 도구를 연결하세요", "Claude Code", "Codex CLI", "로그인", "건너뛰기", "다음"]);
    "window", Typical, WINDOW_SOURCES, onboarding_window, || sv(&["id:desk-app-root", "사용할 도구를 연결하세요", "Claude Code", "Codex CLI", "로그인", "건너뛰기", "다음"]);
    "empty", Empty, SOURCES, empty, || sv(&["확인하지 못함", "준비된 도구가 없어요. 건너뛰고 나중에 연결해도 돼요."]);
    "loading", Busy, SOURCES, loading, || sv(&["확인 중…", "설치와 로그인 상태를 확인하고 있어요."]);
    "error", Blocked, SOURCES, error, || sv(&["도구 상태를 확인하지 못했어요", "CLI 상태 점검에 실패했습니다.", "다시 확인"]);
    "long-text", LongText, SOURCES, long_text, || sv(&["매우긴커스텀도구이름-사내인증게이트웨이CLI-01", "준비됨 · platform-oncall@internal.example.com · 2.4.0-enterprise"]);
    "broken-install", Blocked, SOURCES, broken_install, || sv(&["깨진 설치", "다시 설치", "터미널에서 열기", "[끊긴 링크] /Users/dev/.npm-global/bin/claude — 없는 파일을 가리킵니다 (/Users/dev/.npm-global/bin/../lib/node_modules/@anthropic-ai/claude-code/cli.js)", "준비 완료 · PATH 앞쪽에서 찾은 깨진 사본 1개를 건너뛰었습니다", "[실행 권한 없음] /opt/homebrew/bin/codex — 실행 권한이 없습니다"]);
    "first-project", Empty, SOURCES, first_project, || sv(&["첫 프로젝트를 추가하세요", "아직 프로젝트가 없어요", "이전", "건너뛰기", "프로젝트 추가"]);
    "save-failed", Blocked, SOURCES, save_failed, || sv(&["우리 동네 지도", "설정을 저장하지 못했어요", "서버 저장 실패 (500)", "다시 시도", "시작하기"]);
    "reopened", Typical, SOURCES, reopened, || sv(&["닫기", "사용할 도구를 연결하세요", "다음"]);
);

struct OnboardingWindowPreview {
    desk: Option<Entity<DeskApp>>,
    theme: ThemeMode,
    state: SetupViewState,
}

impl Render for OnboardingWindowPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let theme = self.theme;
        let state = self.state.clone();
        let desk = self.desk.get_or_insert_with(|| {
            let (ui_tx, ui_rx) = async_channel::unbounded();
            let backend = Arc::new(BackendController::new(rt(), ui_tx));
            let bench = Arc::new(Mutex::new(BenchTracker::start_from(
                std::time::Instant::now(),
                None,
                None,
            )));
            let args = Args::parse_from(["desk-gpui", "--home", "/nonexistent-af-gallery-home"]);
            cx.new(|cx| {
                let mut app = DeskApp::new(
                    window,
                    cx,
                    &args,
                    backend,
                    bench,
                    ui_rx,
                    Some("offline".to_string()),
                    ConnectionMode::Local {
                        is_standalone: false,
                        identity: None,
                    },
                    None,
                    None,
                );
                app.theme_mode = theme;
                app.center_mode = CenterMode::Setup;
                app.setup_state = state;
                app.pending_setup_focus = false;
                app
            })
        });
        desk.update(cx, |app, cx| {
            app.render_onboarding_window(palette, window, cx)
        })
    }
}

fn onboarding_window(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let state = typical_state();
    let preview = fx.app.new(|_| OnboardingWindowPreview {
        desk: None,
        theme,
        state,
    });
    Box::new(move || preview.clone().into_any_element())
}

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

fn first_project(fx: &mut FixtureCx) -> GalleryView {
    view_from_state(
        fx,
        SetupViewState {
            step: SetupStep::Project,
            ..Default::default()
        },
    )
}

fn save_failed(fx: &mut FixtureCx) -> GalleryView {
    let mut state = SetupViewState {
        step: SetupStep::Project,
        project: Some(SetupProject {
            id: Some("map".into()),
            name: "우리 동네 지도".into(),
            path: "~/Projects/우리 동네 지도".into(),
        }),
        ..Default::default()
    };
    state.fail_save("서버 저장 실패 (500)".into());
    view_from_state(fx, state)
}

fn reopened(fx: &mut FixtureCx) -> GalleryView {
    let state = SetupViewState {
        reopened: true,
        ..typical_state()
    };
    view_from_state(fx, state)
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    view_from_state(fx, typical_state())
}

fn typical_state() -> SetupViewState {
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
    state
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
        status_error: Some("CLI 상태 점검에 실패했습니다.".into()),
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
    let viewport = size(px(dim::legacy::D860), px(dim::legacy::D860));
    Box::new(move || {
        render_onboarding(&state, &scroll, viewport, palette, |_| {}, None).into_any_element()
    })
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
