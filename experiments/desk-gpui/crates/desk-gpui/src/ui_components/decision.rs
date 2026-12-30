use super::{render_modal_scrim, render_primary_button, render_secondary_button};
use crate::theme::{ThemePalette, border, modal_layout, radius, space, type_scale};
#[cfg(any(test, feature = "test-support"))]
use gpui::{Bounds, Pixels};
use gpui::{
    Context, FocusHandle, FontWeight, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    Styled, Window, anchored, deferred, div, prelude::*, px, rgb, rgba,
};
#[cfg(any(test, feature = "test-support"))]
use std::sync::{Arc, Mutex};

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DecisionLayoutBounds {
    pub card: Bounds<Pixels>,
    pub footer: Bounds<Pixels>,
    pub cancel: Bounds<Pixels>,
    pub submit: Bounds<Pixels>,
    pub clip: Bounds<Pixels>,
}

#[derive(Clone)]
pub(crate) struct DecisionFocus {
    pub root: FocusHandle,
    cancel: FocusHandle,
    submit: FocusHandle,
    close: FocusHandle,
    pub extra: Vec<FocusHandle>,
    #[cfg(any(test, feature = "test-support"))]
    pub layout_probe: Option<Arc<Mutex<Option<DecisionLayoutBounds>>>>,
}

impl DecisionFocus {
    pub fn new<T: 'static>(cx: &Context<T>, extra: usize) -> Self {
        Self {
            root: cx.focus_handle(),
            cancel: cx.focus_handle(),
            submit: cx.focus_handle(),
            close: cx.focus_handle(),
            extra: (0..extra).map(|_| cx.focus_handle()).collect(),
            #[cfg(any(test, feature = "test-support"))]
            layout_probe: None,
        }
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.root.is_focused(window)
            || self.cancel.is_focused(window)
            || self.submit.is_focused(window)
            || self.close.is_focused(window)
            || self.extra.iter().any(|h| h.is_focused(window))
    }

    fn cycle(&self, window: &mut Window, reverse: bool, enabled: bool) {
        let mut controls = vec![&self.cancel];
        if enabled {
            controls.push(&self.submit);
        }
        controls.push(&self.close);
        controls.extend(self.extra.iter());
        let index = controls.iter().position(|h| h.is_focused(window));
        let next = if reverse {
            index
                .unwrap_or(0)
                .checked_sub(1)
                .unwrap_or(controls.len() - 1)
        } else {
            index.map_or(0, |i| (i + 1) % controls.len())
        };
        controls[next].focus(window);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DecisionKind {
    Standard,
    Confirm,
    Destructive,
}

pub(crate) struct Decision {
    pub kind: DecisionKind,
    pub title: &'static str,
    pub submit: &'static str,
    pub enabled: bool,
}

impl Decision {
    pub fn render<T: 'static>(
        self,
        body: impl IntoElement,
        focus: &DecisionFocus,
        palette: &'static ThemePalette,
        finish: fn(&mut T, bool, &mut Window, &mut Context<T>),
        window: &Window,
        cx: &mut Context<T>,
    ) -> impl IntoElement {
        #[cfg(any(test, feature = "test-support"))]
        let footer_probe = focus.layout_probe.clone();
        #[cfg(any(test, feature = "test-support"))]
        let card_probe = focus.layout_probe.clone();
        #[cfg(any(test, feature = "test-support"))]
        let overlay_probe = focus.layout_probe.clone();
        let footer = div()
            .flex()
            .items_center()
            .justify_end()
            .flex_shrink_0()
            .gap(px(space::S2U))
            .px(px(space::legacy::PX22))
            .py(px(space::S4U))
            .border_t_1()
            .border_color(rgba(palette.line2))
            .child(
                render_secondary_button("decision-cancel", "취소", palette)
                    .track_focus(&focus.cancel)
                    .focus(|s| s.shadow(palette.settings_outline(rgb(palette.ring).into())))
                    .on_click(
                        cx.listener(move |this, _, window, cx| finish(this, false, window, cx)),
                    ),
            )
            .child(
                render_primary_button("decision-submit", self.submit, palette, self.enabled)
                    .when(
                        self.enabled && self.kind == DecisionKind::Destructive,
                        |button| {
                            let (fg, bg) = palette.danger_solid_colors();
                            button.bg(bg).border_color(bg).text_color(fg)
                        },
                    )
                    .track_focus(&focus.submit)
                    .focus(|s| s.shadow(palette.settings_outline(rgb(palette.ring).into())))
                    .when(self.enabled, |button| {
                        button.on_click(
                            cx.listener(move |this, _, window, cx| finish(this, true, window, cx)),
                        )
                    }),
            );
        #[cfg(any(test, feature = "test-support"))]
        let footer = footer.when_some(footer_probe, |d, probe| {
            d.on_children_prepainted(move |children, _, _| {
                if let Ok(mut slot) = probe.lock() {
                    let mut next = slot.unwrap_or_default();
                    if let Some(cancel) = children.first().copied() {
                        next.cancel = cancel;
                    }
                    if let Some(submit) = children.get(1).copied() {
                        next.submit = submit;
                    }
                    *slot = Some(next);
                }
            })
        });
        let card = div()
            .w_full()
            .max_w(px(modal_layout::AVATAR_GRID_WIDTH_PX
                + space::legacy::PX22 * 2.
                + border::HAIRLINE * 2.))
            .max_h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_2())
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .px(px(space::S5U))
                    .py(px(space::S4U))
                    .border_b_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::MESSAGE))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child(self.title)
                    .child(
                        render_secondary_button("decision-close", "×", palette)
                            .track_focus(&focus.close)
                            .focus(|s| s.shadow(palette.settings_outline(rgb(palette.ring).into())))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                finish(this, false, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .id("decision-content")
                    .overflow_y_scroll()
                    .min_h_0()
                    .px(px(space::legacy::PX22))
                    .py(px(space::S4U))
                    .bg(rgb(palette.bg))
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(palette.fg2))
                    .child(body),
            )
            .child(footer);
        #[cfg(any(test, feature = "test-support"))]
        let card = card.when_some(card_probe, |d, probe| {
            d.on_children_prepainted(move |children, _, _| {
                if let Some(footer) = children.get(2).copied()
                    && let Ok(mut slot) = probe.lock()
                {
                    let mut next = slot.unwrap_or_default();
                    next.footer = footer;
                    *slot = Some(next);
                }
            })
        });
        let handle = focus.root.clone();
        let controls = focus.clone();
        let dismiss_outside = self.kind != DecisionKind::Standard;
        let card = card.id("decision-card").when(dismiss_outside, |card| {
            card.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        });
        let overlay = render_modal_scrim(palette, card);
        #[cfg(any(test, feature = "test-support"))]
        let overlay = overlay.when_some(overlay_probe, |d, probe| {
            d.on_children_prepainted(move |children, window, _| {
                if let Some(card) = children.first().copied()
                    && let Ok(mut slot) = probe.lock()
                {
                    let mut next = slot.unwrap_or_default();
                    next.card = card;
                    next.clip = window.content_mask().bounds;
                    *slot = Some(next);
                }
            })
        });
        let overlay = overlay
            .id("decision-overlay")
            .track_focus(&focus.root)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if dismiss_outside {
                        finish(this, false, window, cx);
                    } else {
                        handle.focus(window);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                let mods = event.keystroke.modifiers;
                if mods.control || mods.platform || mods.alt || !controls.is_focused(window) {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => finish(this, false, window, cx),
                    "tab" => controls.cycle(window, mods.shift, self.enabled),
                    "enter" | "space" if !event.is_held => {
                        if self.enabled && controls.submit.is_focused(window) {
                            finish(this, true, window, cx);
                        } else if controls.cancel.is_focused(window)
                            || controls.close.is_focused(window)
                        {
                            finish(this, false, window, cx);
                        }
                    }
                    _ => {}
                }
            }));
        deferred(
            anchored().position(gpui::Point::default()).child(
                div()
                    .relative()
                    .w(window.viewport_size().width)
                    .h(window.viewport_size().height)
                    .child(overlay),
            ),
        )
        .with_priority(3)
    }
}
