use std::sync::Arc;

use desk_protocol::ProjectAddFailure;
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::add_project_modal::{AddProjectModal, AddProjectTab};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["add_project_modal.rs"];

const LONG_STARTER_PROMPT: &str = "https://git.internal.example.com/organizations/platform-engineering/services/very-long-monorepo-project-name.git 초기 브랜치 점검";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(AddProjectModal, SOURCES;
    "typical", Typical, typical, || sv(&["프로젝트 추가", "로컬 폴더", "Git 저장소 클론", "PM 방에서 전달된 새 저장소 작업"]), None;
    "empty", Empty, empty, || sv(&["프로젝트 추가", "폴더 경로", "취소"]), None;
    "submitting", Busy, submitting, || sv(&["프로젝트 추가", "클론 중…"]), None;
    "error", Blocked, error, || sv(&["프로젝트 추가", "저장소를 복제하지 못했습니다 (HTTP 502)."]), None;
    "long-url", LongText, long_url, || sv(&["프로젝트 추가", "Git 저장소 클론", "매우긴PM방요약제목-다국어유니코드및대규모모노레포초기세팅검증요청-01", LONG_STARTER_PROMPT]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state
            .set_local_folder_path("/Users/demo/workspace/agentflow-desk");
        m.state.set_room_prefill(
            Some("PM 방에서 전달된 새 저장소 작업".into()),
            Some("초기 CI 설정과 테스트 구조를 점검해 주세요.".into()),
        );
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |_| {})
}

fn submitting(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.switch_tab(AddProjectTab::GitClone);
        m.state
            .url_composer
            .replace_text_in_range(None, "https://github.com/agentflow/desk.git");
        m.state.submitting = true;
    })
}

fn error(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.switch_tab(AddProjectTab::GitClone);
        m.state
            .url_composer
            .replace_text_in_range(None, "https://github.com/agentflow/private-repo.git");
        m.state.set_error(Some(ProjectAddFailure {
            summary_ko: "저장소를 복제하지 못했습니다 (HTTP 502).".into(),
            guidance_ko: Some("원격 Git 인증 또는 네트워크 연결을 확인해 주세요.".into()),
            raw_detail: Some(
                "fatal: repository 'https://github.com/agentflow/private-repo.git' not found"
                    .into(),
            ),
            v1_registration: None,
            retry_path: None,
        }));
        m.state.show_raw_details = true;
    })
}

fn long_url(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.switch_tab(AddProjectTab::GitClone);
        m.state.url_composer.replace_text_in_range(
            None,
            "https://git.internal.example.com/organizations/platform-engineering/services/very-long-monorepo-project-name.git",
        );
        m.state.set_room_prefill(
            Some("매우긴PM방요약제목-다국어유니코드및대규모모노레포초기세팅검증요청-01".into()),
            Some(LONG_STARTER_PROMPT.into()),
        );
    })
}

fn modal_view(fx: &mut FixtureCx, configure: fn(&mut AddProjectModal)) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = AddProjectModal::new(cx, Arc::new(|_, _| 0), Arc::new(|| {}));
        modal.theme_mode = theme;
        configure(&mut modal);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}
