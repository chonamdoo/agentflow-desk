use super::*;

const KEEP_SAVED: &str = "저장한 값이 있으면 비워 둬도 그대로 써요";

pub(super) fn field(kind: ExternalConnectorKind) -> Option<(&'static str, &'static str)> {
    match kind {
        ExternalConnectorKind::Slack => Some((
            "Signing Secret (웹훅 모드 시 필수)",
            "Slack app signing secret",
        )),
        ExternalConnectorKind::Telegram => Some((
            "Webhook Secret Token (웹훅 모드 시 필수)",
            "whsec_telegram_secret_token",
        )),
        _ => None,
    }
}

pub(super) fn next_field(state: &ConnectWizardState, from: WizardField) -> WizardField {
    let mut visible = Vec::with_capacity(6);
    if state.is_oauth_kind() {
        if state.use_oauth_paste && state.pending_authorize_url.is_some() {
            visible.push(WizardField::OAuthCode);
        }
        if state.show_advanced {
            visible.extend([
                WizardField::Label,
                WizardField::Account,
                WizardField::PrimarySecret,
                WizardField::SecondarySecret,
                WizardField::AllowlistSenders,
            ]);
            if state.pending_oauth_state.is_some() && !state.use_oauth_paste {
                visible.push(WizardField::OAuthCode);
            }
        }
    } else {
        match state.step {
            WizardStep::Credentials => {
                let needs_account = matches!(
                    state.kind,
                    ExternalConnectorKind::ImapSmtp | ExternalConnectorKind::Whatsapp
                );
                if needs_account {
                    visible.push(WizardField::Account);
                }
                visible.push(WizardField::PrimarySecret);
                if matches!(
                    state.kind,
                    ExternalConnectorKind::Slack
                        | ExternalConnectorKind::Whatsapp
                        | ExternalConnectorKind::ImapSmtp
                ) {
                    visible.push(WizardField::SecondarySecret);
                }
                if field(state.kind).is_some() {
                    visible.push(WizardField::SigningSecret);
                }
                if state.show_advanced {
                    visible.push(WizardField::Label);
                    if !needs_account {
                        visible.push(WizardField::Account);
                    }
                }
            }
            WizardStep::SafetyPolicy => visible.push(WizardField::AllowlistSenders),
            WizardStep::VerifyAndSave => {}
        }
    }
    if visible.is_empty() {
        return from;
    }
    match visible.iter().position(|f| *f == from) {
        Some(idx) => visible[(idx + 1) % visible.len()],
        None => visible[0],
    }
}

fn names(kind: ExternalConnectorKind) -> &'static [&'static str] {
    match kind {
        ExternalConnectorKind::Slack => &["signingSecret"],
        ExternalConnectorKind::Telegram => &["webhookSecretToken", "webhookSecret"],
        _ => &[],
    }
}

pub(super) fn add_to(kind: ExternalConnectorKind, typed: &str, secrets: &mut serde_json::Value) {
    let typed = typed.trim();
    if typed.is_empty() {
        return;
    }
    if let Some(secrets) = secrets.as_object_mut() {
        for name in names(kind) {
            secrets.insert((*name).to_owned(), typed.into());
        }
    }
}

impl ConnectWizardModal {
    pub(super) fn render_signing_field(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let (title, placeholder) = field(self.state.kind)?;
        Some(
            self.render_field(
                WizardField::SigningSecret,
                title,
                placeholder,
                true,
                palette,
                cx,
            )
            .child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child(KEEP_SAVED),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn saved(kind: ExternalConnectorKind, signing: &str) -> serde_json::Value {
        let mut state = ConnectWizardState::default();
        state.reset_for_kind(kind, false);
        for (composer, text) in [
            (&mut state.primary_secret_composer, "bot"),
            (&mut state.secondary_secret_composer, "app"),
            (&mut state.signing_secret_composer, signing),
        ] {
            composer.replace_text_in_range(None, text);
        }
        let request = state.build_upsert_request().expect("request");
        state.clear_secrets();
        assert!(state.signing_secret_composer.text().is_empty());
        request.secrets.expect("secrets")
    }

    #[test]
    fn a_typed_signing_secret_is_sent_under_the_names_the_server_reads() {
        assert_eq!(
            saved(ExternalConnectorKind::Slack, " sign "),
            json!({ "botToken": "bot", "appToken": "app", "signingSecret": "sign" })
        );
        assert_eq!(
            saved(ExternalConnectorKind::Telegram, "sign"),
            json!({ "botToken": "bot", "webhookSecretToken": "sign", "webhookSecret": "sign" })
        );
    }

    #[test]
    fn a_blank_signing_secret_is_not_sent() {
        assert_eq!(
            saved(ExternalConnectorKind::Slack, "  "),
            json!({ "botToken": "bot", "appToken": "app" })
        );
        assert_eq!(
            saved(ExternalConnectorKind::Telegram, ""),
            json!({ "botToken": "bot" })
        );
    }

    #[test]
    fn tab_from_the_token_reaches_only_a_field_that_is_shown() {
        let mut tg = ConnectWizardState::default();
        tg.reset_for_kind(ExternalConnectorKind::Telegram, false);
        assert_eq!(
            next_field(&tg, WizardField::PrimarySecret),
            WizardField::SigningSecret
        );
        assert_eq!(
            next_field(&tg, WizardField::SigningSecret),
            WizardField::PrimarySecret
        );

        let mut slack = ConnectWizardState::default();
        slack.reset_for_kind(ExternalConnectorKind::Slack, false);
        assert_eq!(
            next_field(&slack, WizardField::PrimarySecret),
            WizardField::SecondarySecret
        );
        assert_eq!(
            next_field(&slack, WizardField::SecondarySecret),
            WizardField::SigningSecret
        );
        assert_eq!(
            next_field(&slack, WizardField::SigningSecret),
            WizardField::PrimarySecret
        );

        slack.step = WizardStep::SafetyPolicy;
        assert_eq!(
            next_field(&slack, WizardField::AllowlistSenders),
            WizardField::AllowlistSenders
        );
        assert_eq!(
            next_field(&slack, WizardField::PrimarySecret),
            WizardField::AllowlistSenders
        );

        slack.step = WizardStep::Credentials;
        slack.show_advanced = true;
        assert_eq!(
            next_field(&slack, WizardField::SigningSecret),
            WizardField::Label
        );
        assert_eq!(next_field(&slack, WizardField::Label), WizardField::Account);
        assert_eq!(
            next_field(&slack, WizardField::Account),
            WizardField::PrimarySecret
        );
    }

    #[test]
    fn oauth_code_field_is_skipped_when_authorization_url_is_absent() {
        let mut gmail = ConnectWizardState::default();
        gmail.reset_for_kind(ExternalConnectorKind::Gmail, true);
        gmail.show_advanced = true;
        assert!(gmail.use_oauth_paste);
        assert!(gmail.pending_authorize_url.is_none());
        assert_eq!(
            next_field(&gmail, WizardField::AllowlistSenders),
            WizardField::Label
        );
        gmail.pending_authorize_url = Some("https://example.invalid/auth".to_owned());
        assert_eq!(
            next_field(&gmail, WizardField::AllowlistSenders),
            WizardField::OAuthCode
        );
    }

    #[test]
    fn only_connections_that_can_check_a_signature_ask_for_the_secret() {
        for kind in WIZARD_KINDS {
            let asks = field(kind).is_some();
            assert_eq!(asks, !names(kind).is_empty(), "{kind:?}");
            assert_eq!(
                asks,
                matches!(
                    kind,
                    ExternalConnectorKind::Slack | ExternalConnectorKind::Telegram
                ),
                "{kind:?}"
            );
        }
    }
}
