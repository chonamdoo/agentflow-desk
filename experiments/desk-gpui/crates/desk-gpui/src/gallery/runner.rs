use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};

use super::Selection;
use super::registry::{
    Frame, FixtureCx, GalleryEntry, ScreenId, Viewport, all_entries, class_gaps, item_key,
    navigation_coverage,
};
use crate::SIDEBAR_WIDTH_PX;
use crate::icons::DeskAssets;
use crate::theme::ThemeMode;

const FAR_ORIGIN: f32 = -20000.0;
const MIN_ROOT_EXTENT: f32 = 0.5;
const SETTLE_PASSES: usize = 2;

struct Item {
    entry: &'static GalleryEntry,
    viewport: Viewport,
    theme: ThemeMode,
}

fn selected_items(selection: &Selection) -> Vec<Item> {
    let mut items = Vec::new();
    for entry in all_entries().filter(|entry| selection.entry_matches(entry)) {
        for viewport in entry
            .viewports
            .0
            .iter()
            .copied()
            .filter(|viewport| selection.viewport_matches(*viewport))
        {
            for theme in entry
                .themes
                .0
                .iter()
                .copied()
                .filter(|theme| selection.theme_matches(*theme))
            {
                items.push(Item {
                    entry,
                    viewport,
                    theme,
                });
            }
        }
    }
    items
}

pub fn list(selection: &Selection) -> i32 {
    let items = selected_items(selection);
    for item in &items {
        println!("{}", item_key(item.entry, item.viewport, item.theme));
    }
    println!("gallery list: items={}", items.len());
    i32::from(items.is_empty())
}

pub fn check(selection: Selection) -> i32 {
    let started = Instant::now();
    let items = selected_items(&selection);
    if items.is_empty() {
        eprintln!("gallery check: FAIL no items match the selection");
        return 1;
    }
    let first = items[0].viewport;
    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            let bounds = Bounds::new(
                point(px(FAR_ORIGIN), px(FAR_ORIGIN)),
                size(px(first.width), px(first.height)),
            );
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |_, cx| {
                    cx.new(|_| CheckRoot {
                        items: Rc::new(items),
                        started,
                    })
                },
            );
            if let Err(err) = opened {
                eprintln!("gallery check: unavailable (hidden window did not open: {err})");
                std::process::exit(3);
            }
        });
    1
}

struct CheckRoot {
    items: Rc<Vec<Item>>,
    started: Instant,
}

impl Render for CheckRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.items.clone();
        let started = self.started;
        canvas(
            move |_, window, cx| {
                let current = Rc::new(RefCell::new(String::new()));
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    render_items(&items, &current, window, cx)
                }));
                let code = match outcome {
                    Ok(report) => report.finish(&items, started, window),
                    Err(_) => {
                        eprintln!("FAIL build-panic {}", current.borrow());
                        1
                    }
                };
                std::process::exit(code);
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

struct Report {
    failures: Vec<String>,
    render_ms: u128,
}

impl Report {
    fn finish(self, items: &[Item], started: Instant, window: &Window) -> i32 {
        let coverage = navigation_coverage();
        println!(
            "gallery coverage: navigation registered={} pending={} [{}]",
            coverage.registered.len(),
            coverage.pending.len(),
            coverage.pending.join(", ")
        );
        let mut failures = self.failures;
        failures.extend(class_gaps().into_iter().map(|gap| format!("FAIL class-gap {gap}")));
        for failure in &failures {
            eprintln!("{failure}");
        }
        let entries = count_distinct(items.iter().map(|item| item.entry.name()));
        let screens = count_distinct(items.iter().map(|item| item.entry.screen.key().to_string()));
        let viewports = count_distinct(
            items
                .iter()
                .map(|item| format!("{}x{}", item.viewport.width, item.viewport.height)),
        );
        let themes = count_distinct(items.iter().map(|item| format!("{:?}", item.theme)));
        let reduced = all_entries().filter(|entry| entry.is_reduced()).count();
        println!(
            "gallery check: items={} entries={entries} screens={screens}/{} viewports={viewports} themes={themes} reduced={reduced} failed={} render_ms={} process_ms={} scale={}",
            items.len(),
            ScreenId::ALL.len(),
            failures.len(),
            self.render_ms,
            started.elapsed().as_millis(),
            window.scale_factor()
        );
        i32::from(!failures.is_empty())
    }
}

fn count_distinct(values: impl Iterator<Item = String>) -> usize {
    let mut values: Vec<String> = values.collect();
    values.sort();
    values.dedup();
    values.len()
}

fn render_items(
    items: &[Item],
    current: &Rc<RefCell<String>>,
    window: &mut Window,
    cx: &mut App,
) -> Report {
    let render_started = Instant::now();
    let mut failures = Vec::new();
    for item in items {
        let key = item_key(item.entry, item.viewport, item.theme);
        current.replace(key.clone());
        let item_started = Instant::now();
        let root = render_item(item, window, cx);
        let elapsed = item_started.elapsed().as_millis();
        match root {
            Some(bounds)
                if f32::from(bounds.size.width) >= MIN_ROOT_EXTENT
                    && f32::from(bounds.size.height) >= MIN_ROOT_EXTENT =>
            {
                println!(
                    "item {key} root={:.1}x{:.1} ms={elapsed}",
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height)
                );
            }
            Some(bounds) => failures.push(format!(
                "FAIL root-empty {key} root={:.1}x{:.1}",
                f32::from(bounds.size.width),
                f32::from(bounds.size.height)
            )),
            None => failures.push(format!("FAIL root-missing {key}")),
        }
    }
    Report {
        failures,
        render_ms: render_started.elapsed().as_millis(),
    }
}

fn render_item(item: &Item, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> {
    let width = match item.entry.screen.frame() {
        Frame::Center => item.viewport.width - SIDEBAR_WIDTH_PX,
        Frame::Window => item.viewport.width,
    };
    let height = item.viewport.height;
    window.resize(size(px(item.viewport.width), px(height)));
    let view = (item.entry.build)(&mut FixtureCx {
        app: cx,
        theme: item.theme,
    });
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    for _ in 0..SETTLE_PASSES {
        slot.replace(None);
        let capture = slot.clone();
        let mut root = div()
            .w(px(width))
            .h(px(height))
            .on_children_prepainted(move |children, _, _| {
                capture.replace(children.first().copied());
            })
            .child(view())
            .into_any_element();
        root.prepaint_as_root(
            point(px(0.0), px(0.0)),
            size(
                AvailableSpace::Definite(px(width)),
                AvailableSpace::Definite(px(height)),
            ),
            window,
            cx,
        );
    }
    *slot.borrow()
}
