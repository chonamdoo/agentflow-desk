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

    fn label(self) -> &'static str {
        match self {
            Self::Quote => "지난 대화 인용",
            Self::Recall => "승인한 기억 쓰기",
            Self::Skills => "맞는 스킬 자동으로 넣기",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Self::Quote => "찾은 지난 대화를 골라 지금 대화에 붙일 수 있어요.",
            Self::Recall => {
                "내가 승인한 기억만 다음 대화에 써요. 승인하지 않은 내용은 쓰지 않아요."
            }
            Self::Skills => {
                "요청에 맞는 스킬을 골라 넣어요. 끄면 직접 부른 스킬만 써요. 봇에 고정한 스킬은 이 설정과 상관없이 써요."
            }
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
        let mut card = Self::render_section_card(
            palette,
            "기억과 스킬 자동 사용",
            Some(
                "대화에 무엇을 저절로 넣을지 정해요. 승인한 기억은 새 대화부터, 나머지는 다음 답변부터 적용돼요.",
            ),
        );
        for choice in AutoContext::ALL {
            let on = *choice.value(&mut self.settings);
            card = card.child(Self::render_setting_row(
                palette,
                choice.label(),
                Some(choice.help().to_string()),
                Self::render_toggle_button(
                    choice.id(),
                    on,
                    "켜짐",
                    "꺼짐",
                    palette,
                    move |this, _, cx| this.toggle_auto_context(choice, cx),
                    cx,
                ),
            ));
        }
        card
    }
}
