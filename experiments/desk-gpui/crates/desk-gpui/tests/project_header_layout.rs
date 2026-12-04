#![forbid(unsafe_code)]

#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/project_header_bar.rs"]
mod project_header_bar;
#[path = "../src/theme.rs"]
mod theme;

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, ClickEvent, Context, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div,
    point, px, size,
};

const SIDEBAR_WIDTH_PX: f32 = 260.0;

fn intersects(a: &Bounds<Pixels>, b: &Bounds<Pixels>) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

fn measure_project_header_bar(window: &mut Window, cx: &mut App) -> Result<(), String> {
    use project_header_bar::{
        ProjectHeaderBarActions, ProjectHeaderBarProps, ProjectHeaderClickHandler,
        ProjectHeaderLayoutProbe, ProjectHeaderTab, render_project_header_tab_bar,
    };
    use theme::{ThemeMode, ThemePalette};

    let noop = || -> ProjectHeaderClickHandler {
        Box::new(|_: &ClickEvent, _: &mut Window, _: &mut App| {})
    };

    let viewports: &[(f32, f32)] = &[
        (900.0, 640.0),
        (1024.0, 700.0),
        (1120.0, 720.0),
        (1280.0, 800.0),
        (1440.0, 900.0),
    ];

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for &(win_w, win_h) in viewports {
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
            root.prepaint_as_root(
                point(px(0.0), px(0.0)),
                size(
                    AvailableSpace::Definite(px(center_w)),
                    AvailableSpace::Definite(px(win_h)),
                ),
                window,
                cx,
            );

            let measured = probe.borrow();
            if measured.groups.len() != 2 {
                return Err(format!(
                    "{mode:?}@{win_w}x{win_h}: expected 2 groups, got {}",
                    measured.groups.len()
                ));
            }
            if measured.left_tabs.len() != 4 {
                return Err(format!(
                    "{mode:?}@{win_w}x{win_h}: expected 4 left tabs, got {}",
                    measured.left_tabs.len()
                ));
            }
            if measured.right_items.len() != 4 {
                return Err(format!(
                    "{mode:?}@{win_w}x{win_h}: expected 4 right items (branch+3 buttons), got {}",
                    measured.right_items.len()
                ));
            }
            let left_group = &measured.groups[0];
            let right_group = &measured.groups[1];
            if intersects(left_group, right_group) {
                return Err(format!(
                    "{mode:?}@{win_w}x{win_h}: left_group {left_group:?} overlaps right_group {right_group:?}"
                ));
            }
            for (idx, tab) in measured.left_tabs.iter().enumerate() {
                let w = f32::from(tab.size.width);
                let h = f32::from(tab.size.height);
                let l = f32::from(tab.left());
                let r = f32::from(tab.right());
                if l < -0.5 || r > center_w + 0.5 || w < 24.0 || !(16.0..=36.0).contains(&h) {
                    return Err(format!(
                        "{mode:?}@{win_w}x{win_h} (center={center_w}): left tab #{idx} clipped/wrapped: l={l:.1} r={r:.1} w={w:.1} h={h:.1}"
                    ));
                }
                if measured.left_tabs[..idx].iter().any(|prev| intersects(prev, tab)) {
                    return Err(format!(
                        "{mode:?}@{win_w}x{win_h}: left tab #{idx} overlaps sibling"
                    ));
                }
            }
            for (idx, item) in measured.right_items.iter().enumerate() {
                let w = f32::from(item.size.width);
                let h = f32::from(item.size.height);
                let l = f32::from(item.left());
                let r = f32::from(item.right());
                if l < -0.5 || r > center_w + 0.5 || w < 24.0 || !(16.0..=36.0).contains(&h) {
                    return Err(format!(
                        "{mode:?}@{win_w}x{win_h} (center={center_w}): right item #{idx} clipped/wrapped: l={l:.1} r={r:.1} w={w:.1} h={h:.1}"
                    ));
                }
                if idx == 0 && w > 140.5 {
                    return Err(format!(
                        "{mode:?}@{win_w}x{win_h}: branch badge exceeded max_w(140): w={w:.1}"
                    ));
                }
                if measured.right_items[..idx]
                    .iter()
                    .any(|prev| intersects(prev, item))
                {
                    return Err(format!(
                        "{mode:?}@{win_w}x{win_h}: right item #{idx} overlaps sibling"
                    ));
                }
            }
            let delete_btn = &measured.right_items[3];
            let del_l = f32::from(delete_btn.left());
            let del_r = f32::from(delete_btn.right());
            let del_w = f32::from(delete_btn.size.width);
            let del_h = f32::from(delete_btn.size.height);
            let del_y = f32::from(delete_btn.top());
            if del_w < 84.0 {
                return Err(format!(
                    "{mode:?}@{win_w}x{win_h}: delete button too narrow (possible clip): w={del_w:.1}"
                ));
            }
            println!(
                "project_header_layout {mode:?}@{win_w:.0}x{win_h:.0} center={center_w:.0}: delete_btn=(x={del_l:.1}, y={del_y:.1}, w={del_w:.1}, h={del_h:.1}, r={del_r:.1}/{center_w:.0})"
            );
        }
    }
    Ok(())
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| {
                let outcome =
                    catch_unwind(AssertUnwindSafe(|| measure_project_header_bar(window, cx)));
                match outcome {
                    Ok(Ok(())) => {
                        println!("project_header_layout: all 10 CoreText/Taffy checks passed");
                        std::process::exit(0);
                    }
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during project_header_layout measurement");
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
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0)));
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
