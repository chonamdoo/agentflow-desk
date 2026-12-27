use std::collections::{HashMap, HashSet};

use desk_protocol::mcp::sanitize_mcp_error_message;
use gpui::{
    App, ClickEvent, Context, Div, FontWeight, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb, rgba,
};

use super::{ThreadItemView, ThreadPane, ThreadRoleKind};
use crate::theme::{ThemePalette, component_size, radius, space, type_scale};
use crate::ui_components::nara::nara_action_button;
use crate::working_card::{AUTH_REQUIRED_ERROR_CODE, WorkingCardData, WorkingVisualState};

const SECRET_NAMES: [&str; 14] = [
    "token",
    "secret",
    "password",
    "passwd",
    "cookie",
    "authorization",
    "credential",
    "access-key",
    "access_key",
    "private-key",
    "private_key",
    "api-key",
    "api_key",
    "apikey",
];
const LONG_SECRET_CHARS: usize = 24;
pub(crate) const SECRET_MASK: &str = "[REDACTED]";

pub(crate) fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let trimmed = lower.trim_matches('-');
    SECRET_NAMES.iter().any(|name| lower.contains(*name)) || trimmed == "auth"
}

pub(crate) fn is_secret_flag(token: &str) -> bool {
    let trimmed = token.trim();
    if trimmed.chars().any(char::is_whitespace)
        || !trimmed.starts_with('-')
        || trimmed.contains('=')
    {
        return false;
    }
    let name = trimmed.trim_start_matches('-');
    !name.is_empty() && is_secret_key(name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginOpenRequest {
    Dispatching,
    LoginCommand(u64),
    SetupStatus(u64),
}

#[derive(Default)]
pub(super) struct LoginAgain {
    asked: HashMap<String, Option<String>>,
    signed_in: HashSet<String>,
    guide_only: HashSet<String>,
    opening: HashMap<String, LoginOpenRequest>,
    detail_open: Option<String>,
    off: bool,
}

impl LoginAgain {
    fn begin_open(&mut self, session_id: &str) -> bool {
        if self.opening.contains_key(session_id) {
            return false;
        }
        self.opening
            .insert(session_id.to_string(), LoginOpenRequest::Dispatching);
        self.signed_in.remove(session_id);
        self.asked.insert(session_id.to_string(), None);
        true
    }

    fn bind_asked_account(&mut self, session_id: &str, account_id: Option<String>) {
        if let Some(target) = self.asked.get_mut(session_id) {
            *target = account_id;
        }
    }

    fn track_open_request(&mut self, session_id: &str, request: LoginOpenRequest) -> bool {
        if let Some(entry) = self.opening.get_mut(session_id) {
            *entry = request;
            true
        } else {
            false
        }
    }

    fn finish_open(&mut self, session_id: &str) -> bool {
        self.opening.remove(session_id).is_some()
    }

    fn finish_open_request(&mut self, request: LoginOpenRequest) -> bool {
        let before = self.opening.len();
        self.opening.retain(|_, pending| match (*pending, request) {
            (
                LoginOpenRequest::LoginCommand(pending_id),
                LoginOpenRequest::LoginCommand(done_id),
            )
            | (
                LoginOpenRequest::SetupStatus(pending_id),
                LoginOpenRequest::SetupStatus(done_id),
            ) => pending_id > done_id,
            _ => true,
        });
        self.opening.len() != before
    }

    fn clear_opening(&mut self) -> bool {
        if self.opening.is_empty() {
            return false;
        }
        self.opening.clear();
        true
    }

    fn signed_out(&mut self, session_id: &str) -> bool {
        self.signed_in.remove(session_id)
    }

    pub(super) fn expired(&mut self, session_id: &str) -> bool {
        let was_asked = self.asked.remove(session_id).is_some();
        let was_signed_in = self.signed_in.remove(session_id);
        let was_opening = self.opening.remove(session_id).is_some();
        was_asked || was_signed_in || was_opening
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
        self.asked.remove(session_id).is_some() && self.signed_in.insert(session_id.to_string())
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
    Quoted(char),
    Line,
}

pub(crate) fn mask_secrets(text: &str) -> String {
    let in_word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut named = None;
    let mut named_by_flag = false;
    let mut hide = Hide::Nothing;
    let mut masked_quote = false;
    let mut escaped = false;
    while let Some(first) = rest.chars().next() {
        let word = in_word(first);
        let end = rest.find(|c| in_word(c) != word).unwrap_or(rest.len());
        let (part, tail) = rest.split_at(end);
        rest = tail;
        if word {
            let lower = part.to_ascii_lowercase();
            let scheme =
                lower == "bearer" || lower == "basic" || (hide == Hide::Next && lower == "token");
            let is_jwt = part.starts_with("eyJ") && part.len() >= 12;
            let shaped = is_jwt
                || (part.len() >= LONG_SECRET_CHARS
                    && part.bytes().any(|b| b.is_ascii_digit())
                    && part.bytes().any(|b| b.is_ascii_alphabetic()));
            if matches!(hide, Hide::Quoted(_)) {
                escaped = false;
                if !masked_quote {
                    out.push_str(SECRET_MASK);
                    masked_quote = true;
                }
            } else if !scheme && (hide != Hide::Nothing || shaped) {
                out.push_str(SECRET_MASK);
                if hide == Hide::Next || (hide == Hide::Nothing && is_jwt) {
                    hide = Hide::Value;
                }
            } else {
                out.push_str(part);
            }
            if !matches!(hide, Hide::Quoted(_)) && !scheme {
                let flag_scope = is_secret_flag(part).then_some(Hide::Next);
                named = flag_scope.or_else(|| {
                    SECRET_NAMES
                        .iter()
                        .find(|name| lower.contains(*name))
                        .map(|name| {
                            if *name == "cookie" {
                                Hide::Line
                            } else {
                                Hide::Next
                            }
                        })
                        .or_else(|| (lower == "auth").then_some(Hide::Next))
                });
                named_by_flag = flag_scope.is_some();
            }
        } else {
            for ch in part.chars() {
                if let Hide::Quoted(quote) = hide {
                    if escaped {
                        escaped = false;
                        if !masked_quote {
                            out.push_str(SECRET_MASK);
                            masked_quote = true;
                        }
                    } else if ch == '\\' {
                        escaped = true;
                        if !masked_quote {
                            out.push_str(SECRET_MASK);
                            masked_quote = true;
                        }
                    } else if ch == quote {
                        hide = Hide::Nothing;
                        masked_quote = false;
                        out.push(ch);
                    } else if !masked_quote {
                        out.push_str(SECRET_MASK);
                        masked_quote = true;
                    }
                } else if matches!(ch, '\n' | '\r') {
                    hide = Hide::Nothing;
                    named = None;
                    named_by_flag = false;
                    masked_quote = false;
                    escaped = false;
                    out.push(ch);
                } else if let Some(scope) = named
                    && hide != Hide::Line
                    && (matches!(ch, ':' | '=') || (named_by_flag && ch.is_whitespace()))
                {
                    named = None;
                    named_by_flag = false;
                    hide = scope;
                    out.push(ch);
                } else if hide == Hide::Next && matches!(ch, '"' | '\'') {
                    hide = Hide::Quoted(ch);
                    masked_quote = false;
                    escaped = false;
                    out.push(ch);
                } else if hide == Hide::Value && (ch.is_whitespace() || "\"',;{}".contains(ch)) {
                    hide = Hide::Nothing;
                    out.push(ch);
                } else if matches!(hide, Hide::Next | Hide::Value | Hide::Line)
                    && !ch.is_ascii()
                    && !ch.is_whitespace()
                {
                    if hide == Hide::Next {
                        hide = Hide::Value;
                    }
                    out.push_str(SECRET_MASK);
                } else {
                    if matches!(ch, ',' | ';' | '{' | '}') {
                        named = None;
                        named_by_flag = false;
                    }
                    out.push(ch);
                }
            }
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

    pub fn clear_login_again_signed_in(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.login_again.signed_out(session_id) {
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

    pub fn bind_login_again_account(&mut self, session_id: &str, account_id: Option<String>) {
        self.login_again.bind_asked_account(session_id, account_id);
    }

    pub(crate) fn track_login_again_request(
        &mut self,
        session_id: &str,
        request: LoginOpenRequest,
    ) {
        self.login_again.track_open_request(session_id, request);
    }

    pub fn finish_login_again_open(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.login_again.finish_open(session_id) {
            cx.notify();
        }
    }

    pub(crate) fn finish_login_again_request(
        &mut self,
        request: LoginOpenRequest,
        cx: &mut Context<Self>,
    ) {
        if self.login_again.finish_open_request(request) {
            cx.notify();
        }
    }

    pub fn clear_login_again_opening(&mut self, cx: &mut Context<Self>) {
        if self.login_again.clear_opening() {
            cx.notify();
        }
    }

    pub fn sessions_asking_for_login(&self) -> Vec<(String, Option<String>)> {
        self.login_again
            .asked
            .iter()
            .map(|(session_id, target_account)| (session_id.clone(), target_account.clone()))
            .collect()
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
        let busy = session.is_some_and(|id| self.login_again.opening.contains_key(id));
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
    use super::{LoginAgain, LoginOpenRequest, last_turn_login_failure, mask_secrets};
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
        state.bind_asked_account("s1", Some("acct-1".to_string()));
        assert_eq!(
            state.asked.get("s1").map(Option::as_deref),
            Some(Some("acct-1"))
        );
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
    fn expired_invalidates_asked_while_signed_out_preserves_it() {
        let mut state = LoginAgain::default();
        assert!(state.begin_open("s1"));
        assert!(!state.signed_out("s1"));
        assert!(state.asked.contains_key("s1"));
        assert!(state.opening.contains_key("s1"));

        assert!(state.expired("s1"));
        assert!(!state.asked.contains_key("s1"));
        assert!(!state.opening.contains_key("s1"));
        assert!(!state.confirmed("s1"));

        assert!(state.begin_open("s1"));
        assert!(state.confirmed("s1"));
        assert!(state.begin_open("s1"));
        assert!(!state.signed_out("s1"));
        assert!(state.asked.contains_key("s1"));
        assert!(state.confirmed("s1"));
        assert!(state.signed_out("s1"));
        assert!(!state.signed_in.contains("s1"));
    }

    #[test]
    fn opening_lock_releases_only_for_the_matching_request() {
        let mut state = LoginAgain::default();
        assert!(state.begin_open("s1"));
        assert!(state.track_open_request("s1", LoginOpenRequest::LoginCommand(10)));
        assert!(state.begin_open("s2"));
        assert!(state.track_open_request("s2", LoginOpenRequest::SetupStatus(10)));

        assert!(!state.finish_open_request(LoginOpenRequest::LoginCommand(9)));
        assert!(state.opening.contains_key("s1"));
        assert!(state.opening.contains_key("s2"));

        assert!(state.begin_open("s3"));
        assert!(state.track_open_request("s3", LoginOpenRequest::LoginCommand(12)));
        assert!(state.begin_open("s4"));

        assert!(state.finish_open_request(LoginOpenRequest::LoginCommand(11)));
        assert!(!state.opening.contains_key("s1"));
        assert!(state.opening.contains_key("s2"));
        assert!(state.opening.contains_key("s3"));
        assert!(state.opening.contains_key("s4"));

        assert!(state.finish_open_request(LoginOpenRequest::SetupStatus(10)));
        assert!(!state.opening.contains_key("s2"));
        assert!(state.opening.contains_key("s3"));
        assert!(state.opening.contains_key("s4"));

        assert!(state.finish_open_request(LoginOpenRequest::LoginCommand(12)));
        assert!(!state.opening.contains_key("s3"));
        assert!(state.opening.contains_key("s4"));

        assert!(state.clear_opening());
        assert!(state.opening.is_empty());
        assert!(!state.clear_opening());
    }

    #[test]
    fn secrets_in_headers_and_bodies_are_hidden() {
        for raw in [
            r#"{"access_token": "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.zzhidden"}"#,
            r#"{"error":"bad","api_key":"zzhidden"}"#,
            r#"{"password":"first zzhidden"}"#,
            r#"{"password":"비밀번호 zzhidden 값"}"#,
            r#"{"password":"escaped \"quote\" zzhidden"}"#,
            "password=\"first\nzzhidden\"",
            "password=비밀번호",
            "password=\u{00A0}\"zzhidden\"",
            "password=\u{00A0}비밀번호",
            "Cookie: 비밀값",
            "token='single quote zzhidden'",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.zzsig",
            "x-api-key: zzhidden",
            "Cookie: theme=dark; sid=zzhidden",
            "refresh_token=1//0gzzhidden",
            "Authorization: Bearer zzhidden",
            "rejected key 0123456789abcdef0123456789zzhidden",
        ] {
            let shown = mask_secrets(raw);
            assert!(!shown.contains("zzhidden"), "{raw} -> {shown}");
            assert!(!shown.contains("zzsig"), "{raw} -> {shown}");
            assert!(!shown.contains("비밀번호"), "{raw} -> {shown}");
            assert!(!shown.contains("비밀값"), "{raw} -> {shown}");
        }
        let plain = "401 Unauthorized: your token has expired, sign in again";
        assert_eq!(mask_secrets(plain), plain);
    }
}
