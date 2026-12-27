use super::*;

impl ConnectWizardState {
    fn sending<R>(&mut self, built: Result<R, String>) -> Option<R> {
        if self.busy {
            return None;
        }
        match built {
            Ok(request) => {
                self.busy = true;
                self.error_message = None;
                Some(request)
            }
            Err(why) => {
                self.error_message = Some(why);
                None
            }
        }
    }

    pub(super) fn submit(&mut self) -> Option<(u64, UpsertConnectorRequest)> {
        if self.busy {
            return None;
        }
        let built = self.build_upsert_request();
        self.sending(built).map(|req| (self.request_gen, req))
    }

    pub(super) fn submit_code(&mut self) -> Option<(u64, String, OAuthCompleteRequest)> {
        if self.busy {
            return None;
        }
        let built = self.build_oauth_complete_request();
        self.sending(built)
            .map(|(id, req)| (self.request_gen, id, req))
    }

    pub(crate) fn saved(&mut self) {
        self.clear_secrets();
        self.busy = false;
        self.error_message = None;
    }

    pub(crate) fn refused(&mut self, why: String) {
        self.busy = false;
        self.error_message = Some(why);
    }

    pub(crate) fn reset_for_reconnect(&mut self, is_remote: bool) {
        self.request_gen = self.request_gen.wrapping_add(1);
        self.clear_secrets();
        self.use_oauth_paste = is_remote;
        self.oauth_configured_providers.clear();
        self.picking_credentials = false;
        self.busy = false;
        self.error_message = None;
        self.verify_message = None;
    }

    pub(super) fn apply_picked_credentials(
        &mut self,
        pick_gen: u64,
        loaded: Option<(Option<String>, Result<String, String>)>,
    ) -> bool {
        if self.request_gen != pick_gen {
            return false;
        }
        self.picking_credentials = false;
        if let Some((filename, read_res)) = loaded {
            match read_res {
                Ok(raw) => {
                    if let Err(err) = self.apply_credentials_json(filename, &raw) {
                        self.error_message = Some(err);
                    }
                }
                Err(err) => {
                    self.error_message = Some(err);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHY: &str = "열쇠 보관함을 풀고 다시 저장해 주세요";

    fn typed(kind: ExternalConnectorKind) -> ConnectWizardState {
        let mut state = ConnectWizardState::default();
        state.reset_for_kind(kind, true);
        for (composer, text) in [
            (&mut state.primary_secret_composer, "bot-value"),
            (&mut state.secondary_secret_composer, "app-value"),
            (&mut state.signing_secret_composer, "signing-value"),
            (&mut state.oauth_code_composer, "code-value"),
        ] {
            composer.replace_text_in_range(None, text);
        }
        state
    }

    fn inputs(state: &ConnectWizardState) -> [&str; 4] {
        [
            state.primary_secret_composer.text(),
            state.secondary_secret_composer.text(),
            state.signing_secret_composer.text(),
            state.oauth_code_composer.text(),
        ]
    }

    #[test]
    fn a_refused_save_keeps_what_was_typed() {
        let mut state = typed(ExternalConnectorKind::Slack);
        let first = state.submit().expect("request");
        assert!(state.busy);
        assert!(state.submit().is_none());
        state.refused(WHY.to_owned());
        assert_eq!(
            inputs(&state),
            ["bot-value", "app-value", "signing-value", "code-value"]
        );
        assert_eq!(state.error_message.as_deref(), Some(WHY));
        assert_eq!(state.submit(), Some(first));
        assert_eq!(state.error_message, None);
    }

    #[test]
    fn a_refused_code_keeps_the_code_and_the_sign_in() {
        let mut state = typed(ExternalConnectorKind::Gmail);
        state.pending_oauth_state = Some("state-1".to_owned());
        assert!(state.submit_code().is_some());
        assert!(state.submit_code().is_none());
        state.refused(WHY.to_owned());
        assert_eq!(state.oauth_code_composer.text(), "code-value");
        assert_eq!(state.pending_oauth_state.as_deref(), Some("state-1"));
        assert!(!state.busy);
    }

    #[test]
    fn a_saved_connection_leaves_nothing_typed_behind() {
        let mut state = typed(ExternalConnectorKind::Slack);
        state.pending_oauth_state = Some("state-1".to_owned());
        assert!(state.submit().is_some());
        assert_eq!(
            inputs(&state),
            ["bot-value", "app-value", "signing-value", "code-value"]
        );
        state.saved();
        assert_eq!(inputs(&state), ["", "", "", ""]);
        assert_eq!(state.pending_oauth_state, None);
        assert!(!state.busy);
    }

    #[test]
    fn reconnect_clears_typed_secrets_and_busy_state() {
        let mut state = typed(ExternalConnectorKind::Slack);
        state.pending_oauth_state = Some("state-1".to_owned());
        state.oauth_configured_providers = vec!["gmail".to_owned()];
        state.use_oauth_paste = true;
        state.picking_credentials = true;
        state.busy = true;
        state.error_message = Some(WHY.to_owned());
        state.verify_message = Some("확인 중".to_owned());
        let before = state.request_gen;
        state.reset_for_reconnect(false);
        assert_eq!(inputs(&state), ["", "", "", ""]);
        assert_eq!(state.pending_oauth_state, None);
        assert!(state.oauth_configured_providers.is_empty());
        assert!(!state.use_oauth_paste);
        assert!(!state.picking_credentials);
        assert!(!state.busy);
        assert_eq!(state.error_message, None);
        assert_eq!(state.verify_message, None);
        assert_ne!(state.request_gen, before);
    }

    #[test]
    fn stale_file_pick_and_channel_switch_generations_are_rejected() {
        let mut state = ConnectWizardState::default();
        state.reset_for_kind(ExternalConnectorKind::Gmail, false);
        let old_pick = state.request_gen;
        state.picking_credentials = true;
        state.reset_for_reconnect(true);
        assert!(!state.apply_picked_credentials(
            old_pick,
            Some((
                Some("old.json".to_owned()),
                Ok(r#"{"client_id":"old-client-id"}"#.to_owned()),
            )),
        ));
        assert!(state.primary_secret_composer.text().is_empty());
        assert_eq!(state.loaded_credentials_filename, None);

        let before_switch = state.request_gen;
        state.busy = true;
        state.reset_for_kind(ExternalConnectorKind::Telegram, true);
        assert_ne!(state.request_gen, before_switch);
        assert!(!state.busy);
    }
}
