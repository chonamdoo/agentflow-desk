#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports)]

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

use std::panic::{AssertUnwindSafe, catch_unwind};

use gpui::{
    App, AppContext, Application, Bounds, Context, IntoElement, ParentElement, Render, Styled,
    Window, WindowBounds, WindowOptions, canvas, point, px, size,
};

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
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
