use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, Div, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};

use super::Selection;
use super::registry::{
    FixtureCx, Frame, GalleryEntry, ScreenId, StateClass, Viewport, all_entries, class_gaps,
    item_key, navigation_coverage,
};
use crate::SIDEBAR_WIDTH_PX;
use crate::icons::DeskAssets;
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::render_modal_scrim;

const FAR_ORIGIN: f32 = -20000.0;
const MIN_ROOT_EXTENT: f32 = 0.5;
const VIEWPORT_TOLERANCE: f32 = 0.5;
const SETTLE_PASSES: usize = 2;
const UNAVAILABLE: i32 = 3;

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

fn group_by_viewport(items: Vec<Item>) -> Vec<(Viewport, Vec<Item>)> {
    let mut groups: Vec<(Viewport, Vec<Item>)> = Vec::new();
    for item in items {
        match groups
            .iter_mut()
            .find(|(viewport, _)| *viewport == item.viewport)
        {
            Some((_, group)) => group.push(item),
            None => groups.push((item.viewport, vec![item])),
        }
    }
    groups
}

pub fn list(selection: &Selection) -> i32 {
    let items = selected_items(selection);
    for item in &items {
        println!("{}", item_key(item.entry, item.viewport, item.theme));
    }
    println!("gallery list: items={}", items.len());
    i32::from(items.is_empty())
}

struct Run {
    groups: Vec<(Viewport, Vec<Item>)>,
    next: usize,
    started: Instant,
    rendered: usize,
    failures: Vec<String>,
    render_ms: u128,
    scale: f32,
}

pub fn check(selection: Selection) -> i32 {
    let started = Instant::now();
    let items = selected_items(&selection);
    if items.is_empty() {
        eprintln!("FAIL no-items no gallery item matches the selection");
        return 1;
    }
    let run = Rc::new(RefCell::new(Run {
        groups: group_by_viewport(items),
        next: 0,
        started,
        rendered: 0,
        failures: Vec::new(),
        render_ms: 0,
        scale: 0.0,
    }));
    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| open_next(run, cx));
    println!("gallery check: unavailable (the app loop ended before any item was rendered)");
    UNAVAILABLE
}

fn open_next(run: Rc<RefCell<Run>>, cx: &mut App) {
    let next = {
        let mut state = run.borrow_mut();
        let next = state.next;
        state.next += 1;
        state
            .groups
            .get(next)
            .map(|(viewport, _)| (next, *viewport))
    };
    let Some((group, viewport)) = next else {
        let code = finish(&run.borrow());
        std::process::exit(code);
    };
    let bounds = Bounds::new(
        point(px(FAR_ORIGIN), px(FAR_ORIGIN)),
        size(px(viewport.width), px(viewport.height)),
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
                run,
                group,
                armed: Rc::new(Cell::new(true)),
            })
        },
    );
    if let Err(err) = opened {
        println!("gallery check: unavailable (hidden window did not open: {err})");
        std::process::exit(UNAVAILABLE);
    }
}

struct CheckRoot {
    run: Rc<RefCell<Run>>,
    group: usize,
    armed: Rc<Cell<bool>>,
}

impl Render for CheckRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let run = self.run.clone();
        let group = self.group;
        let armed = self.armed.clone();
        canvas(
            move |_, window, cx| {
                if !armed.replace(false) {
                    return;
                }
                let current = Rc::new(RefCell::new(String::new()));
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    render_group(&run, group, &current, window, cx)
                }));
                if outcome.is_err() {
                    eprintln!("FAIL build-panic {}", current.borrow());
                    std::process::exit(1);
                }
                let run = run.clone();
                window.defer(cx, move |window, cx| {
                    window.remove_window();
                    open_next(run, cx);
                });
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn render_group(
    run: &Rc<RefCell<Run>>,
    group: usize,
    current: &Rc<RefCell<String>>,
    window: &mut Window,
    cx: &mut App,
) {
    let started = Instant::now();
    let items: Vec<(&'static GalleryEntry, Viewport, ThemeMode)> = run.borrow().groups[group]
        .1
        .iter()
        .map(|item| (item.entry, item.viewport, item.theme))
        .collect();
    let mut failures = Vec::new();
    let mut rendered = 0usize;
    for (entry, viewport, theme) in items {
        let item = Item {
            entry,
            viewport,
            theme,
        };
        let key = item_key(entry, viewport, theme);
        current.replace(key.clone());
        let item_started = Instant::now();
        let actual = window.viewport_size();
        let (actual_w, actual_h) = (f32::from(actual.width), f32::from(actual.height));
        if (actual_w - viewport.width).abs() > VIEWPORT_TOLERANCE
            || (actual_h - viewport.height).abs() > VIEWPORT_TOLERANCE
        {
            failures.push(format!(
                "FAIL viewport-mismatch {key} window={actual_w:.1}x{actual_h:.1}"
            ));
            continue;
        }
        let subject = render_item(&item, window, cx);
        rendered += 1;
        let elapsed = item_started.elapsed().as_millis();
        match subject {
            Some(bounds)
                if f32::from(bounds.size.width) >= MIN_ROOT_EXTENT
                    && f32::from(bounds.size.height) >= MIN_ROOT_EXTENT =>
            {
                println!(
                    "item {key} window={actual_w:.0}x{actual_h:.0} subject={:.1}x{:.1} ms={elapsed}",
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height)
                );
            }
            Some(bounds) => failures.push(format!(
                "FAIL root-empty {key} subject={:.1}x{:.1}",
                f32::from(bounds.size.width),
                f32::from(bounds.size.height)
            )),
            None => failures.push(format!("FAIL root-missing {key}")),
        }
    }
    let mut state = run.borrow_mut();
    state.rendered += rendered;
    state.failures.extend(failures);
    state.render_ms += started.elapsed().as_millis();
    state.scale = window.scale_factor();
}

fn render_item(item: &Item, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> {
    let height = item.viewport.height;
    let width = match item.entry.screen.frame() {
        Frame::Center => item.viewport.width - SIDEBAR_WIDTH_PX,
        Frame::Modal => item.viewport.width,
    };
    let view = (item.entry.build)(&mut FixtureCx {
        app: cx,
        theme: item.theme,
    });
    let palette = ThemePalette::for_mode(item.theme);
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    for _ in 0..SETTLE_PASSES {
        slot.replace(None);
        let capture = slot.clone();
        let measure = move |children: Vec<Bounds<Pixels>>, _: &mut Window, _: &mut App| {
            capture.replace(children.first().copied());
        };
        let frame: Div = div().w(px(width)).h(px(height));
        let root = match item.entry.screen.frame() {
            Frame::Center => frame.on_children_prepainted(measure).child(view()),
            Frame::Modal => frame
                .relative()
                .child(render_modal_scrim(palette, view()).on_children_prepainted(measure)),
        };
        root.into_any_element().prepaint_as_root(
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

fn finish(run: &Run) -> i32 {
    let coverage = navigation_coverage();
    println!(
        "gallery coverage: navigation registered={} pending={} [{}]",
        coverage.registered.len(),
        coverage.pending.len(),
        coverage.pending.join(", ")
    );
    let classes: Vec<String> = StateClass::ALL
        .iter()
        .map(|class| {
            let count = all_entries().filter(|entry| entry.class == *class).count();
            format!("{class:?}={count}")
        })
        .collect();
    println!("gallery classes: {}", classes.join(" "));
    let mut failures = run.failures.clone();
    failures.extend(
        class_gaps()
            .into_iter()
            .map(|gap| format!("FAIL class-gap {gap}")),
    );
    for failure in &failures {
        eprintln!("{failure}");
    }
    let items: Vec<&Item> = run.groups.iter().flat_map(|(_, items)| items).collect();
    let entries = count_distinct(items.iter().map(|item| item.entry.name()));
    let screens = count_distinct(items.iter().map(|item| item.entry.screen.key().to_string()));
    let themes = count_distinct(items.iter().map(|item| format!("{:?}", item.theme)));
    let reduced = all_entries().filter(|entry| entry.is_reduced()).count();
    println!(
        "gallery check: items={} rendered={} entries={entries} screens={screens}/{} viewports={} themes={themes} reduced={reduced} failed={} render_ms={} process_ms={} scale={}",
        items.len(),
        run.rendered,
        ScreenId::ALL.len(),
        run.groups.len(),
        failures.len(),
        run.render_ms,
        run.started.elapsed().as_millis(),
        run.scale
    );
    i32::from(!failures.is_empty() || run.rendered != items.len())
}

fn count_distinct(values: impl Iterator<Item = String>) -> usize {
    let mut values: Vec<String> = values.collect();
    values.sort();
    values.dedup();
    values.len()
}
