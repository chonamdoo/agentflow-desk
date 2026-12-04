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
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};

use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::{
    BotMentionCandidate, MentionLineBoundsObserver, UserMessageBubbleStyle,
    render_user_message_bubble, render_user_message_with_mentions_observed,
};

const LONG_KO_MENTION: &str = "@deep-drill 예를 들면디자인 봇을 만들고 싶은데 코덱스 클로드 각각 봇을 2개를 불러서 서로 대화하는 형태로 디자인을 고도화 하고 싶을때는 어떻게할까?";
const SHORT_MENTION: &str = "@deep-drill 안녕";
const SHORT_PLAIN: &str = "하잉";
const LONG_URL_MENTION: &str = "@deep-drill https://example.com/very/long/unspaced/path/that/must/not/overflow/the/rounded/bubble/border/ever";
const MID_MENTION_WITH_ATTACHMENT: &str =
    "이미지 보냈고 @UI 디자인 좀더 직관적으로 수정해줘\n📎 스크린샷 2026-12-04 오후 10.16.03.png";
const LONG_MID_MENTION_WITH_ATTACHMENT: &str =
    "이미지 보냈고 @UI 디자인 지금 첨부한 화면을 보고 버튼 간격과 카드 배치를 훨씬 더 직관적으로 수정해줘\n📎 스크린샷 2026-12-04 오후 10.16.03.png";

struct MeasuredCase {
    bubble: Bounds<Pixels>,
    lines: Vec<Vec<Bounds<Pixels>>>,
    segments: Vec<Bounds<Pixels>>,
}

fn mention_candidates() -> Vec<BotMentionCandidate> {
    vec![
        BotMentionCandidate {
            bot_id: "bot-deep-drill".to_string(),
            display_name: "딥 드릴".to_string(),
            slug: "deep-drill".to_string(),
            role: "심화 분석".to_string(),
            avatar_key: None,
        },
        BotMentionCandidate {
            bot_id: "bot-ui-design".to_string(),
            display_name: "UI 디자인".to_string(),
            slug: "ui-design".to_string(),
            role: "UI 디자인".to_string(),
            avatar_key: None,
        },
    ]
}

fn measure_thread_user_bubble(
    window: &mut Window,
    cx: &mut App,
    pane_width: f32,
    text: &str,
    palette: &'static ThemePalette,
) -> Result<MeasuredCase, String> {
    let candidates = mention_candidates();
    let bubble_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let lines_slot: Rc<RefCell<Vec<Vec<Bounds<Pixels>>>>> = Rc::new(RefCell::new(Vec::new()));

    let bubble_capture = Rc::clone(&bubble_slot);
    let lines_capture = Rc::clone(&lines_slot);
    let observer: MentionLineBoundsObserver = Rc::new(move |children| {
        lines_capture.borrow_mut().push(children);
    });

    let bubble = render_user_message_bubble(
        UserMessageBubbleStyle::THREAD,
        palette,
        render_user_message_with_mentions_observed(text, &candidates, palette, Some(observer)),
    );

    let bubble_row = div()
        .w_full()
        .min_w_0()
        .flex()
        .justify_end()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *bubble_capture.borrow_mut() = Some(first);
            }
        })
        .child(bubble);

    let col = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .items_end()
        .child(bubble_row);

    let mut root = div()
        .w(px(pane_width))
        .px_6()
        .flex()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(760.0))
                .min_w_0()
                .child(div().w_full().min_w_0().py_2().flex().justify_end().child(col)),
        )
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(pane_width)),
        AvailableSpace::Definite(px(900.0)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    let bubble = bubble_slot
        .borrow()
        .ok_or_else(|| "thread bubble bounds were not captured".to_string())?;
    let lines = lines_slot.borrow().clone();
    let segments = lines.iter().flatten().copied().collect();
    Ok(MeasuredCase {
        bubble,
        lines,
        segments,
    })
}

fn measure_bots_user_bubble(
    window: &mut Window,
    cx: &mut App,
    pane_width: f32,
    text: &str,
    palette: &'static ThemePalette,
) -> Result<MeasuredCase, String> {
    let candidates = mention_candidates();
    let bubble_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let lines_slot: Rc<RefCell<Vec<Vec<Bounds<Pixels>>>>> = Rc::new(RefCell::new(Vec::new()));

    let bubble_capture = Rc::clone(&bubble_slot);
    let lines_capture = Rc::clone(&lines_slot);
    let observer: MentionLineBoundsObserver = Rc::new(move |children| {
        lines_capture.borrow_mut().push(children);
    });

    let bubble = render_user_message_bubble(
        UserMessageBubbleStyle::BOTS,
        palette,
        render_user_message_with_mentions_observed(text, &candidates, palette, Some(observer)),
    );

    let bubble_row = div()
        .w_full()
        .min_w_0()
        .flex()
        .justify_end()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *bubble_capture.borrow_mut() = Some(first);
            }
        })
        .child(bubble);

    let mut root = div()
        .w(px(pane_width))
        .px(px(20.0))
        .flex()
        .flex_col()
        .items_end()
        .child(bubble_row)
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(pane_width)),
        AvailableSpace::Definite(px(900.0)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    let bubble = bubble_slot
        .borrow()
        .ok_or_else(|| "bots bubble bounds were not captured".to_string())?;
    let lines = lines_slot.borrow().clone();
    let segments = lines.iter().flatten().copied().collect();
    Ok(MeasuredCase {
        bubble,
        lines,
        segments,
    })
}

struct VerificationSpec<'a> {
    surface: &'a str,
    theme_name: &'a str,
    case_name: &'a str,
    pane_w: f32,
    max_w: f32,
    expect_compact_max_w: Option<f32>,
    expect_wrapped_min_h: Option<f32>,
}

fn verify_case(
    spec: &VerificationSpec<'_>,
    measured: &MeasuredCase,
    failures: &mut Vec<String>,
) {
    let VerificationSpec {
        surface,
        theme_name,
        case_name,
        pane_w,
        max_w,
        expect_compact_max_w,
        expect_wrapped_min_h,
    } = *spec;
    let bubble_w = f32::from(measured.bubble.size.width);
    let bubble_h = f32::from(measured.bubble.size.height);
    let bubble_r = f32::from(measured.bubble.right());
    let bubble_b = f32::from(measured.bubble.bottom());
    let text_r = measured
        .segments
        .iter()
        .map(|b| f32::from(b.right()))
        .fold(0.0_f32, f32::max);
    let text_b = measured
        .segments
        .iter()
        .map(|b| f32::from(b.bottom()))
        .fold(0.0_f32, f32::max);
    let text_w = measured
        .segments
        .iter()
        .map(|b| f32::from(b.size.width))
        .fold(0.0_f32, f32::max);

    println!(
        "MEASURE {surface:6} {theme_name:5} {case_name:16} pane={pane_w:6.1} bubble=({:.1},{:.1},{bubble_w:.1}x{bubble_h:.1}) bubble_r={bubble_r:6.1} bubble_b={bubble_b:5.1} text_w={text_w:6.1} text_r={text_r:6.1} text_b={text_b:5.1}",
        f32::from(measured.bubble.origin.x),
        f32::from(measured.bubble.origin.y),
    );
    if case_name == "mid_mention_att" || case_name == "long_mid_att" {
        for (line_ix, line) in measured.lines.iter().enumerate() {
            let parts: Vec<String> = line
                .iter()
                .enumerate()
                .map(|(seg_ix, b)| {
                    format!(
                        "s{seg_ix}=[{:.1}..{:.1}, y={:.1}..{:.1}, {:.1}x{:.1}]",
                        f32::from(b.origin.x),
                        f32::from(b.right()),
                        f32::from(b.origin.y),
                        f32::from(b.bottom()),
                        f32::from(b.size.width),
                        f32::from(b.size.height),
                    )
                })
                .collect();
            println!("  line {line_ix}: {}", parts.join(" "));
        }
    }

    if measured.segments.is_empty() {
        failures.push(format!(
            "{surface}/{theme_name}/{case_name}@{pane_w}: no segment bounds captured"
        ));
    }
    for (ix, seg) in measured.segments.iter().enumerate() {
        let seg_w = f32::from(seg.size.width);
        let seg_h = f32::from(seg.size.height);
        if seg_w < 18.0 || seg_h < 18.0 {
            failures.push(format!(
                "{surface}/{theme_name}/{case_name}@{pane_w}: segment {ix} collapsed ({seg_w:.1}x{seg_h:.1})"
            ));
        }
        if seg_w < 28.0 && seg_h > 44.0 {
            failures.push(format!(
                "{surface}/{theme_name}/{case_name}@{pane_w}: segment {ix} vertically crushed ({seg_w:.1}x{seg_h:.1})"
            ));
        }
    }
    let mut prev_line_bottom: Option<f32> = None;
    for (line_ix, line) in measured.lines.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let line_top = line
            .iter()
            .map(|b| f32::from(b.origin.y))
            .fold(f32::INFINITY, f32::min);
        let line_bottom = line
            .iter()
            .map(|b| f32::from(b.bottom()))
            .fold(f32::NEG_INFINITY, f32::max);
        if let Some(prev_bottom) = prev_line_bottom
            && prev_bottom > line_top + 0.5
        {
            failures.push(format!(
                "{surface}/{theme_name}/{case_name}@{pane_w}: line {line_ix} overlaps previous line (prev_bottom={prev_bottom:.1} > line_top={line_top:.1})"
            ));
        }
        for pair in line.windows(2) {
            let left_seg = pair[0];
            let right_seg = pair[1];
            let same_visual_row = f32::from(left_seg.origin.y) < f32::from(right_seg.bottom())
                && f32::from(right_seg.origin.y) < f32::from(left_seg.bottom());
            if same_visual_row {
                let gap_x = f32::from(right_seg.origin.x) - f32::from(left_seg.right());
                if gap_x < -0.5 || gap_x > 12.0 {
                    failures.push(format!(
                        "{surface}/{theme_name}/{case_name}@{pane_w}: line {line_ix} abnormal horizontal gap {gap_x:.1}px"
                    ));
                }
            }
        }
        prev_line_bottom = Some(line_bottom);
    }
    if text_r > bubble_r + 0.5 {
        failures.push(format!(
            "{surface}/{theme_name}/{case_name}@{pane_w}: text_r ({text_r:.1}) > bubble_r ({bubble_r:.1})"
        ));
    }
    if text_b > bubble_b + 0.5 {
        failures.push(format!(
            "{surface}/{theme_name}/{case_name}@{pane_w}: text_b ({text_b:.1}) > bubble_b ({bubble_b:.1})"
        ));
    }
    if bubble_w > max_w + 0.5 {
        failures.push(format!(
            "{surface}/{theme_name}/{case_name}@{pane_w}: bubble_w ({bubble_w:.1}) > max_w ({max_w:.1})"
        ));
    }
    if bubble_w > pane_w + 0.5 {
        failures.push(format!(
            "{surface}/{theme_name}/{case_name}@{pane_w}: bubble_w ({bubble_w:.1}) > pane_w ({pane_w:.1})"
        ));
    }
    if let Some(compact_cap) = expect_compact_max_w
        && bubble_w > compact_cap
    {
        failures.push(format!(
            "{surface}/{theme_name}/{case_name}@{pane_w}: short bubble stretched to {bubble_w:.1}px (expected <= {compact_cap:.1}px)"
        ));
    }
    if let Some(min_h) = expect_wrapped_min_h
        && bubble_h < min_h
    {
        failures.push(format!(
            "{surface}/{theme_name}/{case_name}@{pane_w}: long bubble did not wrap (height={bubble_h:.1}px, expected >= {min_h:.1}px)"
        ));
    }
}

fn run_all_checks(window: &mut Window, cx: &mut App) -> Vec<String> {
    let mut failures = Vec::new();
    let cases = [
        ("long_ko", LONG_KO_MENTION, None, Some(80.0)),
        ("short_mention", SHORT_MENTION, Some(220.0), None),
        ("short_plain", SHORT_PLAIN, Some(120.0), None),
        ("long_url", LONG_URL_MENTION, None, Some(80.0)),
        ("mid_mention_att", MID_MENTION_WITH_ATTACHMENT, None, None),
        ("long_mid_att", LONG_MID_MENTION_WITH_ATTACHMENT, None, Some(80.0)),
    ];
    let themes = [
        ("dark", ThemePalette::for_mode(ThemeMode::Dark)),
        ("light", ThemePalette::for_mode(ThemeMode::Light)),
    ];
    let pane_widths = [1440.0_f32, 900.0, 480.0, 360.0];

    for (theme_name, palette) in themes {
        for (case_name, text, compact_cap, wrapped_min_h) in cases {
            for pane_w in pane_widths {
                match measure_thread_user_bubble(window, cx, pane_w, text, palette) {
                    Ok(measured) => verify_case(
                        &VerificationSpec {
                            surface: "thread",
                            theme_name,
                            case_name,
                            pane_w,
                            max_w: UserMessageBubbleStyle::THREAD.max_width_px,
                            expect_compact_max_w: compact_cap,
                            expect_wrapped_min_h: wrapped_min_h,
                        },
                        &measured,
                        &mut failures,
                    ),
                    Err(err) => failures.push(err),
                }
                match measure_bots_user_bubble(window, cx, pane_w, text, palette) {
                    Ok(measured) => verify_case(
                        &VerificationSpec {
                            surface: "bots",
                            theme_name,
                            case_name,
                            pane_w,
                            max_w: UserMessageBubbleStyle::BOTS.max_width_px,
                            expect_compact_max_w: compact_cap,
                            expect_wrapped_min_h: wrapped_min_h,
                        },
                        &measured,
                        &mut failures,
                    ),
                    Err(err) => failures.push(err),
                }
            }
        }
    }
    failures
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| run_all_checks(window, cx)));
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        println!("mention_bubble_layout: all 96 CoreText/Taffy checks passed");
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for failure in &failures {
                            eprintln!("FAIL: {failure}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during layout measurement");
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
    Application::new().run(|cx: &mut App| {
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
