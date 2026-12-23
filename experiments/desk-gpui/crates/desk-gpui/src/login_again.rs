use std::collections::HashSet;

use desk_protocol::mcp::sanitize_mcp_error_message;
use gpui::{
    Context, Div, FontWeight, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, rgb, rgba,
};

use super::{ThreadItemView, ThreadPane, ThreadRoleKind};
use crate::theme::{ThemePalette, component_size, radius, space, type_scale};
use crate::working_card::{AUTH_REQUIRED_ERROR_CODE, WorkingCardData, WorkingVisualState};

#[derive(Default)]
pub(super) struct LoginAgain {
    needed: HashSet<String>,
    signed_in: HashSet<String>,
    detail_open: Option<String>,
}

impl LoginAgain {
    fn note(&mut self, session_id: &str, needed: bool) -> bool {
        if needed {
            let signed_out = self.signed_in.remove(session_id);
            self.needed.insert(session_id.to_string()) || signed_out
        } else if self.needed.remove(session_id) {
            self.signed_in.insert(session_id.to_string())
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginAgainView {
    pub item_id: String,
    pub title: String,
    pub body: &'static str,
    pub detail: String,
    pub action: &'static str,
    pub signed_in: bool,
    pub blocked: Option<&'static str>,
}

fn last_turn_login_failure(items: &[ThreadItemView]) -> Option<(String, String)> {
    let turn_start = items
        .iter()
        .rposition(|item| item.role_kind == ThreadRoleKind::User)
        .map_or(0, |ix| ix + 1);
    let error = items[turn_start..].iter().rev().find(|item| {
        item.role_kind == ThreadRoleKind::Error
            && !matches!(item.badge.as_str(), "훅 실패" | "훅 차단")
    })?;
    let expired = error
        .meta
        .as_deref()
        .is_some_and(|code| code.trim().eq_ignore_ascii_case(AUTH_REQUIRED_ERROR_CODE));
    expired.then(|| {
        (
            error.id.clone(),
            format!(
                "{AUTH_REQUIRED_ERROR_CODE} · {}",
                sanitize_mcp_error_message(error.body.trim())
            ),
        )
    })
}

impl ThreadPane {
    pub fn set_session_login_needed(
        &mut self,
        session_id: &str,
        needed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.login_again.note(session_id, needed) {
            cx.notify();
        }
    }

    #[cfg(feature = "test-support")]
    pub fn current_login_again(&self) -> Option<LoginAgainView> {
        self.build_working_card_data(std::time::Instant::now())
            .and_then(|card| self.login_again_view(&card))
    }

    pub fn login_again_view(&self, card: &WorkingCardData) -> Option<LoginAgainView> {
        if card.visual_state != WorkingVisualState::Failed {
            return None;
        }
        let (item_id, detail) = last_turn_login_failure(&self.items)?;
        let signed_in = self
            .session_id
            .as_ref()
            .is_some_and(|id| self.login_again.signed_in.contains(id));
        let label = self
            .model_picker
            .model_selection
            .as_ref()
            .map(|selection| self.provider_registry.display_name(&selection.provider))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "프로바이더".to_string());
        let blocked = if self.is_session_archived() {
            Some("보관한 대화라 보기만 할 수 있어요.")
        } else if self.send_connection().is_none() {
            Some("컴퓨터와 연결이 끊겨 지금은 할 수 없어요.")
        } else {
            None
        };
        Some(LoginAgainView {
            item_id,
            title: if signed_in {
                "다시 로그인했어요".to_string()
            } else {
                format!("{label} 로그인이 만료됐어요")
            },
            body: if signed_in {
                "위 요청은 아직 보내지 않았어요."
            } else {
                "작업을 계속하려면 다시 로그인해 주세요. 작성 중인 답장은 그대로 남아요."
            },
            detail,
            action: if signed_in {
                "이 요청만 다시 시도"
            } else {
                "다시 로그인"
            },
            signed_in,
            blocked,
        })
    }

    pub fn press_login_again(&mut self, view: &LoginAgainView, cx: &mut Context<Self>) {
        if view.blocked.is_some() {
            return;
        }
        if view.signed_in {
            self.retry_last_working_prompt(cx);
        } else if let Some(open) = self.on_sign_in_again.clone()
            && let Some(session_id) = self.session_id.clone()
        {
            open(session_id);
        }
    }

    pub(super) fn render_login_again(
        &self,
        view: LoginAgainView,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.login_again.detail_open.as_deref() == Some(view.item_id.as_str());
        let item_id = view.item_id.clone();
        let line = |text: SharedString| {
            div()
                .w_full()
                .min_w_0()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(text)
        };
        let button = div()
            .id("login-again-action")
            .min_h(px(component_size::CONTROL_SM))
            .px(px(space::S2_5U))
            .flex()
            .items_center()
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line2))
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .child(view.action);
        let button = if view.blocked.is_some() {
            button.text_color(rgb(palette.fg3))
        } else {
            let pressed = view.clone();
            button
                .text_color(rgb(palette.fg))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette.s3)))
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.press_login_again(&pressed, cx);
                }))
        };
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::S1_5U))
            .mt(px(space::S1U))
            .p(px(space::S3_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(view.title.clone()),
            )
            .child(line(view.body.into()))
            .when(!view.signed_in, |card| {
                card.child(
                    div()
                        .id("login-again-detail-toggle")
                        .min_h(px(component_size::CONTROL_SM))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.login_again.detail_open = (!open).then(|| item_id.clone());
                            cx.notify();
                        }))
                        .child(if open {
                            "오류 정보 접기"
                        } else {
                            "오류 정보"
                        }),
                )
                .when(open, |card| card.child(line(view.detail.clone().into())))
            })
            .child(button)
            .when_some(view.blocked, |card, reason| card.child(line(reason.into())))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{LoginAgain, last_turn_login_failure};
    use crate::thread_pane::{ThreadItemView, ThreadRoleKind};

    fn item(id: &str, role_kind: ThreadRoleKind, code: Option<&str>, body: &str) -> ThreadItemView {
        ThreadItemView {
            id: id.to_string(),
            badge: String::new(),
            role_kind,
            body: body.to_string(),
            meta: code.map(str::to_string),
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        }
    }

    #[test]
    fn only_the_server_code_marks_the_last_turn_as_an_expired_login() {
        let ask = item("u", ThreadRoleKind::User, None, "해 줘");
        let other = item(
            "e",
            ThreadRoleKind::Error,
            Some("cli_error"),
            "login required",
        );
        assert!(last_turn_login_failure(&[ask.clone(), other]).is_none());

        let expired = item(
            "e",
            ThreadRoleKind::Error,
            Some("auth_required"),
            "rejected Authorization: Bearer sk-ant-abcdefghijklmnop",
        );
        let (id, detail) =
            last_turn_login_failure(&[ask.clone(), expired.clone()]).expect("expired login");
        assert_eq!(id, "e");
        assert!(detail.starts_with("auth_required · "), "{detail}");
        assert!(!detail.contains("abcdefghijklmnop"), "{detail}");
        assert!(last_turn_login_failure(&[expired, ask]).is_none());
    }

    #[test]
    fn a_login_counts_only_after_the_conversation_stopped_needing_one() {
        let mut state = LoginAgain::default();
        state.note("s1", false);
        assert!(state.signed_in.is_empty());
        state.note("s1", true);
        state.note("s2", false);
        assert!(state.signed_in.is_empty());
        state.note("s1", false);
        assert!(state.signed_in.contains("s1"));
        state.note("s1", true);
        assert!(state.signed_in.is_empty());
    }
}
