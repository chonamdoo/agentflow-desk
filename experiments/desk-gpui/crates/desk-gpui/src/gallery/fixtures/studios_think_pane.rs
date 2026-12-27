use std::sync::Arc;

use desk_protocol::{Session, StudioDeliverableRecord, StudioRecipeRecord, StudioRecord};
use gpui::{AppContext, IntoElement};
use serde_json::json;

use super::{gallery_entries, rt, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::studios_think_pane::{
    StudiosThinkCallbacks, StudiosThinkPane, StudiosThinkTab, recent_think_sessions,
};

const SOURCES: &[&str] = &["studios_think_pane.rs", "think_recent.rs"];
const LONG_THINK_TITLE: &str =
    "여러 팀이 함께 쓰는 배포 절차를 어떤 순서로 바꿔야 멈추는 시간이 가장 짧을지 비교하기";
const LONG_STUDIO_ID: &str =
    "studio-release-verification-architecture-audit-20261207-long-identifier";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(StudiosThink, SOURCES;
    "typical", Typical, typical, || sv(&["생각 스튜디오", "스튜디오", "레시피", "결과물 보관함", "세션 시작 →"]), None;
    "recent", Dense, recent, || sv(&["세션 시작 →", "최근 생각 정리", LONG_THINK_TITLE, "출시 순서 정하기", "아이디어"]), None;
    "empty", Empty, empty, || sv(&["생각 스튜디오", "생성된 스튜디오가 없습니다."]), None;
    "dense", Dense, dense, || sv(&["제품 전략 스튜디오", "아키텍처 비교표", "검수 서명 완료"]), None;
    "long-text", LongText, long_text, || sv(&["스튜디오", &format!("선택 스튜디오 산출물 ({LONG_STUDIO_ID})")]), None;
);

fn sample_studio(id: &str, name: &str, category: &str) -> StudioRecord {
    serde_json::from_value(json!({
        "id": id,
        "name": name,
        "category": category,
        "tags": ["design", "audit"],
        "sessions": [{"id": "s-1"}],
        "deliverables": []
    }))
    .unwrap()
}

fn sample_deliverable(
    id: &str,
    studio_id: &str,
    title: &str,
    status: &str,
) -> StudioDeliverableRecord {
    serde_json::from_value(json!({
        "artifactId": id,
        "studioId": studio_id,
        "title": title,
        "verificationStatus": status
    }))
    .unwrap()
}

fn sample_recipe(id: &str, title: &str, category: &str) -> StudioRecipeRecord {
    serde_json::from_value(json!({
        "recipeId": id,
        "title": title,
        "category": category
    }))
    .unwrap()
}

fn build_pane(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut StudiosThinkPane, &mut gpui::Context<StudiosThinkPane>) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = StudiosThinkPane::new(
            cx,
            rt(),
            StudiosThinkCallbacks {
                on_open_session: Arc::new(|_| {}),
            },
        );
        pane.set_theme(theme, cx);
        configure(&mut pane, cx);
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_tab(StudiosThinkTab::Think, cx);
    })
}

fn recent(fx: &mut FixtureCx) -> GalleryView {
    let sessions: Vec<Session> = [
        ("think-1", "출시 순서 정하기", "ideation"),
        ("think-2", "회의에서 나온 질문", "general"),
        ("think-3", LONG_THINK_TITLE, "doc"),
    ]
    .into_iter()
    .map(|(id, title, mode)| {
        serde_json::from_value(json!({
            "id": id,
            "title": title,
            "sessionMode": mode,
            "status": "idle"
        }))
        .unwrap()
    })
    .collect();
    build_pane(fx, move |p, cx| {
        p.set_tab(StudiosThinkTab::Think, cx);
        p.set_recent_sessions(recent_think_sessions(&sessions), cx);
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_tab(StudiosThinkTab::Studios, cx);
        p.seed_fixtures(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    })
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_tab(StudiosThinkTab::Studios, cx);
        let delivs = vec![
            sample_deliverable("art-1", "st-1", "아키텍처 비교표", "signed_off"),
            sample_deliverable("art-2", "st-1", "배포 체크리스트", "verified"),
        ];
        p.seed_fixtures(
            vec![
                sample_studio("st-1", "제품 전략 스튜디오", "planning"),
                sample_studio("st-2", "릴리스 검수 스튜디오", "release"),
            ],
            delivs.clone(),
            vec![sample_recipe("rec-1", "2x2 트레이드오프", "decision")],
            delivs,
        );
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_tab(StudiosThinkTab::Studios, cx);
        p.seed_fixtures(
            vec![sample_studio(LONG_STUDIO_ID, "아키텍처 검수", "release")],
            vec![sample_deliverable(
                "art-long",
                LONG_STUDIO_ID,
                "검수 요약 보고서",
                "pending",
            )],
            Vec::new(),
            Vec::new(),
        );
    })
}
