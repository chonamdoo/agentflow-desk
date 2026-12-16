use std::sync::Arc;

use gpui::{
    App, Div, FocusHandle, FontWeight, Hsla, InteractiveElement, KeyDownEvent, MouseButton,
    ParentElement, SharedString, Styled, Window, div, prelude::*, px, rgb, rgba,
};

#[cfg(feature = "test-support")]
pub use crate::composer::{ComposerAttachment, ComposerAttachmentKind, ComposerBuffer};
#[cfg(not(feature = "test-support"))]
use crate::composer::{ComposerAttachment, ComposerBuffer};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    StatusTone, ThemePalette, modal_layout, primary_action_style, project_home_layout, radius,
    space, type_scale,
};
use crate::ui_components::{render_modal_scrim, render_secondary_button};

pub const HOME_TITLE: &str = "무엇을 도와드릴까요?";
pub const HOME_SUBTITLE: &str = "한 줄의 메모부터 함께 시작해요.";
pub const STARTER_EDIT_HINT: &str = "보내기 전에 내용을 고칠 수 있어요.";
pub const PROJECT_NEUTRAL_SUBTITLE: &str = "목표나 아이디어를 한 줄로 적어 보세요.";
pub const DRAFT_PREVIEW_MAX_CHARS: usize = 140;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterGridLayout {
    ThreeColumn,
    SingleColumn,
}

pub fn resolve_starter_grid_layout(workspace_width: f32) -> StarterGridLayout {
    if workspace_width < project_home_layout::STARTER_GRID_MIN {
        StarterGridLayout::SingleColumn
    } else {
        StarterGridLayout::ThreeColumn
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterAction {
    FillDraft { prompt: &'static str },
    OpenProjectResumePicker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarterCardSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub(crate) icon: IconName,
    pub action: StarterAction,
}

const HOME_STARTERS: [StarterCardSpec; 3] = [
    StarterCardSpec {
        id: "home-starter-polish-writing",
        title: "글 다듬기",
        icon: IconName::Pencil,
        action: StarterAction::FillDraft {
            prompt: "금요일 오후 3시로 회의가 바뀌었어. 팀에 보낼 공지로 다듬어 줘.",
        },
    },
    StarterCardSpec {
        id: "home-starter-organize-todos",
        title: "할 일 정리하기",
        icon: IconName::Check,
        action: StarterAction::FillDraft {
            prompt: "내일 회의 준비를 도와줘. 안건 정리, 자료 공유, 참석자 확인을 할 일로 만들어 줘.",
        },
    },
    StarterCardSpec {
        id: "home-starter-resume-project",
        title: "프로젝트 이어가기",
        icon: IconName::Folder,
        action: StarterAction::OpenProjectResumePicker,
    },
];

const PROJECT_NEUTRAL_STARTERS: [StarterCardSpec; 3] = [
    StarterCardSpec {
        id: "project-starter-first-sentence",
        title: "첫 문장 써 보기",
        icon: IconName::Pencil,
        action: StarterAction::FillDraft {
            prompt: "어떤 글을 쓸지 정하는 질문을 해 줘.",
        },
    },
    StarterCardSpec {
        id: "project-starter-prioritize",
        title: "순서 정하기",
        icon: IconName::Check,
        action: StarterAction::FillDraft {
            prompt: "우선순위를 정할 수 있도록 질문해 줘.",
        },
    },
    StarterCardSpec {
        id: "project-starter-collect-ideas",
        title: "아이디어 모으기",
        icon: IconName::Sparkles,
        action: StarterAction::FillDraft {
            prompt: "아이디어를 모으려면 무엇부터 정하면 좋을까?",
        },
    },
];

pub fn home_starter_cards() -> &'static [StarterCardSpec; 3] {
    &HOME_STARTERS
}

pub fn project_neutral_starter_cards() -> &'static [StarterCardSpec; 3] {
    &PROJECT_NEUTRAL_STARTERS
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DraftTargetKey {
    Home,
    Project(String),
    Session(String),
    Bot(String),
    Room(String),
}

pub fn resolve_project_thread_target(
    project_id: Option<&str>,
    active_session_id: Option<&str>,
    orchestrator_session_id: Option<&str>,
    new_task_draft_mode: bool,
) -> DraftTargetKey {
    if !new_task_draft_mode
        && let Some(sid) = active_session_id
        && orchestrator_session_id != Some(sid)
    {
        return DraftTargetKey::Session(sid.to_string());
    }
    project_id
        .map(|pid| DraftTargetKey::Project(pid.to_string()))
        .unwrap_or(DraftTargetKey::Home)
}

pub fn resolve_thread_draft_owner(
    project_mode: bool,
    project_id: Option<&str>,
    active_session_id: Option<&str>,
    orchestrator_session_id: Option<&str>,
    new_task_draft_mode: bool,
) -> DraftTargetKey {
    if !new_task_draft_mode && let Some(sid) = active_session_id {
        return if orchestrator_session_id == Some(sid) {
            DraftTargetKey::Home
        } else {
            DraftTargetKey::Session(sid.to_string())
        };
    }
    if project_mode || new_task_draft_mode {
        return resolve_project_thread_target(project_id, None, None, new_task_draft_mode);
    }
    DraftTargetKey::Home
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusThreadTarget {
    Home,
    Project { reload_orchestrator: bool },
}

pub fn resolve_focus_thread_target(
    active_project_id: Option<&str>,
    active_session_id: Option<&str>,
    orchestrator_session_id: Option<&str>,
    new_task_draft_project: Option<&str>,
    active_session_owner: Option<Option<&str>>,
) -> FocusThreadTarget {
    let Some(project_id) = active_project_id else {
        return FocusThreadTarget::Home;
    };
    if new_task_draft_project.is_some_and(|draft| draft != project_id) {
        return FocusThreadTarget::Project {
            reload_orchestrator: true,
        };
    }
    let new_task_draft_mode = new_task_draft_project.is_some();
    let on_orchestrator = active_session_id == orchestrator_session_id;
    if !new_task_draft_mode
        && !on_orchestrator
        && active_session_id.is_some()
        && active_session_owner.is_some_and(|owner| owner != Some(project_id))
    {
        return FocusThreadTarget::Home;
    }
    FocusThreadTarget::Project {
        reload_orchestrator: on_orchestrator && !new_task_draft_mode,
    }
}

pub fn attachment_fingerprints(attachments: &[ComposerAttachment]) -> Vec<String> {
    attachments
        .iter()
        .map(|att| {
            format!(
                "{}:{}:{}",
                att.path.display(),
                att.size_bytes,
                att.media_type
            )
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftUndoSnapshot {
    pub target: DraftTargetKey,
    pub previous_text: String,
    pub previous_cursor_utf8: usize,
    pub previous_attachment_count: usize,
    pub applied_text: String,
    pub applied_attachment_ids: Vec<String>,
    pub applied_starter_title: &'static str,
}

impl DraftUndoSnapshot {
    pub fn matches_current_draft(
        &self,
        target: &DraftTargetKey,
        composer_text: &str,
        attachments: &[ComposerAttachment],
    ) -> bool {
        &self.target == target
            && composer_text == self.applied_text
            && attachment_fingerprints(attachments) == self.applied_attachment_ids
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingStarterPrompt {
    pub target: DraftTargetKey,
    pub starter_title: &'static str,
    pub prompt: &'static str,
    pub existing_draft_preview: String,
    pub existing_text_empty: bool,
    pub attachment_count: usize,
}

pub fn should_show_append_action(pending: &PendingStarterPrompt) -> bool {
    !pending.existing_text_empty
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StarterTapOutcome {
    BlockedByImeComposition,
    AppliedDirectly,
    NeedsProtectionConfirm(PendingStarterPrompt),
    OpenProjectPicker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterResolutionMode {
    Append,
    Overwrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterModalResolveOutcome {
    NoPending,
    Cancelled,
    DiscardedTargetMismatch,
    KeptOpenForImeComposition,
    Applied,
}

pub fn format_draft_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let preview: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}

pub fn compose_appended_draft(existing: &str, starter_prompt: &str) -> String {
    if existing.is_empty() {
        starter_prompt.to_string()
    } else {
        format!("{existing}\n{starter_prompt}")
    }
}

pub fn set_composer_text_cursor_end(composer: &mut ComposerBuffer, text: &str) {
    composer.clear();
    if !text.is_empty() {
        composer.replace_text_in_range(None, text);
    }
    composer.move_end();
}

fn set_composer_text_exact(composer: &mut ComposerBuffer, text: &str, cursor_utf8: usize) {
    composer.clear();
    if !text.is_empty() {
        composer.replace_text_in_range(None, text);
    }
    composer.set_cursor_utf8(cursor_utf8.min(composer.text().len()));
}

pub fn handle_starter_tap(
    target: DraftTargetKey,
    starter: &'static StarterCardSpec,
    composer: &mut ComposerBuffer,
    attachments: &[ComposerAttachment],
    undo_slot: &mut Option<DraftUndoSnapshot>,
) -> StarterTapOutcome {
    if composer.is_composing() {
        return StarterTapOutcome::BlockedByImeComposition;
    }
    let prompt = match starter.action {
        StarterAction::OpenProjectResumePicker => return StarterTapOutcome::OpenProjectPicker,
        StarterAction::FillDraft { prompt } => prompt,
    };
    let existing = composer.text();
    if !existing.is_empty() || !attachments.is_empty() {
        return StarterTapOutcome::NeedsProtectionConfirm(PendingStarterPrompt {
            target,
            starter_title: starter.title,
            prompt,
            existing_draft_preview: format_draft_preview(existing, DRAFT_PREVIEW_MAX_CHARS),
            existing_text_empty: existing.is_empty(),
            attachment_count: attachments.len(),
        });
    }
    *undo_slot = Some(DraftUndoSnapshot {
        target,
        previous_text: String::new(),
        previous_cursor_utf8: 0,
        previous_attachment_count: 0,
        applied_text: prompt.to_string(),
        applied_attachment_ids: attachment_fingerprints(attachments),
        applied_starter_title: starter.title,
    });
    set_composer_text_cursor_end(composer, prompt);
    StarterTapOutcome::AppliedDirectly
}

pub fn resolve_pending_starter(
    pending: &PendingStarterPrompt,
    mode: StarterResolutionMode,
    composer: &mut ComposerBuffer,
    attachments: &[ComposerAttachment],
    undo_slot: &mut Option<DraftUndoSnapshot>,
) -> bool {
    if composer.is_composing() {
        return false;
    }
    let previous_text = composer.text().to_string();
    let previous_cursor_utf8 = composer.cursor_utf8();
    let next_text = match mode {
        StarterResolutionMode::Append => compose_appended_draft(&previous_text, pending.prompt),
        StarterResolutionMode::Overwrite => pending.prompt.to_string(),
    };
    *undo_slot = Some(DraftUndoSnapshot {
        target: pending.target.clone(),
        previous_text,
        previous_cursor_utf8,
        previous_attachment_count: attachments.len(),
        applied_text: next_text.clone(),
        applied_attachment_ids: attachment_fingerprints(attachments),
        applied_starter_title: pending.starter_title,
    });
    set_composer_text_cursor_end(composer, &next_text);
    true
}

pub fn resolve_pending_starter_slot(
    pending_slot: &mut Option<PendingStarterPrompt>,
    current_target: &DraftTargetKey,
    mode: Option<StarterResolutionMode>,
    composer: &mut ComposerBuffer,
    attachments: &[ComposerAttachment],
    undo_slot: &mut Option<DraftUndoSnapshot>,
) -> StarterModalResolveOutcome {
    let Some(pending) = pending_slot.as_ref() else {
        return StarterModalResolveOutcome::NoPending;
    };
    let Some(resolution) = mode else {
        *pending_slot = None;
        return StarterModalResolveOutcome::Cancelled;
    };
    if &pending.target != current_target {
        *pending_slot = None;
        return StarterModalResolveOutcome::DiscardedTargetMismatch;
    }
    if composer.is_composing() {
        return StarterModalResolveOutcome::KeptOpenForImeComposition;
    }
    let applied = resolve_pending_starter(pending, resolution, composer, attachments, undo_slot);
    if applied {
        *pending_slot = None;
        StarterModalResolveOutcome::Applied
    } else {
        StarterModalResolveOutcome::KeptOpenForImeComposition
    }
}

pub fn undo_last_starter_apply(
    target: &DraftTargetKey,
    composer: &mut ComposerBuffer,
    attachments: &[ComposerAttachment],
    undo_slot: &mut Option<DraftUndoSnapshot>,
) -> bool {
    if composer.is_composing() {
        return false;
    }
    let Some(snapshot) = undo_slot.as_ref() else {
        return false;
    };
    if &snapshot.target != target {
        return false;
    }
    if !snapshot.matches_current_draft(target, composer.text(), attachments) {
        *undo_slot = None;
        return false;
    }
    let Some(snapshot) = undo_slot.take() else {
        return false;
    };
    set_composer_text_exact(
        composer,
        &snapshot.previous_text,
        snapshot.previous_cursor_utf8,
    );
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeSessionHint {
    pub session_id: String,
    pub title: String,
    pub subtitle: String,
}

pub(crate) type StarterSelectAction = Arc<dyn Fn(&'static StarterCardSpec, &mut Window, &mut App)>;
pub(crate) type ResumeSessionAction = Arc<dyn Fn(String, &mut Window, &mut App)>;
pub(crate) type SimpleWindowAction = Arc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct StarterSurfaceCallbacks {
    pub on_select_starter: StarterSelectAction,
    pub on_resume_session: Option<ResumeSessionAction>,
    pub on_undo_starter: Option<SimpleWindowAction>,
}

pub(crate) struct DraftProtectionCallbacks {
    pub on_append: SimpleWindowAction,
    pub on_overwrite: SimpleWindowAction,
    pub on_cancel: SimpleWindowAction,
}

fn render_starter_cards_grid(
    cards: &'static [StarterCardSpec; 3],
    layout: StarterGridLayout,
    palette: &'static ThemePalette,
    on_select: StarterSelectAction,
    layout_probe: Option<&crate::bots_pane::LayoutProbe>,
) -> Div {
    let mut grid = match layout {
        StarterGridLayout::ThreeColumn => div().w_full().flex().flex_row().gap(px(space::S3U)),
        StarterGridLayout::SingleColumn => div().w_full().flex().flex_col().gap(px(space::S2U)),
    };

    grid = grid.tab_group().when_some(layout_probe, |el, probe| {
        el.on_children_prepainted(record_children(
            probe,
            &[
                "project-starter-card",
                "project-starter-second",
                "project-starter-last",
            ],
        ))
    });
    for (index, starter) in cards.iter().enumerate() {
        let on_select = on_select.clone();
        let trailing_icon = match starter.action {
            StarterAction::OpenProjectResumePicker => IconName::ChevronRight,
            StarterAction::FillDraft { .. } => IconName::ArrowUp,
        };
        let probe = layout_probe.filter(|_| index == 0);
        let card = match layout {
            StarterGridLayout::ThreeColumn => div()
                .id(starter.id)
                .flex_1()
                .min_w_0()
                .min_h(px(crate::theme::project_home_layout::STARTER_HEIGHT)),
            StarterGridLayout::SingleColumn => div()
                .when_some(probe, |el, probe| {
                    el.on_children_prepainted(record_children(
                        probe,
                        &[
                            "project-starter-icon",
                            "project-starter-label",
                            "project-starter-arrow",
                        ],
                    ))
                })
                .id(starter.id)
                .w_full(),
        }
        .tab_index(index as isize)
        .focus(|s| s.border_color(rgb(palette.ring)))
        .px(px(space::S4U))
        .py(px(space::S3U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .hover(|s| s.bg(rgb(palette.s2)))
        .border_1()
        .border_color(rgba(palette.line))
        .cursor_pointer()
        .flex()
        .gap(px(space::S3U))
        .when(layout == StarterGridLayout::ThreeColumn, |d| {
            d.flex_col().items_start().justify_center()
        })
        .when(layout == StarterGridLayout::SingleColumn, |d| {
            d.items_center()
        })
        .on_click(move |_, window, cx| on_select(starter, window, cx))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .when(layout == StarterGridLayout::ThreeColumn, |d| {
                    d.w_full().when_some(probe, |el, probe| {
                        el.on_children_prepainted(record_children(
                            probe,
                            &["project-starter-icon", "project-starter-arrow"],
                        ))
                    })
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .p(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .child(icon_svg(
                            starter.icon,
                            type_scale::BODY,
                            Hsla::from(rgb(palette.fg2)),
                        )),
                )
                .when(layout == StarterGridLayout::ThreeColumn, |d| {
                    d.child(icon_svg(
                        trailing_icon,
                        crate::theme::component_size::ICON_LG,
                        Hsla::from(rgb(palette.fg3)),
                    ))
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(starter.title),
        )
        .when(layout == StarterGridLayout::SingleColumn, |d| {
            d.child(icon_svg(
                trailing_icon,
                crate::theme::component_size::ICON_LG,
                Hsla::from(rgb(palette.fg3)),
            ))
        });

        grid = grid.child(card);
    }

    grid
}

fn render_undo_banner(
    snapshot: &DraftUndoSnapshot,
    palette: &'static ThemePalette,
    on_undo: Option<SimpleWindowAction>,
) -> Div {
    let attachment_note = if snapshot.previous_attachment_count > 0 {
        format!(" · 첨부 {}개 유지됨", snapshot.previous_attachment_count)
    } else {
        String::new()
    };
    let mut row = div()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(format!(
                    "'{}' 예시를 입력창에 넣었어요.{attachment_note}",
                    snapshot.applied_starter_title
                )),
        );
    if let Some(undo_cb) = on_undo {
        row = row.child(
            render_secondary_button("project-home-starter-undo", "되돌리기", palette)
                .on_click(move |_, window, cx| undo_cb(window, cx)),
        );
    }
    row
}

pub(crate) fn render_home_starter_surface(
    workspace_width: f32,
    resume_hint: Option<&ResumeSessionHint>,
    undo_snapshot: Option<&DraftUndoSnapshot>,
    palette: &'static ThemePalette,
    callbacks: StarterSurfaceCallbacks,
) -> Div {
    let layout = resolve_starter_grid_layout(workspace_width);
    let compact_vertical = workspace_width < project_home_layout::DESKTOP_RAIL_MIN;
    let vertical_gap = if compact_vertical {
        space::S2U
    } else {
        space::S3_5U
    };
    let top_pad = if compact_vertical {
        space::S2U
    } else {
        space::S4U
    };
    let mut inner = div()
        .w_full()
        .max_w(px(project_home_layout::CONTENT_MAX))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(vertical_gap))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::S1_5U))
                .when(!compact_vertical, |row| {
                    row.child(
                        div()
                            .size(px(project_home_layout::HERO_TILE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.s1))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .shadow(palette.lift_1())
                            .child(icon_svg(
                                IconName::BrandMark,
                                space::S5U,
                                Hsla::from(rgb(palette.ring)),
                            )),
                    )
                })
                .child(
                    div()
                        .text_size(px(if compact_vertical {
                            type_scale::DISPLAY
                        } else {
                            project_home_layout::HEADLINE
                        }))
                        .line_height(px(type_scale::LH_HERO))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child(HOME_TITLE),
                )
                .when(!compact_vertical, |row| {
                    row.child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .line_height(px(type_scale::LH_BODY))
                            .text_color(rgb(palette.fg3))
                            .child(HOME_SUBTITLE),
                    )
                }),
        );

    if let (Some(hint), Some(on_resume)) = (resume_hint, callbacks.on_resume_session) {
        let sid = hint.session_id.clone();
        inner = inner.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child("이어서 하기"),
                )
                .child(
                    div()
                        .id("home-starter-resume-row")
                        .w_full()
                        .px(px(space::S3_5U))
                        .py(px(space::S2_5U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s1))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .shadow(palette.lift_1())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2_5U))
                        .on_click(move |_, window, cx| on_resume(sid.clone(), window, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .line_height(px(type_scale::LH_UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .truncate()
                                        .child(SharedString::from(hint.title.clone())),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .text_color(rgb(palette.fg3))
                                        .truncate()
                                        .child(SharedString::from(hint.subtitle.clone())),
                                ),
                        )
                        .child(div().flex_shrink_0().child(icon_svg(
                            IconName::ChevronRight,
                            type_scale::UI,
                            Hsla::from(rgb(palette.fg3)),
                        ))),
                ),
        );
    }

    inner = inner
        .child(render_starter_cards_grid(
            home_starter_cards(),
            layout,
            palette,
            callbacks.on_select_starter,
            None,
        ))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(STARTER_EDIT_HINT),
        );

    if let Some(snapshot) = undo_snapshot {
        inner = inner.child(render_undo_banner(
            snapshot,
            palette,
            callbacks.on_undo_starter,
        ));
    }

    div()
        .w_full()
        .px(px(space::S6U))
        .pt(px(top_pad))
        .pb(px(space::S2U))
        .flex()
        .justify_center()
        .child(inner)
}

pub(crate) fn record_children(
    probe: &crate::bots_pane::LayoutProbe,
    keys: &'static [&'static str],
) -> impl Fn(Vec<gpui::Bounds<gpui::Pixels>>, &mut Window, &mut App) + use<> {
    let probe = Arc::clone(probe);
    move |children, _, _| {
        probe
            .lock()
            .expect("project layout probe")
            .extend(keys.iter().copied().zip(children));
    }
}

pub(crate) fn render_project_starter_surface(
    target: &DraftTargetKey,
    project_name: &str,
    layout_probe: Option<&crate::bots_pane::LayoutProbe>,
    workspace_width: f32,
    resume_hint: Option<&ResumeSessionHint>,
    undo_snapshot: Option<&DraftUndoSnapshot>,
    palette: &'static ThemePalette,
    callbacks: StarterSurfaceCallbacks,
) -> Div {
    let layout = resolve_starter_grid_layout(workspace_width);
    let compact_vertical = workspace_width < project_home_layout::DESKTOP_RAIL_MIN;
    let vertical_gap = if compact_vertical {
        space::S2U
    } else {
        space::S3_5U
    };
    let top_pad = if compact_vertical {
        space::S2U
    } else {
        space::S4U
    };
    let mut inner = div()
        .w_full()
        .max_w(px(project_home_layout::CONTENT_MAX))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(vertical_gap))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::S1_5U))
                .when(!compact_vertical, |row| {
                    row.child(
                        div()
                            .size(px(project_home_layout::HERO_TILE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.s1))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .shadow(palette.lift_1())
                            .child(icon_svg(
                                IconName::Folder,
                                space::S5U,
                                Hsla::from(rgb(palette.fg2)),
                            )),
                    )
                })
                .child(
                    div()
                        .text_size(px(if compact_vertical {
                            type_scale::DISPLAY
                        } else {
                            project_home_layout::HEADLINE
                        }))
                        .line_height(px(type_scale::LH_HERO))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child(SharedString::from(project_name.to_string())),
                )
                .when(!compact_vertical, |row| {
                    row.child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .line_height(px(type_scale::LH_BODY))
                            .text_color(rgb(palette.fg3))
                            .child(PROJECT_NEUTRAL_SUBTITLE),
                    )
                }),
        );

    if let (Some(hint), Some(on_resume)) = (resume_hint, callbacks.on_resume_session) {
        let sid = hint.session_id.clone();
        inner = inner.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .when_some(layout_probe, |el, probe| {
                    el.on_children_prepainted(record_children(
                        probe,
                        &[
                            "project-problem-heading",
                            "project-starter-problem-session-row",
                        ],
                    ))
                })
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child("이전 작업 문제 확인하기"),
                )
                .child(
                    div()
                        .id("project-starter-problem-session-row")
                        .w_full()
                        .px(px(space::S3_5U))
                        .py(px(space::S2_5U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s1))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .shadow(palette.lift_1())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2_5U))
                        .on_click(move |_, window, cx| on_resume(sid.clone(), window, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .line_height(px(type_scale::LH_UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .truncate()
                                        .child(SharedString::from(hint.title.clone())),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .text_color(rgb(palette.fg3))
                                        .truncate()
                                        .child(SharedString::from(hint.subtitle.clone())),
                                ),
                        )
                        .child(div().flex_shrink_0().child(icon_svg(
                            IconName::ChevronRight,
                            type_scale::UI,
                            Hsla::from(rgb(palette.fg3)),
                        ))),
                ),
        );
    }

    inner = inner
        .child(render_starter_cards_grid(
            project_neutral_starter_cards(),
            layout,
            palette,
            callbacks.on_select_starter,
            layout_probe,
        ))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(STARTER_EDIT_HINT),
        );

    if let Some(snapshot) = undo_snapshot
        && &snapshot.target == target
    {
        inner = inner.child(render_undo_banner(
            snapshot,
            palette,
            callbacks.on_undo_starter,
        ));
    }

    div()
        .w_full()
        .px(px(space::S6U))
        .pt(px(top_pad))
        .pb(px(space::S2U))
        .flex()
        .justify_center()
        .min_h_full()
        .items_center()
        .child(inner)
}

pub(crate) fn render_draft_protection_modal(
    pending: &PendingStarterPrompt,
    focus_handle: &FocusHandle,
    action_focus: &[FocusHandle; 3],
    palette: &'static ThemePalette,
    callbacks: DraftProtectionCallbacks,
) -> Div {
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let (badge_fg, badge_bg, badge_border) = palette.badge_colors(StatusTone::Needs);
    let cancel_on_key = callbacks.on_cancel.clone();
    let cancel_on_click = callbacks.on_cancel;
    let overwrite_on_click = callbacks.on_overwrite;
    let append_on_click = callbacks.on_append;

    let show_append = should_show_append_action(pending);
    let handles = action_focus.clone();
    let mut dialog = div()
        .id("starter-draft-protection-dialog")
        .track_focus(focus_handle)
        .tab_group()
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "tab" {
                let count = if show_append { 3 } else { 2 };
                let index = handles[..count].iter().position(|handle| handle.is_focused(window));
                let next = if event.keystroke.modifiers.shift { index.map_or(count - 1, |i| (i + count - 1) % count) } else { index.map_or(0, |i| (i + 1) % count) };
                handles[next].focus(window);
                cx.stop_propagation();
            } else if event.keystroke.key == "escape" {
                cancel_on_key(window, cx);
                cx.stop_propagation();
            } else if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                let count = if show_append { 3 } else { 2 };
                if handles[..count]
                    .iter()
                    .any(|handle| handle.is_focused(window))
                {
                    cx.stop_propagation();
                }
            }
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .w_full()
        .max_w(px(modal_layout::LIMIT_SWITCH_MAX_WIDTH_PX))
        .p(px(space::S5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_2())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .text_size(px(type_scale::TITLE))
                .line_height(px(type_scale::LH_TITLE))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child("작성 중인 초안을 보호할까요?"),
        )
        .child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg2))
                .child(format!(
                    "'{}' 예시를 넣기 전에 기존 입력을 어떻게 처리할지 골라 주세요. 바로 전송하지 않아요.",
                    pending.starter_title
                )),
        );

    if !pending.existing_text_empty {
        dialog = dialog.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .line_height(px(type_scale::LH_XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child("현재 작성 중인 초안"),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg))
                        .child(SharedString::from(pending.existing_draft_preview.clone())),
                ),
        );
    }

    if pending.attachment_count > 0 {
        let attachment_copy = if show_append {
            format!(
                "첨부 파일 {}개는 이어 붙이기·덮어쓰기·되돌리기 모두에서 그대로 유지돼요.",
                pending.attachment_count
            )
        } else {
            format!(
                "첨부 파일 {}개는 초안 채우기·되돌리기 모두에서 그대로 유지돼요.",
                pending.attachment_count
            )
        };
        dialog = dialog.child(
            div()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(badge_bg)
                .border_1()
                .border_color(badge_border)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(badge_fg)
                .child(attachment_copy),
        );
    }

    let mut actions = div()
        .w_full()
        .pt(px(space::S1U))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(space::S2U))
        .child(
            render_secondary_button("starter-draft-cancel", "취소", palette)
                .track_focus(&action_focus[0])
                .on_click(move |_, window, cx| cancel_on_click(window, cx)),
        );
    if show_append {
        actions = actions
            .child(
                render_secondary_button("starter-draft-overwrite", "덮어쓰기", palette)
                    .track_focus(&action_focus[1])
                    .on_click(move |_, window, cx| overwrite_on_click(window, cx)),
            )
            .child(
                div()
                    .id("starter-draft-append")
                    .track_focus(&action_focus[2])
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S3_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(action_bg)
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(action_fg)
                    .shadow(palette.lift_1())
                    .cursor_pointer()
                    .on_click(move |_, window, cx| append_on_click(window, cx))
                    .child("이어 붙이기"),
            );
    } else {
        actions = actions.child(
            div()
                .id("starter-draft-overwrite")
                .track_focus(&action_focus[1])
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S3_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::MD))
                .bg(action_bg)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(action_fg)
                .shadow(palette.lift_1())
                .cursor_pointer()
                .on_click(move |_, window, cx| overwrite_on_click(window, cx))
                .child("초안 채우기"),
        );
    }
    dialog = dialog.child(actions);

    render_modal_scrim(palette, dialog)
}

#[cfg(test)]
mod tests {
    #[test]
    fn focus_thread_keeps_projectless_or_foreign_session_out_of_active_project() {
        use super::FocusThreadTarget as T;
        let r = super::resolve_focus_thread_target;
        assert_eq!(r(None, Some("s"), Some("o"), None, Some(None)), T::Home);
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), None, Some(None)),
            T::Home
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), None, Some(Some("q"))),
            T::Home
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), None, Some(Some("p"))),
            T::Project {
                reload_orchestrator: false
            }
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), None, None),
            T::Project {
                reload_orchestrator: false
            }
        );
        assert_eq!(
            r(Some("p"), Some("o"), Some("o"), None, Some(None)),
            T::Project {
                reload_orchestrator: true
            }
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), Some("p"), Some(None)),
            T::Project {
                reload_orchestrator: false
            }
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), Some("q"), Some(None)),
            T::Project {
                reload_orchestrator: true
            }
        );
    }

    use std::path::PathBuf;

    use crate::composer::{ComposerAttachment, ComposerAttachmentKind, ComposerBuffer};

    use super::*;

    fn sample_attachment(name: &str) -> ComposerAttachment {
        ComposerAttachment {
            path: PathBuf::from(format!("/tmp/{name}")),
            name: name.to_string(),
            size_bytes: 128,
            kind: ComposerAttachmentKind::File,
            media_type: "text/plain".to_string(),
        }
    }

    #[test]
    fn starter_tap_on_empty_composer_fills_draft_only_without_sending() {
        let mut composer = ComposerBuffer::new();
        let attachments: Vec<ComposerAttachment> = Vec::new();
        let mut undo_slot = None;
        let starter = &home_starter_cards()[0];

        let outcome = handle_starter_tap(
            DraftTargetKey::Home,
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );

        assert_eq!(outcome, StarterTapOutcome::AppliedDirectly);
        assert_eq!(
            composer.text(),
            "금요일 오후 3시로 회의가 바뀌었어. 팀에 보낼 공지로 다듬어 줘."
        );
        assert_eq!(composer.cursor_utf8(), composer.text().len());
        assert!(undo_slot.is_some());
    }

    #[test]
    fn project_resume_starter_opens_picker_without_mutating_draft() {
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "기존 메모");
        let attachments = vec![sample_attachment("memo.txt")];
        let mut undo_slot = None;
        let resume_starter = &home_starter_cards()[2];

        let outcome = handle_starter_tap(
            DraftTargetKey::Home,
            resume_starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );

        assert_eq!(outcome, StarterTapOutcome::OpenProjectPicker);
        assert_eq!(composer.text(), "기존 메모");
        assert_eq!(attachments.len(), 1);
        assert!(undo_slot.is_none());
    }

    #[test]
    fn append_preserves_leading_trailing_whitespace_newlines_and_sets_cursor_end() {
        let mut composer = ComposerBuffer::new();
        let existing = "  첫 줄 메모\n둘째 줄   ";
        composer.replace_text_in_range(None, existing);
        composer.set_cursor_utf8(2);
        let attachments = vec![sample_attachment("note.txt"), sample_attachment("plan.md")];
        let mut undo_slot = None;
        let starter = &home_starter_cards()[1];

        let outcome = handle_starter_tap(
            DraftTargetKey::Home,
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        let pending = match outcome {
            StarterTapOutcome::NeedsProtectionConfirm(p) => p,
            other => panic!("expected protection confirm, got {other:?}"),
        };
        assert_eq!(pending.attachment_count, 2);
        assert_eq!(pending.existing_draft_preview, existing);

        let applied = resolve_pending_starter(
            &pending,
            StarterResolutionMode::Append,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(applied);
        let expected = format!("{existing}\n{}", pending.prompt);
        assert_eq!(composer.text(), expected);
        assert_eq!(composer.cursor_utf8(), expected.len());
        assert_eq!(attachments.len(), 2);

        let undone = undo_last_starter_apply(
            &DraftTargetKey::Home,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(undone);
        assert_eq!(composer.text(), existing);
        assert_eq!(composer.cursor_utf8(), 2);
        assert_eq!(attachments.len(), 2);
    }

    #[test]
    fn overwrite_and_undo_preserve_attachments_even_when_text_was_empty() {
        let mut composer = ComposerBuffer::new();
        let attachments = vec![sample_attachment("draft.pdf")];
        let mut undo_slot = None;
        let starter = &project_neutral_starter_cards()[0];

        let outcome = handle_starter_tap(
            DraftTargetKey::Project("proj-1".to_string()),
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        let pending = match outcome {
            StarterTapOutcome::NeedsProtectionConfirm(p) => p,
            other => panic!("expected protection confirm for attachment-only draft, got {other:?}"),
        };
        assert!(pending.existing_text_empty);
        assert!(!should_show_append_action(&pending));
        assert_eq!(pending.attachment_count, 1);

        let applied = resolve_pending_starter(
            &pending,
            StarterResolutionMode::Overwrite,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(applied);
        assert_eq!(composer.text(), pending.prompt);
        assert_eq!(composer.cursor_utf8(), pending.prompt.len());
        assert_eq!(attachments.len(), 1);

        let wrong_target_undo = undo_last_starter_apply(
            &DraftTargetKey::Home,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(!wrong_target_undo);

        let undone = undo_last_starter_apply(
            &DraftTargetKey::Project("proj-1".to_string()),
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(undone);
        assert_eq!(composer.text(), "");
        assert_eq!(attachments.len(), 1);
    }

    #[test]
    fn pending_starter_modal_rejects_target_mismatch_and_keeps_open_during_ime() {
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "기존 메모");
        let attachments: Vec<ComposerAttachment> = Vec::new();
        let mut undo_slot = None;
        let starter = &home_starter_cards()[0];
        let pending = match handle_starter_tap(
            DraftTargetKey::Home,
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ) {
            StarterTapOutcome::NeedsProtectionConfirm(p) => p,
            other => panic!("expected protection confirm, got {other:?}"),
        };
        assert!(should_show_append_action(&pending));

        let mut mismatch_slot = Some(pending.clone());
        let mismatch = resolve_pending_starter_slot(
            &mut mismatch_slot,
            &DraftTargetKey::Project("proj-other".to_string()),
            Some(StarterResolutionMode::Append),
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert_eq!(
            mismatch,
            StarterModalResolveOutcome::DiscardedTargetMismatch
        );
        assert!(mismatch_slot.is_none());
        assert_eq!(composer.text(), "기존 메모");
        assert!(undo_slot.is_none());

        composer.replace_and_mark_text_in_range(None, "가", None);
        assert!(composer.is_composing());
        let mut ime_slot = Some(pending);
        let kept = resolve_pending_starter_slot(
            &mut ime_slot,
            &DraftTargetKey::Home,
            Some(StarterResolutionMode::Append),
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert_eq!(kept, StarterModalResolveOutcome::KeptOpenForImeComposition);
        assert!(ime_slot.is_some());
        assert_eq!(composer.text(), "기존 메모가");

        composer.unmark_text();
        let applied = resolve_pending_starter_slot(
            &mut ime_slot,
            &DraftTargetKey::Home,
            Some(StarterResolutionMode::Append),
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert_eq!(applied, StarterModalResolveOutcome::Applied);
        assert!(ime_slot.is_none());
        assert!(composer.text().starts_with("기존 메모가\n"));
    }

    #[test]
    fn undo_never_clobbers_subsequent_user_text_or_attachment_edits() {
        let mut composer = ComposerBuffer::new();
        let mut attachments = vec![sample_attachment("a.txt")];
        let mut undo_slot = None;
        let starter = &home_starter_cards()[0];

        let outcome = handle_starter_tap(
            DraftTargetKey::Home,
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        let pending = match outcome {
            StarterTapOutcome::NeedsProtectionConfirm(p) => p,
            other => panic!("expected protection confirm, got {other:?}"),
        };
        assert!(resolve_pending_starter(
            &pending,
            StarterResolutionMode::Overwrite,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));
        let applied_text = composer.text().to_string();

        composer.replace_text_in_range(None, " 추가 수정");
        let edited_text = composer.text().to_string();
        assert_ne!(edited_text, applied_text);

        assert!(!undo_last_starter_apply(
            &DraftTargetKey::Home,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));
        assert_eq!(composer.text(), edited_text);
        assert!(undo_slot.is_none());

        composer.clear();
        assert!(resolve_pending_starter(
            &pending,
            StarterResolutionMode::Overwrite,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));
        attachments.push(sample_attachment("b.txt"));
        assert!(!undo_last_starter_apply(
            &DraftTargetKey::Home,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));
        assert_eq!(composer.text(), pending.prompt);
        assert!(undo_slot.is_none());
    }

    #[test]
    fn thread_draft_owner_follows_loaded_session_across_home_and_project_modes() {
        assert_eq!(
            resolve_thread_draft_owner(false, Some("proj-a"), None, None, false),
            DraftTargetKey::Home
        );
        assert_eq!(
            resolve_thread_draft_owner(false, None, Some("orch"), Some("orch"), false),
            DraftTargetKey::Home
        );
        assert_eq!(
            resolve_thread_draft_owner(false, Some("proj-a"), Some("sess-a"), Some("orch"), false),
            DraftTargetKey::Session("sess-a".to_string())
        );
        assert_eq!(
            resolve_thread_draft_owner(true, Some("proj-a"), Some("orch"), Some("orch"), false),
            DraftTargetKey::Home
        );
        assert_eq!(
            resolve_thread_draft_owner(true, Some("proj-a"), Some("sess-a"), Some("orch"), false),
            DraftTargetKey::Session("sess-a".to_string())
        );
        assert_eq!(
            resolve_thread_draft_owner(true, Some("proj-a"), None, Some("orch"), false),
            DraftTargetKey::Project("proj-a".to_string())
        );
        assert_eq!(
            resolve_thread_draft_owner(false, Some("proj-a"), None, Some("orch"), true),
            DraftTargetKey::Project("proj-a".to_string())
        );
        assert_eq!(
            resolve_thread_draft_owner(false, None, None, Some("orch"), true),
            DraftTargetKey::Home
        );
    }

    #[test]
    fn responsive_grid_matches_d_option_threshold() {
        assert_eq!(
            resolve_starter_grid_layout(1440.0),
            StarterGridLayout::ThreeColumn
        );
        assert_eq!(
            resolve_starter_grid_layout(700.0),
            StarterGridLayout::ThreeColumn
        );
        assert_eq!(
            resolve_starter_grid_layout(699.0),
            StarterGridLayout::SingleColumn
        );
    }

    #[test]
    fn project_neutral_starters_do_not_depend_on_project_name_classification() {
        let cards = project_neutral_starter_cards();
        assert_eq!(cards.len(), 3);
        for card in cards {
            assert!(!card.title.contains("PR"));
            assert!(!card.title.contains("코드"));
            assert!(!card.title.contains("낭독회"));
            assert!(!card.title.contains("산책"));
        }
        let preview = format_draft_preview(&"가".repeat(150), DRAFT_PREVIEW_MAX_CHARS);
        assert_eq!(preview.chars().count(), DRAFT_PREVIEW_MAX_CHARS + 1);
        assert!(preview.ends_with('…'));
    }
}
