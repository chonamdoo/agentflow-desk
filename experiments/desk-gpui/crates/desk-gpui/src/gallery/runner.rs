use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, Div, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};

use super::Selection;
use super::registry::{
    FixtureCx, Frame, GalleryEntry, ScreenId, StateClass, Viewport, all_entries, class_gaps,
    item_key, navigation_coverage,
};
use super::rules::{RULES, Rule, Scene, Violation, evaluate};
use super::tree::{self, LayoutNode, Rect, first_child};
use crate::SIDEBAR_WIDTH_PX;
use crate::icons::DeskAssets;
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::render_modal_scrim;

const FAR_ORIGIN: f32 = -20000.0;
const MIN_ROOT_EXTENT: f32 = 0.5;
const VIEWPORT_TOLERANCE: f32 = 0.5;
const SETTLE_PASSES: usize = 2;
const OBSERVATIONS_SHOWN: usize = 40;
pub const UNAVAILABLE: i32 = 3;
pub const TREE_UNAVAILABLE: &str =
    "element tree collection needs the gpui observe patch; run sh tools/gallery-gate.sh";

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
    nodes: usize,
    rule_counts: BTreeMap<Rule, usize>,
    flagged_items: usize,
    observations: Vec<String>,
    json_items: Vec<String>,
    json_out: Option<String>,
}

pub fn check(selection: Selection) -> i32 {
    let started = Instant::now();
    if !tree::AVAILABLE {
        println!("gallery check: unavailable ({TREE_UNAVAILABLE})");
        return UNAVAILABLE;
    }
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
        nodes: 0,
        rule_counts: RULES.iter().map(|rule| (*rule, 0)).collect(),
        flagged_items: 0,
        observations: Vec::new(),
        json_items: Vec::new(),
        json_out: selection.json_out.clone(),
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
    let opened = cx.open_window(hidden_window(viewport), move |_, cx| {
        cx.new(|_| CheckRoot {
            run,
            group,
            armed: Rc::new(Cell::new(true)),
        })
    });
    if let Err(err) = opened {
        println!("gallery check: unavailable (hidden window did not open: {err})");
        std::process::exit(UNAVAILABLE);
    }
}

fn hidden_window(viewport: Viewport) -> WindowOptions {
    let bounds = Bounds::new(
        point(px(FAR_ORIGIN), px(FAR_ORIGIN)),
        size(px(viewport.width), px(viewport.height)),
    );
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        show: false,
        focus: false,
        ..Default::default()
    }
}

type OneShot = Box<dyn FnOnce(&mut Window, &mut App) -> i32>;

pub fn run_in_hidden_window(
    viewport: Viewport,
    job: impl FnOnce(&mut Window, &mut App) -> i32 + 'static,
) -> i32 {
    let job: Rc<RefCell<Option<OneShot>>> = Rc::new(RefCell::new(Some(Box::new(job))));
    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            let opened = cx.open_window(hidden_window(viewport), move |_, cx| {
                cx.new(|_| OneShotRoot { job })
            });
            if let Err(err) = opened {
                println!("gallery: unavailable (hidden window did not open: {err})");
                std::process::exit(UNAVAILABLE);
            }
        });
    println!("gallery: unavailable (the app loop ended before the job ran)");
    UNAVAILABLE
}

struct OneShotRoot {
    job: Rc<RefCell<Option<OneShot>>>,
}

impl Render for OneShotRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let job = self.job.clone();
        canvas(
            move |_, window, cx| {
                let Some(job) = job.borrow_mut().take() else {
                    return;
                };
                match catch_unwind(AssertUnwindSafe(|| job(window, cx))) {
                    Ok(code) => std::process::exit(code),
                    Err(_) => {
                        eprintln!("FAIL build-panic gallery job");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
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
    let mut outcomes = Vec::new();
    for (entry, viewport, theme) in items {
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
        let view = (entry.build)(&mut FixtureCx { app: cx, theme });
        let drawn = render_view(entry.screen.frame(), viewport, theme, &*view, window, cx);
        rendered += 1;
        let elapsed = item_started.elapsed().as_millis();
        if drawn.nodes.is_empty() {
            failures.push(format!(
                "FAIL tree-empty {key} the observe patch recorded no nodes"
            ));
        } else if drawn.nodes.len() < entry.node_floor() {
            failures.push(format!(
                "FAIL tree-sparse {key} nodes={} below the entry floor {}",
                drawn.nodes.len(),
                entry.node_floor()
            ));
        }
        for wanted in entry.expect.map(|expect| expect()).unwrap_or_default() {
            if let Some(id) = wanted.strip_prefix("svg-button:") {
                if !drawn.has_svg_button(id) {
                    failures.push(format!(
                        "FAIL fixture-expect-svg-button {key} expected one interactive button {id:?} with a visible SVG"
                    ));
                }
            } else if let Some(id) = wanted.strip_prefix("id:") {
                if !drawn.has_id(id) {
                    failures.push(format!(
                        "FAIL fixture-expect-id {key} missing element id {id:?}"
                    ));
                }
            } else if let Some(id) = wanted.strip_prefix("!id:") {
                if drawn.has_id(id) {
                    failures.push(format!(
                        "FAIL fixture-forbid-id {key} forbidden element id {id:?} rendered"
                    ));
                }
            } else if let Some(text) = wanted.strip_prefix("!text:") {
                if drawn.has_text(text) {
                    failures.push(format!(
                        "FAIL fixture-forbid-text {key} forbidden text {text:?} rendered"
                    ));
                }
            } else if wanted == "!hangul" {
                for text in drawn.hangul_texts() {
                    failures.push(format!(
                        "FAIL fixture-forbid-hangul {key} English view rendered {text:?}"
                    ));
                }
            } else if !drawn.has_text(&wanted) {
                failures.push(format!(
                    "FAIL fixture-expect {key} no text node reads {wanted:?}"
                ));
            }
        }
        let violations = drawn.violations();
        let json = drawn.json(&key, &violations);
        let subject = drawn.subject;
        outcomes.push((key.clone(), json, violations, drawn.nodes));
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
    for (key, json, violations, nodes) in outcomes {
        state.nodes += nodes.len();
        state.flagged_items += usize::from(!violations.is_empty());
        for violation in &violations {
            *state.rule_counts.entry(violation.rule).or_insert(0) += 1;
            state
                .observations
                .push(format!("observe {key} {}", violation.describe(&nodes)));
        }
        state.json_items.push(json);
    }
    state.rendered += rendered;
    state.failures.extend(failures);
    state.render_ms += started.elapsed().as_millis();
    state.scale = window.scale_factor();
}

pub struct Rendered {
    pub subject: Option<Bounds<Pixels>>,
    pub nodes: Vec<LayoutNode>,
    pub frame: Rect,
    pub modal: Option<usize>,
}

impl Rendered {
    pub fn has_text(&self, wanted: &str) -> bool {
        self.nodes
            .iter()
            .any(|node| node.text.as_ref().is_some_and(|text| text.text == wanted))
    }

    pub(super) fn hangul_texts(&self) -> Vec<&str> {
        self.nodes
            .iter()
            .filter_map(|node| node.text.as_ref().map(|text| text.text.as_str()))
            .filter(|text| crate::ui_components::nara::has_hangul(text))
            .collect()
    }

    pub fn has_id(&self, wanted: &str) -> bool {
        self.nodes
            .iter()
            .any(|node| node.id.as_deref() == Some(wanted))
    }

    pub(super) fn has_svg_button(&self, id: &str) -> bool {
        let mut matches = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.id.as_deref() == Some(id));
        let Some((index, button)) = matches.next() else {
            return false;
        };
        if !button.interactive || matches.next().is_some() {
            return false;
        }
        let visible = self.frame.intersect(&button.bounds).intersect(&button.clip);
        self.nodes.iter().enumerate().any(|(i, node)| {
            if node.kind != tree::NodeKind::Svg
                || !tree::ancestors(&self.nodes, i).any(|parent| parent == index)
            {
                return false;
            }
            let icon = visible.intersect(&node.bounds).intersect(&node.clip);
            icon.w > 0. && icon.h > 0.
        })
    }

    pub fn violations(&self) -> Vec<Violation> {
        evaluate(
            RULES,
            &Scene {
                nodes: &self.nodes,
                frame: self.frame,
                modal: self.modal,
            },
        )
    }

    fn json(&self, key: &str, violations: &[Violation]) -> String {
        serde_json::json!({
            "key": key,
            "frame": [self.frame.x, self.frame.y, self.frame.w, self.frame.h],
            "nodes": self.nodes.iter().map(LayoutNode::json).collect::<Vec<_>>(),
            "violations": violations.iter().map(Violation::json).collect::<Vec<_>>(),
        })
        .to_string()
    }
}

pub fn render_view(
    frame: Frame,
    viewport: Viewport,
    theme: ThemeMode,
    view: &dyn Fn() -> AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> Rendered {
    let height = viewport.height;
    let width = match frame {
        Frame::Center => viewport.width - SIDEBAR_WIDTH_PX,
        Frame::Window | Frame::Modal => viewport.width,
    };
    let palette = ThemePalette::for_mode(theme);
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let mut nodes = Vec::new();
    for pass in 0..SETTLE_PASSES {
        slot.replace(None);
        let capture = slot.clone();
        let measure = move |children: Vec<Bounds<Pixels>>, _: &mut Window, _: &mut App| {
            capture.replace(children.first().copied());
        };
        let root: Div = div().w(px(width)).h(px(height));
        let root = match frame {
            Frame::Center | Frame::Window => root.on_children_prepainted(measure).child(view()),
            Frame::Modal => root
                .relative()
                .child(render_modal_scrim(palette, view()).on_children_prepainted(measure)),
        };
        let observed = pass + 1 == SETTLE_PASSES;
        let deferred_start = tree::deferred_count(window);
        if observed {
            tree::begin(window);
        }
        root.into_any_element().prepaint_as_root(
            point(px(0.0), px(0.0)),
            size(
                AvailableSpace::Definite(px(width)),
                AvailableSpace::Definite(px(height)),
            ),
            window,
            cx,
        );
        tree::prepaint_deferred_from(window, deferred_start, cx);
        if observed {
            nodes = tree::take(window);
        }
    }
    let modal = match frame {
        Frame::Center | Frame::Window => None,
        Frame::Modal => first_child(&nodes, 0).and_then(|scrim| first_child(&nodes, scrim)),
    };
    Rendered {
        subject: *slot.borrow(),
        nodes,
        frame: Rect {
            x: 0.0,
            y: 0.0,
            w: width,
            h: height,
        },
        modal,
    }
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
    if let Some(path) = run.json_out.as_deref() {
        let body = format!("{{\"items\":[{}]}}\n", run.json_items.join(","));
        if let Err(err) = std::fs::write(path, body) {
            failures.push(format!("FAIL json-write {path}: {err}"));
        }
    }
    for failure in &failures {
        eprintln!("{failure}");
    }
    for observation in run.observations.iter().take(OBSERVATIONS_SHOWN) {
        println!("{observation}");
    }
    let counts: Vec<String> = run
        .rule_counts
        .iter()
        .map(|(rule, count)| format!("{} {}={count}", rule.code(), rule.name()))
        .collect();
    println!(
        "gallery rules: mode=observe {} flagged_items={} nodes={}",
        counts.join(" "),
        run.flagged_items,
        run.nodes
    );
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
