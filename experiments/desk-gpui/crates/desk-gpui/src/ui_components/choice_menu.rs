use crate::theme::{ThemePalette, component_size, radius, settings_layout, space, type_scale};
use gpui::{
    App, Bounds, ClickEvent, Corner, Div, FocusHandle, IntoElement, Pixels, RenderOnce,
    ScrollHandle, Stateful, Window, anchored, deferred, div, prelude::*, px, rgb, rgba,
};
use std::cell::Cell;
use std::rc::Rc;

type Action = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct Entry {
    pub label: String,
    pub action: Action,
}

#[derive(IntoElement)]
pub(crate) struct ChoiceMenu {
    pub id: &'static str,
    pub trigger: Stateful<Div>,
    pub items: Vec<Entry>,
    pub current: Option<usize>,
    pub palette: &'static ThemePalette,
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
            .focus(|s| {
                s.bg(rgb(palette.surface_card))
                    .shadow(palette.settings_outline(rgb(palette.ring).into()))
            })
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
            .border_1()
            .border_color(rgba(palette.line))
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
}
