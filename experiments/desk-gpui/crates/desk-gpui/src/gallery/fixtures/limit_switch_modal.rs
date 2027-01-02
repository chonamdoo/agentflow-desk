use desk_protocol::{ProviderRegistry, realtime::ProviderLimitReachedNotice};
use gpui::{IntoElement, ScrollHandle};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::limit_switch_modal::{
    LimitSwitchDialogHandlers, LimitSwitchModalState, render_limit_switch_dialog,
};
use crate::model_picker::{PickerModelOption, PickerProvider};
use crate::theme::ThemePalette;

const SOURCES: &[&str] = &["limit_switch_modal.rs"];
const LONG_MESSAGE: &str = "현재 계정의 주간 사용 한도에 도달하여 백업 프로바이더와 장문 세션 컨텍스트 인계 옵션을 함께 확인해 주세요.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(LimitSwitchModal, SOURCES;
    "typical", Typical, typical, || sv(&["codex 사용 한도 도달", "전환 후 계속", "닫기"]), None;
    "dense", Dense, dense, || sv(&["codex 사용 한도 도달", "Anthropic Claude", "추론 강도"]), None;
    "blocked", Blocked, blocked, || sv(&["전환 요청이 일시적으로 거절되었습니다."]), None;
    "busy", Busy, busy, || sv(&["전환 중…"]), None;
    "long-text", LongText, long_text, || sv(&[LONG_MESSAGE]), None;
);

fn sample_provider(
    id: &str,
    display_name: &str,
    model_id: &str,
    model_label: &str,
) -> PickerProvider {
    PickerProvider {
        id: id.to_string(),
        display_name: display_name.to_string(),
        supports_effort: true,
        discovery_status: Some("live".to_string()),
        discovery_error: None,
        discovery_failure_kind: None,
        omitted_model_count: 0,
        omitted_model_reasons: Vec::new(),
        models: vec![
            PickerModelOption {
                id: model_id.to_string(),
                label: model_label.to_string(),
                resolved_id: Some(model_id.to_string()),
                description: Some("기본 전환 대상 모델".to_string()),
                efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                default_effort: Some("high".to_string()),
                is_default: true,
                service_tiers: Vec::new(),
            },
            PickerModelOption {
                id: format!("{model_id}-fast"),
                label: format!("{model_label} Fast"),
                resolved_id: Some(format!("{model_id}-fast")),
                description: Some("응답 속도 우선 모델".to_string()),
                efforts: vec!["low".to_string(), "high".to_string()],
                default_effort: Some("low".to_string()),
                is_default: false,
                service_tiers: Vec::new(),
            },
        ],
        dropped_models: Default::default(),
    }
}

fn build_state(
    message: &str,
    resets_at: Option<&str>,
    session_title: Option<&str>,
    dense_providers: bool,
    patch_gen: Option<u64>,
    error: Option<&str>,
) -> LimitSwitchModalState {
    let mut providers = vec![sample_provider(
        "claude",
        "Anthropic Claude",
        "claude-sonnet-4-6",
        "Claude Sonnet 4.6",
    )];
    if dense_providers {
        providers.push(sample_provider(
            "gemini",
            "Google Gemini",
            "gemini-2.5-pro",
            "Gemini 2.5 Pro",
        ));
    }
    let notice = ProviderLimitReachedNotice {
        session_id: "sess-1".to_string(),
        project_id: Some("proj-1".to_string()),
        provider: "codex".to_string(),
        model: Some("gpt-5".to_string()),
        role: "agent".to_string(),
        message: message.to_string(),
        resets_at: resets_at.map(str::to_string),
        last_prompt: "이전 PR 리뷰 요약을 계속 진행해 주세요.".to_string(),
    };
    let mut state = LimitSwitchModalState::new(ProviderRegistry::default(), notice, &providers)
        .expect("limit switch preview state");
    state.session_title = session_title.map(str::to_string);
    state.patch_gen = patch_gen;
    state.error = error.map(str::to_string);
    state
}

fn build_view(fx: &mut FixtureCx, state: LimitSwitchModalState) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    Box::new(move || {
        render_limit_switch_dialog(
            &state,
            &scroll,
            None,
            palette,
            LimitSwitchDialogHandlers::default(),
        )
        .into_any_element()
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_view(
        fx,
        build_state(
            "기본 모델 사용 한도에 도달했습니다.",
            Some("2026-12-09 00:00 KST"),
            Some("릴리즈 검증 작업"),
            false,
            None,
            None,
        ),
    )
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_view(
        fx,
        build_state(
            "기본 모델 사용 한도에 도달했습니다.",
            Some("2026-12-09 00:00 KST"),
            Some("새 일반 대화 · 멀티 프로바이더 검증"),
            true,
            None,
            None,
        ),
    )
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    build_view(
        fx,
        build_state(
            "기본 모델 사용 한도에 도달했습니다.",
            None,
            Some("릴리즈 검증 작업"),
            false,
            None,
            Some("전환 요청이 일시적으로 거절되었습니다."),
        ),
    )
}

fn busy(fx: &mut FixtureCx) -> GalleryView {
    build_view(
        fx,
        build_state(
            "선택한 모델로 세션을 전환하는 중입니다.",
            None,
            Some("릴리즈 검증 작업"),
            false,
            Some(1),
            None,
        ),
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_view(
        fx,
        build_state(
            LONG_MESSAGE,
            Some("2026-12-09T09:00:00+09:00"),
            Some("매우긴세션제목-배포전회귀검증및보안감사결과종합요약리포트작성"),
            true,
            None,
            None,
        ),
    )
}
