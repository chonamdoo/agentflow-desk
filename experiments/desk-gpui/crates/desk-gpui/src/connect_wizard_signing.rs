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

pub(super) fn next_field(kind: ExternalConnectorKind, from: WizardField) -> WizardField {
    match from {
        WizardField::Label => WizardField::Account,
        WizardField::Account => WizardField::PrimarySecret,
        WizardField::PrimarySecret if kind == ExternalConnectorKind::Telegram => {
            WizardField::SigningSecret
        }
        WizardField::PrimarySecret => WizardField::SecondarySecret,
        WizardField::SecondarySecret if field(kind).is_some() => WizardField::SigningSecret,
        WizardField::SecondarySecret | WizardField::SigningSecret => WizardField::AllowlistSenders,
        WizardField::AllowlistSenders => WizardField::OAuthCode,
        WizardField::OAuthCode => WizardField::Label,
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
        assert_eq!(
            next_field(ExternalConnectorKind::Telegram, WizardField::PrimarySecret),
            WizardField::SigningSecret
        );
        assert_eq!(
            next_field(ExternalConnectorKind::Slack, WizardField::PrimarySecret),
            WizardField::SecondarySecret
        );
        assert_eq!(
            next_field(ExternalConnectorKind::Slack, WizardField::SecondarySecret),
            WizardField::SigningSecret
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
