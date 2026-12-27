use std::sync::Arc;

use desk_protocol::ExternalConnectorKind;
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::connect_wizard_modal::{
    ConnectWizardCallbacks, ConnectWizardModal, WizardField, WizardStep,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["connect_wizard_modal.rs", "connect_wizard_signing.rs"];

const LONG_CRED_FILE: &str = "very-long-oauth-credentials-team-alpha-staging-config.json";
const LONG_CRED_BANNER: &str =
    "✓ very-long-oauth-credentials-team-alpha-staging-config.json 불러옴";
const LONG_VERIFY_MSG: &str = "https://oauth.internal.example.com/v2/workspaces/team-alpha/credentials/callback 검증 대기 중입니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ConnectWizardModal, SOURCES;
    "typical", Typical, typical, || sv(&["외부 채널 연결", "1. 채널 · 인증", "2. 안전 정책", "3. 연결 확인", "Signing Secret (웹훅 모드 시 필수)", "저장한 값이 있으면 비워 둬도 그대로 써요"]), None;
    "telegram-signing", Empty, telegram_signing, || sv(&["외부 채널 연결", "Webhook Secret Token (웹훅 모드 시 필수)", "저장한 값이 있으면 비워 둬도 그대로 써요"]), None;
    "oauth-browser", Busy, oauth_browser, || sv(&["외부 채널 연결", "Google로 연결", "인증 완료"]), None;
    "blocked", Blocked, blocked, || sv(&["외부 채널 연결", "긴급 정지(E-Stop) 중에는 새 연결을 저장할 수 없습니다."]), None;
    "long-text", LongText, long_text, || sv(&["외부 채널 연결", LONG_CRED_BANNER, LONG_VERIFY_MSG]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m, cx| {
        m.open_for_kind(ExternalConnectorKind::Slack, false, false, cx);
        m.state
            .account_composer
            .replace_text_in_range(None, "team@agentflow.dev");
        m.state
            .primary_secret_composer
            .replace_text_in_range(None, "xoxb-demo-bot-token");
        m.state
            .secondary_secret_composer
            .replace_text_in_range(None, "xapp-demo-app-token");
    })
}

fn telegram_signing(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m, cx| {
        m.open_for_kind(ExternalConnectorKind::Telegram, false, false, cx);
    })
}

fn oauth_browser(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m, cx| {
        m.set_oauth_configured_providers(vec!["gmail".into()], cx);
        m.open_for_kind(ExternalConnectorKind::Gmail, true, false, cx);
        m.state.pending_oauth_state = Some("oauth-state-01".into());
        m.state.pending_authorize_url =
            Some("https://accounts.google.com/o/oauth2/v2/auth?client_id=demo".into());
        m.state.verify_message = Some("브라우저에서 인증 후 코드를 붙여넣으세요.".into());
        m.state.active_field = WizardField::OAuthCode;
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m, cx| {
        m.open_for_kind(ExternalConnectorKind::Telegram, false, true, cx);
        m.state.step = WizardStep::VerifyAndSave;
        m.state.policy_acknowledged = true;
        m.state.error_message =
            Some("긴급 정지(E-Stop) 중에는 새 연결을 저장할 수 없습니다.".into());
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m, cx| {
        m.set_oauth_configured_providers(Vec::new(), cx);
        m.open_for_kind(ExternalConnectorKind::Gmail, false, false, cx);
        m.state.show_advanced = true;
        m.state.loaded_credentials_filename = Some(LONG_CRED_FILE.into());
        m.state.verify_message = Some(LONG_VERIFY_MSG.into());
    })
}

fn modal_view(
    fx: &mut FixtureCx,
    configure: fn(&mut ConnectWizardModal, &mut gpui::Context<ConnectWizardModal>),
) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = ConnectWizardModal::new(
            cx,
            ConnectWizardCallbacks {
                on_submit_upsert: Arc::new(|_, _| {}),
                on_start_oauth: Arc::new(|_, _, _| {}),
                on_complete_oauth: Arc::new(|_, _, _| {}),
                on_open_url: Arc::new(|_| {}),
                on_close: Arc::new(|| {}),
            },
        );
        modal.theme_mode = theme;
        configure(&mut modal, cx);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}
