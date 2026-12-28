use std::sync::Arc;

use desk_protocol::HomeProjectCandidate;
use gpui::{ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, space};
use crate::ui_components::home_project_request::{
    HomeProjectRequestUiState, HomeProjectTarget, format_home_project_request_error_ko,
    render_home_project_request_card, render_home_target_bar,
};

const SOURCES: &[&str] = &["ui_components/home_project_request.rs"];

const LONG_PROJECT_NAME: &str =
    "결제 서비스 정산 파이프라인 재구성 및 월말 마감 자동화 검증 프로젝트";
const LONG_CONTENT: &str = "지난주 배포 이후 월말 정산 배치가 두 번 연속 지연됐어요. /Users/demo/workspace/agentflow-desk/server-rs/crates/af-desk-server 로그를 확인하고 재시도 정책과 알림 기준을 함께 정리해서 이번 주 안에 PR로 올려 주세요.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(HomeProjectRequest, SOURCES;
    "typical", Typical, typical, || sv(&["PM 직접 요청 대상", "프로젝트 없음", "PM에 전달됨", "결제 서비스 PM에게 요청을 전달했어요", "프로젝트 열기", "id:home-project-delivered-open"]), None;
    "empty", Empty, empty, || sv(&["PM 직접 요청 대상", "프로젝트 없음", "프로젝트 선택 필요", "선택할 수 있는 활성 프로젝트가 없어요. 먼저 프로젝트를 추가해 주세요.", "!id:home-project-candidate-btn-0"]), None;
    "dense", Dense, dense, || sv(&["+3개 · /pm 이름으로 지정", "같은 이름의 프로젝트가 여러 개 있어요. 요청을 전달할 프로젝트를 선택해 주세요.", "모바일 앱"]), None;
    "busy", Busy, busy, || sv(&["요청 전달 중", "결제 서비스 PM에게 요청 전달 중", "모바일 앱 전달 중..."]), None;
    "blocked", Blocked, blocked, || sv(&["전달 실패", "결제 서비스 요청을 전달하지 못했어요", "전체 정지가 켜져 있어 요청을 전달할 수 없어요. 정지를 해제한 뒤 다시 시도해 주세요.", "선택한 프로젝트가 후보 목록에 없어요. 후보 중에서 다시 선택해 주세요."]), None;
    "long-text", LongText, long_text, || sv(&["PM에 전달됨", LONG_CONTENT]), None;
);

fn target(id: &str, name: &str) -> HomeProjectTarget {
    HomeProjectTarget {
        project_id: id.to_string(),
        project_name: name.to_string(),
        target_epoch: Some(format!("epoch-{id}")),
    }
}

fn candidate(id: &str, name: &str) -> HomeProjectCandidate {
    HomeProjectCandidate {
        project_id: id.to_string(),
        project_name: name.to_string(),
        target_epoch: format!("epoch-{id}"),
    }
}

fn base_targets() -> Vec<HomeProjectTarget> {
    vec![
        target("proj-pay", "결제 서비스"),
        target("proj-app", "모바일 앱"),
        target("proj-web", "웹 대시보드"),
    ]
}

fn ambiguous(
    reason: &str,
    candidates: Vec<HomeProjectCandidate>,
    confirming_project_id: Option<&str>,
    error: Option<String>,
) -> HomeProjectRequestUiState {
    HomeProjectRequestUiState::Ambiguous {
        binding_id: "bind-demo".to_string(),
        reason: reason.to_string(),
        content: "로그인 화면 오류 리포트 정리해 주세요".to_string(),
        model_selection: None,
        candidates,
        confirming_project_id: confirming_project_id.map(str::to_string),
        error,
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let delivered = HomeProjectRequestUiState::Delivered {
        binding_id: "bind-demo".to_string(),
        project_id: "proj-pay".to_string(),
        project_name: "결제 서비스".to_string(),
        session_id: "sess-demo".to_string(),
        content: "환불 API 응답 지연 원인을 확인해 주세요".to_string(),
    };
    view(fx, base_targets(), Some("proj-pay"), vec![delivered])
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    view(
        fx,
        Vec::new(),
        None,
        vec![ambiguous("no_match", Vec::new(), None, None)],
    )
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let names = [
        "결제 서비스",
        "모바일 앱",
        "웹 대시보드",
        "데이터 파이프라인",
        "검색 개선",
        "알림 센터",
        "관리자 콘솔",
        "인증 서버",
        "문서 사이트",
    ];
    let targets = names
        .iter()
        .enumerate()
        .map(|(ix, name)| target(&format!("proj-{ix}"), name))
        .collect();
    let candidates = vec![
        candidate("proj-app-ios", "모바일 앱"),
        candidate("proj-app-android", "모바일 앱 (Android)"),
        candidate("proj-app-legacy", "모바일 앱 레거시"),
        candidate("proj-app-design", "모바일 앱 디자인 시스템"),
        candidate("proj-app-qa", "모바일 앱 QA"),
    ];
    view(
        fx,
        targets,
        Some("proj-7"),
        vec![ambiguous("multiple_matches", candidates, None, None)],
    )
}

fn busy(fx: &mut FixtureCx) -> GalleryView {
    let sending = HomeProjectRequestUiState::Sending {
        target_label: "결제 서비스".to_string(),
        content: "환불 API 응답 지연 원인을 확인해 주세요".to_string(),
    };
    let confirming = ambiguous(
        "multiple_matches",
        vec![
            candidate("proj-app", "모바일 앱"),
            candidate("proj-app-legacy", "모바일 앱 레거시"),
        ],
        Some("proj-app"),
        None,
    );
    view(
        fx,
        base_targets(),
        Some("proj-pay"),
        vec![sending, confirming],
    )
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let failed = HomeProjectRequestUiState::Failed {
        target_label: "결제 서비스".to_string(),
        content: "환불 API 응답 지연 원인을 확인해 주세요".to_string(),
        message: format_home_project_request_error_ko("estop_active"),
    };
    let rejected = ambiguous(
        "released_name",
        vec![
            candidate("proj-app", "모바일 앱"),
            candidate("proj-web", "웹 대시보드"),
        ],
        None,
        Some(format_home_project_request_error_ko("target_not_candidate")),
    );
    view(fx, base_targets(), None, vec![failed, rejected])
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let targets = vec![
        target("proj-long", LONG_PROJECT_NAME),
        target("proj-app", "모바일 앱"),
    ];
    let delivered = HomeProjectRequestUiState::Delivered {
        binding_id: "bind-demo".to_string(),
        project_id: "proj-long".to_string(),
        project_name: LONG_PROJECT_NAME.to_string(),
        session_id: "sess-demo".to_string(),
        content: LONG_CONTENT.to_string(),
    };
    view(fx, targets, Some("proj-long"), vec![delivered])
}

fn view(
    fx: &mut FixtureCx,
    targets: Vec<HomeProjectTarget>,
    selected: Option<&'static str>,
    states: Vec<HomeProjectRequestUiState>,
) -> GalleryView {
    let (theme, palette, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    Box::new(move || {
        let bar = render_home_target_bar(&targets, selected, palette, Arc::new(|_| {}));
        let mut stack = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(bar);
        for state in &states {
            if let Some(card) = render_home_project_request_card(
                state,
                palette,
                Arc::new(|_| {}),
                Arc::new(|| {}),
                Arc::new(|_| {}),
            ) {
                stack = stack.child(card);
            }
        }
        centered_scroll("gallery-home-project-request-scroll", &scroll, theme, stack)
    })
}
