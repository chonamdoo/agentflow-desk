use std::collections::HashSet;

use desk_protocol::{
    InboxItem, InboxItemKind, InboxItemStatus, NotificationSettings, inbox::InboxNotify,
};
use gpui::{
    App, FontWeight, InteractiveElement, ParentElement, SharedString, Styled, div, prelude::*, px,
    rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::mac_helper::SystemNotice;
use crate::theme::{StatusTone, ThemePalette, dim, radius, space, type_scale};
use crate::ui_components::{HoverPausableTimer, render_fill_row};

const CHIME_DEBOUNCE_MS: u64 = 3_000;
const UPDATE_GROUP_WINDOW_MS: u64 = 5_000;
const UPDATE_TOAST_MS: u64 = 6_000;
const MAX_LINE_CHARS: usize = 120;
const MAX_VISIBLE_TOASTS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttentionTarget {
    Session(String),
    Inbox,
}

#[derive(Debug, Clone)]
pub(crate) struct AttentionToast {
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub tone: StatusTone,
    pub target: AttentionTarget,
    item_ids: Vec<String>,
    joined_at_ms: u64,
    timer: Option<HoverPausableTimer>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct AttentionCues {
    pub chime: bool,
    pub notices: Vec<SystemNotice>,
}

#[derive(Debug, Default)]
pub(crate) struct Attention {
    known: Option<HashSet<String>>,
    last_chime_ms: Option<u64>,
    pub(crate) toasts: Vec<AttentionToast>,
}

fn is_blocking(item: &InboxItem) -> bool {
    matches!(item.kind, InboxItemKind::Approval | InboxItemKind::Question)
}

fn is_open(item: &InboxItem) -> bool {
    item.status == InboxItemStatus::Open
}

fn category_on(item: &InboxItem, settings: &NotificationSettings) -> bool {
    let categories = &settings.categories;
    match item.notify {
        InboxNotify::NeedsYou => categories.needs_you,
        InboxNotify::Failure => categories.failure,
        InboxNotify::Factory => categories.factory,
        InboxNotify::Automation => categories.automation,
        InboxNotify::Unknown => false,
    }
}

fn single_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MAX_LINE_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(MAX_LINE_CHARS - 1).collect();
    cut.push('…');
    cut
}

fn body_line(item: &InboxItem) -> Option<String> {
    item.body
        .as_deref()?
        .lines()
        .map(|line| {
            let plain = line.replace("**", "").replace("__", "").replace('`', "");
            single_line(plain.trim_start_matches([' ', '#', '>', '-', '\t']))
        })
        .find(|line| !line.is_empty() && !item.title.contains(line.as_str()))
}

fn session_target(item: &InboxItem) -> AttentionTarget {
    item.session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map_or(AttentionTarget::Inbox, |id| {
            AttentionTarget::Session(id.to_string())
        })
}

impl AttentionToast {
    fn blocking(item: &InboxItem, now_ms: u64) -> Self {
        Self {
            id: format!("attention:{}", item.id),
            title: if item.kind == InboxItemKind::Question {
                "에이전트가 답을 기다립니다".to_string()
            } else {
                "승인이 필요합니다".to_string()
            },
            detail: Some(single_line(&item.title)).filter(|line| !line.is_empty()),
            tone: StatusTone::Needs,
            target: session_target(item),
            item_ids: vec![item.id.clone()],
            joined_at_ms: now_ms,
            timer: None,
        }
    }

    fn update(item: &InboxItem, now_ms: u64) -> Self {
        Self {
            id: format!("update:{}", item.id),
            title: single_line(&item.title),
            detail: body_line(item),
            tone: if item.notify == InboxNotify::Failure {
                StatusTone::Failed
            } else {
                StatusTone::Running
            },
            target: if item.kind == InboxItemKind::RunFailed {
                session_target(item)
            } else {
                AttentionTarget::Inbox
            },
            item_ids: vec![item.id.clone()],
            joined_at_ms: now_ms,
            timer: Some(HoverPausableTimer::new(now_ms, UPDATE_TOAST_MS)),
        }
    }

    fn join(&mut self, item: &InboxItem, now_ms: u64) {
        self.item_ids.push(item.id.clone());
        self.title = format!("새 인박스 항목 {}건", self.item_ids.len());
        self.detail = Some(format!("최근: {}", single_line(&item.title)));
        if item.notify != InboxNotify::Failure {
            self.tone = StatusTone::Running;
        }
        self.target = AttentionTarget::Inbox;
        self.joined_at_ms = now_ms;
        self.timer = Some(HoverPausableTimer::new(now_ms, UPDATE_TOAST_MS));
    }

    fn notice(&self) -> SystemNotice {
        SystemNotice {
            id: self.id.clone(),
            title: self.title.clone(),
            body: self.detail.clone().unwrap_or_default(),
        }
    }
}

impl Attention {
    pub(crate) fn sync(
        &mut self,
        items: &[InboxItem],
        settings: &NotificationSettings,
        focused: bool,
        now_ms: u64,
    ) -> AttentionCues {
        let mut cues = AttentionCues::default();
        self.toasts.retain(|toast| {
            toast.timer.is_some()
                || items
                    .iter()
                    .any(|item| is_open(item) && toast.item_ids.contains(&item.id))
        });
        let Some(known) = self.known.as_mut() else {
            self.known = Some(items.iter().map(|item| item.id.clone()).collect());
            return cues;
        };
        let fresh: Vec<&InboxItem> = items
            .iter()
            .filter(|item| known.insert(item.id.clone()) && is_open(item))
            .collect();
        for item in fresh {
            if is_blocking(item) {
                let toast = AttentionToast::blocking(item, now_ms);
                if settings.sound
                    && self
                        .last_chime_ms
                        .is_none_or(|last| now_ms.saturating_sub(last) >= CHIME_DEBOUNCE_MS)
                {
                    self.last_chime_ms = Some(now_ms);
                    cues.chime = true;
                }
                if settings.browser && !focused {
                    cues.notices.push(SystemNotice {
                        body: item.title.clone(),
                        ..toast.notice()
                    });
                }
                if settings.toasts {
                    self.toasts.push(toast);
                }
            } else if category_on(item, settings) {
                self.add_update(item, settings, focused, now_ms, &mut cues);
            }
        }
        cues
    }

    fn add_update(
        &mut self,
        item: &InboxItem,
        settings: &NotificationSettings,
        focused: bool,
        now_ms: u64,
        cues: &mut AttentionCues,
    ) {
        let open_batch = self.toasts.iter_mut().rev().find(|toast| {
            toast.timer.is_some()
                && now_ms.saturating_sub(toast.joined_at_ms) <= UPDATE_GROUP_WINDOW_MS
        });
        let toast = match open_batch {
            Some(batch) => {
                batch.join(item, now_ms);
                batch.clone()
            }
            None => {
                let toast = AttentionToast::update(item, now_ms);
                if settings.toasts {
                    self.toasts.push(toast.clone());
                }
                toast
            }
        };
        if settings.browser && !focused {
            cues.notices.retain(|notice| notice.id != toast.id);
            cues.notices.push(toast.notice());
        }
    }

    pub(crate) fn tick(&mut self, now_ms: u64) -> bool {
        let before = self.toasts.len();
        for timer in self.toasts.iter_mut().filter_map(|t| t.timer.as_mut()) {
            timer.advance(now_ms);
        }
        self.toasts.retain(|toast| {
            toast
                .timer
                .as_ref()
                .is_none_or(|timer| !timer.is_expired(now_ms))
        });
        self.toasts.len() != before
    }

    pub(crate) fn set_hovered(&mut self, id: &str, hovered: bool, now_ms: u64) {
        if let Some(timer) = self
            .toasts
            .iter_mut()
            .find(|toast| toast.id == id)
            .and_then(|toast| toast.timer.as_mut())
        {
            timer.set_hovered(hovered, now_ms);
        }
    }

    pub(crate) fn dismiss(&mut self, id: &str) -> Option<AttentionToast> {
        let index = self.toasts.iter().position(|toast| toast.id == id)?;
        Some(self.toasts.remove(index))
    }

    pub(crate) fn hide_toasts(&mut self) -> bool {
        let shown = !self.toasts.is_empty();
        self.toasts.clear();
        shown
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AttentionAction {
    Open,
    Dismiss,
    Hover(bool),
}

pub(crate) fn render_attention_toasts(
    toasts: &[AttentionToast],
    palette: &'static ThemePalette,
    on_action: impl Fn(&str, AttentionAction, &mut App) + Clone + 'static,
) -> gpui::Div {
    let hidden = toasts.len().saturating_sub(MAX_VISIBLE_TOASTS);
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(space::S2U))
        .when(hidden > 0, |col| {
            col.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(format!("외 {hidden}건은 인박스에서 확인하세요.")),
            )
        })
        .children(toasts.iter().skip(hidden).map(|toast| {
            let id = toast.id.clone();
            let on_action = on_action.clone();
            let run = move |action: AttentionAction, cx: &mut App| on_action(&id, action, cx);
            let (hover, open, dismiss) = (run.clone(), run.clone(), run);
            div()
                .id(SharedString::from(format!("attention-toast-{}", toast.id)))
                .w(px(dim::legacy::D360))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s3))
                .border_1()
                .border_color(rgba(palette.line2))
                .shadow(palette.lift_3())
                .p(px(space::S3_5U))
                .on_hover(move |hovered, _, cx| hover(AttentionAction::Hover(*hovered), cx))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(px(space::S2_5U))
                        .child(
                            render_fill_row()
                                .child(icon_svg(
                                    IconName::Alert,
                                    15.0,
                                    rgb(palette.tone_hex(toast.tone)).into(),
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .line_clamp(2)
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(toast.title.clone()),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("attention-close-{}", toast.id)))
                                .flex_shrink_0()
                                .px(px(space::S1_5U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::SM))
                                .hover(|s| s.bg(rgb(palette.s2)))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .cursor_pointer()
                                .on_click(move |_, _, cx| dismiss(AttentionAction::Dismiss, cx))
                                .child("✕"),
                        ),
                )
                .when_some(toast.detail.clone(), |card, detail| {
                    card.child(
                        div()
                            .w_full()
                            .line_clamp(3)
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg2))
                            .child(detail),
                    )
                })
                .child(
                    div().flex().justify_end().child(
                        div()
                            .id(SharedString::from(format!("attention-open-{}", toast.id)))
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s1)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
                            .cursor_pointer()
                            .on_click(move |_, _, cx| open(AttentionAction::Open, cx))
                            .child(if toast.target == AttentionTarget::Inbox {
                                "인박스 열기"
                            } else {
                                "대화 열기"
                            }),
                    ),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, kind: &str, notify: &str, status: &str) -> InboxItem {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "kind": kind,
            "status": status,
            "notify": notify,
            "title": format!("{id} 제목"),
            "body": "**요약** 한 줄",
            "sessionId": "sess-1"
        }))
        .expect("inbox item")
    }

    fn all_on() -> NotificationSettings {
        NotificationSettings {
            browser: true,
            ..NotificationSettings::default()
        }
    }

    fn seeded() -> Attention {
        let mut attention = Attention::default();
        let old = [item("old", "approval", "needs_you", "open")];
        assert_eq!(
            attention.sync(&old, &all_on(), false, 0),
            AttentionCues::default(),
            "items from before the start stay quiet"
        );
        assert!(attention.toasts.is_empty());
        attention
    }

    #[test]
    fn a_new_approval_makes_every_enabled_cue_once() {
        let mut attention = seeded();
        let items = [
            item("old", "approval", "needs_you", "open"),
            item("new", "approval", "needs_you", "open"),
        ];
        let cues = attention.sync(&items, &all_on(), false, 10_000);
        assert!(cues.chime);
        assert_eq!(cues.notices.len(), 1);
        assert_eq!(cues.notices[0].title, "승인이 필요합니다");
        assert_eq!(attention.toasts.len(), 1);
        assert_eq!(
            attention.sync(&items, &all_on(), false, 20_000),
            AttentionCues::default()
        );
        assert_eq!(attention.toasts.len(), 1);
        assert!(!attention.tick(1_000_000), "a blocking toast stays");
    }

    #[test]
    fn each_switch_turns_off_only_its_own_cue() {
        let fresh = [item("new", "question", "needs_you", "open")];
        let run = |settings: NotificationSettings, focused| {
            let mut attention = seeded();
            let cues = attention.sync(&fresh, &settings, focused, 10_000);
            (cues.chime, cues.notices.len(), attention.toasts.len())
        };
        assert_eq!(run(all_on(), false), (true, 1, 1));
        assert_eq!(run(all_on(), true), (true, 0, 1));
        let mut settings = all_on();
        settings.sound = false;
        assert_eq!(run(settings, false), (false, 1, 1));
        let mut settings = all_on();
        settings.browser = false;
        assert_eq!(run(settings, false), (true, 0, 1));
        let mut settings = all_on();
        settings.toasts = false;
        assert_eq!(run(settings, false), (true, 1, 0));
    }

    #[test]
    fn a_question_notification_shows_only_the_title_for_every_provider() {
        for provider in ["claude", "codex", "agy", "provider-not-known-yet"] {
            for title in ["어느 방식으로 배포할까요?", ""] {
                let question: InboxItem = serde_json::from_value(serde_json::json!({
                    "id": "ask",
                    "kind": "question",
                    "status": "open",
                    "notify": "needs_you",
                    "title": title,
                    "body": "질문 본문",
                    "provider": provider,
                    "sessionId": "sess-1",
                    "questions": [{
                        "id": "q1",
                        "question": "질문 본문",
                        "header": "배포",
                        "options": [{ "label": "선택지 하나", "description": "설명" }]
                    }]
                }))
                .expect("question");
                assert_eq!(question.questions.len(), 1);
                let cues = seeded().sync(&[question], &all_on(), false, 10_000);
                assert_eq!(
                    cues.notices,
                    vec![SystemNotice {
                        id: "attention:ask".into(),
                        title: "에이전트가 답을 기다립니다".into(),
                        body: title.into(),
                    }],
                    "{provider}"
                );
            }
        }
    }

    #[test]
    fn updates_follow_their_category_and_never_chime() {
        let mut attention = seeded();
        let quiet = [item("fac", "message", "factory", "open")];
        assert_eq!(
            attention.sync(&quiet, &all_on(), false, 10_000),
            AttentionCues::default()
        );
        assert!(attention.toasts.is_empty());

        let failed = [item("fail", "run_failed", "failure", "open")];
        let cues = attention.sync(&failed, &all_on(), false, 11_000);
        assert!(!cues.chime);
        assert_eq!(cues.notices.len(), 1);
        assert_eq!(attention.toasts[0].tone, StatusTone::Failed);
        assert_eq!(attention.toasts[0].detail.as_deref(), Some("요약 한 줄"));
        assert_eq!(
            attention.toasts[0].target,
            AttentionTarget::Session("sess-1".into())
        );
        assert!(!attention.tick(16_000));
        assert!(attention.tick(17_001));
    }

    #[test]
    fn a_burst_is_one_chime_and_one_update_toast() {
        let mut attention = seeded();
        let burst = [
            item("a1", "approval", "needs_you", "open"),
            item("u1", "message", "automation", "open"),
            item("u2", "message", "automation", "open"),
        ];
        let cues = attention.sync(&burst, &all_on(), false, 10_000);
        assert!(cues.chime);
        assert_eq!(cues.notices.len(), 2, "one approval and one grouped update");
        assert_eq!(attention.toasts.len(), 2);
        assert_eq!(attention.toasts[1].title, "새 인박스 항목 2건");

        let next = [item("a2", "approval", "needs_you", "open")];
        assert!(!attention.sync(&next, &all_on(), false, 12_000).chime);
        let later = [item("a3", "approval", "needs_you", "open")];
        assert!(attention.sync(&later, &all_on(), false, 13_000).chime);
    }

    #[test]
    fn a_resolved_request_closes_its_toast_and_a_reset_seeds_again() {
        let mut attention = seeded();
        attention.sync(
            &[item("new", "approval", "needs_you", "open")],
            &all_on(),
            true,
            10_000,
        );
        attention.sync(
            &[item("new", "approval", "needs_you", "resolved")],
            &all_on(),
            true,
            11_000,
        );
        assert!(attention.toasts.is_empty());

        attention.reset();
        let other = [item("other", "approval", "needs_you", "open")];
        assert_eq!(
            attention.sync(&other, &all_on(), false, 12_000),
            AttentionCues::default()
        );
    }
}
