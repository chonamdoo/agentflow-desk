#![forbid(unsafe_code)]

#[path = "../../../../experiments/desk-gpui/crates/desk-gpui/src/icons.rs"]
mod icons;
#[path = "../../../../experiments/desk-gpui/crates/desk-gpui/src/project_header_bar.rs"]
mod project_header_bar;
#[path = "../../../../experiments/desk-gpui/crates/desk-gpui/src/theme.rs"]
mod theme;

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::Instant;

use gpui::observe::ObservedNode;
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, ClickEvent, Context, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};
use serde_json::{Value, json};

const SIDEBAR_WIDTH_PX: f32 = 260.0;
const FAR_ORIGIN: (f32, f32) = (-20000.0, -20000.0);
const VIEWPORTS: [(f32, f32); 5] = [
    (900.0, 640.0),
    (1024.0, 700.0),
    (1120.0, 720.0),
    (1280.0, 800.0),
    (1440.0, 900.0),
];

fn rect(b: &Bounds<Pixels>) -> [f32; 4] {
    [
        b.origin.x.into(),
        b.origin.y.into(),
        b.size.width.into(),
        b.size.height.into(),
    ]
}

fn portable(path: &str) -> String {
    for anchor in ["experiments/desk-gpui/", "gpui-0.2.2/"] {
        if let Some(at) = path.find(anchor) {
            return path[at..].to_string();
        }
    }
    path.to_string()
}

fn short_kind(kind: &str) -> String {
    kind.split('<')
        .next()
        .and_then(|head| head.rsplit("::").next())
        .map(|head| {
            if kind.contains('<') {
                format!("{head}<…>")
            } else {
                head.to_string()
            }
        })
        .unwrap_or_else(|| kind.to_string())
}

fn node_json(n: &ObservedNode) -> Value {
    json!({
        "parent": n.parent,
        "depth": n.depth,
        "kind": short_kind(n.kind),
        "id": n.id,
        "source": n.source.as_deref().map(portable),
        "bounds": rect(&n.bounds),
        "clip": rect(&n.clip),
        "style": n.style.as_ref().map(|s| json!({
            "display": s.display,
            "position": s.position,
            "flex_direction": s.flex_direction,
            "overflow": [s.overflow.0, s.overflow.1],
            "padding": s.padding,
            "border": s.border,
            "gap": [s.gap.0, s.gap.1],
            "radius": s.radius,
            "background": s.background,
            "inner_clip": s.inner_clip.as_ref().map(rect),
        })),
        "text": n.text.as_ref().map(|t| json!({
            "text": t.text,
            "shown": t.shown,
            "lines": t.lines,
            "font_size": t.font_size,
            "line_height": t.line_height,
            "ascent": t.ascent,
            "descent": t.descent,
        })),
    })
}

fn children(nodes: &[ObservedNode], parent: usize) -> Vec<usize> {
    nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.parent == Some(parent))
        .map(|(i, _)| i)
        .collect()
}

struct Compare {
    coords: usize,
    max_diff: f32,
    failures: Vec<String>,
}

impl Compare {
    fn rects(&mut self, label: &str, probe: &[Bounds<Pixels>], tree: &[&ObservedNode]) {
        if probe.len() != tree.len() {
            self.failures.push(format!(
                "{label}: probe has {} rects, tree has {}",
                probe.len(),
                tree.len()
            ));
            return;
        }
        for (i, (p, t)) in probe.iter().zip(tree).enumerate() {
            for (a, b) in rect(p).iter().zip(rect(&t.bounds).iter()) {
                let d = (a - b).abs();
                self.coords += 1;
                self.max_diff = self.max_diff.max(d);
                if d > 0.01 {
                    self.failures.push(format!(
                        "{label}#{i}: probe {:?} tree {:?}",
                        rect(p),
                        rect(&t.bounds)
                    ));
                }
            }
        }
    }
}

fn run(window: &mut Window, cx: &mut App) -> Result<Value, String> {
    use project_header_bar::{
        ProjectHeaderBarActions, ProjectHeaderBarProps, ProjectHeaderClickHandler,
        ProjectHeaderLayoutProbe, ProjectHeaderTab, render_project_header_tab_bar,
    };
    use theme::{ThemeMode, ThemePalette};

    let noop = || -> ProjectHeaderClickHandler {
        Box::new(|_: &ClickEvent, _: &mut Window, _: &mut App| {})
    };
    let mut cmp = Compare {
        coords: 0,
        max_diff: 0.0,
        failures: Vec::new(),
    };
    let mut entries = Vec::new();
    let started = Instant::now();
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for (win_w, win_h) in VIEWPORTS {
            let center_w = win_w - SIDEBAR_WIDTH_PX;
            let probe = Rc::new(RefCell::new(ProjectHeaderLayoutProbe::default()));
            let bar = render_project_header_tab_bar(
                ProjectHeaderBarProps {
                    palette,
                    active_tab: ProjectHeaderTab::Chat,
                    task_count: 12,
                    branch: Some("feature/very-long-branch-name-for-clip-verification"),
                    custom_workflow_count: 3,
                    has_project: true,
                    can_start_work: true,
                },
                ProjectHeaderBarActions {
                    on_chat: noop(),
                    on_tasks_pr: noop(),
                    on_qa: noop(),
                    on_factory: noop(),
                    on_workflows: Some(noop()),
                    on_new_task: noop(),
                    on_delete_project: Some(noop()),
                },
                Some(probe.clone()),
            );
            let mut root = div()
                .w(px(center_w))
                .h(px(win_h))
                .overflow_hidden()
                .child(bar)
                .into_any_element();
            window.observe_begin();
            root.prepaint_as_root(
                point(px(0.0), px(0.0)),
                size(
                    AvailableSpace::Definite(px(center_w)),
                    AvailableSpace::Definite(px(win_h)),
                ),
                window,
                cx,
            );
            let nodes = window.observe_take();
            let key = format!("project.header/chat@{win_w:.0}x{win_h:.0}/{mode:?}").to_lowercase();
            let measured = probe.borrow();
            let bar_ix = children(&nodes, 0);
            let groups = bar_ix
                .first()
                .map(|&b| children(&nodes, b))
                .unwrap_or_default();
            let pick = |ix: &[usize]| ix.iter().map(|&i| &nodes[i]).collect::<Vec<_>>();
            cmp.rects(&format!("{key} groups"), &measured.groups, &pick(&groups));
            if let [left, right] = groups.as_slice() {
                cmp.rects(
                    &format!("{key} left_tabs"),
                    &measured.left_tabs,
                    &pick(&children(&nodes, *left)),
                );
                cmp.rects(
                    &format!("{key} right_items"),
                    &measured.right_items,
                    &pick(&children(&nodes, *right)),
                );
            }
            let delete = nodes
                .iter()
                .find(|n| n.id.as_deref() == Some("project-header-delete-btn"))
                .ok_or_else(|| format!("{key}: delete button id not observed"))?;
            if let Some(probe_delete) = measured.right_items.get(3) {
                cmp.rects(&format!("{key} delete-by-id"), &[*probe_delete], &[delete]);
            }
            let [x, y, w, h] = rect(&delete.bounds);
            println!(
                "project_header_layout {mode:?}@{win_w:.0}x{win_h:.0} center={center_w:.0}: delete_btn=(x={x:.1}, y={y:.1}, w={w:.1}, h={h:.1}, r={:.1}/{center_w:.0})",
                x + w
            );
            let texts = nodes.iter().filter(|n| n.text.is_some()).count();
            let styled = nodes.iter().filter(|n| n.style.is_some()).count();
            let with_source = nodes.iter().filter(|n| n.source.is_some()).count();
            println!(
                "tree {key}: nodes={} text={texts} styled={styled} with_source={with_source}",
                nodes.len()
            );
            entries.push(json!({
                "key": key,
                "nodes": nodes.iter().map(node_json).collect::<Vec<_>>(),
            }));
        }
    }
    println!(
        "probe-compare: coords={} max_abs_diff={:.6} mismatches={} elapsed_ms={}",
        cmp.coords,
        cmp.max_diff,
        cmp.failures.len(),
        started.elapsed().as_millis()
    );
    for failure in cmp.failures.iter().take(10) {
        println!("mismatch: {failure}");
    }
    if !cmp.failures.is_empty() {
        return Err(format!("{} probe/tree mismatches", cmp.failures.len()));
    }
    Ok(json!({
        "gpui": "0.2.2+observe",
        "scale_factor": window.scale_factor(),
        "rem_size": f32::from(window.rem_size()),
        "entries": entries,
    }))
}

struct SpikeRoot {
    out: String,
}

impl Render for SpikeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let out = self.out.clone();
        canvas(
            move |_, window, cx| match catch_unwind(AssertUnwindSafe(|| run(window, cx))) {
                Ok(Ok(value)) => {
                    let text = serde_json::to_string_pretty(&value).unwrap_or_default();
                    if let Err(err) = std::fs::write(&out, text + "\n") {
                        eprintln!("FAIL: write {out}: {err}");
                        std::process::exit(1);
                    }
                    println!("wrote {out}");
                    std::process::exit(0);
                }
                Ok(Err(err)) => {
                    eprintln!("FAIL: {err}");
                    std::process::exit(1);
                }
                Err(_) => {
                    eprintln!("FAIL: panic during spike");
                    std::process::exit(1);
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

#[derive(Clone, Copy)]
struct PixelJob {
    mode: theme::ThemeMode,
    win_w: f32,
    win_h: f32,
    variant: usize,
}

fn pixel_jobs() -> Vec<PixelJob> {
    let mut jobs = Vec::new();
    for variant in 0..10 {
        for mode in [theme::ThemeMode::Dark, theme::ThemeMode::Light] {
            for (win_w, win_h) in [(900.0, 640.0), (1440.0, 900.0)] {
                jobs.push(PixelJob {
                    mode,
                    win_w,
                    win_h,
                    variant,
                });
            }
        }
    }
    jobs
}

fn header_variant(job: PixelJob) -> gpui::Div {
    use project_header_bar::{
        ProjectHeaderBarActions, ProjectHeaderBarProps, ProjectHeaderClickHandler,
        ProjectHeaderTab, render_project_header_tab_bar,
    };
    let noop = || -> ProjectHeaderClickHandler {
        Box::new(|_: &ClickEvent, _: &mut Window, _: &mut App| {})
    };
    let tabs = [
        ProjectHeaderTab::Chat,
        ProjectHeaderTab::TasksPr,
        ProjectHeaderTab::Qa,
    ];
    let branches = [
        Some("main"),
        Some("feature/very-long-branch-name-for-clip-verification"),
        None,
    ];
    render_project_header_tab_bar(
        ProjectHeaderBarProps {
            palette: theme::ThemePalette::for_mode(job.mode),
            active_tab: tabs[job.variant % 3],
            task_count: job.variant * 7,
            branch: branches[job.variant % 3],
            custom_workflow_count: job.variant % 4,
            has_project: job.variant % 5 != 4,
            can_start_work: job.variant % 2 == 0,
        },
        ProjectHeaderBarActions {
            on_chat: noop(),
            on_tasks_pr: noop(),
            on_qa: noop(),
            on_factory: noop(),
            on_workflows: Some(noop()),
            on_new_task: noop(),
            on_delete_project: Some(noop()),
        },
        None,
    )
}

fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

struct PixelState {
    jobs: Vec<PixelJob>,
    next: usize,
    out_dir: String,
    manifest: Vec<String>,
    started: Instant,
    origin: (f32, f32),
    cursor: Option<(f32, f32)>,
    hover_at: Option<(f32, f32)>,
}

struct PixelRoot {
    job: PixelJob,
    state: Rc<RefCell<PixelState>>,
    armed: Rc<std::cell::Cell<bool>>,
}

impl Render for PixelRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::ThemePalette::for_mode(self.job.mode);
        let state = self.state.clone();
        let job = self.job;
        let armed = self.armed.clone();
        div()
            .size_full()
            .bg(gpui::rgb(palette.surface_card))
            .child(
                div()
                    .w(px(job.win_w - SIDEBAR_WIDTH_PX))
                    .child(header_variant(job)),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| {
                        if !armed.replace(false) {
                            return;
                        }
                        let state = state.clone();
                        window.defer(cx, move |window, cx| capture(job, state, window, cx));
                    },
                )
                .size_0(),
            )
    }
}

fn capture(job: PixelJob, state: Rc<RefCell<PixelState>>, window: &mut Window, cx: &mut App) {
    let key = format!(
        "project.header/v{}@{:.0}x{:.0}/{:?}",
        job.variant, job.win_w, job.win_h, job.mode
    )
    .to_lowercase();
    let Some((w, h, bytes)) = window.observe_render_image() else {
        eprintln!("FAIL: observe_render_image returned None for {key}");
        std::process::exit(1);
    };
    let bg = bytes.get(0..4).map(|p| p.to_vec()).unwrap_or_default();
    let painted = bytes
        .chunks_exact(4)
        .filter(|p| *p != bg.as_slice())
        .count();
    {
        let mut st = state.borrow_mut();
        if st.next == 1 || std::env::var_os("GALLERY_SPIKE_PNG_ALL").is_some() {
            let mut rgba = bytes.clone();
            for px in rgba.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let file = format!("{}/{}.png", st.out_dir, key.replace(['/', '@'], "_"));
            if let Err(err) = image::save_buffer(&file, &rgba, w, h, image::ColorType::Rgba8) {
                eprintln!("FAIL: png {file}: {err}");
                std::process::exit(1);
            }
        }
        if std::env::var_os("GALLERY_SPIKE_RAW").is_some() {
            let file = format!("{}/{}.bgra", st.out_dir, key.replace(['/', '@'], "_"));
            let _ = std::fs::write(&file, &bytes);
        }
        let mouse = window.mouse_position();
        let (mx, my) = (f32::from(mouse.x), f32::from(mouse.y));
        let origin = st.origin;
        st.cursor = Some((mx + origin.0, my + origin.1));
        st.manifest.push(format!(
            "{key} {w}x{h} scale={} fnv64={:016x} painted={painted} mouse={mx:.1},{my:.1} origin={:.0},{:.0}",
            window.scale_factor(),
            fnv64(&bytes),
            origin.0,
            origin.1
        ));
    }
    if state.borrow().next == 1
        && let Some(hold) = std::env::var("GALLERY_SPIKE_HOLD_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
    {
        println!("hold pid={} ms={hold}", std::process::id());
        std::thread::sleep(std::time::Duration::from_millis(hold));
    }
    window.remove_window();
    open_next(state, cx);
}

fn open_next(state: Rc<RefCell<PixelState>>, cx: &mut App) {
    let job = {
        let mut st = state.borrow_mut();
        if st.next >= st.jobs.len() {
            let path = format!("{}/manifest.txt", st.out_dir);
            let body = st.manifest.join("\n") + "\n";
            if let Err(err) = std::fs::write(&path, body) {
                eprintln!("FAIL: write {path}: {err}");
                std::process::exit(1);
            }
            println!(
                "pixels: captures={} elapsed_ms={} manifest={path}",
                st.manifest.len(),
                st.started.elapsed().as_millis()
            );
            std::process::exit(0);
        }
        let job = st.jobs[st.next];
        st.next += 1;
        st.origin = match (st.hover_at, st.cursor) {
            (Some((tx, ty)), Some((cx, cy))) => ((cx - tx).round(), (cy - ty).round()),
            (Some(_), None) => (0.0, 0.0),
            (None, _) => FAR_ORIGIN,
        };
        (job, st.origin)
    };
    let (job, origin) = job;
    let bounds = Bounds::new(
        point(px(origin.0), px(origin.1)),
        size(px(job.win_w), px(job.win_h)),
    );
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            show: false,
            focus: false,
            ..Default::default()
        },
        move |_, cx| {
            cx.new(|_| PixelRoot {
                job,
                state,
                armed: Rc::new(std::cell::Cell::new(true)),
            })
        },
    );
    if let Err(err) = opened {
        eprintln!("FAIL: failed to open hidden window: {err}");
        std::process::exit(1);
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let first = args.next();
    if first.as_deref() == Some("--pixels") {
        let out_dir = args
            .next()
            .unwrap_or_else(|| "gallery-spike-pixels".to_string());
        if let Err(err) = std::fs::create_dir_all(&out_dir) {
            eprintln!("FAIL: mkdir {out_dir}: {err}");
            std::process::exit(1);
        }
        let state = Rc::new(RefCell::new(PixelState {
            jobs: pixel_jobs(),
            next: 0,
            out_dir,
            manifest: Vec::new(),
            started: Instant::now(),
            origin: FAR_ORIGIN,
            cursor: None,
            hover_at: std::env::var("GALLERY_SPIKE_HOVER_AT").ok().and_then(|v| {
                let (x, y) = v.split_once(',')?;
                Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
            }),
        }));
        Application::new()
            .with_assets(icons::DeskAssets)
            .run(move |cx: &mut App| open_next(state, cx));
        return;
    }
    let out = first.unwrap_or_else(|| "gallery-spike-tree.json".to_string());
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::new(
            point(px(FAR_ORIGIN.0), px(FAR_ORIGIN.1)),
            size(px(1440.0), px(900.0)),
        );
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| cx.new(|_| SpikeRoot { out }),
        ) {
            eprintln!("FAIL: failed to open hidden window: {err}");
            std::process::exit(1);
        }
    });
}
