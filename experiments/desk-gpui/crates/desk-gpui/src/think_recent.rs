use desk_protocol::Session;
use gpui::{
    Context, FontWeight, InteractiveElement, ParentElement, Styled, div, prelude::*, px, rgb, rgba,
};

use super::{EverydaySessionMode, StudiosThinkPane};
use crate::task_pane::normalize_session_title;
use crate::theme::{ThemePalette, radius, space, type_scale};

const RECENT_LIMIT: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecentThinkSession {
    pub(crate) id: String,
    title: String,
    mode: EverydaySessionMode,
}

pub(crate) fn recent_think_sessions(sessions: &[Session]) -> Vec<RecentThinkSession> {
    let mut newest: Vec<&Session> = sessions.iter().rev().collect();
    newest.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    newest
        .into_iter()
        .filter(|session| session.archived_at.is_none())
        .filter_map(|session| {
            let wire = session.session_mode.as_deref()?;
            let mode = EverydaySessionMode::ALL
                .into_iter()
                .find(|mode| mode.as_wire() == wire)?;
            let title = session
                .title
                .as_deref()
                .filter(|title| !title.trim().is_empty())
                .unwrap_or(&session.purpose);
            Some(RecentThinkSession {
                id: session.id.clone(),
                title: normalize_session_title(title),
                mode,
            })
        })
        .take(RECENT_LIMIT)
        .collect()
}

impl StudiosThinkPane {
    pub(crate) fn set_recent_sessions(
        &mut self,
        recent: Vec<RecentThinkSession>,
        cx: &mut Context<Self>,
    ) {
        if self.recent_sessions != recent {
            self.recent_sessions = recent;
            cx.notify();
        }
    }

    pub(crate) fn open_recent(&self, id: &str) {
        (self.callbacks.on_open_session)(id.to_string());
    }

    pub(super) fn render_recent_sessions(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if self.recent_sessions.is_empty() {
            return None;
        }
        let mut list = div()
            .w_full()
            .rounded(px(radius::XL))
            .bg(rgb(palette.surface_card))
            .border_1()
            .border_color(rgba(palette.line))
            .overflow_hidden()
            .flex()
            .flex_col();
        for (ix, session) in self.recent_sessions.iter().enumerate() {
            let id = session.id.clone();
            list = list.child(
                div()
                    .id(("st-think-recent", ix))
                    .w_full()
                    .px(px(space::S4U))
                    .py(px(space::S2_5U))
                    .when(ix > 0, |row| {
                        row.border_t_1().border_color(rgba(palette.line))
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::S2_5U))
                    .cursor_pointer()
                    .hover(|row| row.bg(rgb(palette.s2)))
                    .on_click(cx.listener(move |this, _, _, _| this.open_recent(&id)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
                            .child(session.title.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .child(session.mode.label_ko()),
                    ),
            );
        }
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg3))
                        .child("최근 생각 정리"),
                )
                .child(list),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session(id: &str, mode: Option<&str>, provider: &str, archived: bool) -> Session {
        serde_json::from_value(json!({
            "id": id,
            "sessionMode": mode,
            "purpose": format!("{id} 주제"),
            "provider": provider,
            "status": "idle",
            "archivedAt": archived.then_some("2026-12-23T00:00:00Z")
        }))
        .unwrap()
    }

    #[test]
    fn lists_open_think_sessions_newest_first_for_any_provider() {
        let sessions = [
            session("first", Some("ideation"), "claude", false),
            session("code", Some("code"), "claude", false),
            session("plain", None, "claude", false),
            session("old", Some("general"), "codex", true),
            session("last", Some("doc"), "provider-not-seen-before", false),
        ];
        let recent = recent_think_sessions(&sessions);
        let rows: Vec<(&str, &str)> = recent
            .iter()
            .map(|row| (row.id.as_str(), row.title.as_str()))
            .collect();
        assert_eq!(rows, [("last", "last 주제"), ("first", "first 주제")]);
    }

    #[test]
    fn keeps_only_the_newest_twelve() {
        let sessions: Vec<Session> = (0..15)
            .map(|n| session(&format!("s{n}"), Some("general"), "codex", false))
            .collect();
        let recent = recent_think_sessions(&sessions);
        assert_eq!(recent.len(), RECENT_LIMIT);
        assert_eq!(recent[0].id, "s14");
        assert_eq!(recent[11].id, "s3");
    }
}
