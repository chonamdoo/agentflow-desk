use std::collections::HashSet;

use desk_protocol::mcp::sanitize_mcp_error_message;
use gpui::{
    App, ClickEvent, Context, Div, FontWeight, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb, rgba,
};

use super::{ThreadItemView, ThreadPane, ThreadRoleKind};
use crate::theme::{ThemePalette, component_size, radius, space, type_scale};
use crate::ui_components::nara::nara_action_button;
use crate::working_card::{AUTH_REQUIRED_ERROR_CODE, WorkingCardData, WorkingVisualState};

const SECRET_NAMES: [&str; 8] = [
    "token",
    "secret",
    "password",
    "cookie",
    "authorization",
    "api-key",
    "api_key",
    "apikey",
];
const LONG_SECRET_CHARS: usize = 24;
const SECRET_MASK: &str = "[REDACTED]";

#[derive(Default)]
pub(super) struct LoginAgain {
    asked: HashSet<String>,
    signed_in: HashSet<String>,
    guide_only: HashSet<String>,
    opening: HashSet<String>,
    detail_open: Option<String>,
    off: bool,
}

impl LoginAgain {
    fn begin_open(&mut self, session_id: &str) -> bool {
        if !self.opening.insert(session_id.to_string()) {
            return false;
        }
        self.signed_in.remove(session_id);
        self.asked.insert(session_id.to_string());
        true
    }

    fn finish_open(&mut self, session_id: &str) -> bool {
        self.opening.remove(session_id)
    }

    fn clear_opening(&mut self) -> bool {
        if self.opening.is_empty() {
            return false;
        }
        self.opening.clear();
        true
    }

    pub(super) fn expired(&mut self, session_id: &str) -> bool {
        let was_signed_in = self.signed_in.remove(session_id);
        let was_opening = self.opening.remove(session_id);
        was_signed_in || was_opening
    }

    pub(super) fn clear_sessions(&mut self) {
        self.asked.clear();
        self.signed_in.clear();
        self.guide_only.clear();
        self.opening.clear();
        self.detail_open = None;
    }

    fn confirmed(&mut self, session_id: &str) -> bool {
        self.opening.remove(session_id);
        self.asked.remove(session_id) && self.signed_in.insert(session_id.to_string())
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
    pub busy: bool,
    pub blocked: Option<&'static str>,
}

pub(crate) fn login_again_words(
    label: &str,
    item_id: String,
    detail: String,
    signed_in: bool,
    guide_only: bool,
    busy: bool,
    blocked: Option<&'static str>,
) -> LoginAgainView {
    let (title, body, action) = if signed_in {
        (
            "다시 로그인했어요".to_string(),
            "위 요청은 아직 보내지 않았어요.",
            "이 요청만 다시 시도",
        )
    } else if guide_only {
        (
            format!("{label} 로그인이 만료됐어요"),
            "이 연결은 앱에서 바로 로그인할 수 없어요. 모델 설정에서 키나 연결 방법을 확인해 주세요.",
            "모델 설정 열기",
        )
    } else {
        (
            format!("{label} 로그인이 만료됐어요"),
            "작업을 계속하려면 다시 로그인해 주세요. 작성 중인 답장은 그대로 남아요.",
            "다시 로그인",
        )
    };
    LoginAgainView {
        item_id,
        title,
        body,
        detail,
        action,
        signed_in,
        busy,
        blocked,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Hide {
    Nothing,
    Next,
    Value,
    Line,
}

fn mask_secrets(text: &str) -> String {
    let in_word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut named = None;
    let mut hide = Hide::Nothing;
    while let Some(first) = rest.chars().next() {
        let word = in_word(first);
        let end = rest.find(|c| in_word(c) != word).unwrap_or(rest.len());
        let (part, tail) = rest.split_at(end);
        rest = tail;
        if word {
            let lower = part.to_ascii_lowercase();
            let scheme = lower == "bearer" || lower == "basic";
            let shaped = (part.starts_with("eyJ") && part.len() >= 12)
                || (part.len() >= LONG_SECRET_CHARS
                    && part.bytes().any(|b| b.is_ascii_digit())
                    && part.bytes().any(|b| b.is_ascii_alphabetic()));
            if !scheme && (hide != Hide::Nothing || shaped) {
                out.push_str(SECRET_MASK);
                if hide == Hide::Next {
                    hide = Hide::Value;
                }
            } else {
                out.push_str(part);
            }
            named = SECRET_NAMES
                .iter()
                .find(|name| lower.contains(*name))
                .map(|name| {
                    if *name == "cookie" {
                        Hide::Line
                    } else {
                        Hide::Next
                    }
                });
        } else {
            if part.contains('\n') {
                hide = Hide::Nothing;
                named = None;
            } else if let Some(scope) = named.take()
                && hide != Hide::Line
                && part.contains([':', '='])
            {
                hide = scope;
            } else if hide == Hide::Value
                && part.contains(|c: char| c.is_whitespace() || "\"',;{}".contains(c))
            {
                hide = Hide::Nothing;
            }
            out.push_str(part);
        }
    }
    out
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
                sanitize_mcp_error_message(&mask_secrets(error.body.trim()))
            ),
        )
    })
}

impl ThreadPane {
    pub fn expire_login_again(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.login_again.expired(session_id) {
            cx.notify();
        }
    }

    pub fn set_login_again_guide_only(
        &mut self,
        session_id: &str,
        guide_only: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = if guide_only {
            self.login_again.guide_only.insert(session_id.to_string())
        } else {
            self.login_again.guide_only.remove(session_id)
        };
        if changed {
            cx.notify();
        }
    }

    pub fn set_login_again_off(&mut self, off: bool, cx: &mut Context<Self>) {
        if self.login_again.off != off {
            self.login_again.off = off;
            cx.notify();
        }
    }

    pub fn finish_login_again_open(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.login_again.finish_open(session_id) {
            cx.notify();
        }
    }

    pub fn clear_login_again_opening(&mut self, cx: &mut Context<Self>) {
        if self.login_again.clear_opening() {
            cx.notify();
        }
    }

    pub fn sessions_asking_for_login(&self) -> Vec<String> {
        self.login_again.asked.iter().cloned().collect()
    }

    pub fn confirm_login_again(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.login_again.confirmed(session_id) {
            cx.notify();
        }
    }

    pub fn reset_login_again(&mut self, cx: &mut Context<Self>) {
        self.login_again = LoginAgain::default();
        cx.notify();
    }

    #[cfg(feature = "test-support")]
    pub fn current_login_again(&self) -> Option<LoginAgainView> {
        self.build_working_card_data(std::time::Instant::now())
            .and_then(|card| self.login_again_view(&card))
    }

    pub fn login_again_view(&self, card: &WorkingCardData) -> Option<LoginAgainView> {
        if self.login_again.off || card.visual_state != WorkingVisualState::Failed {
            return None;
        }
        let (item_id, detail) = last_turn_login_failure(&self.items)?;
        let session = self.session_id.as_deref();
        let signed_in = session.is_some_and(|id| self.login_again.signed_in.contains(id));
        let guide_only = session.is_some_and(|id| self.login_again.guide_only.contains(id));
        let busy = session.is_some_and(|id| self.login_again.opening.contains(id));
        let label = self
            .relogin_provider_id()
            .map(|provider| self.model_picker.provider_registry.display_name(&provider))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "프로바이더".to_string());
        let blocked = if self.is_session_archived() {
            Some("보관한 대화라 보기만 할 수 있어요.")
        } else if self.send_connection().is_none() {
            Some("컴퓨터와 연결이 끊겨 지금은 할 수 없어요.")
        } else if signed_in && !self.can_send() {
            Some("지금은 보낼 수 없어요. 입력창의 모델을 확인해 주세요.")
        } else {
            None
        };
        Some(login_again_words(
            &label, item_id, detail, signed_in, guide_only, busy, blocked,
        ))
    }

    pub fn press_login_again(&mut self, view: &LoginAgainView, cx: &mut Context<Self>) {
        if view.blocked.is_some() {
            return;
        }
        if view.signed_in {
            self.retry_last_working_prompt(cx);
        } else if let Some(open) = self.on_sign_in_again.clone()
            && let Some(session_id) = self.session_id.clone()
            && self.login_again.begin_open(&session_id)
        {
            cx.notify();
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
        let pressed = view.clone();
        login_again_card(
            &view,
            open,
            palette,
            Box::new(cx.listener(move |pane, _: &ClickEvent, _, cx| {
                pane.login_again.detail_open = (!open).then(|| item_id.clone());
                cx.notify();
            })),
            Box::new(cx.listener(move |pane, _: &ClickEvent, _, cx| {
                pane.press_login_again(&pressed, cx);
            })),
        )
    }
}

pub(crate) type LoginAgainClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub(crate) fn login_again_card(
    view: &LoginAgainView,
    open: bool,
    palette: &'static ThemePalette,
    on_toggle: LoginAgainClick,
    on_press: LoginAgainClick,
) -> Div {
    let line = |text: SharedString| {
        div()
            .w_full()
            .min_w_0()
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .text_color(rgb(palette.fg2))
            .child(text)
    };
    let disabled = view.blocked.is_some() || view.busy;
    let button = nara_action_button("login-again-action", view.action, true, disabled, palette)
        .when(!disabled, |btn| {
            btn.cursor_pointer()
                .on_click(move |event, window, cx| on_press(event, window, cx))
        });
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
                    .on_click(move |event, window, cx| on_toggle(event, window, cx))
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

#[cfg(test)]
mod tests {
    use super::{LoginAgain, last_turn_login_failure, mask_secrets};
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
    fn signed_in_needs_a_press_and_a_later_positive_check() {
        let mut state = LoginAgain::default();
        assert!(!state.confirmed("s1"));
        assert!(state.begin_open("s1"));
        assert!(!state.begin_open("s1"));
        assert!(state.finish_open("s1"));
        assert!(!state.confirmed("s2"));
        assert!(state.confirmed("s1"));
        assert!(state.expired("s1"));
        assert!(!state.confirmed("s1"));

        state.off = true;
        assert!(state.begin_open("s1"));
        assert!(state.confirmed("s1"));
        state.guide_only.insert("s1".to_string());
        assert!(state.begin_open("s2"));
        state.detail_open = Some("item-1".to_string());
        state.clear_sessions();
        assert!(state.asked.is_empty());
        assert!(state.signed_in.is_empty());
        assert!(state.guide_only.is_empty());
        assert!(state.opening.is_empty());
        assert!(state.detail_open.is_none());
        assert!(state.off);
    }

    #[test]
    fn clear_opening_and_expired_release_the_busy_lock() {
        let mut state = LoginAgain::default();
        assert!(state.begin_open("s1"));
        assert!(!state.begin_open("s1"));
        assert!(state.clear_opening());
        assert!(!state.clear_opening());
        assert!(state.begin_open("s1"));
        assert!(state.expired("s1"));
        assert!(state.begin_open("s1"));
    }

    #[test]
    fn secrets_in_headers_and_bodies_are_hidden() {
        for raw in [
            r#"{"access_token": "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.zzhidden"}"#,
            r#"{"error":"bad","api_key":"zzhidden"}"#,
            "x-api-key: zzhidden",
            "Cookie: theme=dark; sid=zzhidden",
            "refresh_token=1//0gzzhidden",
            "Authorization: Bearer zzhidden",
            "rejected key 0123456789abcdef0123456789zzhidden",
        ] {
            let shown = mask_secrets(raw);
            assert!(!shown.contains("zzhidden"), "{raw} -> {shown}");
        }
        let plain = "401 Unauthorized: your token has expired, sign in again";
        assert_eq!(mask_secrets(plain), plain);
    }
}
