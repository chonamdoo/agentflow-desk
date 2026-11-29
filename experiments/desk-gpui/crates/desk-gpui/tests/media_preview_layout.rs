#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports)]

#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/media_preview.rs"]
mod media_preview;
#[path = "../src/theme.rs"]
mod theme;

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

use crate::media_preview::{
    ChatImageRef, IMAGE_PREVIEW_PANE_WIDTH_PX, INLINE_THUMB_CARD_WIDTH_PX, ImagePreviewGallery,
    ImagePreviewPanelCallbacks, MediaGalleryBoundsObserver, render_chat_image_gallery_observed,
    render_image_preview_panel,
};
use crate::theme::{ThemeMode, ThemePalette};

const THREAD_MAX_W: f32 = 780.0;
const BOTS_MAX_W: f32 = 780.0;

struct MeasuredGallery {
    msg_bounds: Bounds<Pixels>,
    card_bounds: Vec<Bounds<Pixels>>,
}

struct TempFixture {
    dir: PathBuf,
    images: Vec<ChatImageRef>,
}

impl TempFixture {
    fn create() -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "desk-gpui-media-layout-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;

        let specs = [
            ("가상 기준안 (데스크톱)", "shot1-desktop.png", Some((640u32, 400u32))),
            ("모바일 세로 시안", "shot2-mobile.png", Some((240u32, 480u32))),
            ("컴포넌트 정사각 카드", "shot3-square.png", Some((320u32, 320u32))),
            ("상단 헤더 와이드 배너", "shot4-wide.png", Some((720u32, 200u32))),
            ("누락된 시안 폴백 확인", "shot5-missing.png", None),
        ];

        let mut images = Vec::with_capacity(specs.len());
        for (label, filename, dims) in specs {
            let path = dir.join(filename);
            if let Some((w, h)) = dims {
                write_test_png(&path, w, h)?;
            }
            images.push(ChatImageRef {
                label: label.to_string(),
                raw_target: path.to_string_lossy().to_string(),
                path,
            });
        }
        Ok(Self { dir, images })
    }

    fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write_test_png(path: &Path, width: u32, height: u32) -> Result<(), String> {
    let pixels = vec![96u8; (width * height * 4) as usize];
    let mut encoded = Vec::new();
    PngEncoder::new(&mut encoded)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .map_err(|err| err.to_string())?;
    std::fs::write(path, encoded).map_err(|err| err.to_string())
}

fn measure_gallery_in_surface(
    window: &mut Window,
    cx: &mut App,
    pane_width: f32,
    pad_x: f32,
    reading_max_w: f32,
    images: &[ChatImageRef],
    palette: &'static ThemePalette,
) -> Result<MeasuredGallery, String> {
    let msg_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let cards_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));

    let msg_capture = Rc::clone(&msg_slot);
    let cards_capture = Rc::clone(&cards_slot);
    let observer: MediaGalleryBoundsObserver = Rc::new(move |children| {
        cards_capture.borrow_mut().extend(children);
    });

    let gallery = render_chat_image_gallery_observed(
        "layout-test-card",
        0,
        images,
        palette,
        None,
        Some(observer),
    );

    let msg_col = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(gallery);

    let centered = div()
        .w_full()
        .max_w(px(reading_max_w))
        .min_w_0()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *msg_capture.borrow_mut() = Some(first);
            }
        })
        .child(msg_col);

    let mut root = div()
        .w(px(pane_width))
        .px(px(pad_x))
        .flex()
        .justify_center()
        .child(centered)
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(pane_width)),
        AvailableSpace::Definite(px(1200.0)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    let msg_bounds = msg_slot
        .borrow()
        .ok_or_else(|| "message container bounds were not captured".to_string())?;
    let card_bounds = cards_slot.borrow().clone();
    Ok(MeasuredGallery {
        msg_bounds,
        card_bounds,
    })
}

fn measure_right_preview_panel(
    window: &mut Window,
    cx: &mut App,
    images: &[ChatImageRef],
    palette: &'static ThemePalette,
) -> Result<Bounds<Pixels>, String> {
    let gallery = ImagePreviewGallery::new(images.to_vec(), 0)
        .ok_or_else(|| "gallery should be non-empty".to_string())?;
    let panel_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let panel_capture = Rc::clone(&panel_slot);

    let panel = render_image_preview_panel(
        &gallery,
        palette,
        ImagePreviewPanelCallbacks {
            on_prev: Arc::new(|| {}),
            on_next: Arc::new(|| {}),
            on_select: Arc::new(|_| {}),
            on_close: Arc::new(|| {}),
        },
    );

    let mut root = div()
        .w(px(IMAGE_PREVIEW_PANE_WIDTH_PX))
        .h(px(760.0))
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *panel_capture.borrow_mut() = Some(first);
            }
        })
        .child(panel)
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(IMAGE_PREVIEW_PANE_WIDTH_PX)),
        AvailableSpace::Definite(px(760.0)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    panel_slot
        .borrow()
        .ok_or_else(|| "right image preview panel bounds were not captured".to_string())
}

fn run_all_checks(window: &mut Window, cx: &mut App, fixture: &TempFixture) -> Vec<String> {
    let mut failures = Vec::new();
    let themes = [
        ("dark", ThemePalette::for_mode(ThemeMode::Dark)),
        ("light", ThemePalette::for_mode(ThemeMode::Light)),
    ];
    let surfaces = [
        ("thread", 24.0_f32, THREAD_MAX_W),
        ("bots", 20.0_f32, BOTS_MAX_W),
    ];
    let pane_widths = [1440.0_f32, 900.0, 480.0];

    for (theme_name, palette) in themes {
        for (surface, pad_x, reading_max_w) in surfaces {
            for pane_w in pane_widths {
                let measured = match measure_gallery_in_surface(
                    window,
                    cx,
                    pane_w,
                    pad_x,
                    reading_max_w,
                    &fixture.images,
                    palette,
                ) {
                    Ok(m) => m,
                    Err(err) => {
                        failures.push(format!("{surface}/{theme_name}@{pane_w}: {err}"));
                        continue;
                    }
                };

                let msg_l = f32::from(measured.msg_bounds.left());
                let msg_r = f32::from(measured.msg_bounds.right());
                let msg_w = f32::from(measured.msg_bounds.size.width);
                let msg_h = f32::from(measured.msg_bounds.size.height);

                let max_card_r = measured
                    .card_bounds
                    .iter()
                    .map(|b| f32::from(b.right()))
                    .fold(0.0_f32, f32::max);
                let max_card_w = measured
                    .card_bounds
                    .iter()
                    .map(|b| f32::from(b.size.width))
                    .fold(0.0_f32, f32::max);
                let mut distinct_rows: Vec<i32> = measured
                    .card_bounds
                    .iter()
                    .map(|b| (f32::from(b.top()) / 4.0).round() as i32)
                    .collect();
                distinct_rows.sort_unstable();
                distinct_rows.dedup();

                println!(
                    "GALLERY {surface:6} {theme_name:5} pane={pane_w:6.1} msg_w={msg_w:5.1} msg_h={msg_h:5.1} msg_r={msg_r:6.1} max_card_w={max_card_w:5.1} max_card_r={max_card_r:6.1} rows={}",
                    distinct_rows.len()
                );

                if measured.card_bounds.len() != fixture.images.len() {
                    failures.push(format!(
                        "{surface}/{theme_name}@{pane_w}: expected {} cards, got {}",
                        fixture.images.len(),
                        measured.card_bounds.len()
                    ));
                }
                if msg_w > pane_w + 0.5 {
                    failures.push(format!(
                        "{surface}/{theme_name}@{pane_w}: msg_w ({msg_w:.1}) > pane_w ({pane_w:.1})"
                    ));
                }
                if msg_r > pane_w + 0.5 {
                    failures.push(format!(
                        "{surface}/{theme_name}@{pane_w}: msg_r ({msg_r:.1}) > pane_w ({pane_w:.1})"
                    ));
                }
                if distinct_rows.len() < 2 {
                    failures.push(format!(
                        "{surface}/{theme_name}@{pane_w}: 5 cards failed to wrap into multiple rows (rows={})",
                        distinct_rows.len()
                    ));
                }
                if pane_w <= 480.0 && distinct_rows.len() < 3 {
                    failures.push(format!(
                        "{surface}/{theme_name}@{pane_w}: at 480px, 5 cards should wrap to >= 3 rows (got {})",
                        distinct_rows.len()
                    ));
                }
                for (ix, card) in measured.card_bounds.iter().enumerate() {
                    let cl = f32::from(card.left());
                    let cr = f32::from(card.right());
                    let cw = f32::from(card.size.width);
                    let ch = f32::from(card.size.height);
                    if cl < msg_l - 0.5 || cr > msg_r + 0.5 || cr > pane_w + 0.5 {
                        failures.push(format!(
                            "{surface}/{theme_name}@{pane_w}: card {ix} overflowed horizontal bounds (left={cl:.1}, right={cr:.1}, msg=[{msg_l:.1}, {msg_r:.1}])"
                        ));
                    }
                    if !(80.0..=INLINE_THUMB_CARD_WIDTH_PX + 1.0).contains(&cw) {
                        failures.push(format!(
                            "{surface}/{theme_name}@{pane_w}: card {ix} unexpected width {cw:.1}"
                        ));
                    }
                    if ch < 40.0 {
                        failures.push(format!(
                            "{surface}/{theme_name}@{pane_w}: card {ix} collapsed height {ch:.1}"
                        ));
                    }
                }
            }
        }

        match measure_right_preview_panel(window, cx, &fixture.images, palette) {
            Ok(bounds) => {
                let pw = f32::from(bounds.size.width);
                let ph = f32::from(bounds.size.height);
                println!("PANEL   right  {theme_name:5} panel_w={pw:5.1} panel_h={ph:5.1}");
                if (pw - IMAGE_PREVIEW_PANE_WIDTH_PX).abs() > 1.0 || (ph - 760.0).abs() > 1.0 {
                    failures.push(format!(
                        "right_panel/{theme_name}: unexpected bounds {pw:.1}x{ph:.1}"
                    ));
                }
            }
            Err(err) => failures.push(format!("right_panel/{theme_name}: {err}")),
        }
    }

    failures
}

struct ProbeRoot {
    fixture: TempFixture,
}

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let fixture_dir = self.fixture.dir.clone();
        let fixture_images = self.fixture.images.clone();
        canvas(
            move |_bounds, window, cx| {
                let fixture = TempFixture {
                    dir: fixture_dir,
                    images: fixture_images,
                };
                let outcome =
                    catch_unwind(AssertUnwindSafe(|| run_all_checks(window, cx, &fixture)));
                fixture.cleanup();
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        println!("media_preview_layout: all 14 CoreText/Taffy checks passed");
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for failure in &failures {
                            eprintln!("FAIL: {failure}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during media preview layout measurement");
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
    let fixture = match TempFixture::create() {
        Ok(f) => f,
        Err(err) => {
            eprintln!("FAIL: could not create temp PNG fixture: {err}");
            std::process::exit(1);
        }
    };

    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| ProbeRoot { fixture }),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
