#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports)]

#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/model_picker.rs"]
mod model_picker;
#[path = "../src/settings_pane.rs"]
mod settings_pane;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::panic::{AssertUnwindSafe, catch_unwind};

use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement, Pixels,
    Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};

fn measure_factory_stop_row(window: &mut Window, cx: &mut App) -> Result<(), String> {
    use desk_protocol::KillSwitchResponse;
    use theme::{ThemeMode, ThemePalette};
    use ui_components::factory_stop::{FactoryCommand, FactoryRequest, FactoryStopControl, StopState};

    let last = Rc::new(Cell::new(None::<FactoryRequest>));
    let sink = last.clone();
    let control = cx.new(|_| FactoryStopControl::new(move |request| { sink.set(Some(request)); true }));
    let intersects = |a: &Bounds<Pixels>, b: &Bounds<Pixels>| {
        a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
    };
    for expected in [StopState::Reading, StopState::Unknown, StopState::Stopping, StopState::On(7), StopState::Resuming, StopState::Off] {
        control.update(cx, |c, cx| match expected {
            StopState::Reading => c.bind(Some(1), cx),
            StopState::Unknown => c.apply(last.get().unwrap(), None, cx),
            StopState::Stopping => c.issue(1, FactoryCommand::Stop, cx),
            StopState::On(_) | StopState::Off => c.apply(last.get().unwrap(), Some(KillSwitchResponse {
                ok: true, kill_switch: matches!(expected, StopState::On(_)), revision: 7,
            }), cx),
            StopState::Resuming => c.issue(1, FactoryCommand::Resume(7), cx),
        });
        assert_eq!(control.read(cx).state(), expected);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for width in [360.0_f32, 1080.0] {
                let items = Rc::new(RefCell::new(Vec::new()));
                let cells = Rc::new(RefCell::new(Vec::new()));
                let capture = items.clone();
                let buttons = control.update(cx, |c, cx| {
                    c.theme_mode = mode;
                    c.controls(cx).on_children_prepainted(move |children, _, _| *capture.borrow_mut() = children)
                });
                let capture = cells.clone();
                let row = settings_pane::SettingsPane::factory_stop_row(ThemePalette::for_mode(mode), buttons)
                    .on_children_prepainted(move |children, _, _| *capture.borrow_mut() = children);
                let mut root = div().w(px(width)).max_w(px(760.)).px(px(40.)).child(row).into_any_element();
                root.prepaint_as_root(point(px(0.), px(0.)), size(AvailableSpace::Definite(px(width)), AvailableSpace::MinContent), window, cx);
                let cells = cells.borrow();
                let items = items.borrow();
                let expected_items = if matches!(expected, StopState::Unknown | StopState::On(_)) { 3 } else { 2 };
                let [description, group] = cells.as_slice() else { return Err(format!("factory stop row missing: {cells:?}")) };
                if items.len() != expected_items || intersects(description, group)
                    || description.left() < px(39.5) || description.right() > px(width.min(760.) - 39.5)
                    || description.size.width < px(180.) || description.size.height < px(12.)
                    || group.left() < px(39.5) || group.right() > px(width.min(760.) - 39.5) {
                    return Err(format!("factory stop {expected:?}/{mode:?}@{width}: invalid row {cells:?}, controls {items:?}"));
                }
                for (i, item) in items.iter().enumerate() {
                    if item.left() < group.left() - px(0.5) || item.right() > group.right() + px(0.5)
                        || item.top() < group.top() - px(0.5) || item.bottom() > group.bottom() + px(0.5)
                        || item.size.width < px(if i == 0 { 60. } else { 42. })
                        || item.size.height < px(12.) || item.size.height > px(44.)
                        || items[..i].iter().any(|other| intersects(other, item)) {
                        return Err(format!("factory stop {expected:?}/{mode:?}@{width}: clipped or overlapping control #{i}: {item:?} in {group:?}"));
                    }
                }
                println!("factory_stop_layout {expected:?}/{mode:?}@{width}: description={description:?} group={group:?} text/actions={items:?}");
            }
        }
    }
    Ok(())
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    measure_factory_stop_row(window, cx)?;
                    settings_pane::measure_settings_pane_layout_in_window(window, cx)
                }));
                match outcome {
                    Ok(Ok(rows)) => {
                        for row in &rows {
                            println!(
                                "settings_pane_layout {:?}/{:?}@{}x{}: root=[{:.1}..{:.1}] ({:.1}x{:.1}) outer=[{:.1}..{:.1}]",
                                row.tab,
                                row.theme,
                                row.window_width,
                                row.window_height,
                                row.root_left,
                                row.root_right,
                                row.root_width,
                                row.root_height,
                                row.outer_left,
                                row.outer_right
                            );
                        }
                        println!(
                            "settings_pane_layout: all {} CoreText/Taffy checks passed",
                            rows.len()
                        );
                        std::process::exit(0);
                    }
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during settings_pane layout measurement");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn main() {
    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| ProbeRoot),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
