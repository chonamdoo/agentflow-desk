use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoContext {
    Quote,
    Recall,
    Skills,
}

impl AutoContext {
    const ALL: [Self; 3] = [Self::Quote, Self::Recall, Self::Skills];

    fn id(self) -> &'static str {
        match self {
            Self::Quote => "settings-auto-quote",
            Self::Recall => "settings-auto-recall",
            Self::Skills => "settings-auto-skills",
        }
    }

    fn label(self, ui_lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Quote => ui_lang.text("지난 대화 인용", "Quote past conversations"),
            Self::Recall => ui_lang.text("승인한 기억 쓰기", "Use approved memories"),
            Self::Skills => ui_lang.text("맞는 스킬 자동으로 넣기", "Auto-load matching skills"),
        }
    }

    fn help(self, ui_lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Quote => ui_lang.text(
                "찾은 지난 대화를 골라 지금 대화에 붙일 수 있어요.",
                "Pick found past conversations to attach to the current chat.",
            ),
            Self::Recall => ui_lang.text(
                "내가 승인한 기억만 다음 대화에 써요. 승인하지 않은 내용은 쓰지 않아요.",
                "Uses only memories you approved in future chats. Unapproved items are excluded.",
            ),
            Self::Skills => ui_lang.text(
                "요청에 맞는 스킬을 골라 넣어요. 끄면 직접 부른 스킬만 써요. 봇에 고정한 스킬은 이 설정과 상관없이 써요.",
                "Automatically includes matching skills. When off, only explicitly invoked skills run. Pinned bot skills always apply.",
            ),
        }
    }

    fn value(self, settings: &mut SettingsDocument) -> &mut bool {
        match self {
            Self::Quote => &mut settings.sessions.conversation_quote,
            Self::Recall => &mut settings.sessions.approved_recall,
            Self::Skills => &mut settings.skills.auto_load,
        }
    }

    fn patch(self, on: bool) -> Value {
        match self {
            Self::Quote => json!({ "sessions": { "conversationQuote": on } }),
            Self::Recall => json!({ "sessions": { "approvedRecall": on } }),
            Self::Skills => json!({ "skills": { "autoLoad": on } }),
        }
    }
}

impl SettingsPane {
    pub(crate) fn toggle_auto_context(&mut self, choice: AutoContext, cx: &mut Context<Self>) {
        let value = choice.value(&mut self.settings);
        *value = !*value;
        let patch = choice.patch(*value);
        self.dispatch_settings_patch(patch);
        cx.notify();
    }

    pub(super) fn render_auto_context_card(
        &mut self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ui_lang = self.display_lang;
        let on_lbl = ui_lang.text("켜짐", "On");
        let off_lbl = ui_lang.text("꺼짐", "Off");
        let mut card = Self::render_section_card(
            palette,
            ui_lang.text("기억과 스킬 자동 사용", "Auto-use memories & skills"),
            Some(ui_lang.text(
                "대화에 무엇을 저절로 넣을지 정해요. 승인한 기억은 새 대화부터, 나머지는 다음 답변부터 적용돼요.",
                "Choose what is added automatically to chats. Approved memories apply to new chats; the others apply to the next reply.",
            )),
        );
        for choice in AutoContext::ALL {
            let on = *choice.value(&mut self.settings);
            card = card.child(Self::render_setting_row(
                palette,
                choice.label(ui_lang),
                Some(choice.help(ui_lang).to_string()),
                Self::render_toggle_button(
                    choice.id(),
                    on,
                    on_lbl,
                    off_lbl,
                    palette,
                    move |this, _, cx| this.toggle_auto_context(choice, cx),
                    cx,
                ),
            ));
        }
        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_context_copy_switches_between_ko_and_en() {
        for choice in AutoContext::ALL {
            let ko_label = choice.label(NaraDisplayLang::Ko);
            let en_label = choice.label(NaraDisplayLang::En);
            let ko_help = choice.help(NaraDisplayLang::Ko);
            let en_help = choice.help(NaraDisplayLang::En);
            assert_ne!(ko_label, en_label);
            assert_ne!(ko_help, en_help);
            assert!(en_label.is_ascii());
            assert!(en_help.is_ascii());
        }
    }
}
