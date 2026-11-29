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
#[path = "../src/media_preview.rs"]
mod media_preview;
#[path = "../src/selectable_text.rs"]
mod selectable_text;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, FontWeight, InteractiveElement,
    IntoElement, ListAlignment, ListOffset, ListState, ParentElement, Pixels, Render, ScrollHandle,
    Styled, StyledText, Window, WindowBounds, WindowOptions, canvas, div, list, point, px, rgb,
    rgba, size,
};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

use crate::media_preview::{
    ChatImageRef, MediaGalleryBoundsObserver, render_chat_image_gallery_observed,
};
use crate::selectable_text::{ChatTextSelection, SelectableText, make_block_id, render_copy_chip};
use crate::theme::{MONO_FONT_FAMILY, ThemeMode, ThemePalette, radius, spacing};
use crate::ui_components::render_centered_block_scroll_viewport;

const READING_MAX_W: f32 = 780.0;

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
            "desk-gpui-scroll-reach-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;

        let specs = [
            ("가상 기준안 (데스크톱)", "shot1-desktop.png", (640u32, 400u32)),
            ("모바일 세로 시안", "shot2-mobile.png", (240u32, 480u32)),
            ("컴포넌트 정사각 카드", "shot3-square.png", (320u32, 320u32)),
            ("상단 헤더 와이드 배너", "shot4-wide.png", (720u32, 200u32)),
            ("하단 다크 테마 캡처", "shot5-dark.png", (640u32, 360u32)),
        ];

        let mut images = Vec::with_capacity(specs.len());
        for (label, filename, (w, h)) in specs {
            let path = dir.join(filename);
            write_test_png(&path, w, h)?;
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
    let pixels = vec![108u8; (width * height * 4) as usize];
    let mut encoded = Vec::new();
    PngEncoder::new(&mut encoded)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .map_err(|err| err.to_string())?;
    std::fs::write(path, encoded).map_err(|err| err.to_string())
}

fn long_korean_paragraphs() -> Vec<String> {
    let base = [
        "1. 현재 딥 드릴 분석 결과: 멀티 에이전트 기반 디자인 고도화 흐름에서는 초안 생성 봇과 비평·검증 봇의 역할을 엄격히 분리하고, 각 단계의 산출물을 파일 경로와 시각 캡처로 고정해 누적 오차를 줄이는 것이 핵심입니다.",
        "2. 레이아웃 및 타이포그래피 계층 점검: 데스크톱 1440px, 중간 1100px, 협소 640px 뷰포트에서 본문 읽기 폭을 780px로 제한하되 내부 카드와 이미지 스트립, 코드 블록, 푸터 영역이 부모 스크롤 컨테이너의 측정 높이와 일치해야 합니다.",
        "3. 디자인 토큰 단일 진실 공급원(SSOT): 표면 색상(bg, sunk, s1, s2, s3), 텍스트 계층(fg, fg2, fg3, fg4), 테두리(line, line2), 상태 배지, 채팅 하단 여백(CHAT_TAIL_BREATHING_PX)을 모두 테마 모듈에서 참조해 다크·라이트 테마 전환 시 대비가 무너지지 않게 유지합니다.",
        "4. 실측 검증 체크리스트: 각 시안 스크린샷 5장을 인라인 갤러리로 첨부했을 때 1440px와 1100px에서는 2행으로, 640px에서는 3행으로 줄바꿈되어야 하며 스크롤을 최하단까지 내렸을 때 마지막 이미지 카드와 복사 버튼·타임스탬프 푸터가 컴포저 뒤에 가려지지 않고 완전히 노출되어야 합니다.",
        "5. 실행 및 회귀 방지 계획: 기존 멘션 말풍선 줄바꿈, 우측 미디어 미리보기 패널, 모달 스크롤 뷰포트 계약을 그대로 보존하면서 대화 본문과 룸 피드 및 스레드 목록의 스크롤 도달성을 자동 테스트로 고정합니다.",
    ];
    let mut out = Vec::new();
    for round in 0..5 {
        for (ix, para) in base.iter().enumerate() {
            out.push(format!("[섹션 {}-{}] {}", round + 1, ix + 1, para));
        }
    }
    out
}

#[derive(Default)]
struct ScrollMeasured {
    viewport: Option<Bounds<Pixels>>,
    body_col: Option<Bounds<Pixels>>,
    feed_inner: Option<Bounds<Pixels>>,
    bubble: Option<Bounds<Pixels>>,
    cards: Vec<Bounds<Pixels>>,
    footer: Option<Bounds<Pixels>>,
    max_offset: gpui::Size<Pixels>,
    offset_after: gpui::Point<Pixels>,
}

fn render_bots_runs_pass(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    palette: &'static ThemePalette,
    images: &[ChatImageRef],
    scroll_handle: &ScrollHandle,
) -> ScrollMeasured {
    let selection = ChatTextSelection::shared();
    let focus_handle = cx.focus_handle();
    let paragraphs = long_korean_paragraphs();

    let viewport_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let feed_inner_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let bubble_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let cards_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let footer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));

    let cards_cap = Rc::clone(&cards_slot);
    let observer: MediaGalleryBoundsObserver = Rc::new(move |children| {
        cards_cap.borrow_mut().extend(children);
    });

    let mut prose_container = div().w_full().min_w_0().flex().flex_col().gap(px(8.0));
    for (b_ix, para) in paragraphs.iter().enumerate() {
        prose_container = prose_container.child(div().w_full().min_w_0().child(
            SelectableText::new(
                make_block_id(1, 1, b_ix),
                StyledText::new(para.clone()),
                selection.clone(),
                focus_handle.clone(),
                palette.mode,
            ),
        ));
    }

    let footer = div()
        .flex_shrink_0()
        .pt(px(2.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(render_copy_chip(
            ("bots-copy", 1usize),
            false,
            palette,
            |_, _| {},
        ))
        .child(
            div()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(10.0))
                .text_color(rgb(palette.fg4))
                .child("오전 12:25"),
        );

    let footer_cap = Rc::clone(&footer_slot);
    let footer_wrap = div()
        .w_full()
        .flex_shrink_0()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *footer_cap.borrow_mut() = Some(first);
            }
        })
        .child(footer);

    let body = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("딥 드릴"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .max_w_full()
                .text_size(px(13.5))
                .line_height(px(22.0))
                .text_color(rgb(palette.fg))
                .child(prose_container),
        )
        .child(render_chat_image_gallery_observed(
            "bots-assistant-img-card",
            1,
            images,
            palette,
            None,
            Some(observer),
        ))
        .child(footer_wrap);

    let assistant_bubble = div()
        .id(("bots-chat-msg", 1usize))
        .relative()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .max_w_full()
        .px(px(16.0))
        .py(px(13.0))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .child(body);

    let bubble_cap = Rc::clone(&bubble_slot);
    let feed_inner = div()
        .w_full()
        .max_w(px(READING_MAX_W))
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .on_children_prepainted(move |children, _, _| {
            if let Some(last) = children.last().copied() {
                *bubble_cap.borrow_mut() = Some(last);
            }
        })
        .child(
            div()
                .id(("bots-chat-msg", 0usize))
                .flex_shrink_0()
                .w_full()
                .h(px(64.0))
                .bg(rgb(palette.s2))
                .child("사용자 질문"),
        )
        .child(assistant_bubble);

    let feed_inner_cap = Rc::clone(&feed_inner_slot);
    let feed_inner_observed = div()
        .w_full()
        .max_w(px(READING_MAX_W))
        .min_w_0()
        .flex_shrink_0()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *feed_inner_cap.borrow_mut() = Some(first);
            }
        })
        .child(feed_inner);

    let feed = render_centered_block_scroll_viewport(
        "bots-runs-scroll",
        scroll_handle,
        24.0,
        spacing::CHAT_TAIL_BREATHING_PX,
        spacing::CHAT_TAIL_BREATHING_PX,
        feed_inner_observed,
    );

    let header = div().flex_shrink_0().w_full().h(px(36.0)).child("대화");

    let viewport_cap = Rc::clone(&viewport_slot);
    let section = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_children_prepainted(move |children, _, _| {
            if let Some(last) = children.last().copied() {
                *viewport_cap.borrow_mut() = Some(last);
            }
        })
        .child(header)
        .child(feed);

    let mut root = div()
        .w(px(win_w))
        .h(px(win_h))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(div().flex_shrink_0().w_full().h(px(60.0)).child("hero"))
        .child(div().flex_shrink_0().w_full().h(px(38.0)).child("safety"))
        .child(section)
        .child(div().flex_shrink_0().w_full().h(px(140.0)).child("composer"))
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(win_w)),
        AvailableSpace::Definite(px(win_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    ScrollMeasured {
        viewport: *viewport_slot.borrow(),
        body_col: scroll_handle.bounds_for_item(0),
        feed_inner: *feed_inner_slot.borrow(),
        bubble: *bubble_slot.borrow(),
        cards: cards_slot.borrow().clone(),
        footer: *footer_slot.borrow(),
        max_offset: scroll_handle.max_offset(),
        offset_after: scroll_handle.offset(),
    }
}

fn render_room_feed_pass(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    palette: &'static ThemePalette,
    images: &[ChatImageRef],
    scroll_handle: &ScrollHandle,
) -> ScrollMeasured {
    let paragraphs = long_korean_paragraphs();
    let viewport_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let feed_inner_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let bubble_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let cards_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let footer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));

    let cards_cap = Rc::clone(&cards_slot);
    let observer: MediaGalleryBoundsObserver = Rc::new(move |children| {
        cards_cap.borrow_mut().extend(children);
    });

    let full_text = paragraphs.join("\n\n");
    let footer_cap = Rc::clone(&footer_slot);
    let footer_wrap = div()
        .w_full()
        .flex_shrink_0()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *footer_cap.borrow_mut() = Some(first);
            }
        })
        .child(div().h(px(18.0)).child("룸 푸터"));

    let room_card = div()
        .id(("room-msg", 1usize))
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(13.0))
                .line_height(px(19.0))
                .text_color(rgb(palette.fg))
                .child(StyledText::new(full_text)),
        )
        .child(render_chat_image_gallery_observed(
            "bots-room-img-card",
            1,
            images,
            palette,
            None,
            Some(observer),
        ))
        .child(footer_wrap);

    let bubble_cap = Rc::clone(&bubble_slot);
    let feed_inner = div()
        .w_full()
        .max_w(px(READING_MAX_W))
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .on_children_prepainted(move |children, _, _| {
            if let Some(last) = children.last().copied() {
                *bubble_cap.borrow_mut() = Some(last);
            }
        })
        .child(div().flex_shrink_0().w_full().h(px(64.0)).child("룸 질문"))
        .child(room_card);

    let feed_inner_cap = Rc::clone(&feed_inner_slot);
    let feed_inner_observed = div()
        .w_full()
        .max_w(px(READING_MAX_W))
        .min_w_0()
        .flex_shrink_0()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *feed_inner_cap.borrow_mut() = Some(first);
            }
        })
        .child(feed_inner);

    let feed = render_centered_block_scroll_viewport(
        "room-feed-scroll",
        scroll_handle,
        24.0,
        18.0,
        spacing::CHAT_TAIL_BREATHING_PX,
        feed_inner_observed,
    );

    let viewport_cap = Rc::clone(&viewport_slot);
    let mut root = div()
        .w(px(win_w))
        .h(px(win_h))
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_children_prepainted(move |children, _, _| {
            if let Some(mid) = children.get(1).copied() {
                *viewport_cap.borrow_mut() = Some(mid);
            }
        })
        .child(div().flex_shrink_0().w_full().h(px(60.0)).child("room-header"))
        .child(feed)
        .child(div().flex_shrink_0().w_full().h(px(140.0)).child("room-composer"))
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(win_w)),
        AvailableSpace::Definite(px(win_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    ScrollMeasured {
        viewport: *viewport_slot.borrow(),
        body_col: scroll_handle.bounds_for_item(0),
        feed_inner: *feed_inner_slot.borrow(),
        bubble: *bubble_slot.borrow(),
        cards: cards_slot.borrow().clone(),
        footer: *footer_slot.borrow(),
        max_offset: scroll_handle.max_offset(),
        offset_after: scroll_handle.offset(),
    }
}

struct ThreadMeasured {
    viewport: Bounds<Pixels>,
    cards: Vec<Bounds<Pixels>>,
    footer: Option<Bounds<Pixels>>,
    max_offset: f32,
}

fn render_thread_list_pass(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    palette: &'static ThemePalette,
    images: &[ChatImageRef],
    list_state: &ListState,
) -> ThreadMeasured {
    let selection = ChatTextSelection::shared();
    let focus_handle = cx.focus_handle();
    let paragraphs = long_korean_paragraphs();
    let images_vec = images.to_vec();

    let viewport_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let cards_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let footer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));

    let cards_cap = Rc::clone(&cards_slot);
    let footer_cap = Rc::clone(&footer_slot);

    let list_el = list(list_state.clone(), move |ix, _window, _cx| {
        if ix == 0 {
            return div()
                .w_full()
                .px_6()
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(READING_MAX_W))
                        .min_w_0()
                        .h(px(64.0))
                        .child("질문"),
                )
                .into_any_element();
        }
        let cards_cap_inner = Rc::clone(&cards_cap);
        let observer: MediaGalleryBoundsObserver = Rc::new(move |children| {
            let mut slot = cards_cap_inner.borrow_mut();
            slot.clear();
            slot.extend(children);
        });
        let footer_cap_inner = Rc::clone(&footer_cap);
        let mut content = div()
            .w_full()
            .min_w_0()
            .max_w_full()
            .flex()
            .flex_col()
            .gap_3();
        for (b_ix, para) in paragraphs.iter().enumerate() {
            content = content.child(
                div()
                    .w_full()
                    .min_w_0()
                    .max_w_full()
                    .text_size(px(14.0))
                    .line_height(px(24.0))
                    .text_color(rgb(palette.fg))
                    .child(SelectableText::new(
                        make_block_id(1, 1, b_ix),
                        StyledText::new(para.clone()),
                        selection.clone(),
                        focus_handle.clone(),
                        palette.mode,
                    )),
            );
        }
        content = content.child(render_chat_image_gallery_observed(
            "thread-assistant-img-card",
            1,
            &images_vec,
            palette,
            None,
            Some(observer),
        ));
        let footer = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(render_copy_chip(
                ("thread-copy", 1usize),
                false,
                palette,
                |_, _| {},
            ))
            .child(
                div()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(10.5))
                    .text_color(rgb(palette.fg4))
                    .child("오전 12:25"),
            );
        content = content.child(
            div()
                .w_full()
                .flex_shrink_0()
                .on_children_prepainted(move |children, _, _| {
                    if let Some(first) = children.first().copied() {
                        *footer_cap_inner.borrow_mut() = Some(first);
                    }
                })
                .child(footer),
        );

        let row_el = div()
            .w_full()
            .px_6()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(READING_MAX_W))
                    .min_w_0()
                    .child(
                        div()
                            .id(("thread-assistant", 1usize))
                            .w_full()
                            .min_w_0()
                            .max_w_full()
                            .py_2p5()
                            .child(content),
                    ),
            );
        div()
            .w_full()
            .pb(px(spacing::CHAT_TAIL_BREATHING_PX))
            .child(row_el)
            .into_any_element()
    })
    .size_full()
    .pt_4()
    .pb(px(spacing::CHAT_TAIL_BREATHING_PX));

    let vp_cap = Rc::clone(&viewport_slot);
    let mut root = div()
        .w(px(win_w))
        .h(px(win_h))
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_children_prepainted(move |children, _, _| {
            if let Some(mid) = children.get(1).copied() {
                *vp_cap.borrow_mut() = Some(mid);
            }
        })
        .child(div().flex_shrink_0().w_full().h(px(56.0)).child("thread-header"))
        .child(div().flex_1().w_full().min_h_0().child(list_el))
        .child(div().flex_shrink_0().w_full().h(px(140.0)).child("thread-composer"))
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(win_w)),
        AvailableSpace::Definite(px(win_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);
    let max_y = f32::from(list_state.max_offset_for_scrollbar().height);
    ThreadMeasured {
        viewport: viewport_slot.borrow().expect("thread viewport"),
        cards: cards_slot.borrow().clone(),
        footer: *footer_slot.borrow(),
        max_offset: max_y,
    }
}

struct SurfaceCheckSpec<'a> {
    label: &'a str,
    theme_name: &'a str,
    win_w: f32,
    win_h: f32,
    expected_top_pad: f32,
    expected_bottom_pad: f32,
}

fn verify_scroll_surface(
    spec: &SurfaceCheckSpec<'_>,
    p1: &ScrollMeasured,
    p2: &ScrollMeasured,
    failures: &mut Vec<String>,
) {
    let SurfaceCheckSpec {
        label,
        theme_name,
        win_w,
        win_h,
        expected_top_pad,
        expected_bottom_pad,
    } = *spec;
    let vp = p2.viewport.expect("viewport");
    let bc = p2.body_col.expect("body_col");
    let fi = p2.feed_inner.expect("feed_inner");
    let bub = p2.bubble.expect("bubble");
    let ftr = p2.footer.expect("footer");

    let max_off = f32::from(p1.max_offset.height);
    let bc_h = f32::from(bc.size.height);
    let fi_h = f32::from(fi.size.height);
    let bub_r = f32::from(bub.right());
    let ftr_b = f32::from(ftr.bottom());
    let vp_b = f32::from(vp.bottom());
    let content_span = ftr_b - f32::from(fi.top());
    let max_card_b = p2
        .cards
        .iter()
        .map(|b| f32::from(b.bottom()))
        .fold(f32::NEG_INFINITY, f32::max);
    let max_card_r = p2
        .cards
        .iter()
        .map(|b| f32::from(b.right()))
        .fold(f32::NEG_INFINITY, f32::max);

    let bc_p1 = p1.body_col.expect("body_col p1");
    let fi_p1 = p1.feed_inner.expect("feed_inner p1");
    let top_pad = f32::from(fi_p1.top()) - f32::from(bc_p1.top());
    let bottom_pad = f32::from(bc_p1.bottom()) - f32::from(fi_p1.bottom());
    let left_margin = f32::from(fi.left()) - f32::from(vp.left());
    let right_margin = f32::from(vp.right()) - f32::from(fi.right());

    let mut rows: Vec<i32> = p2
        .cards
        .iter()
        .map(|b| (f32::from(b.top()) / 4.0).round() as i32)
        .collect();
    rows.sort_unstable();
    rows.dedup();

    println!(
        "{label:4} {theme_name:5} {win_w:6.1}x{win_h:5.1} | max_off={max_off:6.1} | body_col_h={bc_h:6.1} feed_inner_h={fi_h:6.1} span={content_span:6.1} | card_b={max_card_b:5.1} footer_b={ftr_b:5.1} vp_b={vp_b:5.1} | pad=({top_pad:.1},{bottom_pad:.1}) rows={}",
        rows.len()
    );

    if max_off <= 0.0 {
        failures.push(format!("{label}/{theme_name}@{win_w}x{win_h}: max_offset <= 0"));
    }
    if p2.cards.len() != 5 {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: expected 5 gallery cards, got {}",
            p2.cards.len()
        ));
    }
    if bc_h + 0.5 < content_span {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: body_col_h ({bc_h:.1}) < content_span ({content_span:.1})"
        ));
    }
    if fi_h + 0.5 < content_span {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: feed_inner_h ({fi_h:.1}) < content_span ({content_span:.1})"
        ));
    }
    if max_card_b > vp_b + 0.5 {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: last gallery card bottom ({max_card_b:.1}) > viewport bottom ({vp_b:.1})"
        ));
    }
    if ftr_b > vp_b + 0.5 {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: footer bottom ({ftr_b:.1}) > viewport bottom ({vp_b:.1})"
        ));
    }
    if vp_b - ftr_b < spacing::CHAT_TAIL_BREATHING_PX - 1.5 {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: tail clearance ({:.1}) < CHAT_TAIL_BREATHING_PX ({:.1})",
            vp_b - ftr_b,
            spacing::CHAT_TAIL_BREATHING_PX
        ));
    }
    if max_card_r > bub_r + 0.5 {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: gallery card right ({max_card_r:.1}) > bubble right ({bub_r:.1})"
        ));
    }
    if (top_pad - expected_top_pad).abs() > 1.5 || (bottom_pad - expected_bottom_pad).abs() > 1.5 {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: pad=({top_pad:.1},{bottom_pad:.1}) != expected ({expected_top_pad:.1},{expected_bottom_pad:.1})"
        ));
    }
    if (left_margin - right_margin).abs() > 1.5 {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: horizontal centering off (left={left_margin:.1}, right={right_margin:.1})"
        ));
    }
    let min_rows = if win_w <= 640.0 { 3 } else { 2 };
    if rows.len() < min_rows {
        failures.push(format!(
            "{label}/{theme_name}@{win_w}x{win_h}: expected >= {min_rows} gallery rows, got {}",
            rows.len()
        ));
    }
}

fn run_all_checks(window: &mut Window, cx: &mut App, fixture: &TempFixture) -> Vec<String> {
    let mut failures = Vec::new();
    let themes = [
        ("dark", ThemePalette::for_mode(ThemeMode::Dark)),
        ("light", ThemePalette::for_mode(ThemeMode::Light)),
    ];
    let windows = [(1440.0_f32, 900.0_f32), (1100.0, 720.0), (640.0, 700.0)];

    for (theme_name, palette) in themes {
        for (win_w, win_h) in windows {
            let bots_scroll = ScrollHandle::new();
            let bp1 = render_bots_runs_pass(
                window,
                cx,
                win_w,
                win_h,
                palette,
                &fixture.images,
                &bots_scroll,
            );
            let max_y = bots_scroll.max_offset().height;
            bots_scroll.set_offset(point(px(0.0), -max_y));
            let bp2 = render_bots_runs_pass(
                window,
                cx,
                win_w,
                win_h,
                palette,
                &fixture.images,
                &bots_scroll,
            );
            verify_scroll_surface(
                &SurfaceCheckSpec {
                    label: "BOTS",
                    theme_name,
                    win_w,
                    win_h,
                    expected_top_pad: spacing::CHAT_TAIL_BREATHING_PX,
                    expected_bottom_pad: spacing::CHAT_TAIL_BREATHING_PX,
                },
                &bp1,
                &bp2,
                &mut failures,
            );

            let room_scroll = ScrollHandle::new();
            let rp1 = render_room_feed_pass(
                window,
                cx,
                win_w,
                win_h,
                palette,
                &fixture.images,
                &room_scroll,
            );
            let r_max = room_scroll.max_offset().height;
            room_scroll.set_offset(point(px(0.0), -r_max));
            let rp2 = render_room_feed_pass(
                window,
                cx,
                win_w,
                win_h,
                palette,
                &fixture.images,
                &room_scroll,
            );
            verify_scroll_surface(
                &SurfaceCheckSpec {
                    label: "ROOM",
                    theme_name,
                    win_w,
                    win_h,
                    expected_top_pad: 18.0,
                    expected_bottom_pad: spacing::CHAT_TAIL_BREATHING_PX,
                },
                &rp1,
                &rp2,
                &mut failures,
            );

            let list_state = ListState::new(2, ListAlignment::Bottom, px(400.0));
            list_state.reset(2);
            list_state.scroll_to(ListOffset {
                item_ix: 2,
                offset_in_item: px(0.0),
            });
            let tp1 = render_thread_list_pass(
                window,
                cx,
                win_w,
                win_h,
                palette,
                &fixture.images,
                &list_state,
            );
            let tmax = tp1.max_offset;
            list_state.set_offset_from_scrollbar(point(px(0.0), px(-tmax)));
            let tp2 = render_thread_list_pass(
                window,
                cx,
                win_w,
                win_h,
                palette,
                &fixture.images,
                &list_state,
            );
            let tvp_b = f32::from(tp2.viewport.bottom());
            let t_card_b = tp2
                .cards
                .iter()
                .map(|b| f32::from(b.bottom()))
                .fold(f32::NEG_INFINITY, f32::max);
            let tftr_b = tp2
                .footer
                .map(|b| f32::from(b.bottom()))
                .unwrap_or(f32::INFINITY);
            println!(
                "THRD {theme_name:5} {win_w:6.1}x{win_h:5.1} | max_off={tmax:6.1} | cards={} card_b={t_card_b:5.1} footer_b={tftr_b:5.1} vp_b={tvp_b:5.1}",
                tp2.cards.len()
            );
            if tmax <= 0.0 {
                failures.push(format!("THRD/{theme_name}@{win_w}x{win_h}: max_offset <= 0"));
            }
            if tp2.cards.len() != 5 {
                failures.push(format!(
                    "THRD/{theme_name}@{win_w}x{win_h}: expected 5 cards, got {}",
                    tp2.cards.len()
                ));
            }
            if t_card_b > tvp_b + 0.5 {
                failures.push(format!(
                    "THRD/{theme_name}@{win_w}x{win_h}: card bottom ({t_card_b:.1}) > vp bottom ({tvp_b:.1})"
                ));
            }
            if tftr_b > tvp_b + 0.5 {
                failures.push(format!(
                    "THRD/{theme_name}@{win_w}x{win_h}: footer bottom ({tftr_b:.1}) > vp bottom ({tvp_b:.1})"
                ));
            }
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
                        println!("chat_scroll_reachability: all 18 CoreText/Taffy checks passed");
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for failure in &failures {
                            eprintln!("FAIL: {failure}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during chat scroll reachability test");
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
