use desk_protocol::{PromoteSessionRequest, PromoteSessionTarget, Session};
use gpui::{
    Context, FontWeight, InteractiveElement, ParentElement, Styled, div, prelude::*, px, rgb, rgba,
};

use super::{EverydaySessionMode, StudiosThinkPane};
use crate::task_pane::normalize_session_title;
use crate::theme::{ThemePalette, danger_pill_colors, radius, space, type_scale};

const RECENT_LIMIT: usize = 12;

fn format_promote_error(err: &desk_protocol::DeskError) -> String {
    match err {
        desk_protocol::DeskError::HttpStatus { status, message } => {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(message)
                && let Some(msg) = parsed
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                    .filter(|s| !s.trim().is_empty())
            {
                let code = parsed
                    .get("error")
                    .and_then(|e| e.get("code"))
                    .and_then(|c| c.as_str())
                    .unwrap_or("promote_failed");
                return format!("{msg} (HTTP {status} · {code})");
            }
            format!("HTTP {status}: {message}")
        }
        other => other.to_string(),
    }
}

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

    pub(crate) fn promote_recent(
        &mut self,
        session_id: String,
        target: PromoteSessionTarget,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error_message = Some("Nara 서버에 연결되지 않았습니다.".to_string());
            self.status_message = None;
            cx.notify();
            return;
        };
        let label = match target {
            PromoteSessionTarget::Note => "노트",
            PromoteSessionTarget::Prd => "PRD",
            PromoteSessionTarget::Project => "프로젝트 PRD 초안",
        };
        self.busy = true;
        self.error_message = None;
        self.status_message = Some(format!("{label}로 저장하는 중…"));
        cx.notify();
        let req = PromoteSessionRequest::for_target(target);
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .promote_session(&session_id, &req)
                .await
                .map_err(|err| format_promote_error(&err));
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(saved) => {
                            pane.error_message = None;
                            pane.status_message = Some(format!(
                                "{label} 저장 완료: {} ({})",
                                saved.saved_name(),
                                saved.saved_path()
                            ));
                        }
                        Err(err) => {
                            pane.status_message = None;
                            pane.error_message = Some(format!("{label} 저장 실패: {err}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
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
            let note_id = session.id.clone();
            let prd_id = session.id.clone();
            let proj_id = session.id.clone();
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
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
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
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .id(("st-think-promote-note", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.promote_recent(
                                            note_id.clone(),
                                            PromoteSessionTarget::Note,
                                            cx,
                                        );
                                    }))
                                    .child("노트"),
                            )
                            .child(
                                div()
                                    .id(("st-think-promote-prd", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.promote_recent(
                                            prd_id.clone(),
                                            PromoteSessionTarget::Prd,
                                            cx,
                                        );
                                    }))
                                    .child("PRD"),
                            )
                            .child(
                                div()
                                    .id(("st-think-promote-project", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.promote_recent(
                                            proj_id.clone(),
                                            PromoteSessionTarget::Project,
                                            cx,
                                        );
                                    }))
                                    .child("프로젝트 초안"),
                            ),
                    ),
            );
        }
        let mut container = div()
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
            );
        if let Some(status) = self.status_message.as_deref() {
            container = container.child(
                div()
                    .id("st-think-promote-status")
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(status.to_string()),
            );
        }
        if let Some(err) = self.error_message.as_deref() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            container = container.child(
                div()
                    .id("st-think-promote-error")
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }
        Some(container.child(list))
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
