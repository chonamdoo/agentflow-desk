use super::*;
use crate::backend::{BackendController, format_automation_api_error_ko};
use crate::ui_components::render_secondary_button;
use desk_protocol::schedule_words::ScheduleWords;

const HINT: &str = "적은 말로 날짜와 시각을 채워요. 만들기 전에 고칠 수 있어요.";
const READING: &str = "적은 말을 읽고 있어요.";
const NOT_READ: &str = "언제 할지 읽지 못했어요. ‘평일 아침 9시’처럼 적어 주세요.";
const ONLY_ONCE: &str =
    "한 번만 하는 예약은 채우지 못해요. ‘평일 아침 9시’처럼 되풀이할 때를 적어 주세요.";
const NOT_CONNECTED: &str = "Desk 서버에 연결되지 않았습니다.";

type WordsRead = Result<ScheduleWords, String>;
pub(crate) type ReadWordsHandler =
    Arc<dyn Fn(String, async_channel::Sender<WordsRead>) + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub(crate) struct Words {
    pub(crate) input: ComposerBuffer,
    pub(crate) note: Option<Result<String, String>>,
    reading: bool,
}

pub(super) fn not_connected() -> ReadWordsHandler {
    Arc::new(|_, done| {
        let _ = done.try_send(Err(NOT_CONNECTED.to_string()));
    })
}

impl BackendController {
    pub(crate) fn read_schedule_words(&self, text: String, done: async_channel::Sender<WordsRead>) {
        let (Some(client), _) = self.scoped_client() else {
            let _ = done.try_send(Err(NOT_CONNECTED.to_string()));
            return;
        };
        self.runtime.spawn(async move {
            let read = client.read_schedule_words(&text).await.map_err(|err| {
                match err.api_error_code().as_deref() {
                    Some("invalid_schedule_text") => NOT_READ.to_string(),
                    _ => format_automation_api_error_ko(&err),
                }
            });
            let _ = done.send(read).await;
        });
    }
}

impl RoutineModalState {
    pub(super) fn next_field(&self, back: bool) -> RoutineField {
        let mut order = Vec::with_capacity(6);
        if self.editing_routine_id.is_none() {
            order.push(RoutineField::Words);
        }
        order.extend([
            RoutineField::Title,
            RoutineField::Prompt,
            RoutineField::ScheduleArg,
        ]);
        if self.quiet_hours_enabled {
            order.extend([RoutineField::QuietStart, RoutineField::QuietEnd]);
        }
        let at = order
            .iter()
            .position(|field| *field == self.active_field)
            .unwrap_or(0);
        let step = if back { order.len() - 1 } else { 1 };
        order[(at + step) % order.len()]
    }

    fn fill(&mut self, read: ScheduleWords) -> Result<String, String> {
        if read.relative_minutes.is_some() {
            return Err(ONLY_ONCE.to_string());
        }
        let (mode, arg) = match (
            read.schedule_mode.as_str(),
            read.time_of_day,
            read.day_of_month,
        ) {
            ("daily", Some(time), _) => (SchedulePresetMode::Daily, time),
            ("weekdays", Some(time), _) => (SchedulePresetMode::Weekly, time),
            ("monthly", Some(time), Some(day @ 1..=28)) => {
                (SchedulePresetMode::Monthly, format!("{day}:{time}"))
            }
            _ => (SchedulePresetMode::Custom, read.cron.ok_or(NOT_READ)?),
        };
        self.mode = mode;
        for (composer, text) in [
            (&mut self.schedule_arg_composer, arg.as_str()),
            (&mut self.title_composer, read.title.trim()),
            (&mut self.prompt_composer, read.prompt_md.trim()),
        ] {
            composer.clear();
            composer.replace_text_in_range(None, text);
        }
        self.error_message = None;
        Ok(if read.schedule_mode == "custom" {
            "적은 주기를 Cron 식으로 채웠어요. 확인하고 만들어 주세요.".to_string()
        } else {
            format!(
                "{}에 맞춰 채웠어요. 확인하고 만들어 주세요.",
                read.schedule_summary
            )
        })
    }
}

impl RoutineModal {
    pub(crate) fn fill_from_words(&mut self, cx: &mut Context<Self>) {
        if self.state.words.reading || self.state.submitting {
            return;
        }
        self.state.words.input.unmark_text();
        let asked = self.state.words.input.text().trim().to_string();
        if asked.is_empty() {
            self.state.words.note = Some(Err(NOT_READ.to_string()));
            cx.notify();
            return;
        }
        self.state.words.reading = true;
        self.state.words.note = None;
        let (done, read) = async_channel::bounded(1);
        (self.read_words)(asked.clone(), done);
        cx.spawn(async move |this, cx| {
            let read = read
                .recv()
                .await
                .unwrap_or_else(|_| Err(NOT_CONNECTED.to_string()));
            let _ = this.update(cx, |modal, cx| {
                let state = &mut modal.state;
                state.words.reading = false;
                if state.words.input.text().trim() == asked && !state.submitting {
                    let note = read.and_then(|read| state.fill(read));
                    state.words.note = Some(note);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_words(
        &self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let words = &self.state.words;
        let active = self.state.active_field == RoutineField::Words;
        let (note, failed) = match &words.note {
            _ if words.reading => (READING.to_string(), false),
            Some(Ok(note)) => (note.clone(), false),
            Some(Err(note)) => (note.clone(), true),
            None => (HINT.to_string(), false),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child("말로 적기"),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("routine-words-field")
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(RoutineField::Words, window, cx);
                                }),
                            )
                            .child(RoutineFieldInputHook {
                                modal: cx.entity().clone(),
                                field: RoutineField::Words,
                                palette,
                                placeholder: "예시 · 평일 아침 9시에 검토할 PR 알려 줘",
                                text: words.input.text().to_string(),
                                selected: words.input.selected_range(),
                                marked: words.input.marked_range(),
                                is_active: active,
                                modal_focused: caret_visible,
                            }),
                    )
                    .child(
                        render_secondary_button("routine-words-fill", "아래 칸 채우기", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.fill_from_words(cx))),
                    ),
            )
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(if failed { palette.needs } else { palette.fg3 }))
                    .child(note),
            )
    }
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
