use std::sync::Arc;

use desk_protocol::HostMode;
use desk_protocol::orchestration::{SwarmBatchDetail, SwarmBatchListResponse};
use gpui::{AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div, rgb};
use serde_json::json;

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::session_question_card::SessionQuestionDraftStore;
use crate::swarm_batches::{SwarmActionGuardInput, SwarmBatchPresentation, SwarmBatchesState};
use crate::swarm_view::{
    SwarmPanelProps, SwarmPanelScrollState, SwarmQuestionCardContext, SwarmViewCallbacks,
    render_swarm_batches_panel,
};
use crate::theme::{ThemeMode, ThemePalette};

const SOURCES: &[&str] = &["swarm_view.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SwarmBatches, SOURCES;
    "typical", Typical, typical, || sv(&[
        "id:swarm-batches-panel",
        "id:swarm-batch-card-batch-demo",
        "id:swarm-slice-row-batch-demo-0",
        "id:swarm-slice-row-batch-demo-1",
        "id:swarm-batch-approve",
        "id:swarm-batch-reject",
        "id:swarm-batch-revise",
        "id:swarm-batch-refresh",
        "제안된 작업 묶음 검토",
        "◌ 승인 대기",
        "승인하고 실행",
        "계획 수정",
    ]), None;
    "blocked", Blocked, blocked, || sv(&[
        "id:swarm-batches-panel",
        "설정의 ‘무인 실행 권한 상한’이 낮아 작업자가 혼자 일할 수 없어요. 이 상한을 ‘자동’ 이상으로 올리면 이어서 시작해요.",
        "id:swarm-batch-unblock-0",
        "권한 상한 열기",
        "id:swarm-batch-approve",
    ]), None;
);

struct SwarmBatchesPreview {
    theme: ThemeMode,
    batches: Vec<SwarmBatchPresentation>,
    panel_scroll: SwarmPanelScrollState,
    drafts: SessionQuestionDraftStore,
}

impl SwarmBatchesPreview {
    fn drafts(this: &Self) -> &SessionQuestionDraftStore {
        &this.drafts
    }

    fn drafts_mut(this: &mut Self) -> &mut SessionQuestionDraftStore {
        &mut this.drafts
    }
}

fn sample_swarm_presentations(warnings: serde_json::Value) -> Vec<SwarmBatchPresentation> {
    let batch: SwarmBatchDetail = serde_json::from_value(json!({
        "batchId": "batch-demo",
        "planSha": "abc123def456",
        "state": "proposed",
        "baseOid": "0123456789abcdef",
        "warnings": warnings,
        "slices": [
            {
                "sliceId": "s1",
                "ref": "slice-1",
                "attemptCount": 1,
                "status": "proposed",
                "task": "등록되지 않은 화면 찾기",
                "ownedPaths": ["experiments/desk-gpui/crates/desk-gpui/src/gallery/"],
                "acceptanceCommand": "tools/gallery-gate.sh",
                "provider": "claude",
                "model": "opus",
                "effort": "high"
            },
            {
                "sliceId": "s2",
                "ref": "slice-2",
                "attemptCount": 1,
                "status": "proposed",
                "task": "시안 링크 확인",
                "ownedPaths": ["docs/design/nara/check-feature-links.mjs"],
                "acceptanceCommand": "node docs/design/nara/check-feature-links.mjs focused menus",
                "provider": "codex",
                "model": "gpt-5.4",
                "effort": "medium"
            }
        ]
    }))
    .expect("gallery swarm batch detail");
    let mut state = SwarmBatchesState::default();
    if let Some((pid, project_gen, epoch)) = state.select_project(Some("proj-demo".to_string())) {
        let _ = state.apply_list_result(
            &pid,
            project_gen,
            epoch,
            Ok(SwarmBatchListResponse {
                batches: vec![batch],
            }),
        );
    }
    state.present_visible_batches(
        &[],
        SwarmActionGuardInput {
            connected: true,
            host_mode: HostMode::Normal,
            can_start_work: true,
            bots_estop: false,
        },
    )
}

impl Render for SwarmBatchesPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let width = (f32::from(window.viewport_size().width) - crate::SIDEBAR_WIDTH_PX).max(0.0);
        let panel = render_swarm_batches_panel(
            SwarmPanelProps {
                batches: &self.batches,
                selected_batch_id: Some("batch-demo"),
                loading: false,
                unsupported_server: false,
                load_error: None,
                action_notice: None,
                can_mutate: true,
                workspace_width: width,
            },
            palette,
            &self.panel_scroll,
            SwarmViewCallbacks {
                on_refresh: Arc::new(|_, _| {}),
                on_select_batch: Arc::new(|_, _, _| {}),
                on_decide: Arc::new(|_, _, _, _, _| {}),
                on_revise: Some(Arc::new(|_, _, _| {})),
                on_toggle_retry_ref: Arc::new(|_, _, _, _| {}),
                on_retry_selected: Arc::new(|_, _, _, _| {}),
                on_open_inbox: Arc::new(|_, _| {}),
                on_unblock: Arc::new(|_, _, _| {}),
            },
            SwarmQuestionCardContext {
                view: self,
                gate_blocked: false,
                draft_store: Self::drafts,
                draft_store_mut: Self::drafts_mut,
                on_respond: Arc::new(|_, _, _, _| Ok(())),
            },
            cx,
        );
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .justify_end()
            .overflow_hidden()
            .bg(rgb(palette.bg))
            .children(panel)
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    preview(fx, json!([]))
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    preview(
        fx,
        json!([{
            "code": "worker_permission",
            "message": "설정의 ‘무인 실행 권한 상한’이 낮아 작업자가 혼자 일할 수 없어요. 이 상한을 ‘자동’ 이상으로 올리면 이어서 시작해요.",
            "unblock": "permission_limits"
        }]),
    )
}

fn preview(fx: &mut FixtureCx, warnings: serde_json::Value) -> GalleryView {
    let theme = fx.theme;
    let batches = sample_swarm_presentations(warnings);
    let entity = fx.app.new(|cx| SwarmBatchesPreview {
        theme,
        batches,
        panel_scroll: SwarmPanelScrollState::new(cx),
        drafts: SessionQuestionDraftStore::default(),
    });
    Box::new(move || entity.clone().into_any_element())
}
