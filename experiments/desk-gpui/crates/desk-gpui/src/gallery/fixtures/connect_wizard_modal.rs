use std::sync::Arc;

use desk_protocol::ExternalConnectorKind;
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::connect_wizard_modal::{
    ConnectWizardCallbacks, ConnectWizardModal, WizardField, WizardStep,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["connect_wizard_modal.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ConnectWizardModal, SOURCES;
    "typical", Typical, typical, || sv(&["외부 채널 연결", "1. 채널 · 인증", "2. 안전 정책", "3. 연결 확인"]), None;
    "oauth-browser", Busy, oauth_browser, || sv(&["외부 채널 연결", "Google로 연결", "인증 완료"]), None;
    "blocked", Blocked, blocked, || sv(&["외부 채널 연결", "긴급 정지(E-Stop) 중에는 새 연결을 저장할 수 없습니다."]), None;
    "long-text", LongText, long_text, || sv(&["외부 채널 연결", "1. 채널 · 인증", "IMAP 호스트 (기본 imap.gmail.com:993)"]), None;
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
        m.open_for_kind(ExternalConnectorKind::ImapSmtp, false, false, cx);
        m.state.show_advanced = true;
        m.state.label_composer.clear();
        m.state.label_composer.replace_text_in_range(
            None,
            "매우긴사내메일연결라벨-보안감사알림및자동보고전용워크스페이스-01",
        );
        m.state.account_composer.replace_text_in_range(
            None,
            "very-long-automation-alerts-mailbox@platform-engineering.internal.example.com",
        );
        m.state.allowlist_composer.replace_text_in_range(
            None,
            "security-ops@example.com, release-manager@example.com, oncall-primary@example.com",
        );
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
                on_submit_upsert: Arc::new(|_| {}),
                on_start_oauth: Arc::new(|_, _| {}),
                on_complete_oauth: Arc::new(|_, _| {}),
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
