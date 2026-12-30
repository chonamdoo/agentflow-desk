use super::*;
use crate::bot_avatars::{PRESET_COUNT, PRESET_NAMES};
use crate::theme::modal_layout;

pub(super) struct Profile {
    target: BotListItemView,
    focus: crate::ui_components::decision::DecisionFocus,
    selection: Option<String>,
    pending: bool,
    error: Option<String>,
}

fn approved_selection<'a>(
    selection: Option<&'a str>,
    current: Option<&str>,
    pending: bool,
    confirmed: bool,
) -> Option<&'a str> {
    selection.filter(|seed| confirmed && !pending && Some(*seed) != current)
}

fn preset_seed(index: usize) -> Option<String> {
    PRESET_NAMES.get(index).map(|_| format!("preset:{index}"))
}

impl Profile {
    fn can_apply(&self) -> bool {
        approved_selection(
            self.selection.as_deref(),
            self.target.avatar_seed.as_deref(),
            self.pending,
            true,
        )
        .is_some()
    }
}

impl BotsPane {
    fn profile_available(&self, bot: &BotListItemView) -> bool {
        !self.busy
            && self.selection.active_room_id().is_none()
            && !bot.bot_id.trim().is_empty()
            && self
                .active_bot()
                .is_some_and(|b| b.bot_id == bot.bot_id && b.avatar_seed == bot.avatar_seed)
    }

    pub(crate) fn edit_profile(
        &mut self,
        bot: &BotListItemView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.profile_available(bot) {
            return;
        }
        let focus = crate::ui_components::decision::DecisionFocus::new(cx, PRESET_COUNT + 1);
        focus.root.focus(window);
        self.profile = Some(Profile {
            target: bot.clone(),
            focus,
            selection: None,
            pending: false,
            error: None,
        });
        cx.notify();
    }

    fn finish_profile(&mut self, confirm: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.profile.take() else {
            return;
        };
        if p.focus.is_focused(window) {
            self.focus_handle.focus(window);
            if self.profile_available(&p.target)
                && let Some(seed) = approved_selection(
                    p.selection.as_deref(),
                    p.target.avatar_seed.as_deref(),
                    p.pending,
                    confirm,
                )
            {
                (self.callbacks.on_update_bot_avatar)(p.target.bot_id, seed.to_owned());
            }
        }
        cx.notify();
    }

    fn choose_preset(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(p) = self.profile.as_mut().filter(|p| !p.pending) {
            p.selection = preset_seed(index);
            p.error = None;
            cx.notify();
        }
    }

    fn choose_image(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.profile.as_mut().filter(|p| !p.pending) else {
            return;
        };
        p.pending = true;
        p.error = None;
        let ticket = p.focus.root.clone();
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("캐릭터 이미지 선택".into()),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let path = rx
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            let result = if let Some(path) = path {
                Some(
                    cx.background_executor()
                        .spawn(async move { crate::bot_avatars::import_custom_avatar_file(&path) })
                        .await,
                )
            } else {
                None
            };
            let _ = this.update(cx, |pane, cx| {
                let Some(p) = pane
                    .profile
                    .as_mut()
                    .filter(|p| p.focus.root == ticket && p.pending)
                else {
                    return;
                };
                p.pending = false;
                match result {
                    Some(Ok((seed, _))) => p.selection = Some(seed),
                    Some(Err(err)) => p.error = Some(err),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn profile_view(
        &mut self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let p = self.profile.as_ref()?;
        if !p.focus.is_focused(window) || !self.profile_available(&p.target) {
            self.finish_profile(false, window, cx);
            return None;
        }
        let seed = p
            .selection
            .as_ref()
            .or(p.target.avatar_seed.as_ref())
            .map(String::as_str);
        let avatar = resolve_bot_avatar(seed, &p.target.bot_id, palette.agents.len());
        let narrow = window.viewport_size().width < px(dim::legacy::D600);
        let mut tiles = div()
            .grid()
            .grid_cols(if narrow { 4 } else { 8 })
            .w_full()
            .flex_shrink_0()
            .gap(px(space::S1_5U));
        for (index, label) in PRESET_NAMES.iter().enumerate() {
            let active = matches!(avatar,ResolvedBotAvatar::Preset(value) if value==index);
            let tile = div()
                .id(("profile-preset", index))
                .track_focus(&p.focus.extra[index])
                .focus(|s| s.shadow(palette.settings_outline(rgb(palette.ring).into())))
                .min_w_0()
                .whitespace_nowrap()
                .flex()
                .flex_col()
                .items_center()
                .py(px(space::S2U))
                .gap(px(space::legacy::PX5))
                .rounded(px(radius::MD))
                .border_1()
                .border_color(if active {
                    gpui::Hsla::from(rgb(palette.brand_amber))
                } else {
                    gpui::Hsla::from(rgba(palette.line))
                })
                .bg(rgb(if active {
                    palette.brand_tile_bg
                } else {
                    palette.bg
                }))
                .when(!p.pending, |row| {
                    row.cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .on_key_down(cx.listener(
                            move |this, event: &gpui::KeyDownEvent, window, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    window.prevent_default();
                                    this.choose_preset(index, cx);
                                }
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_preset(index, cx)))
                })
                .child(render_resolved_bot_avatar(
                    &ResolvedBotAvatar::Preset(index),
                    palette,
                    None,
                    space::legacy::PX36,
                    palette.s1,
                ))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(modal_layout::AVATAR_CAPTION_LINE_PX))
                        .child(label.as_str()),
                );
            tiles = tiles.child(tile);
        }
        let content = div()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S3U))
                    .bg(rgb(palette.s2))
                    .rounded(px(radius::MD))
                    .p(px(space::S4U))
                    .child(render_resolved_bot_avatar(
                        &avatar,
                        palette,
                        None,
                        space::legacy::PX36,
                        palette.s1,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(display_bot_title(&p.target).to_owned()),
                    ),
            )
            .child("기본 아바타")
            .child(tiles)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        crate::ui_components::render_secondary_button(
                            "profile-upload",
                            if p.pending {
                                "이미지 확인 중"
                            } else {
                                "+ 이미지 추가"
                            },
                            palette,
                        )
                        .track_focus(&p.focus.extra[PRESET_COUNT])
                        .focus(|s| s.shadow(palette.settings_outline(rgb(palette.ring).into())))
                        .when(!p.pending, |b| {
                            b.on_key_down(cx.listener(
                                |this, event: &gpui::KeyDownEvent, window, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                        && !event.is_held
                                    {
                                        cx.stop_propagation();
                                        window.prevent_default();
                                        this.choose_image(cx);
                                    }
                                },
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.choose_image(cx)))
                        }),
                    )
                    .child("PNG, JPG, WebP, GIF · 최대 5MB"),
            )
            .children(p.error.clone());
        Some(
            crate::ui_components::decision::Decision {
                kind: crate::ui_components::decision::DecisionKind::Standard,
                title: "봇 프로필 편집",
                submit: "적용",
                enabled: p.can_apply(),
            }
            .render(content, &p.focus, palette, Self::finish_profile, window, cx)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_existing_bot_preset_requires_confirmation_and_reopens_selected() {
        assert_eq!(PRESET_COUNT, 16);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let palette = ThemePalette::for_mode(mode);
            for index in 0..PRESET_COUNT {
                let selection = preset_seed(index).unwrap();
                for (pending, confirm) in [(true, false), (true, true), (false, false)] {
                    assert_eq!(
                        approved_selection(Some(&selection), None, pending, confirm),
                        None
                    );
                }
                let applied = approved_selection(Some(&selection), None, false, true).unwrap();
                assert!(
                    matches!(resolve_bot_avatar(Some(applied),"bot",palette.agents.len()),ResolvedBotAvatar::Preset(value) if value == index)
                );
                assert_eq!(
                    approved_selection(Some(&selection), Some(applied), false, true),
                    None
                );
            }
        }
        assert_eq!(approved_selection(None, None, false, true), None);
        assert_eq!(preset_seed(PRESET_COUNT), None);
    }
}
