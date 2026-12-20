use super::{render_modal_scrim, render_primary_button, render_secondary_button};
use crate::theme::{ThemePalette, border, modal_layout, radius, space, type_scale};
use gpui::{
    Context, FocusHandle, FontWeight, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    Styled, Window, anchored, deferred, div, prelude::*, px, rgb, rgba,
};

pub(crate) struct Decision {
    pub title: &'static str,
    pub submit: &'static str,
    pub enabled: bool,
}

impl Decision {
    pub fn render<T: 'static>(
        self,
        body: impl IntoElement,
        focus: &FocusHandle,
        palette: &'static ThemePalette,
        finish: fn(&mut T, bool, &mut Window, &mut Context<T>),
        window: &Window,
        cx: &mut Context<T>,
    ) -> impl IntoElement {
        let card = div()
            .id("decision-card")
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
                        render_secondary_button("decision-close", "×", palette).on_click(
                            cx.listener(move |this, _, window, cx| finish(this, false, window, cx)),
                        ),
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
            .child(
                div()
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
                        render_secondary_button("decision-cancel", "취소", palette).on_click(
                            cx.listener(move |this, _, window, cx| finish(this, false, window, cx)),
                        ),
                    )
                    .child(
                        render_primary_button(
                            "decision-submit",
                            self.submit,
                            palette,
                            self.enabled,
                        )
                        .when(self.enabled, |button| {
                            button.on_click(cx.listener(move |this, _, window, cx| {
                                finish(this, true, window, cx)
                            }))
                        }),
                    ),
            );
        let handle = focus.clone();
        let overlay = render_modal_scrim(palette, card)
            .id("decision-overlay")
            .track_focus(focus)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                handle.focus(window);
                cx.stop_propagation();
            })
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                if event.keystroke.key == "escape" {
                    finish(this, false, window, cx);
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
        .with_priority(2)
    }
}
