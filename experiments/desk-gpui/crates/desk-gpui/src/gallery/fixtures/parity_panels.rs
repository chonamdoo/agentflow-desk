use desk_protocol::parity::{
    BotDashboardView, BotMemoryNoteView, DashboardStateKind, HarnessProgressListView,
    ProjectMaterialItemView, ProjectMaterialsListView,
};
use gpui::{ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::parity_panels::{
    BotDashboardPanelState, BotMemoryPanelState, HarnessProgressPanelState, ParityLoadState,
    ProjectMaterialsPanelState, render_bot_dashboard_panel, render_bot_memory_panel,
    render_harness_progress_panel, render_parity_state_banner, render_project_materials_panel,
};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["parity_panels.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ParityPanels, SOURCES;
    "typical", Typical, typical, || sv(&["봇 대시보드", "봇 메모리", "프로젝트 자료", "실행 진행 상황"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let palette = ThemePalette::for_mode(theme);
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let dashboard = BotDashboardPanelState {
            state: ParityLoadState::Ready,
            bot_id: Some("bot-demo".to_string()),
            serial: 1,
            dashboard: Some(BotDashboardView {
                bot_id: "bot-demo".to_string(),
                state: DashboardStateKind::Confirmed,
                confirmed_version: 2,
                goal: "주간 릴리즈 점검 자동화".to_string(),
                preview_sha256: None,
                can_restore: false,
                deleted_at: None,
                freshness: "fresh".to_string(),
                stale: false,
                pending_approvals_count: 1,
                starter_questions: vec![(
                    "q1".to_string(),
                    "실패 확인".to_string(),
                    "오늘 실패한 작업을 알려 주세요.".to_string(),
                )],
                milestones: Vec::new(),
                metrics: Vec::new(),
                decision_items: Vec::new(),
                coding_complete: false,
                raw: serde_json::json!({}),
            }),
            revoked: false,
            pending_confirm_action: None,
        };
        let memory = BotMemoryPanelState {
            state: ParityLoadState::Ready,
            bot_id: Some("bot-demo".to_string()),
            serial: 1,
            notes: vec![BotMemoryNoteView {
                bot_id: "bot-demo".to_string(),
                note_id: "note-1".to_string(),
                rev: 1,
                title: "배포 창구 규칙".to_string(),
                body: "월요일 오전 10시 전에는 배포를 미룹니다.".to_string(),
                body_sha256: "a".repeat(64),
                provenance: "user".to_string(),
                status: "active".to_string(),
                pinned: true,
                priority: 1,
                scope_ref: None,
                source_ref: None,
                expires_at: None,
                updated_at: 1_700_000_000,
            }],
            ..Default::default()
        };
        let materials = ProjectMaterialsPanelState {
            state: ParityLoadState::Ready,
            project_id: Some("proj-demo".to_string()),
            serial: 1,
            list: Some(ProjectMaterialsListView {
                project_id: "proj-demo".to_string(),
                items: vec![ProjectMaterialItemView {
                    project_id: "proj-demo".to_string(),
                    material_id: "mat-1".to_string(),
                    kind: "markdown".to_string(),
                    title: "릴리즈 체크리스트".to_string(),
                    rel_path: "docs/release.md".to_string(),
                    size_bytes: 512,
                    sha256: "b".repeat(64),
                    excerpt: "배포 전 정적 검사 통과".to_string(),
                    truncated: false,
                }],
                truncated: false,
            }),
            selected: None,
            detail_error: None,
        };
        let harness = HarnessProgressPanelState {
            state: ParityLoadState::Empty,
            project_id: Some("proj-demo".to_string()),
            serial: 1,
            list: Some(HarnessProgressListView {
                schema: 1,
                generated_at: "2026-12-20T00:00:00Z".to_string(),
                managed_run_count: 0,
                runs: Vec::new(),
            }),
            selected: None,
            detail_error: None,
        };
        let content = div()
            .w_full()
            .max_w(px(640.0))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .children(render_parity_state_banner(
                &ParityLoadState::Loading,
                palette,
            ))
            .child(render_bot_dashboard_panel(&dashboard, palette))
            .child(render_bot_memory_panel(&memory, palette))
            .child(render_project_materials_panel(&materials, palette))
            .child(render_harness_progress_panel(&harness, palette));
        centered_scroll("gallery-parity-panels-scroll", &scroll, theme, content)
    })
}
