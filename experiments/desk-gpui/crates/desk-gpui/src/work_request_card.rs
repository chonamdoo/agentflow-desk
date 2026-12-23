use std::sync::Arc;

use gpui::{
    App, Asset, Div, ElementId, FocusHandle, FontWeight, Image, ImageCacheError,
    InteractiveElement, IntoElement, KeyDownEvent, ObjectFit, ParentElement, RenderImage,
    SharedString, Stateful, StatefulInteractiveElement, Styled, StyledImage, Window, div,
    prelude::*, px, rgb, rgba,
};

use crate::bots_pane::{SelectableMarkdownParams, render_selectable_markdown_blocks};
use crate::selectable_text::SharedChatTextSelection;
use crate::session_question_card::SessionQuestionTextInput;
use crate::theme::{
    ThemePalette, border, is_primary_shortcut_modifier, radius, space, type_scale,
    work_panel_layout,
};
use crate::thread_pane::open_safe_markdown_link;
use crate::ui_components::{
    render_fixed_wrap_row_tight, render_primary_button, render_secondary_button,
};
use crate::work_board::WorkState;
use crate::work_panel::{problem_text, secondary_text, state_dot};
use crate::work_request::{
    DraftFormat, WorkAnswer, WorkDraft, WorkOption, WorkRequest, WorkRequestBody, WorkRequestCard,
    WorkRequestContent, WorkSend,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkRequestAction {
    Answer(WorkAnswer),
    Write(bool),
    Type(String),
    SendTyped,
    Reload,
    OpenInBrowser(String),
}

pub type WorkRequestHandler = Arc<dyn Fn(&str, WorkRequestAction, &mut App) + Send + Sync>;

#[derive(Clone)]
pub struct WorkRequestView {
    pub selection: SharedChatTextSelection,
    pub text_focus: FocusHandle,
    pub input_focus: FocusHandle,
    pub shows_task: bool,
    pub index: usize,
    pub on_action: WorkRequestHandler,
}

pub fn work_request_action_id(action: &str, request_id: &str) -> ElementId {
    ElementId::Name(format!("work-request-{action}-{request_id}").into())
}

fn body_text(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .min_w_0()
        .text_size(px(type_scale::BODY))
        .line_height(px(type_scale::LH_BODY))
        .text_color(rgb(palette.fg))
}

fn screen_pixels(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let alpha = u32::from(pixel[3]);
        if alpha > 0 {
            for channel in &mut pixel[..3] {
                *channel = (u32::from(*channel) * 255 / alpha).min(255) as u8;
            }
        }
    }
}

enum DraftPicture {}

impl Asset for DraftPicture {
    type Source = Arc<Image>;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            let drawn = source.to_image_data(renderer)?;
            let size = drawn.size(0);
            let mut pixels = drawn.as_bytes(0).unwrap_or_default().to_vec();
            screen_pixels(&mut pixels);
            let buffer = image::RgbaImage::from_raw(
                size.width.0.unsigned_abs(),
                size.height.0.unsigned_abs(),
                pixels,
            )
            .unwrap_or_default();
            Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
        }
    }
}

fn drawn_picture(
    image: Arc<Image>,
) -> impl Fn(&mut Window, &mut App) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    move |window, cx| window.use_asset::<DraftPicture>(&image, cx)
}

fn preview_frame(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .min_w_0()
        .rounded(px(radius::LG))
        .bg(rgb(palette.sunk))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
}

impl WorkRequestView {
    fn act(
        &self,
        card: &WorkRequestCard,
        action: WorkRequestAction,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let on_action = Arc::clone(&self.on_action);
        let id = card.request_id().to_string();
        let input_focus =
            (action == WorkRequestAction::Write(true)).then(|| self.input_focus.clone());
        move |_, window, cx| {
            on_action(&id, action.clone(), cx);
            if let Some(focus) = &input_focus {
                focus.focus(window);
            }
        }
    }

    fn secondary(
        &self,
        card: &WorkRequestCard,
        name: &str,
        label: impl Into<SharedString>,
        action: WorkRequestAction,
        palette: &'static ThemePalette,
    ) -> Stateful<Div> {
        render_secondary_button(
            work_request_action_id(name, card.request_id()),
            label,
            palette,
        )
        .tab_index(0)
        .on_click(self.act(card, action))
    }

    fn primary(
        &self,
        card: &WorkRequestCard,
        name: &str,
        label: &'static str,
        action: WorkRequestAction,
        palette: &'static ThemePalette,
    ) -> Stateful<Div> {
        render_primary_button(
            work_request_action_id(name, card.request_id()),
            label,
            palette,
            true,
        )
        .tab_index(0)
        .on_click(self.act(card, action))
    }

    fn markdown(&self, content: &str, section: usize, palette: &'static ThemePalette) -> Div {
        render_selectable_markdown_blocks(&SelectableMarkdownParams {
            card_ix: self.index,
            section: section as u8,
            content,
            palette,
            base_color: rgb(palette.fg),
            code_bg: rgb(palette.s2),
            selection: self.selection.clone(),
            focus_handle: self.text_focus.clone(),
            on_click_link: Some(Arc::new(|target, _, cx| {
                open_safe_markdown_link(target, None, None, cx);
            })),
        })
        .text_size(px(type_scale::MESSAGE))
        .line_height(px(type_scale::LH_MESSAGE))
        .text_color(rgb(palette.fg))
    }

    fn render_draft(
        &self,
        draft: &WorkDraft,
        section: usize,
        palette: &'static ThemePalette,
    ) -> Div {
        match (&draft.image, draft.format) {
            (Some(image), _) => preview_frame(palette)
                .h(px(work_panel_layout::DRAFT_PICTURE_HEIGHT))
                .p(px(space::S2U))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    gpui::img(drawn_picture(Arc::clone(image)))
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .with_fallback(move || {
                            secondary_text(palette)
                                .child("그림을 그리지 못했어요. 브라우저에서 볼 수 있어요.")
                                .into_any_element()
                        }),
                ),
            (None, DraftFormat::Markdown) => preview_frame(palette)
                .p(px(space::S3U))
                .child(self.markdown(&draft.content, section, palette)),
            (None, DraftFormat::Html) => preview_frame(palette)
                .p(px(space::S3U))
                .child(secondary_text(palette).child("웹 화면으로 만든 시안이에요.")),
            (None, DraftFormat::Svg) => preview_frame(palette)
                .p(px(space::S3U))
                .child(secondary_text(palette).child("그림이 커서 브라우저에서 볼 수 있어요.")),
        }
    }

    fn browser_button(
        &self,
        card: &WorkRequestCard,
        draft: &WorkDraft,
        palette: &'static ThemePalette,
    ) -> Option<Stateful<Div>> {
        draft.format.opens_in_browser().then(|| {
            self.secondary(
                card,
                &format!("open-{}", draft.id),
                "브라우저에서 보기",
                WorkRequestAction::OpenInBrowser(draft.id.clone()),
                palette,
            )
        })
    }

    fn render_choice(
        &self,
        card: &WorkRequestCard,
        drafts: &[WorkDraft],
        palette: &'static ThemePalette,
    ) -> Div {
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(space::S3U))
            .children(drafts.iter().enumerate().map(|(section, draft)| {
                div()
                    .flex_1()
                    .min_w(px(work_panel_layout::DRAFT_MIN_WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(self.render_draft(draft, section, palette))
                    .child(
                        body_text(palette)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(draft.title.clone()),
                    )
                    .child(
                        render_fixed_wrap_row_tight()
                            .when(!card.sending, |row| {
                                row.child(self.primary(
                                    card,
                                    &format!("pick-{}", draft.id),
                                    "이걸로 고르기",
                                    WorkRequestAction::Answer(WorkAnswer::Pick(draft.id.clone())),
                                    palette,
                                ))
                            })
                            .children(self.browser_button(card, draft, palette)),
                    )
            }))
    }

    fn render_send(&self, send: &WorkSend, palette: &'static ThemePalette) -> Div {
        let line = |label: &'static str, value: String| {
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(space::S3U))
                .child(
                    secondary_text(palette)
                        .flex_shrink_0()
                        .w(px(work_panel_layout::SEND_LABEL_WIDTH))
                        .child(label),
                )
                .child(body_text(palette).flex_1().child(value))
        };
        preview_frame(palette)
            .p(px(space::S3U))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(line("보내는 계정", send.account.clone()))
            .child(line("받는 곳", send.recipients.join(", ")))
            .children(send.subject.clone().map(|subject| line("제목", subject)))
            .child(line("내용", send.body.clone()))
    }

    fn option_buttons(
        &self,
        card: &WorkRequestCard,
        options: &[WorkOption],
        answer: fn(String) -> WorkAnswer,
        palette: &'static ThemePalette,
    ) -> Vec<Stateful<Div>> {
        options
            .iter()
            .map(|option| {
                self.secondary(
                    card,
                    &format!("option-{}", option.id),
                    option.title.clone(),
                    WorkRequestAction::Answer(answer(option.id.clone())),
                    palette,
                )
                .whitespace_normal()
                .flex_shrink()
                .min_w_0()
            })
            .collect()
    }

    fn render_actions(
        &self,
        card: &WorkRequestCard,
        request: &WorkRequest,
        palette: &'static ThemePalette,
    ) -> Div {
        let answer = |answer| WorkRequestAction::Answer(answer);
        let write = |label: &'static str| {
            (!card.writing).then(|| {
                self.secondary(
                    card,
                    "write",
                    label,
                    WorkRequestAction::Write(true),
                    palette,
                )
            })
        };
        let row = render_fixed_wrap_row_tight();
        match &request.content {
            WorkRequestContent::Choice(_) => row.children(write("고칠 점 말하기")),
            WorkRequestContent::Approval(draft) => row
                .child(self.primary(card, "allow", "승인", answer(WorkAnswer::Allow), palette))
                .children(self.browser_button(card, draft, palette))
                .children(write("고칠 점 말하기")),
            WorkRequestContent::Question(options) => row
                .children(self.option_buttons(card, options, WorkAnswer::Reply, palette))
                .children(write("직접 답하기")),
            WorkRequestContent::Send(_) => row
                .child(self.primary(
                    card,
                    "allow",
                    "승인하고 보내기",
                    answer(WorkAnswer::Allow),
                    palette,
                ))
                .child(self.secondary(
                    card,
                    "deny",
                    "보내지 않기",
                    answer(WorkAnswer::Deny(None)),
                    palette,
                ))
                .children(write("고칠 점 말하기")),
            WorkRequestContent::SendCheck(_, options) => {
                row.children(self.option_buttons(card, options, WorkAnswer::Pick, palette))
            }
        }
    }

    fn render_writing(
        &self,
        card: &WorkRequestCard,
        request: &WorkRequest,
        palette: &'static ThemePalette,
    ) -> Div {
        let id = card.request_id().to_string();
        let on_type = Arc::clone(&self.on_action);
        let on_submit = Arc::clone(&self.on_action);
        let (type_id, submit_id) = (id.clone(), id.clone());
        let answers = matches!(request.content, WorkRequestContent::Question(_));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(SessionQuestionTextInput {
                id: work_request_action_id("text", &id),
                state_id: work_request_action_id("text-state", &id),
                focus_handle: self.input_focus.clone(),
                external_value: card.typed.clone(),
                placeholder: if answers {
                    "답을 적어 주세요"
                } else {
                    "무엇을 고치면 될지 적어 주세요"
                }
                .to_string(),
                single_line: false,
                palette,
                on_change: Arc::new(move |typed, cx| {
                    on_type(&type_id, WorkRequestAction::Type(typed), cx);
                }),
                on_submit: Arc::new(move |cx| {
                    on_submit(&submit_id, WorkRequestAction::SendTyped, cx);
                }),
                on_focus_ready: Arc::new(|_, _| {}),
            })
            .child(
                render_fixed_wrap_row_tight()
                    .child(self.primary(
                        card,
                        "send-typed",
                        if answers {
                            "답 보내기"
                        } else {
                            "고칠 점 보내기"
                        },
                        WorkRequestAction::SendTyped,
                        palette,
                    ))
                    .when(!request.needs_typing_first(), |row| {
                        row.child(self.secondary(
                            card,
                            "stop-writing",
                            "닫기",
                            WorkRequestAction::Write(false),
                            palette,
                        ))
                    }),
            )
    }

    pub fn render(&self, card: &WorkRequestCard, palette: &'static ThemePalette) -> Stateful<Div> {
        let ready = match &card.body {
            WorkRequestBody::Ready(request) => Some(request),
            _ => None,
        };
        let note = ready.and_then(|request| request.note.clone());
        let task_title = ready
            .filter(|request| self.shows_task && !request.task_title.is_empty())
            .map(|request| request.task_title.clone());
        let selection = self.selection.clone();
        let mut frame = div()
            .id(work_request_action_id("card", card.request_id()))
            .w_full()
            .p(px(space::S4U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border(px(border::HAIRLINE))
            .border_color(palette.needs_rim_border())
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "c"
                    && is_primary_shortcut_modifier(&event.keystroke.modifiers)
                    && let Some(selected) = selection.borrow().selected_text()
                {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected));
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(space::S3U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .children(task_title.map(|title| secondary_text(palette).child(title)))
                            .child(
                                body_text(palette)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(card.title.clone()),
                            )
                            .children(note.map(|note| secondary_text(palette).child(note))),
                    )
                    .child(
                        secondary_text(palette)
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(state_dot(WorkState::NeedsReview, palette))
                            .child(WorkState::NeedsReview.label_ko()),
                    ),
            );
        frame = match &card.body {
            WorkRequestBody::Loading => {
                frame.child(secondary_text(palette).child("내용을 불러오는 중이에요."))
            }
            WorkRequestBody::Failed(message) => frame
                .child(problem_text(message.clone(), palette))
                .child(render_fixed_wrap_row_tight().child(self.secondary(
                    card,
                    "reload",
                    "다시 불러오기",
                    WorkRequestAction::Reload,
                    palette,
                ))),
            WorkRequestBody::Ready(request) => {
                let content = match &request.content {
                    WorkRequestContent::Choice(drafts) => {
                        Some(self.render_choice(card, drafts, palette))
                    }
                    WorkRequestContent::Approval(draft) => {
                        Some(self.render_draft(draft, 0, palette))
                    }
                    WorkRequestContent::Send(send) | WorkRequestContent::SendCheck(send, _) => {
                        Some(self.render_send(send, palette))
                    }
                    WorkRequestContent::Question(_) => None,
                };
                let frame = frame.children(content);
                if card.sending {
                    frame.child(secondary_text(palette).child("답을 보내는 중이에요."))
                } else {
                    frame
                        .child(self.render_actions(card, request, palette))
                        .when(card.writing, |frame| {
                            frame.child(self.render_writing(card, request, palette))
                        })
                }
            }
        };
        frame.when_some(card.error.clone(), |frame, error| {
            frame.child(problem_text(error, palette))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::screen_pixels;

    #[test]
    fn a_drawn_picture_keeps_its_own_colors_on_screen() {
        let mut pixels = vec![0xd9, 0x77, 0x06, 0xff, 0x40, 0x20, 0x00, 0x80, 0, 0, 0, 0];
        screen_pixels(&mut pixels);
        assert_eq!(
            pixels,
            [0x06, 0x77, 0xd9, 0xff, 0x00, 0x3f, 0x7f, 0x80, 0, 0, 0, 0]
        );
    }
}
