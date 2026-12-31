use crate::theme::{
    ThemePalette, border, component_size, opacity, radius, settings_layout, space, type_scale,
};
use gpui::{
    App, Bounds, ClickEvent, Corner, Div, FocusHandle, FontWeight, IntoElement, Pixels, Point,
    RenderOnce, ScrollHandle, Stateful, Window, anchored, deferred, div, prelude::*, px, rgb, rgba,
};
use std::cell::Cell;
use std::rc::Rc;

pub(crate) type Action = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct Entry {
    pub label: String,
    pub action: Action,
}

pub(crate) enum MenuItem {
    Action {
        id: &'static str,
        label: String,
        checked: bool,
        disabled: bool,
        destructive: bool,
        action: Action,
    },
    Header(&'static str),
    Separator,
}

#[derive(IntoElement)]
pub(crate) struct ChoiceMenu {
    pub id: &'static str,
    pub trigger: Stateful<Div>,
    pub items: Vec<Entry>,
    pub current: Option<usize>,
    pub palette: &'static ThemePalette,
}

#[derive(IntoElement)]
pub(crate) struct ActionMenu {
    pub id: &'static str,
    pub trigger: Stateful<Div>,
    pub items: Vec<MenuItem>,
    pub palette: &'static ThemePalette,
    pub anchor_left: bool,
}

struct MenuState {
    focus: FocusHandle,
    index: Option<usize>,
    anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    scroll: ScrollHandle,
}

fn moved(index: Option<usize>, count: usize, backwards: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let current = index.filter(|i| *i < count);
    Some(if backwards {
        current.filter(|i| *i > 0).map_or(count - 1, |i| i - 1)
    } else {
        current.map_or(0, |i| (i + 1) % count)
    })
}

pub(crate) fn enabled_menu_indices(items: &[MenuItem]) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter_map(|(ix, item)| match item {
            MenuItem::Action {
                disabled: false, ..
            } => Some(ix),
            _ => None,
        })
        .collect()
}

pub(crate) fn moved_enabled(
    current: Option<usize>,
    enabled: &[usize],
    backwards: bool,
) -> Option<usize> {
    if enabled.is_empty() {
        return None;
    }
    let pos = current.and_then(|cur| enabled.iter().position(|i| *i == cur));
    let next_pos = if backwards {
        pos.filter(|p| *p > 0).map_or(enabled.len() - 1, |p| p - 1)
    } else {
        pos.map_or(0, |p| (p + 1) % enabled.len())
    };
    Some(enabled[next_pos])
}

pub(crate) fn render_menu_card(
    id: &'static str,
    items: Vec<MenuItem>,
    selected: Option<usize>,
    viewport_width: Pixels,
    max_height: Pixels,
    scroll: &ScrollHandle,
    palette: &'static ThemePalette,
    on_close: Rc<dyn Fn(&mut Window, &mut App)>,
) -> Stateful<Div> {
    let inset = px(space::S2U);
    let mut card = div()
        .id(gpui::SharedString::from(format!("{id}-options")))
        .flex()
        .flex_col()
        .occlude()
        .w(px(settings_layout::MENU_WIDTH).min(viewport_width - inset - inset))
        .max_h(max_height.max(px(component_size::CONTROL_LG)))
        .track_scroll(scroll)
        .overflow_y_scroll()
        .p(px(space::S1U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.surface_popover))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_2())
        .text_size(px(type_scale::BODY))
        .text_color(rgb(palette.text_primary))
        .on_mouse_down(gpui::MouseButton::Left, |_, w, c| {
            w.prevent_default();
            c.stop_propagation();
        });
    for (i, item) in items.into_iter().enumerate() {
        match item {
            MenuItem::Separator => {
                card = card.child(
                    div()
                        .w_full()
                        .my(px(space::S1U))
                        .h(px(border::HAIRLINE))
                        .bg(rgba(palette.line2))
                        .flex_shrink_0(),
                );
            }
            MenuItem::Header(label) => {
                card = card.child(
                    div()
                        .w_full()
                        .px(px(space::S2U))
                        .pt(px(space::S1U))
                        .pb(px(space::S0_5U))
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_tertiary))
                        .child(label),
                );
            }
            MenuItem::Action {
                id: item_id,
                label,
                checked,
                disabled,
                destructive,
                action,
            } => {
                let is_sel = selected == Some(i) && !disabled;
                let close = on_close.clone();
                let row = div()
                    .id(item_id)
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(space::S2U))
                    .min_h(px(component_size::CONTROL_MD))
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::MD))
                    .text_color(if disabled {
                        rgb(palette.text_disabled)
                    } else if destructive {
                        rgb(palette.failed)
                    } else {
                        rgb(palette.text_primary)
                    })
                    .when(disabled, |d| d.opacity(opacity::MUTED))
                    .when(is_sel, |d| {
                        d.bg(palette.selected_surface())
                            .when(!destructive, |s| s.text_color(palette.selected_ink()))
                    })
                    .when(!disabled, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(palette.sidebar_hover_bg()))
                            .on_click(move |_, w, c| {
                                close(w, c);
                                action(w, c);
                                c.stop_propagation();
                            })
                    })
                    .tooltip(super::build_room_hint_tooltip(label.clone(), palette))
                    .child(div().min_w_0().flex_1().truncate().child(label))
                    .when(checked, |d| {
                        d.child(crate::icons::icon_svg(
                            crate::icons::IconName::Check,
                            component_size::ICON_MD,
                            if disabled {
                                rgb(palette.text_disabled).into()
                            } else {
                                palette.selected_ink().into()
                            },
                        ))
                    });
                card = card.child(row);
            }
        }
    }
    card
}

pub(crate) fn clamp_popup_origin(
    anchor: Point<Pixels>,
    viewport: gpui::Size<Pixels>,
    menu_width: Pixels,
    menu_height: Pixels,
) -> Point<Pixels> {
    let inset = px(space::S2U);
    let max_x = (viewport.width - menu_width - inset).max(inset);
    let max_y = (viewport.height - menu_height - inset).max(inset);
    gpui::point(
        anchor.x.max(inset).min(max_x),
        anchor.y.max(inset).min(max_y),
    )
}

impl RenderOnce for ActionMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            trigger,
            items,
            palette,
            anchor_left,
        } = self;
        let menu = window.use_keyed_state(id, cx, |win, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            cx.on_blur(&focus, win, |this: &mut MenuState, _, cx| {
                if this.index.take().is_some() {
                    cx.notify();
                }
            })
            .detach();
            MenuState {
                focus,
                index: None,
                anchor: Rc::default(),
                scroll: ScrollHandle::new(),
            }
        });
        let enabled = enabled_menu_indices(&items);
        let state = menu.read(cx);
        let anchor = state.anchor.clone();
        let selected = state.index.filter(|i| enabled.contains(i));
        let key_state = menu.clone();
        let click_state = menu.clone();
        let key_enabled = enabled.clone();
        let click_enabled = enabled.clone();
        let chosen = selected.and_then(|i| match items.get(i) {
            Some(MenuItem::Action {
                disabled: false,
                action,
                ..
            }) => Some(action.clone()),
            _ => None,
        });
        let trigger = trigger
            .track_focus(&state.focus)
            .tab_index(0)
            .focus(|s| s.bg(palette.sidebar_active_bg()))
            .on_key_down(move |event, w, c| {
                let key = event.keystroke.key.as_str();
                let is_open = key_state.read(c).index.is_some();
                match key {
                    "escape" if is_open => {
                        key_state.update(c, |s, c| {
                            s.index = None;
                            c.notify();
                        });
                    }
                    "up" | "down" => {
                        key_state.update(c, |s, c| {
                            s.index = moved_enabled(s.index, &key_enabled, key == "up");
                            if let Some(i) = s.index {
                                s.scroll.scroll_to_item(i);
                            }
                            c.notify();
                        });
                    }
                    "home" if is_open => {
                        key_state.update(c, |s, c| {
                            s.index = key_enabled.first().copied();
                            if let Some(i) = s.index {
                                s.scroll.scroll_to_item(i);
                            }
                            c.notify();
                        });
                    }
                    "end" if is_open => {
                        key_state.update(c, |s, c| {
                            s.index = key_enabled.last().copied();
                            if let Some(i) = s.index {
                                s.scroll.scroll_to_item(i);
                            }
                            c.notify();
                        });
                    }
                    _ => return,
                }
                c.stop_propagation();
                w.prevent_default();
            })
            .on_click(move |ev, w, c| {
                let was_open = click_state.read(c).index.is_some();
                click_state.update(c, |s, c| {
                    w.focus(&s.focus);
                    s.index = if was_open {
                        None
                    } else {
                        click_enabled.first().copied()
                    };
                    if let Some(i) = s.index {
                        s.scroll.scroll_to_item(i);
                    }
                    c.notify();
                });
                if was_open
                    && matches!(ev, ClickEvent::Keyboard(_))
                    && let Some(action) = chosen.as_ref()
                {
                    action(w, c);
                }
                c.stop_propagation();
            });
        let row = div()
            .flex()
            .flex_shrink_0()
            .min_w(px(component_size::CONTROL_MD))
            .max_w_full()
            .child(trigger)
            .on_children_prepainted(move |bounds, _, _| anchor.set(bounds.first().copied()));
        let (Some(index), Some(bounds)) = (selected, state.anchor.get()) else {
            return row;
        };
        let inset = px(space::S2U);
        let size = window.viewport_size();
        let up = bounds.top() > size.height - bounds.bottom();
        let height = (if up {
            bounds.top()
        } else {
            size.height - bounds.bottom()
        }) - inset
            - inset;
        let outside = menu.clone();
        let close_menu = menu.clone();
        let focus_restore = state.focus.clone();
        let on_close: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |w, c| {
            close_menu.update(c, |s, c| {
                s.index = None;
                c.notify();
            });
            w.focus(&focus_restore);
        });
        let options = render_menu_card(
            id,
            items,
            Some(index),
            size.width,
            px(settings_layout::MENU_HEIGHT).min(height),
            &state.scroll,
            palette,
            on_close,
        )
        .on_mouse_down_out(move |ev, _, c| {
            if !bounds.contains(&ev.position) {
                outside.update(c, |s, c| {
                    s.index = None;
                    c.notify();
                });
            }
        });
        let (corner, x, y) = match (up, anchor_left) {
            (true, true) => (
                Corner::BottomLeft,
                bounds.left(),
                bounds.top() - px(space::S1U),
            ),
            (true, false) => (
                Corner::BottomRight,
                bounds.right(),
                bounds.top() - px(space::S1U),
            ),
            (false, true) => (
                Corner::TopLeft,
                bounds.left(),
                bounds.bottom() + px(space::S1U),
            ),
            (false, false) => (
                Corner::TopRight,
                bounds.right(),
                bounds.bottom() + px(space::S1U),
            ),
        };
        row.child(
            deferred(
                anchored()
                    .anchor(corner)
                    .position(gpui::point(x, y))
                    .snap_to_window_with_margin(inset)
                    .child(options),
            )
            .with_priority(2),
        )
    }
}

impl RenderOnce for ChoiceMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            trigger,
            items,
            current,
            palette,
        } = self;
        let menu = window.use_keyed_state(id, cx, |win, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            cx.on_blur(&focus, win, |this: &mut MenuState, _, cx| {
                if this.index.take().is_some() {
                    cx.notify();
                }
            })
            .detach();
            MenuState {
                focus,
                index: None,
                anchor: Rc::default(),
                scroll: ScrollHandle::new(),
            }
        });
        let count = items.len();
        let state = menu.read(cx);
        let anchor = state.anchor.clone();
        let selected = state.index.filter(|i| *i < count);
        let key_state = menu.clone();
        let click_state = menu.clone();
        let chosen = selected.map(|i| items[i].action.clone());
        let trigger = trigger
            .track_focus(&state.focus)
            .tab_index(0)
            .focus(|s| s.bg(palette.sidebar_active_bg()))
            .on_key_down(move |event, w, c| {
                let key = event.keystroke.key.as_str();
                if !matches!(key, "up" | "down" | "escape")
                    || (key == "escape" && key_state.read(c).index.is_none())
                {
                    return;
                }
                key_state.update(c, |s, c| {
                    s.index = if key == "escape" {
                        None
                    } else {
                        moved(s.index, count, key == "up")
                    };
                    if let Some(i) = s.index {
                        s.scroll.scroll_to_item(i);
                    }
                    c.notify();
                });
                c.stop_propagation();
                w.prevent_default();
            })
            .on_click(move |ev, w, c| {
                let was_open = click_state.read(c).index.is_some();
                click_state.update(c, |s, c| {
                    w.focus(&s.focus);
                    s.index = if was_open || count == 0 {
                        None
                    } else {
                        Some(current.filter(|i| *i < count).unwrap_or(0))
                    };
                    if let Some(i) = s.index {
                        s.scroll.scroll_to_item(i);
                    }
                    c.notify();
                });
                if was_open
                    && matches!(ev, ClickEvent::Keyboard(_))
                    && let Some(action) = chosen.as_ref()
                {
                    action(w, c);
                }
                c.stop_propagation();
            });
        let row = div()
            .flex()
            .min_w(px(component_size::CONTROL_MD))
            .max_w_full()
            .child(trigger)
            .on_children_prepainted(move |bounds, _, _| anchor.set(bounds.first().copied()));
        let (Some(index), Some(bounds)) = (selected, state.anchor.get()) else {
            return row;
        };
        let inset = px(space::S2U);
        let size = window.viewport_size();
        let up = bounds.top() > size.height - bounds.bottom();
        let height = (if up {
            bounds.top()
        } else {
            size.height - bounds.bottom()
        }) - inset
            - inset;
        let outside = menu.clone();
        let mut options = div()
            .id(gpui::SharedString::from(format!("{id}-options")))
            .flex()
            .flex_col()
            .occlude()
            .w(px(settings_layout::MENU_WIDTH).min(size.width - inset - inset))
            .max_h(px(settings_layout::MENU_HEIGHT).min(height.max(px(component_size::CONTROL_LG))))
            .track_scroll(&state.scroll)
            .overflow_y_scroll()
            .p(px(space::S1U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.surface_popover))
            .shadow(palette.lift_2())
            .text_size(px(type_scale::BODY))
            .text_color(rgb(palette.text_primary))
            .on_mouse_down_out(move |ev, _, c| {
                if !bounds.contains(&ev.position) {
                    outside.update(c, |s, c| {
                        s.index = None;
                        c.notify();
                    });
                }
            })
            .on_mouse_down(gpui::MouseButton::Left, |_, w, c| {
                w.prevent_default();
                c.stop_propagation();
            });
        for (i, entry) in items.into_iter().enumerate() {
            let close = menu.clone();
            options = options.child(
                div()
                    .id((id, i))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .h(px(component_size::CONTROL_MD))
                    .px(px(space::S2U))
                    .rounded(px(radius::MD))
                    .cursor_pointer()
                    .when(i == index, |d| {
                        d.bg(palette.selected_surface())
                            .text_color(palette.selected_ink())
                    })
                    .hover(|s| s.bg(palette.sidebar_hover_bg()))
                    .tooltip(super::build_room_hint_tooltip(entry.label.clone(), palette))
                    .child(div().min_w_0().flex_1().truncate().child(entry.label))
                    .when(current == Some(i), |d| {
                        d.child(crate::icons::icon_svg(
                            crate::icons::IconName::Check,
                            component_size::ICON_MD,
                            palette.selected_ink().into(),
                        ))
                    })
                    .on_click(move |_, w, c| {
                        close.update(c, |s, c| {
                            s.index = None;
                            c.notify();
                        });
                        (entry.action)(w, c);
                        c.stop_propagation();
                    }),
            );
        }
        let (corner, y) = if up {
            (Corner::BottomRight, bounds.top() - px(space::S1U))
        } else {
            (Corner::TopRight, bounds.bottom() + px(space::S1U))
        };
        row.child(
            deferred(
                anchored()
                    .anchor(corner)
                    .position(gpui::point(bounds.right(), y))
                    .snap_to_window_with_margin(inset)
                    .child(options),
            )
            .with_priority(2),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choice_menu_keyboard_wraps_and_handles_disappearing_entries() {
        assert_eq!(moved(None, 3, false), Some(0));
        assert_eq!(moved(Some(0), 3, true), Some(2));
        assert_eq!(moved(Some(2), 3, false), Some(0));
        assert_eq!(moved(Some(2), 1, false), Some(0));
        assert_eq!(moved(Some(1), 0, true), None);
    }

    #[test]
    fn action_menu_navigation_skips_headers_separators_and_disabled_items() {
        let noop: Action = Rc::new(|_, _| {});
        let items = vec![
            MenuItem::Action {
                id: "open",
                label: "open".into(),
                checked: false,
                disabled: false,
                destructive: false,
                action: noop.clone(),
            },
            MenuItem::Separator,
            MenuItem::Header("mode"),
            MenuItem::Action {
                id: "disabled",
                label: "disabled".into(),
                checked: true,
                disabled: true,
                destructive: false,
                action: noop.clone(),
            },
            MenuItem::Action {
                id: "delete",
                label: "delete".into(),
                checked: false,
                disabled: false,
                destructive: true,
                action: noop,
            },
        ];
        let enabled = enabled_menu_indices(&items);
        assert_eq!(enabled, vec![0, 4]);
        assert_eq!(moved_enabled(None, &enabled, false), Some(0));
        assert_eq!(moved_enabled(Some(0), &enabled, false), Some(4));
        assert_eq!(moved_enabled(Some(4), &enabled, false), Some(0));
        assert_eq!(moved_enabled(Some(0), &enabled, true), Some(4));
        assert_eq!(moved_enabled(Some(3), &enabled, false), Some(0));
        assert_eq!(moved_enabled(None, &[], false), None);

        let clamped = clamp_popup_origin(
            gpui::point(px(380.0), px(360.0)),
            gpui::size(px(400.0), px(380.0)),
            px(200.0),
            px(180.0),
        );
        assert_eq!(clamped.x, px(192.0));
        assert_eq!(clamped.y, px(192.0));
    }
}
