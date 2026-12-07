use desk_protocol::{FactorySettings, SelfImprovementSettings, Snapshot};
use gpui::{AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div, px, rgb};
use serde_json::json;

use super::{gallery_entries, sv};
use crate::features::workflows::workflow_progress::{
    FactoryObservation, ObservedItem, WorkflowRecords, detail, summary, with_drawer,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemeMode, ThemePalette, space};
use crate::ui_components::factory_stop::StopState;

const SOURCES: &[&str] = &["features/workflows/workflow_progress.rs"];
const LONG_WAIT_REASON: &str = "https://ci.internal.example.com/pipelines/release-gate/run-904/approvals 승인이 완료될 때까지 현재 단계가 일시 정지되었습니다.";
const LONG_TASK_TITLE: &str =
    "매우긴작업진행제목-멀티모듈빌드검증및회귀테스트자동수정파이프라인-01";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(WorkflowProgress, SOURCES;
    "typical", Typical, typical, || sv(&["작업 진행 진단", "진행 보기", "코어 저장소"]), None;
    "busy", Busy, busy, || sv(&["작업 진행 진단", "확인 중", "코어 저장소"]), None;
    "blocked", Blocked, blocked, || sv(&["작업 진행 진단", "사람 승인 대기"]), None;
    "long-text", LongText, long_text, || sv(&["작업 진행 진단", LONG_TASK_TITLE, LONG_WAIT_REASON]), None;
);

fn make_records(
    card_state: &str,
    title: &str,
    wait: Option<&str>,
    refused: Option<&str>,
) -> WorkflowRecords {
    let snap: Snapshot = serde_json::from_value(json!({
        "seq": 12,
        "runner": { "state": "connected" },
        "projects": [{"id": "proj-1", "path": "/workspace/core", "name": "코어 저장소", "autonomyMode": "assisted"}],
        "sessions": [{"id": "sess-1", "projectId": "proj-1", "af_run": "run-904", "status": "running"}],
        "af": {"projects": [{
            "id": "proj-1",
            "path": "/workspace/core",
            "runs": [{"run": "run-904", "card_state": card_state, "waiting_on": wait, "attempt": {"task": "implement", "n": 2}}],
            "cards": [{"key": "card-904", "run": "run-904", "title": title, "card_state": card_state, "refused": refused}]
        }]}
    }))
    .unwrap();
    snap.into()
}

struct WorkflowProgressPreview {
    theme: ThemeMode,
    records: WorkflowRecords,
    factory: FactoryObservation,
    stop: StopState,
}

impl Render for WorkflowProgressPreview {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let factory_settings = FactorySettings {
            enabled: true,
            ..Default::default()
        };
        let si_settings = SelfImprovementSettings {
            enabled: false,
            ..Default::default()
        };
        let progress = self
            .records
            .for_conversation("sess-1", Some("proj-1"))
            .unwrap_or_else(|| panic!("missing workflow progress"));
        let center = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(palette.bg))
            .child(summary(&progress, palette, |_, _, _| {}))
            .child(
                div()
                    .flex_1()
                    .px(px(space::S3U))
                    .py(px(space::S5U))
                    .text_color(rgb(palette.fg2))
                    .child("작업 대화 본문 영역"),
            );
        let panel = detail(
            &progress,
            Some(&factory_settings),
            Some(&si_settings),
            self.stop,
            &self.factory,
            palette,
            |_, _, _| {},
        );
        let width = (f32::from(window.viewport_size().width) - crate::SIDEBAR_WIDTH_PX).max(0.0);
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(with_drawer(center, panel, width))
    }
}

fn render_progress(
    fx: &mut FixtureCx,
    records: WorkflowRecords,
    factory: FactoryObservation,
    stop: StopState,
) -> GalleryView {
    let theme = fx.theme;
    let entity = fx.app.new(|_| WorkflowProgressPreview {
        theme,
        records,
        factory,
        stop,
    });
    Box::new(move || entity.clone().into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let records = make_records("RUNNING", "인증 흐름 정리", None, None);
    let obs = FactoryObservation::Observed {
        in_run: vec![ObservedItem {
            id: "fac-1".into(),
            stage: "verifying".into(),
            reason: None,
        }],
        session_history_count: 1,
    };
    render_progress(fx, records, obs, StopState::Off)
}

fn busy(fx: &mut FixtureCx) -> GalleryView {
    let records = make_records("RUNNING", "빌드 검증 중", Some("테스트 실행 중"), None);
    render_progress(fx, records, FactoryObservation::Loading, StopState::Off)
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let records = make_records(
        "BLOCKED",
        "배포 승인 대기",
        Some("사람 승인 대기"),
        Some("보안 검토가 필요합니다."),
    );
    render_progress(
        fx,
        records,
        FactoryObservation::Unavailable,
        StopState::On(1),
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let records = make_records(
        "BLOCKED",
        LONG_TASK_TITLE,
        Some("승인 대기"),
        Some(LONG_WAIT_REASON),
    );
    render_progress(
        fx,
        records,
        FactoryObservation::Observed {
            in_run: Vec::new(),
            session_history_count: 0,
        },
        StopState::Off,
    )
}
