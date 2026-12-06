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
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};

const SIDEBAR_WIDTH_PX: f32 = 260.0;
const VERTICAL_CRUSH_MAX_WIDTH_PX: f32 = 28.0;
const VERTICAL_CRUSH_MIN_HEIGHT_PX: f32 = 44.0;
const BADGE_BORDER_PX: f32 = 1.0;
const CLIP_TOLERANCE_PX: f32 = 0.5;

struct BranchCase {
    label: &'static str,
    branch: &'static str,
    expect_truncated: bool,
}

const BRANCH_CASES: &[BranchCase] = &[
    BranchCase {
        label: "long-ascii",
        branch: "feature/very-long-branch-name-for-clip-verification",
        expect_truncated: true,
    },
    BranchCase {
        label: "long-mixed-ko",
        branch: "feature/very-long-branch-name-for-clip-verification-한국어-브랜치",
        expect_truncated: true,
    },
    BranchCase {
        label: "long-ko",
        branch: "브랜치/한국어-매우-긴-브랜치-이름-클리핑-검증용-테스트",
        expect_truncated: true,
    },
    BranchCase {
        label: "short",
        branch: "main",
        expect_truncated: false,
    },
];

fn intersects(a: &Bounds<Pixels>, b: &Bounds<Pixels>) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

fn check_no_vertical_crush(label: &str, bounds: &Bounds<Pixels>) -> Result<(), String> {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < VERTICAL_CRUSH_MAX_WIDTH_PX && h > VERTICAL_CRUSH_MIN_HEIGHT_PX {
        return Err(format!(
            "{label}: vertical text crush detected w={w:.1} (<{VERTICAL_CRUSH_MAX_WIDTH_PX:.1}) h={h:.1} (>{VERTICAL_CRUSH_MIN_HEIGHT_PX:.1})"
        ));
    }
    Ok(())
}

fn measure_project_header_bar(window: &mut Window, cx: &mut App) -> Result<usize, String> {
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

    let mut checked = 0usize;
    for case in BRANCH_CASES {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for &(win_w, win_h) in viewports {
                let tag = format!("{} {mode:?}@{win_w:.0}x{win_h:.0}", case.label);
                let center_w = win_w - SIDEBAR_WIDTH_PX;
                let probe = Rc::new(RefCell::new(ProjectHeaderLayoutProbe::default()));
                let bar = render_project_header_tab_bar(
                    ProjectHeaderBarProps {
                        palette,
                        active_tab: ProjectHeaderTab::Chat,
                        task_count: 12,
                        branch: Some(case.branch),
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
                        "{tag}: expected 2 groups, got {}",
                        measured.groups.len()
                    ));
                }
                if measured.left_tabs.len() != 4 {
                    return Err(format!(
                        "{tag}: expected 4 left tabs, got {}",
                        measured.left_tabs.len()
                    ));
                }
                if measured.right_items.len() != 4 {
                    return Err(format!(
                        "{tag}: expected 4 right items (branch+3 buttons), got {}",
                        measured.right_items.len()
                    ));
                }
                let left_group = &measured.groups[0];
                let right_group = &measured.groups[1];
                if intersects(left_group, right_group) {
                    return Err(format!(
                        "{tag}: left_group {left_group:?} overlaps right_group {right_group:?}"
                    ));
                }
                for (idx, tab) in measured.left_tabs.iter().enumerate() {
                    let w = f32::from(tab.size.width);
                    let h = f32::from(tab.size.height);
                    let l = f32::from(tab.left());
                    let r = f32::from(tab.right());
                    check_no_vertical_crush(&format!("{tag} left tab #{idx}"), tab)?;
                    if l < -CLIP_TOLERANCE_PX
                        || r > center_w + CLIP_TOLERANCE_PX
                        || w < 24.0
                        || !(16.0..=36.0).contains(&h)
                    {
                        return Err(format!(
                            "{tag} (center={center_w}): left tab #{idx} clipped/wrapped: l={l:.1} r={r:.1} w={w:.1} h={h:.1}"
                        ));
                    }
                    if measured.left_tabs[..idx]
                        .iter()
                        .any(|prev| intersects(prev, tab))
                    {
                        return Err(format!("{tag}: left tab #{idx} overlaps sibling"));
                    }
                }
                for (idx, item) in measured.right_items.iter().enumerate() {
                    let w = f32::from(item.size.width);
                    let h = f32::from(item.size.height);
                    let l = f32::from(item.left());
                    let r = f32::from(item.right());
                    check_no_vertical_crush(&format!("{tag} right item #{idx}"), item)?;
                    if l < -CLIP_TOLERANCE_PX
                        || r > center_w + CLIP_TOLERANCE_PX
                        || w < 24.0
                        || !(16.0..=36.0).contains(&h)
                    {
                        return Err(format!(
                            "{tag} (center={center_w}): right item #{idx} clipped/wrapped: l={l:.1} r={r:.1} w={w:.1} h={h:.1}"
                        ));
                    }
                    if idx == 0 && w > 140.5 {
                        return Err(format!("{tag}: branch badge exceeded max_w(140): w={w:.1}"));
                    }
                    if measured.right_items[..idx]
                        .iter()
                        .any(|prev| intersects(prev, item))
                    {
                        return Err(format!("{tag}: right item #{idx} overlaps sibling"));
                    }
                }

                let badge = &measured.right_items[0];
                let badge_l = f32::from(badge.left());
                let badge_r = f32::from(badge.right());
                let badge_t = f32::from(badge.top());
                let badge_b = f32::from(badge.bottom());
                let badge_w = f32::from(badge.size.width);
                let badge_inner_l = badge_l + BADGE_BORDER_PX;
                let badge_inner_r = badge_r - BADGE_BORDER_PX;
                let badge_inner_t = badge_t + BADGE_BORDER_PX;
                let badge_inner_b = badge_b - BADGE_BORDER_PX;
                let right_group_w = f32::from(right_group.size.width);
                let branch_text = measured
                    .branch_text
                    .as_ref()
                    .ok_or_else(|| format!("{tag}: branch text metrics missing"))?;
                check_no_vertical_crush(&format!("{tag} branch text"), &branch_text.bounds)?;
                let text_l = f32::from(branch_text.bounds.left());
                let text_r = f32::from(branch_text.bounds.right());
                let text_t = f32::from(branch_text.bounds.top());
                let text_b = f32::from(branch_text.bounds.bottom());
                let text_w = f32::from(branch_text.bounds.size.width);
                let text_h = f32::from(branch_text.bounds.size.height);
                let shaped_w = f32::from(branch_text.shaped_width);
                if branch_text.wrapped_lines != 1 || !(10.0..=24.0).contains(&text_h) {
                    return Err(format!(
                        "{tag}: branch text wrapped or wrong height: lines={} h={text_h:.1} shown={:?}",
                        branch_text.wrapped_lines, branch_text.shown
                    ));
                }
                if text_l < badge_inner_l - CLIP_TOLERANCE_PX
                    || text_r > badge_inner_r + CLIP_TOLERANCE_PX
                    || text_t < badge_inner_t - CLIP_TOLERANCE_PX
                    || text_b > badge_inner_b + CLIP_TOLERANCE_PX
                {
                    return Err(format!(
                        "{tag}: branch text bounds ({text_l:.1}..{text_r:.1}, {text_t:.1}..{text_b:.1}) outside badge inner ({badge_inner_l:.1}..{badge_inner_r:.1}, {badge_inner_t:.1}..{badge_inner_b:.1})"
                    ));
                }
                if shaped_w > text_w + CLIP_TOLERANCE_PX
                    || text_l + shaped_w > badge_inner_r + CLIP_TOLERANCE_PX
                {
                    return Err(format!(
                        "{tag}: branch text clipped: shaped_w={shaped_w:.2} text_w={text_w:.1} badge_inner_w={:.1} shown={:?}",
                        badge_inner_r - badge_inner_l,
                        branch_text.shown
                    ));
                }
                if case.expect_truncated {
                    if !branch_text.shown.ends_with('…')
                        || branch_text.shown == case.branch
                        || branch_text.shown.chars().count() <= 1
                    {
                        return Err(format!(
                            "{tag}: expected ellipsis truncation for {:?}, got {:?}",
                            case.branch, branch_text.shown
                        ));
                    }
                    if text_w < VERTICAL_CRUSH_MAX_WIDTH_PX {
                        return Err(format!(
                            "{tag}: truncated branch text collapsed too narrow: text_w={text_w:.1}"
                        ));
                    }
                } else {
                    if branch_text.shown != case.branch {
                        return Err(format!(
                            "{tag}: short branch unexpectedly truncated: expected {:?}, got {:?}",
                            case.branch, branch_text.shown
                        ));
                    }
                    if badge_w >= 100.0 {
                        return Err(format!(
                            "{tag}: short branch badge unexpectedly wide: badge_w={badge_w:.1}"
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
                        "{tag}: delete button too narrow (possible clip): w={del_w:.1}"
                    ));
                }
                println!(
                    "project_header_layout {tag} center={center_w:.0}: parent_w={right_group_w:.1} badge_w={badge_w:.1} inner_w={:.1} text_w={text_w:.1} shaped_w={shaped_w:.2} h={text_h:.1} lines={} shown={:?} delete_btn=(x={del_l:.1}, y={del_y:.1}, w={del_w:.1}, h={del_h:.1}, r={del_r:.1}/{center_w:.0})",
                    badge_inner_r - badge_inner_l,
                    branch_text.wrapped_lines,
                    branch_text.shown
                );
                checked += 1;
            }
        }
    }
    Ok(checked)
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| {
                let outcome =
                    catch_unwind(AssertUnwindSafe(|| measure_project_header_bar(window, cx)));
                match outcome {
                    Ok(Ok(checked)) => {
                        println!(
                            "project_header_layout: all {checked} CoreText/Taffy checks passed"
                        );
                        std::process::exit(0);
                    }
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!(
                            "FAIL: unexpected panic during project_header_layout measurement"
                        );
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
