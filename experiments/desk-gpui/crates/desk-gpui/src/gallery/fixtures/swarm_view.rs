use std::sync::Arc;

use desk_protocol::SwarmBatchState;
use gpui::{
    AppContext, Context, IntoElement, ParentElement, Render, ScrollHandle, Styled, Window, div, px,
};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::session_question_card::SessionQuestionDraftStore;
use crate::swarm_batches::{
    SwarmBadgePresentation, SwarmBatchPresentation, SwarmSlicePresentation,
};
use crate::swarm_view::{
    SwarmPanelProps, SwarmPanelScrollState, SwarmQuestionCardContext, SwarmViewCallbacks,
    render_swarm_batches_panel,
};
use crate::theme::{StatusTone, ThemeMode, ThemePalette, space};

const SOURCES: &[&str] = &["swarm_view.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SwarmBatches, SOURCES;
    "typical", Typical, typical, || sv(&["id:swarm-batch-card-batch-demo", "병렬 작업 묶음", "● 승인 대기"]), None;
);

struct SwarmBatchesPreview {
    theme: ThemeMode,
    scroll: ScrollHandle,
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

impl Render for SwarmBatchesPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let batches = vec![SwarmBatchPresentation {
            batch_id: "batch-demo".to_string(),
            plan_sha: "abc123def456".to_string(),
            state: SwarmBatchState::Proposed,
            title: "병렬 작업 묶음",
            badge: SwarmBadgePresentation {
                glyph: "●",
                label: "승인 대기",
                tone: StatusTone::Needs,
            },
            is_proposed: true,
            can_approve: true,
            can_reject: true,
            integration_ready: false,
            integration_label: "통합 대기",
            integration_tone: StatusTone::Idle,
            completion_withheld_reason: None,
            unknown_count: 0,
            excluded_cancelled_count: 0,
            bulk_retry_refs: Vec::new(),
            selected_retry_refs: Vec::new(),
            slices: vec![SwarmSlicePresentation {
                slice_ref: "slice-1".to_string(),
                slice_id: "s1".to_string(),
                title: "갤러리 정적 검사 연결".to_string(),
                badge: SwarmBadgePresentation {
                    glyph: "○",
                    label: "대기",
                    tone: StatusTone::Idle,
                },
                waiting_for_answer: false,
                owned_paths: vec![
                    "experiments/desk-gpui/crates/desk-gpui/src/gallery/".to_string(),
                ],
                actual_changed_paths: Vec::new(),
                attempt_count: 1,
                acceptance_command: "cargo test --locked".to_string(),
                model_summary: "claude · high".to_string(),
                workflow: None,
                af_run_id: None,
                retryable: false,
                selected_for_retry: false,
                unknown_submission: false,
                scope_drift_count: 0,
                linked_questions: Vec::new(),
            }],
            unlinked_open_project_questions: 0,
        }];
        let width = f32::from(window.viewport_size().width);
        let panel = render_swarm_batches_panel(
            SwarmPanelProps {
                batches: &batches,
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
        let content = div()
            .w_full()
            .max_w(px(760.0))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .children(panel);
        centered_scroll(
            "gallery-swarm-batches-scroll",
            &self.scroll,
            self.theme,
            content,
        )
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let entity = fx.app.new(|cx| SwarmBatchesPreview {
        theme,
        scroll: ScrollHandle::new(),
        panel_scroll: SwarmPanelScrollState::new(cx),
        drafts: SessionQuestionDraftStore::default(),
    });
    Box::new(move || entity.clone().into_any_element())
}
