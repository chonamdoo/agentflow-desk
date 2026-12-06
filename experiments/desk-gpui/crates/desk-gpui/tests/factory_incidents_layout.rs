#![forbid(unsafe_code)]

#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/factory_incidents_pane.rs"]
mod factory_incidents_pane;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use desk_protocol::{
    DeskClient, DeskConfig, FactoryAutonomyMode, FactoryItemRecord, FactoryLoopRecord,
    FactoryProjectState, FactoryScorecard, IncidentRecordEntry, IncidentsStoreResponse,
    KillSwitchResponse, ScorecardParticipantRow,
};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, EntityInputHandler,
    IntoElement, ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions,
    canvas, div, point, px, size,
};
use serde_json::json;
use tokio::runtime::Runtime;

use crate::factory_incidents_pane::{
    FactoryErrorKind, FactoryIncidentsPane, FactoryIncidentsTab, VISION_STARTER_TEMPLATE,
    analyze_vision_markdown, format_factory_error,
};
use crate::theme::{StatusTone, ThemeMode, ThemePalette};
use crate::ui_components::factory_stop::{
    FactoryCommand, FactoryRequest, FactoryStopControl, StopState,
};

fn px_f(v: Pixels) -> f32 {
    f32::from(v)
}

fn rects_intersect(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

fn check_vertical_crush(label: &str, bounds: Bounds<Pixels>, failures: &mut Vec<String>) {
    let w = px_f(bounds.size.width);
    let h = px_f(bounds.size.height);
    if w < 28.0 && h > 44.0 {
        failures.push(format!(
            "{label}: vertical crush detected w={w:.1} (<28.0) h={h:.1} (>44.0)"
        ));
    }
}

fn check_heading_or_button(
    label: &str,
    bounds: Bounds<Pixels>,
    min_w: f32,
    max_h: f32,
    max_width: f32,
    failures: &mut Vec<String>,
) {
    let w = px_f(bounds.size.width);
    let h = px_f(bounds.size.height);
    check_vertical_crush(label, bounds, failures);
    check_horizontal_bounds(label, bounds, max_width, failures);
    if w < min_w {
        failures.push(format!("{label}: width too narrow w={w:.1} (<{min_w:.1})"));
    }
    if h > max_h {
        failures.push(format!(
            "{label}: unexpected wrapping/height h={h:.1} (>{max_h:.1})"
        ));
    }
}

fn check_horizontal_bounds(
    label: &str,
    bounds: Bounds<Pixels>,
    max_width: f32,
    failures: &mut Vec<String>,
) {
    let left = px_f(bounds.left());
    let right = px_f(bounds.right());
    if left < -0.5 || right > max_width + 0.5 {
        failures.push(format!(
            "{label}: horizontal overflow left={left:.1} right={right:.1} max={max_width:.1}"
        ));
    }
}

fn check_symmetric_padding(
    label: &str,
    outer: Bounds<Pixels>,
    children: &[Bounds<Pixels>],
    failures: &mut Vec<String>,
) {
    if let (Some(min_top), Some(max_bottom)) = (
        children.iter().map(|b| px_f(b.top())).reduce(f32::min),
        children.iter().map(|b| px_f(b.bottom())).reduce(f32::max),
    ) {
        let top_pad = min_top - px_f(outer.top());
        let bottom_pad = px_f(outer.bottom()) - max_bottom;
        if (top_pad - bottom_pad).abs() > 1.5 {
            failures.push(format!(
                "{label}: asymmetric vertical padding top={top_pad:.2} bottom={bottom_pad:.2}"
            ));
        }
    }
}

fn measure_div_children(
    element: AnyElement,
    width: f32,
    height: AvailableSpace,
    window: &mut Window,
    cx: &mut App,
) -> (Bounds<Pixels>, Vec<Bounds<Pixels>>) {
    let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let outer_cap = Rc::clone(&outer_slot);
    let children_cap = Rc::clone(&children_slot);

    let mut root = div()
        .w(px(width))
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *outer_cap.borrow_mut() = Some(first);
            }
            children_cap.borrow_mut().extend(children);
        })
        .child(element)
        .into_any_element();

    root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(AvailableSpace::Definite(px(width)), height),
        window,
        cx,
    );

    let outer = outer_slot
        .borrow()
        .expect("outer bounds should be captured");
    let children = children_slot.borrow().clone();
    (outer, children)
}

fn measure_pane_entity(
    pane: &gpui::Entity<FactoryIncidentsPane>,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    let (outer, _) = measure_div_children(
        div()
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .child(pane.clone())
            .into_any_element(),
        width,
        AvailableSpace::Definite(px(height)),
        window,
        cx,
    );
    outer
}

fn measure_direct_children(
    container: gpui::Div,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> (Bounds<Pixels>, Vec<Bounds<Pixels>>) {
    let direct_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let direct_cap = Rc::clone(&direct_slot);
    let observed = container.on_children_prepainted(move |children, _, _| {
        *direct_cap.borrow_mut() = children;
    });
    let (outer, _) = measure_div_children(
        observed.into_any_element(),
        width,
        AvailableSpace::MinContent,
        window,
        cx,
    );
    let children = direct_slot.borrow().clone();
    (outer, children)
}

fn run_autonomy_http_wiring_checks(
    rt: &Arc<Runtime>,
    factory_stop: &gpui::Entity<FactoryStopControl>,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
    let addr = listener.local_addr().expect("listener addr");
    let (put_tx, put_rx) = mpsc::channel::<(String, serde_json::Value)>();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                continue;
            }
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((name, val)) = line.split_once(':')
                    && name.trim().eq_ignore_ascii_case("content-length")
                {
                    content_len = val.trim().parse::<usize>().unwrap_or(0);
                }
            }
            let mut body_bytes = vec![0u8; content_len];
            if content_len > 0 {
                let _ = reader.read_exact(&mut body_bytes);
            }
            if method == "PUT" && path.ends_with("/autonomy") {
                let parsed = serde_json::from_slice::<serde_json::Value>(&body_bytes)
                    .unwrap_or(serde_json::Value::Null);
                let _ = put_tx.send((path.clone(), parsed));
            }
            let resp_body = if path.ends_with("/autonomy") {
                r#"{"projectId":"p1","state":"idle","loop":{},"updatedAt":"2026-12-06T00:00:00Z"}"#
            } else if path.ends_with("/incidents") {
                r#"{"incidents":[],"drafts":{}}"#
            } else {
                r#"{}"#
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let mut stream = reader.into_inner();
            let _ = stream.write_all(response.as_bytes());
        }
    });

    let client = DeskClient::new(
        DeskConfig::new(format!("http://{addr}"), "test-token-fb1-wiring-0123456789")
            .expect("desk config"),
    )
    .expect("desk client");

    let unloaded_pane =
        cx.new(|cx| FactoryIncidentsPane::new(cx, Arc::clone(rt), factory_stop.clone()));
    unloaded_pane.update(cx, |p, cx| {
        p.set_context(
            Some(client.clone()),
            Some("p1".to_string()),
            Some("P1".to_string()),
            None,
            cx,
        );
        p.save_daily_budget(cx);
    });
    if let Ok((path, body)) = put_rx.recv_timeout(Duration::from_millis(200)) {
        failures.push(format!(
            "unloaded pane sent unexpected PUT autonomy ({path}): {body}"
        ));
    }

    let gated_pane =
        cx.new(|cx| FactoryIncidentsPane::new(cx, Arc::clone(rt), factory_stop.clone()));
    gated_pane.update(cx, |p, cx| {
        p.set_context(
            Some(client.clone()),
            Some("p1".to_string()),
            Some("P1".to_string()),
            Some("manual"),
            cx,
        );
        p.sync_snapshot_autonomy(Some("manual"), None, cx);
        p.update_autonomy(FactoryAutonomyMode::SoftwareFactory, cx);
    });
    if let Ok((path, body)) = put_rx.recv_timeout(Duration::from_millis(200)) {
        failures.push(format!(
            "gated factory mode sent unexpected PUT autonomy without saved budget ({path}): {body}"
        ));
    }

    let full_limits = json!({
        "dailyBudgetUsd": 25.0,
        "trustedAuthors": ["alice"],
        "protectedPaths": ["secrets/**"],
        "intakeBatchLimit": 5
    });

    let save_pane =
        cx.new(|cx| FactoryIncidentsPane::new(cx, Arc::clone(rt), factory_stop.clone()));
    save_pane.update(cx, |p, cx| {
        p.set_context(
            Some(client.clone()),
            Some("p1".to_string()),
            Some("P1".to_string()),
            Some("manual"),
            cx,
        );
        p.sync_snapshot_autonomy(Some("manual"), Some(full_limits.clone()), cx);
        p.save_daily_budget(cx);
    });
    match put_rx.recv_timeout(Duration::from_secs(5)) {
        Ok((path, body)) => {
            if path != "/api/projects/p1/autonomy" {
                failures.push(format!("save_daily_budget unexpected path: {path}"));
            }
            if body["mode"] != "manual"
                || body["limits"]["dailyBudgetUsd"] != json!(25.0)
                || body["limits"]["trustedAuthors"] != json!(["alice"])
                || body["limits"]["protectedPaths"] != json!(["secrets/**"])
                || body["limits"]["intakeBatchLimit"] != json!(5)
            {
                failures.push(format!(
                    "save_daily_budget did not preserve full limits over HTTP: {body}"
                ));
            }
        }
        Err(_) => failures.push("save_daily_budget did not send PUT autonomy".to_string()),
    }

    let mode_pane =
        cx.new(|cx| FactoryIncidentsPane::new(cx, Arc::clone(rt), factory_stop.clone()));
    mode_pane.update(cx, |p, cx| {
        p.set_context(
            Some(client.clone()),
            Some("p1".to_string()),
            Some("P1".to_string()),
            Some("manual"),
            cx,
        );
        p.sync_snapshot_autonomy(Some("manual"), Some(full_limits), cx);
        p.update_autonomy(FactoryAutonomyMode::SoftwareFactory, cx);
    });
    match put_rx.recv_timeout(Duration::from_secs(5)) {
        Ok((path, body)) => {
            if path != "/api/projects/p1/autonomy" {
                failures.push(format!("update_autonomy unexpected path: {path}"));
            }
            if body["mode"] != "software_factory"
                || body["limits"]["dailyBudgetUsd"] != json!(25.0)
                || body["limits"]["trustedAuthors"] != json!(["alice"])
                || body["limits"]["protectedPaths"] != json!(["secrets/**"])
                || body["limits"]["intakeBatchLimit"] != json!(5)
            {
                failures.push(format!(
                    "update_autonomy did not send full limits with budget over HTTP: {body}"
                ));
            }
        }
        Err(_) => failures.push("update_autonomy did not send PUT autonomy".to_string()),
    }
}

fn run_checks(window: &mut Window, cx: &mut App) -> Vec<String> {
    let mut failures = Vec::new();
    let rt = Arc::new(Runtime::new().expect("tokio runtime"));

    let last_req = Rc::new(Cell::new(None::<FactoryRequest>));
    let req_sink = Rc::clone(&last_req);
    let factory_stop = cx.new(|_| {
        FactoryStopControl::new(move |req| {
            req_sink.set(Some(req));
            true
        })
    });

    for (expected_state, expected_count) in [
        (StopState::Off, 2usize),
        (StopState::On(2), 3usize),
        (StopState::Unknown, 3usize),
    ] {
        factory_stop.update(cx, |ctrl, cx| match expected_state {
            StopState::Off => {
                ctrl.bind(Some(1), cx);
                let req = last_req.get().expect("bind read request");
                ctrl.apply(
                    req,
                    Some(KillSwitchResponse {
                        ok: true,
                        kill_switch: false,
                        revision: 1,
                    }),
                    cx,
                );
            }
            StopState::On(_) => {
                ctrl.issue(1, FactoryCommand::Stop, cx);
                let stop_req = last_req.get().expect("stop request");
                ctrl.apply(
                    stop_req,
                    Some(KillSwitchResponse {
                        ok: true,
                        kill_switch: true,
                        revision: 2,
                    }),
                    cx,
                );
            }
            StopState::Unknown => {
                ctrl.lost_transport(cx);
            }
            _ => {}
        });
        assert_eq!(factory_stop.read(cx).state(), expected_state);
        let label = factory_stop.read(cx).state().label();
        match expected_state {
            StopState::Off => assert_eq!(label, "자동 실행 켜짐"),
            StopState::On(_) => assert!(
                matches!(label, "전체 정지 상태" | "전체 자동 실행 멈춤 상태"),
                "unexpected StopState::On label: {label}"
            ),
            StopState::Unknown => assert_eq!(label, "자동 실행 상태 확인 필요"),
            _ => assert!(!label.is_empty()),
        }

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let stop_div = factory_stop.update(cx, |ctrl, cx| {
                ctrl.theme_mode = mode;
                ctrl.controls(cx)
            });
            let (_, stop_items) = measure_direct_children(stop_div, 420.0, window, cx);
            if stop_items.len() != expected_count {
                failures.push(format!(
                    "factory_stop {expected_state:?}/{mode:?}: expected {expected_count} controls, got {}",
                    stop_items.len()
                ));
            }
            for (ix, item) in stop_items.iter().enumerate() {
                check_heading_or_button(
                    &format!("factory_stop[{ix}]/{expected_state:?}/{mode:?}"),
                    *item,
                    if ix == 0 { 60.0 } else { 42.0 },
                    38.0,
                    420.0,
                    &mut failures,
                );
                for prev in &stop_items[..ix] {
                    if rects_intersect(*prev, *item) {
                        failures.push(format!(
                            "factory_stop {expected_state:?}/{mode:?}: control[{ix}] overlaps previous"
                        ));
                    }
                }
            }
        }
    }

    factory_stop.update(cx, |ctrl, cx| {
        ctrl.refresh(cx);
        let refresh_req = last_req.get().expect("refresh request");
        ctrl.apply(
            refresh_req,
            Some(KillSwitchResponse {
                ok: true,
                kill_switch: false,
                revision: 3,
            }),
            cx,
        );
    });

    let pane = cx.new(|cx| FactoryIncidentsPane::new(cx, Arc::clone(&rt), factory_stop.clone()));
    let raw_409 = r#"http error 409: {"error":{"code":"vision_required","message":"A non-empty VISION.md document is required before enabling software_factory or dark_factory mode"}}"#;
    let formatted = format_factory_error(raw_409);
    if formatted.kind != FactoryErrorKind::VisionRequired {
        failures.push("vision_required error was not classified as VisionRequired".to_string());
    }
    if formatted.message.contains("http error") || formatted.message.contains('{') {
        failures.push(format!(
            "raw JSON leaked into error banner: {}",
            formatted.message
        ));
    }

    pane.update(cx, |p, cx| {
        p.set_context(
            None,
            Some("p0".to_string()),
            Some("초기 프로젝트".to_string()),
            Some("manual"),
            cx,
        );
        p.record_error(raw_409, cx);
        p.set_context(
            None,
            Some("p1".to_string()),
            Some("팩토리 테스트 프로젝트".to_string()),
            Some("assisted"),
            cx,
        );
    });
    if pane.read(cx).error_banner().is_some() {
        failures
            .push("project switch via set_context did not clear stale error banner".to_string());
    }

    pane.update(cx, |p, cx| {
        p.record_error(raw_409, cx);
        p.clear_error(cx);
    });
    if pane.read(cx).error_banner().is_some() {
        failures.push("clear_error did not dismiss error banner".to_string());
    }

    pane.update(cx, |p, cx| {
        p.set_tab(FactoryIncidentsTab::Factory, cx);
        p.record_error(raw_409, cx);
        p.open_vision_editor(window, cx);
    });
    if pane.read(cx).active_tab() != FactoryIncidentsTab::Vision
        || pane.read(cx).error_banner().is_some()
    {
        failures.push("open_vision_editor must switch to Vision tab and clear error".to_string());
    }

    pane.update(cx, |p, cx| {
        p.replace_and_mark_text_in_range(None, "한글", None, window, cx);
        p.replace_text_in_range(None, "한글 비전\r\n둘째 줄", window, cx);
    });
    if pane.read(cx).vision_text() != "한글 비전\n둘째 줄" {
        failures.push(format!(
            "real IME Korean + CRLF normalization mismatch: {:?}",
            pane.read(cx).vision_text()
        ));
    }

    pane.update(cx, |p, cx| {
        p.set_tab(FactoryIncidentsTab::Factory, cx);
        p.replace_text_in_range(None, "숨겨진 탭 입력", window, cx);
    });
    if pane.read(cx).vision_text() != "한글 비전\n둘째 줄" {
        failures.push(format!(
            "off-tab input mutated hidden Vision buffer: {:?}",
            pane.read(cx).vision_text()
        ));
    }

    pane.update(cx, |p, cx| {
        p.seed_fixtures(None, None, "# Goals\n- 사용자 고유 목표\n", None);
        p.apply_vision_template(cx);
    });
    let merged_vision = pane.read(cx).vision_text().to_string();
    if !merged_vision.contains("사용자 고유 목표") {
        failures.push("apply_vision_template overwrote existing user Vision content".to_string());
    }
    if analyze_vision_markdown(&merged_vision).filled_sections != 5 {
        failures
            .push("apply_vision_template did not reach 5/5 sections on partial doc".to_string());
    }

    let long_korean_doc = "# Goals\n- ".to_string()
        + &"아주 긴 한국어 비전 설명 문장이 좁은 화면에서도 오른쪽으로 잘리지 않고 자연스럽게 다음 줄로 줄바꿈되어야 합니다. "
            .repeat(10);
    pane.update(cx, |p, cx| {
        p.seed_fixtures(None, None, &long_korean_doc, None);
        p.open_vision_editor(window, cx);
    });
    let vision_narrow = pane.update(cx, |p, cx| {
        p.render_vision_tab(window, ThemePalette::for_mode(ThemeMode::Dark), cx)
    });
    let (_, narrow_children) = measure_direct_children(vision_narrow, 420.0, window, cx);
    let narrow_ed_h = narrow_children
        .last()
        .map(|b| px_f(b.size.height))
        .unwrap_or(0.0);

    let vision_wide = pane.update(cx, |p, cx| {
        p.render_vision_tab(window, ThemePalette::for_mode(ThemeMode::Dark), cx)
    });
    let (_, wide_children) = measure_direct_children(vision_wide, 920.0, window, cx);
    let wide_ed_h = wide_children
        .last()
        .map(|b| px_f(b.size.height))
        .unwrap_or(0.0);
    if narrow_ed_h <= wide_ed_h {
        failures.push(format!(
            "long Korean Vision line did not soft-wrap taller at narrow width: narrow={narrow_ed_h:.1} wide={wide_ed_h:.1}"
        ));
    }
    pane.update(cx, |p, cx| {
        p.seed_fixtures(None, None, "", None);
        p.open_vision_editor(window, cx);
    });
    let empty_hit_div = pane.update(cx, |p, cx| {
        p.render_vision_tab(window, ThemePalette::for_mode(ThemeMode::Dark), cx)
    });
    let _ = measure_direct_children(empty_hit_div, 720.0, window, cx);
    let empty_origin = pane
        .update(cx, |p, cx| {
            p.bounds_for_range(0..0, Bounds::default(), window, cx)
        })
        .expect("empty vision caret bounds")
        .origin;
    let empty_hit = pane.update(cx, |p, cx| {
        p.character_index_for_point(
            point(empty_origin.x + px(40.0), empty_origin.y + px(4.0)),
            window,
            cx,
        )
    });
    if empty_hit != Some(0) {
        failures.push(format!(
            "empty Vision character_index_for_point expected Some(0), got {empty_hit:?}"
        ));
    }

    let korean_multiline = "가나다라\n마바";
    pane.update(cx, |p, cx| {
        p.seed_fixtures(None, None, korean_multiline, None);
        p.open_vision_editor(window, cx);
        p.replace_text_in_range(Some(0..0), "", window, cx);
    });
    let ko_hit_div = pane.update(cx, |p, cx| {
        p.render_vision_tab(window, ThemePalette::for_mode(ThemeMode::Dark), cx)
    });
    let _ = measure_direct_children(ko_hit_div, 720.0, window, cx);
    let ko_origin = pane
        .update(cx, |p, cx| {
            p.bounds_for_range(0..0, Bounds::default(), window, cx)
        })
        .expect("korean vision caret bounds")
        .origin;
    let ko_start = pane.update(cx, |p, cx| {
        p.character_index_for_point(point(ko_origin.x, ko_origin.y + px(4.0)), window, cx)
    });
    let ko_line1_end = pane.update(cx, |p, cx| {
        p.character_index_for_point(
            point(ko_origin.x + px(400.0), ko_origin.y + px(4.0)),
            window,
            cx,
        )
    });
    let ko_line2_end = pane.update(cx, |p, cx| {
        p.character_index_for_point(
            point(ko_origin.x + px(400.0), ko_origin.y + px(24.0)),
            window,
            cx,
        )
    });
    if ko_start != Some(0) {
        failures.push(format!(
            "Korean Vision start click expected Some(0), got {ko_start:?}"
        ));
    }
    if ko_line1_end != Some(4) {
        failures.push(format!(
            "Korean Vision line1 end expected Some(4) UTF-16 (not 12 UTF-8 / 0), got {ko_line1_end:?}"
        ));
    }
    if ko_line2_end != Some(7) {
        failures.push(format!(
            "Korean Vision line2 end expected Some(7) UTF-16 (not 19 UTF-8), got {ko_line2_end:?}"
        ));
    }

    let trailing_nl = "가\n";
    pane.update(cx, |p, cx| {
        p.seed_fixtures(None, None, trailing_nl, None);
        p.open_vision_editor(window, cx);
        p.replace_text_in_range(Some(0..0), "", window, cx);
    });
    let nl_hit_div = pane.update(cx, |p, cx| {
        p.render_vision_tab(window, ThemePalette::for_mode(ThemeMode::Dark), cx)
    });
    let _ = measure_direct_children(nl_hit_div, 720.0, window, cx);
    let nl_origin = pane
        .update(cx, |p, cx| {
            p.bounds_for_range(0..0, Bounds::default(), window, cx)
        })
        .expect("trailing newline caret bounds")
        .origin;
    let nl_line1_end = pane.update(cx, |p, cx| {
        p.character_index_for_point(
            point(nl_origin.x + px(200.0), nl_origin.y + px(4.0)),
            window,
            cx,
        )
    });
    let nl_trailing_hit = pane.update(cx, |p, cx| {
        p.character_index_for_point(
            point(nl_origin.x + px(4.0), nl_origin.y + px(24.0)),
            window,
            cx,
        )
    });
    if nl_line1_end != Some(1) {
        failures.push(format!(
            "trailing-newline line1 end expected Some(1) UTF-16, got {nl_line1_end:?}"
        ));
    }
    if nl_trailing_hit != Some(trailing_nl.encode_utf16().count()) {
        failures.push(format!(
            "trailing-newline empty second line click expected Some({}), got {nl_trailing_hit:?}",
            trailing_nl.encode_utf16().count()
        ));
    }

    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        pane.update(cx, |p, cx| p.set_theme(theme, cx));
        let palette = ThemePalette::for_mode(theme);

        for (width, height) in [(900.0_f32, 640.0_f32), (1280.0_f32, 800.0_f32)] {
            pane.update(cx, |p, cx| {
                p.seed_fixtures(None, None, "", None);
                p.set_tab(FactoryIncidentsTab::Factory, cx);
                p.record_error(raw_409, cx);
            });

            let root = measure_pane_entity(&pane, width, height, window, cx);
            check_horizontal_bounds(
                &format!("pane_factory_empty_err/{theme:?}@{width:.0}x{height:.0}"),
                root,
                width,
                &mut failures,
            );

            let top_bar = pane.update(cx, |p, cx| p.render_top_bar(palette, cx));
            let (top_outer, top_children) = measure_direct_children(top_bar, width, window, cx);
            check_symmetric_padding(
                &format!("top_bar/{theme:?}@{width:.0}"),
                top_outer,
                &top_children,
                &mut failures,
            );
            for (ix, child) in top_children.iter().enumerate() {
                let tag = format!("top_bar[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, width, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            let title_group = pane.update(cx, |p, cx| p.render_top_bar_title_group(palette, cx));
            let (_, title_parts) = measure_direct_children(title_group, 520.0, window, cx);
            if let Some(title_bounds) = title_parts.first() {
                check_heading_or_button(
                    &format!("top_bar_heading/{theme:?}@{width:.0}"),
                    *title_bounds,
                    110.0,
                    36.0,
                    520.0,
                    &mut failures,
                );
            }

            let err_banner =
                pane.update(cx, |p, cx| p.render_error_banner(&formatted, palette, cx));
            let (err_outer, err_children) = measure_direct_children(err_banner, width, window, cx);
            check_symmetric_padding(
                &format!("error_banner/{theme:?}@{width:.0}"),
                err_outer,
                &err_children,
                &mut failures,
            );
            for (ix, child) in err_children.iter().enumerate() {
                let tag = format!("error_banner[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, width, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            let err_actions = pane.update(cx, |p, cx| {
                p.render_error_banner_actions(&formatted, palette, cx)
            });
            let (_, err_buttons) = measure_direct_children(err_actions, 320.0, window, cx);
            if err_buttons.len() != 2 {
                failures.push(format!(
                    "expected 2 error banner buttons (CTA + dismiss), got {}",
                    err_buttons.len()
                ));
            }
            for (ix, btn) in err_buttons.iter().enumerate() {
                check_heading_or_button(
                    &format!("error_banner_btn[{ix}]/{theme:?}@{width:.0}"),
                    *btn,
                    if ix == 0 { 90.0 } else { 36.0 },
                    36.0,
                    320.0,
                    &mut failures,
                );
            }

            let factory_title_group = FactoryIncidentsPane::render_factory_title_pill_group(
                "대기 중",
                StatusTone::Idle,
                palette,
            );
            let (_, ft_parts) = measure_direct_children(factory_title_group, 320.0, window, cx);
            if ft_parts.len() != 2 {
                failures.push(format!(
                    "expected 2 factory title+pill items, got {}",
                    ft_parts.len()
                ));
            } else {
                check_heading_or_button(
                    &format!("factory_heading/{theme:?}@{width:.0}"),
                    ft_parts[0],
                    65.0,
                    36.0,
                    320.0,
                    &mut failures,
                );
                check_heading_or_button(
                    &format!("factory_status_pill/{theme:?}@{width:.0}"),
                    ft_parts[1],
                    44.0,
                    34.0,
                    320.0,
                    &mut failures,
                );
                if rects_intersect(ft_parts[0], ft_parts[1]) {
                    failures.push("factory heading overlaps status pill".to_string());
                }
            }

            let everyday_btns =
                pane.update(cx, |p, cx| p.render_factory_everyday_buttons(palette, cx));
            let (_, btn_bounds) = measure_direct_children(everyday_btns, 560.0, window, cx);
            if btn_bounds.len() != 4 {
                failures.push(format!(
                    "expected 4 everyday factory buttons, got {}",
                    btn_bounds.len()
                ));
            }
            for (ix, btn) in btn_bounds.iter().enumerate() {
                check_heading_or_button(
                    &format!("factory_action_btn[{ix}]/{theme:?}@{width:.0}"),
                    *btn,
                    50.0,
                    36.0,
                    560.0,
                    &mut failures,
                );
            }

            let item_title_row = FactoryIncidentsPane::render_factory_item_title_row(
                "진행 중",
                StatusTone::Running,
                "긴 한국어 팩토리 작업 항목 제목 세로 찌그러짐 방지 검증".to_string(),
                palette,
            );
            let (_, item_parts) = measure_direct_children(item_title_row, 280.0, window, cx);
            if item_parts.len() != 2 {
                failures.push(format!(
                    "expected 2 item title row parts, got {}",
                    item_parts.len()
                ));
            } else {
                check_heading_or_button(
                    &format!("item_stage_pill/{theme:?}@{width:.0}"),
                    item_parts[0],
                    44.0,
                    34.0,
                    280.0,
                    &mut failures,
                );
                check_heading_or_button(
                    &format!("item_title_heading/{theme:?}@{width:.0}"),
                    item_parts[1],
                    140.0,
                    36.0,
                    280.0,
                    &mut failures,
                );
            }

            let inc_header_row = FactoryIncidentsPane::render_incident_row_header(
                "초안 등록",
                StatusTone::Needs,
                "inc-20261202-001".to_string(),
                palette,
            );
            let (_, inc_parts) = measure_direct_children(inc_header_row, 260.0, window, cx);
            if inc_parts.len() != 2 {
                failures.push(format!(
                    "expected 2 incident header parts, got {}",
                    inc_parts.len()
                ));
            } else {
                check_heading_or_button(
                    &format!("incident_badge/{theme:?}@{width:.0}"),
                    inc_parts[0],
                    50.0,
                    34.0,
                    260.0,
                    &mut failures,
                );
                check_heading_or_button(
                    &format!("incident_id_heading/{theme:?}@{width:.0}"),
                    inc_parts[1],
                    100.0,
                    34.0,
                    260.0,
                    &mut failures,
                );
            }

            for (title, ok) in [
                ("목표", true),
                ("대상 사용자", false),
                ("원칙", true),
                ("제외 범위", false),
                ("품질 기준", true),
            ] {
                let hdr =
                    FactoryIncidentsPane::render_vision_checklist_card_header(title, ok, palette);
                let (_, hdr_parts) = measure_direct_children(hdr, 160.0, window, cx);
                if hdr_parts.len() != 2 {
                    failures.push(format!("checklist header {title}: expected 2 items"));
                } else {
                    check_heading_or_button(
                        &format!("vision_check_title[{title}]/{theme:?}@{width:.0}"),
                        hdr_parts[0],
                        20.0,
                        32.0,
                        160.0,
                        &mut failures,
                    );
                    check_heading_or_button(
                        &format!("vision_check_pill[{title}]/{theme:?}@{width:.0}"),
                        hdr_parts[1],
                        36.0,
                        32.0,
                        160.0,
                        &mut failures,
                    );
                    if rects_intersect(hdr_parts[0], hdr_parts[1]) {
                        failures.push(format!("checklist header {title}: title overlaps pill"));
                    }
                }
            }

            let content_w = (width - 40.0).min(960.0);
            let mode_div = pane.update(cx, |p, cx| p.render_autonomy_chips(palette, cx));
            let (_, mode_chips) = measure_direct_children(mode_div, content_w - 32.0, window, cx);
            if mode_chips.len() != 4 {
                failures.push(format!(
                    "expected 4 autonomy chips, got {}",
                    mode_chips.len()
                ));
            }
            for (ix, chip) in mode_chips.iter().enumerate() {
                check_heading_or_button(
                    &format!("autonomy_chip[{ix}]/{theme:?}@{width:.0}"),
                    *chip,
                    56.0,
                    36.0,
                    content_w - 32.0,
                    &mut failures,
                );
            }

            let kpi_div = pane.read(cx).render_kpi_strip(palette);
            let (_, kpi_cards) = measure_direct_children(kpi_div, content_w, window, cx);
            if kpi_cards.len() != 6 {
                failures.push(format!("expected 6 KPI cards, got {}", kpi_cards.len()));
            }
            for (ix, card) in kpi_cards.iter().enumerate() {
                let tag = format!("kpi_card[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *card, content_w, &mut failures);
                check_vertical_crush(&tag, *card, &mut failures);
            }

            let factory_div = pane.update(cx, |p, cx| p.render_factory_tab(window, palette, cx));
            let (factory_outer, factory_children) =
                measure_direct_children(factory_div, content_w, window, cx);
            for (ix, child) in factory_children.iter().enumerate() {
                let tag = format!("factory_empty_section[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, content_w, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            pane.update(cx, |p, cx| p.set_tab(FactoryIncidentsTab::Vision, cx));
            if pane.read(cx).error_banner().is_some() {
                failures.push(format!(
                    "stale error banner was not cleared on tab switch ({theme:?}@{width:.0})"
                ));
            }

            let vision_empty_div = pane.update(cx, |p, cx| {
                p.seed_fixtures(None, None, "", None);
                p.render_vision_tab(window, palette, cx)
            });
            let (vision_empty_outer, vision_empty_children) =
                measure_direct_children(vision_empty_div, content_w, window, cx);
            for (ix, child) in vision_empty_children.iter().enumerate() {
                let tag = format!("vision_empty_section[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, content_w, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            pane.update(cx, |p, cx| p.apply_vision_template(cx));
            let checklist_div = pane.read(cx).render_vision_checklist(palette);
            let (_, checklist_cards) =
                measure_direct_children(checklist_div, content_w - 32.0, window, cx);
            if checklist_cards.len() != 5 {
                failures.push(format!(
                    "expected 5 vision checklist cards, got {}",
                    checklist_cards.len()
                ));
            }
            for (ix, card) in checklist_cards.iter().enumerate() {
                let tag = format!("vision_checklist_card[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *card, content_w - 32.0, &mut failures);
                check_vertical_crush(&tag, *card, &mut failures);
            }
            let tpl_summary = analyze_vision_markdown(pane.read(cx).vision_text());
            if tpl_summary.filled_sections != 5 || tpl_summary.total_sections != 5 {
                failures.push(format!(
                    "template did not satisfy 5/5 vision sections: {}/{}",
                    tpl_summary.filled_sections, tpl_summary.total_sections
                ));
            }
            if pane.read(cx).vision_text() != VISION_STARTER_TEMPLATE {
                failures.push(
                    "apply_vision_template on empty doc did not populate VISION_STARTER_TEMPLATE"
                        .to_string(),
                );
            }

            let vision_filled_div =
                pane.update(cx, |p, cx| p.render_vision_tab(window, palette, cx));
            let (vision_filled_outer, vision_filled_children) =
                measure_direct_children(vision_filled_div, content_w, window, cx);
            for (ix, child) in vision_filled_children.iter().enumerate() {
                let tag = format!("vision_filled_section[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, content_w, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            let empty_editor_h = vision_empty_children
                .last()
                .map(|b| px_f(b.size.height))
                .unwrap_or(0.0);
            let filled_editor_h = vision_filled_children
                .last()
                .map(|b| px_f(b.size.height))
                .unwrap_or(0.0);
            if empty_editor_h < 240.0 {
                failures.push(format!(
                    "vision empty editor card too short: {empty_editor_h:.1}px ({theme:?}@{width:.0})"
                ));
            }
            if filled_editor_h <= empty_editor_h + 100.0 {
                failures.push(format!(
                    "multiline vision template did not expand editor height: empty={empty_editor_h:.1}px filled={filled_editor_h:.1}px"
                ));
            }

            pane.update(cx, |p, cx| p.set_tab(FactoryIncidentsTab::Incidents, cx));
            let inc_empty_div =
                pane.update(cx, |p, cx| p.render_incidents_tab(window, palette, cx));
            let (inc_empty_outer, inc_empty_children) =
                measure_direct_children(inc_empty_div, content_w, window, cx);
            for (ix, child) in inc_empty_children.iter().enumerate() {
                let tag = format!("incidents_empty_section[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, content_w, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            let mut drafts = BTreeMap::new();
            drafts.insert(
                "inc-101".to_string(),
                IncidentRecordEntry {
                    id: "inc-101".to_string(),
                    action: "report".to_string(),
                    updated_at: "2026-12-02T12:00:00Z".to_string(),
                    data: json!({ "summary": "자동 실행 전환 시 비전 문서 안내 배너가 표시되지 않는 증상 확인" }),
                },
            );
            pane.update(cx, |p, cx| {
                p.seed_fixtures(
                    Some(FactoryProjectState {
                        project_id: "p1".to_string(),
                        loop_state: Some(FactoryLoopRecord {
                            project_id: "p1".to_string(),
                            state: "running".to_string(),
                            loop_data: json!({ "mode": "software_factory" }),
                            updated_at: "2026-12-02T12:00:00Z".to_string(),
                        }),
                        items: vec![
                            FactoryItemRecord {
                                id: "item-1".to_string(),
                                stage: "building".to_string(),
                                work_key: "issue:42".to_string(),
                                item: json!({
                                    "title": "팩토리 보드 한국어 문구 개선 및 비전 템플릿 추가 작업",
                                    "specApproval": { "state": "pending" }
                                }),
                                created_at: "2026-12-02T11:00:00Z".to_string(),
                                updated_at: "2026-12-02T12:00:00Z".to_string(),
                            },
                            FactoryItemRecord {
                                id: "item-2".to_string(),
                                stage: "merged".to_string(),
                                work_key: "issue:39".to_string(),
                                item: json!({
                                    "title": "비전 문서 편집기 멀티라인 표시 수정"
                                }),
                                created_at: "2026-12-02T10:00:00Z".to_string(),
                                updated_at: "2026-12-02T11:30:00Z".to_string(),
                            },
                        ],
                        held: Vec::new(),
                        digests: Vec::new(),
                        lessons: Vec::new(),
                        worker: None,
                    }),
                    Some(FactoryScorecard {
                        project_id: "p1".to_string(),
                        days: 30,
                        since: "2026-11-02T00:00:00Z".to_string(),
                        finished: 12,
                        merged: 10,
                        failed: 1,
                        first_pass: 9,
                        revise_rounds: 3,
                        reverted: 0,
                        spot_checked: 5,
                        spot_problems: 1,
                        cost_usd: 4.85,
                        builders: vec![ScorecardParticipantRow {
                            key: "claude".to_string(),
                            finished: 12,
                            merged: 10,
                            failed: 1,
                        }],
                        reviewers: Vec::new(),
                    }),
                    VISION_STARTER_TEMPLATE,
                    Some(IncidentsStoreResponse {
                        incidents: Vec::new(),
                        drafts,
                    }),
                );
                p.set_tab(FactoryIncidentsTab::Factory, cx);
            });

            let factory_pop_div =
                pane.update(cx, |p, cx| p.render_factory_tab(window, palette, cx));
            let (factory_pop_outer, factory_pop_children) =
                measure_direct_children(factory_pop_div, content_w, window, cx);
            for (ix, child) in factory_pop_children.iter().enumerate() {
                let tag = format!("factory_populated_section[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, content_w, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            pane.update(cx, |p, cx| p.set_tab(FactoryIncidentsTab::Incidents, cx));
            let inc_pop_div = pane.update(cx, |p, cx| p.render_incidents_tab(window, palette, cx));
            let (inc_pop_outer, inc_pop_children) =
                measure_direct_children(inc_pop_div, content_w, window, cx);
            for (ix, child) in inc_pop_children.iter().enumerate() {
                let tag = format!("incidents_populated_section[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, content_w, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            pane.update(cx, |p, cx| {
                p.set_tab(FactoryIncidentsTab::Factory, cx);
                p.sync_snapshot_autonomy(Some("manual"), None, cx);
            });
            if !pane.read(cx).daily_budget_input_text().is_empty()
                || pane.read(cx).saved_daily_budget_usd().is_some()
            {
                failures.push(format!(
                    "expected empty daily budget without limits ({theme:?}@{width:.0})"
                ));
            }
            let budget_missing_tab =
                pane.update(cx, |p, cx| p.render_factory_tab(window, palette, cx));
            let (missing_tab_outer, _) =
                measure_direct_children(budget_missing_tab, content_w, window, cx);

            let budget_sec_missing = pane.update(cx, |p, cx| {
                p.render_daily_budget_section(window, palette, cx)
            });
            let (bsec_outer, bsec_children) =
                measure_direct_children(budget_sec_missing, 420.0, window, cx);
            if bsec_children.len() != 3 {
                failures.push(format!(
                    "daily budget section expected 3 children, got {}",
                    bsec_children.len()
                ));
            }
            check_horizontal_bounds(
                &format!("daily_budget_section/{theme:?}@{width:.0}"),
                bsec_outer,
                420.0,
                &mut failures,
            );
            for (ix, child) in bsec_children.iter().enumerate() {
                let tag = format!("daily_budget_child[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, 420.0, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            pane.update(cx, |p, cx| {
                p.sync_snapshot_autonomy(
                    Some("manual"),
                    Some(json!({
                        "dailyBudgetUsd": 25.0,
                        "trustedAuthors": ["alice"],
                        "protectedPaths": ["secrets/**"],
                        "intakeBatchLimit": 5
                    })),
                    cx,
                );
            });
            if pane.read(cx).daily_budget_input_text() != "25"
                || pane.read(cx).saved_daily_budget_usd() != Some(25.0)
            {
                failures.push(format!(
                    "daily budget prefill mismatch: text={:?} saved={:?}",
                    pane.read(cx).daily_budget_input_text(),
                    pane.read(cx).saved_daily_budget_usd()
                ));
            }
            let budget_set_tab = pane.update(cx, |p, cx| p.render_factory_tab(window, palette, cx));
            let (set_tab_outer, _) = measure_direct_children(budget_set_tab, content_w, window, cx);
            if px_f(missing_tab_outer.size.height) <= px_f(set_tab_outer.size.height) {
                failures.push(format!(
                    "missing-budget mode gate hint did not add height ({theme:?}@{width:.0}): missing={:.1} set={:.1}",
                    px_f(missing_tab_outer.size.height),
                    px_f(set_tab_outer.size.height),
                ));
            }

            println!(
                "MEASURED factory_incidents/{theme:?}@{width:.0}x{height:.0} | top={:.1}x{:.1} err={:.1}x{:.1} factory_empty={:.1}x{:.1} factory_pop={:.1}x{:.1} vision_empty={:.1}x{:.1}(ed={:.1}) vision_tpl={:.1}x{:.1}(ed={:.1}) wrap_narrow={:.1}>wide={:.1} inc_empty={:.1}x{:.1} inc_pop={:.1}x{:.1}",
                px_f(top_outer.size.width),
                px_f(top_outer.size.height),
                px_f(err_outer.size.width),
                px_f(err_outer.size.height),
                px_f(factory_outer.size.width),
                px_f(factory_outer.size.height),
                px_f(factory_pop_outer.size.width),
                px_f(factory_pop_outer.size.height),
                px_f(vision_empty_outer.size.width),
                px_f(vision_empty_outer.size.height),
                empty_editor_h,
                px_f(vision_filled_outer.size.width),
                px_f(vision_filled_outer.size.height),
                filled_editor_h,
                narrow_ed_h,
                wide_ed_h,
                px_f(inc_empty_outer.size.width),
                px_f(inc_empty_outer.size.height),
                px_f(inc_pop_outer.size.width),
                px_f(inc_pop_outer.size.height),
            );
        }
    }

    run_autonomy_http_wiring_checks(&rt, &factory_stop, cx, &mut failures);

    failures
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| run_checks(window, cx)));
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        println!(
                            "factory_incidents_layout: all CoreText/Taffy checks passed across 900x640 & 1280x800 (Dark + Light, 0 overflow, 0 vertical crush, inner headings & soft-wrap verified)"
                        );
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for f in &failures {
                            eprintln!("FAIL: {f}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic in factory_incidents_layout");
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
