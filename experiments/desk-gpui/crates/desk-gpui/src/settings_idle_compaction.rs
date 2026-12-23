use super::*;

const IDLE_COMPACTION_TITLE: &str = "쉬는 대화 미리 압축";
const IDLE_COMPACTION_HELP: &str = "1시간 넘게 쉰 긴 대화에 다시 말하면 전체 대신 요약과 최근 대화만 보내요. AI가 읽어 둔 파일은 다시 읽어야 할 수 있어요. 지금은 1시간 캐시를 쓴 Claude 대화에만 적용돼요.";

fn idle_compaction_choices(current: u8) -> Vec<u8> {
    let mut choices = vec![40, 50, 75, 90];
    choices.push(current);
    choices.sort_unstable();
    choices.dedup();
    choices
}

impl SettingsPane {
    #[cfg(feature = "test-support")]
    pub(crate) fn settings_are_saved(&self) -> bool {
        self.settings_sync.pending_patches == 0
    }

    pub fn set_idle_compaction_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings.compaction.idle_compact_enabled = Some(enabled);
        self.notice = None;
        self.dispatch_settings_patch(json!({
            "compaction": { "idleCompactEnabled": enabled }
        }));
        cx.notify();
    }

    pub fn set_idle_compaction_min_used_percent(&mut self, pct: u8, cx: &mut Context<Self>) {
        self.settings.compaction.idle_compact_min_used_percent = Some(pct);
        self.notice = None;
        self.dispatch_settings_patch(json!({
            "compaction": { "idleCompactMinUsedPercent": pct }
        }));
        cx.notify();
    }

    pub(super) fn render_idle_compaction_rows(
        &self,
        enabled: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let toggle = Self::render_setting_row(
            palette,
            IDLE_COMPACTION_TITLE,
            Some(IDLE_COMPACTION_HELP.to_string()),
            Self::render_toggle_button(
                "settings-idle-compaction",
                enabled,
                "켜짐",
                "꺼짐",
                palette,
                move |this, _, cx| this.set_idle_compaction_enabled(!enabled, cx),
                cx,
            ),
        );
        let min_used = self
            .settings
            .compaction
            .idle_compact_min_used_percent
            .filter(|_| enabled)
            .map(|current| {
                let mut choices = div().flex().flex_wrap().items_center().gap(px(space::S1U));
                for pct in idle_compaction_choices(current) {
                    choices = choices.child(Self::render_pill_button(
                        format!("settings-idle-compaction-min-{pct}"),
                        format!("{pct}% 이상"),
                        pct == current,
                        palette,
                        move |this, _, cx| this.set_idle_compaction_min_used_percent(pct, cx),
                        cx,
                    ));
                }
                Self::render_setting_row(
                    palette,
                    "압축할 대화",
                    Some("이보다 적게 찬 대화는 그대로 둬요.".to_string()),
                    choices,
                )
            });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(toggle)
            .children(min_used)
    }
}
