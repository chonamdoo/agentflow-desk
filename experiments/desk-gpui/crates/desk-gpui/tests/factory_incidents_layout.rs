use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, DeskError, FactoryAdmitRequest, FactoryAutonomyMode, FactoryItemRecord,
    FactoryLoopRecord, FactoryProjectState, FactoryScorecard, IncidentRecordEntry,
    IncidentsStoreResponse, KillSwitchResponse, ScorecardParticipantRow,
};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, Application, AsyncApp, AvailableSpace, Bounds,
    Context, Entity, EntityInputHandler, IntoElement, ParentElement, Pixels, Render, Styled,
    Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::factory_incidents_pane::{
    FactoryConflictKind, FactoryErrorKind, FactoryIncidentsPane, FactoryIncidentsTab,
    VISION_STARTER_TEMPLATE, analyze_vision_markdown, format_factory_error,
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
                            FactoryItemRecord {
                                id: "item-3".to_string(),
                                stage: "building".to_string(),
                                work_key: "issue:44".to_string(),
                                item: json!({
                                    "title": "구현 전 작업 계획 검토 및 피드백 메모 줄바꿈 검증",
                                    "specApproval": {
                                        "state": "changes_requested",
                                        "feedback": "변경 범위를 두 단계로 나누어 다시 제안해 주세요.",
                                        "rounds": 1
                                    }
                                }),
                                created_at: "2026-12-03T09:00:00Z".to_string(),
                                updated_at: "2026-12-03T09:30:00Z".to_string(),
                            },
                        ],
                        held: Vec::new(),
                        digests: vec![
                            desk_protocol::FactoryDigestRecord {
                                id: "dig-1".to_string(),
                                day: "2026-12-03".to_string(),
                                digest: json!({
                                    "shipped": [
                                        { "itemId": "item-2", "title": "비전 문서 편집기 멀티라인 표시 수정" }
                                    ],
                                    "waiting": [
                                        { "itemId": "item-3", "title": "구현 전 작업 계획 검토 및 피드백 메모 줄바꿈 검증", "stage": "building" }
                                    ],
                                    "rejected": [],
                                    "totalItems": 2
                                }),
                                created_at: "2026-12-03T10:00:00Z".to_string(),
                            },
                            desk_protocol::FactoryDigestRecord {
                                id: "dig-2".to_string(),
                                day: "2026-12-02".to_string(),
                                digest: json!({
                                    "shipped": [],
                                    "waiting": [],
                                    "rejected": [
                                        { "itemId": "item-0", "title": "오래된 초안 정리", "stage": "rejected" }
                                    ],
                                    "totalItems": 1
                                }),
                                created_at: "2026-12-02T18:00:00Z".to_string(),
                            },
                        ],
                        lessons: Vec::new(),
                        start_throttle: None,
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
                        stage_durations: Vec::new(),
                    }),
                    VISION_STARTER_TEMPLATE,
                    Some(IncidentsStoreResponse {
                        incidents: Vec::new(),
                        drafts,
                        ..Default::default()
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

    pane.update(cx, |p, cx| {
        p.set_context(
            None,
            Some("p-spend".to_string()),
            Some("예산 테스트".to_string()),
            Some("software_factory"),
            cx,
        );
        p.sync_snapshot_autonomy(
            Some("software_factory"),
            Some(json!({ "dailyBudgetUsd": 20.0 })),
            cx,
        );
        p.seed_fixtures(
            Some(FactoryProjectState {
                project_id: "p-spend".to_string(),
                loop_state: Some(FactoryLoopRecord {
                    project_id: "p-spend".to_string(),
                    state: "paused".to_string(),
                    loop_data: json!({
                        "mode": "software_factory",
                        "pausedReason": "daily_budget",
                        "spendToday": 22.5
                    }),
                    updated_at: "2026-12-07T00:00:00Z".to_string(),
                }),
                ..FactoryProjectState::default()
            }),
            None,
            VISION_STARTER_TEMPLATE,
            None,
        );
        p.set_tab(FactoryIncidentsTab::Factory, cx);
    });
    if pane.read(cx).spend_today_usd() != Some(22.5) {
        failures.push(format!(
            "expected spend_today_usd Some(22.5), got {:?}",
            pane.read(cx).spend_today_usd()
        ));
    }
    if pane.read(cx).spend_today_summary_ko().as_deref() != Some("오늘 사용 $22.50 / $20.00") {
        failures.push(format!(
            "expected spend_today_summary_ko Some(\"오늘 사용 $22.50 / $20.00\"), got {:?}",
            pane.read(cx).spend_today_summary_ko()
        ));
    }
    if !pane.read(cx).is_daily_budget_exceeded() {
        failures.push(
            "expected is_daily_budget_exceeded() == true when spendToday >= budget".to_string(),
        );
    }
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(theme);
        for w in [220.0_f32, 420.0, 900.0, 1280.0] {
            let header = pane.update(cx, |p, _| p.render_daily_budget_header(palette));
            let (hdr_outer, hdr_children) = measure_direct_children(header, w, window, cx);
            if hdr_children.len() != 2 {
                failures.push(format!(
                    "spendToday daily_budget_header expected 2 children, got {} ({theme:?}@{w:.0})",
                    hdr_children.len()
                ));
            } else {
                for (ix, child) in hdr_children.iter().enumerate() {
                    let tag = format!("spend_today_header_child[{ix}]/{theme:?}@{w:.0}");
                    check_horizontal_bounds(&tag, *child, w, &mut failures);
                    check_vertical_crush(&tag, *child, &mut failures);
                }
                if rects_intersect(hdr_children[0], hdr_children[1]) {
                    failures.push(format!(
                        "spendToday daily_budget_header children intersect ({theme:?}@{w:.0})"
                    ));
                }
                if w >= 420.0
                    && (px_f(hdr_children[0].top()) - px_f(hdr_children[1].top())).abs() > 1.5
                {
                    failures.push(format!(
                        "spendToday daily_budget_header wrapped unexpectedly at {w:.0} ({theme:?}): y0={:.1} y1={:.1}",
                        px_f(hdr_children[0].top()),
                        px_f(hdr_children[1].top())
                    ));
                }
            }
            check_horizontal_bounds(
                &format!("spend_today_budget_header/{theme:?}@{w:.0}"),
                hdr_outer,
                w,
                &mut failures,
            );
            if w < 420.0 {
                continue;
            }
            let bsec = pane.update(cx, |p, cx| {
                p.render_daily_budget_section(window, palette, cx)
            });
            let (bsec_outer, bsec_children) = measure_direct_children(bsec, w, window, cx);
            if bsec_children.len() != 3 {
                failures.push(format!(
                    "spendToday daily_budget_section expected 3 children, got {}",
                    bsec_children.len()
                ));
            }
            check_horizontal_bounds(
                &format!("spend_today_budget_section/{theme:?}@{w:.0}"),
                bsec_outer,
                w,
                &mut failures,
            );
            for (ix, child) in bsec_children.iter().enumerate() {
                let tag = format!("spend_today_budget_child[{ix}]/{theme:?}@{w:.0}");
                check_horizontal_bounds(&tag, *child, w, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }
        }
    }

    let guard_dir =
        std::env::temp_dir().join(format!("af-factory-guard-check-{}", std::process::id()));
    std::fs::create_dir_all(&guard_dir).expect("create guard_dir");
    let sleep_child = Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn dummy sleep child");
    let guard_srv = Mutex::new(Some(ChildGuard(Some(sleep_child))));
    let guard_tmp = Mutex::new(Some(TempDirGuard(guard_dir.clone())));
    cleanup_isolated_guards(&guard_srv, &guard_tmp);
    if guard_dir.exists() {
        failures.push(format!(
            "cleanup_isolated_guards did not remove {}",
            guard_dir.display()
        ));
    }
    if guard_srv.lock().expect("lock").is_some() {
        failures.push("cleanup_isolated_guards did not clear ChildGuard".to_string());
    }

    failures
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn cleanup_isolated_guards(
    server_guard: &Mutex<Option<ChildGuard>>,
    tmp_guard: &Mutex<Option<TempDirGuard>>,
) {
    if let Ok(mut guard) = server_guard.lock() {
        drop(guard.take());
    }
    if let Ok(mut guard) = tmp_guard.lock() {
        drop(guard.take());
    }
}

fn resolve_desk_server_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(bin);
        assert!(
            path.is_file(),
            "AF_DESK_SERVER_BIN does not point to an existing file: {}",
            path.display()
        );
        return path;
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let server_manifest = manifest_dir.join("../../../../server-rs/Cargo.toml");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../server-rs/target"));
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let status = Command::new(cargo)
        .args(["build", "--locked", "--quiet", "--manifest-path"])
        .arg(&server_manifest)
        .args(["--target-dir"])
        .arg(&target_dir)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .status()
        .expect("invoke cargo build for af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    let exe = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
    let candidate = target_dir.join("debug").join(exe);
    assert!(
        candidate.is_file(),
        "af-desk-server binary missing after build: {}",
        candidate.display()
    );
    candidate
}

fn http_post_json(
    base_url: &str,
    path: &str,
    token: &str,
    body: &serde_json::Value,
) -> (u16, serde_json::Value) {
    let addr = base_url
        .strip_prefix("http://")
        .expect("http:// base_url")
        .trim_end_matches('/');
    let payload = serde_json::to_string(body).expect("serialize body");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let mut stream = TcpStream::connect(addr).expect("connect isolated server");
    stream
        .write_all(req.as_bytes())
        .expect("write HTTP request");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read HTTP response");
    let (head, resp_body) = raw.split_once("\r\n\r\n").expect("split HTTP response");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("parse HTTP status");
    let parsed = serde_json::from_str::<serde_json::Value>(resp_body.trim())
        .unwrap_or_else(|_| json!({ "raw": resp_body }));
    (status, parsed)
}

fn setup_fake_git_repo(repo_dir: &Path) -> String {
    std::fs::create_dir_all(repo_dir).expect("create repo_dir");
    std::fs::write(
        repo_dir.join("VISION.md"),
        "# Goals\n- Safe factory\n\n# Protected Paths\n- secrets/**\n",
    )
    .expect("write VISION.md");
    for args in [
        vec!["init", "-b", "main"],
        vec!["config", "user.email", "test@example.com"],
        vec!["config", "user.name", "Test User"],
        vec!["add", "VISION.md"],
        vec!["commit", "-m", "init"],
    ] {
        let out = Command::new("git")
            .current_dir(repo_dir)
            .args(&args)
            .output()
            .expect("run git setup");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let sha_out = Command::new("git")
        .current_dir(repo_dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("git rev-parse HEAD");
    assert!(sha_out.status.success(), "git rev-parse HEAD failed");
    String::from_utf8_lossy(&sha_out.stdout).trim().to_string()
}

fn write_fake_af_script(
    bin_dir: &Path,
    cost_file: &Path,
    board_mode_file: &Path,
    head_sha: &str,
) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin_dir).expect("create bin_dir");
    let af_bin = bin_dir.join("af");
    let cost_path = cost_file.display();
    let mode_path = board_mode_file.display();
    let script = format!(
        "#!/bin/sh\n\
         sub=\"\"\n\
         has_board=0\n\
         has_summary=0\n\
         for arg in \"$@\"; do\n\
           case \"$arg\" in\n\
             --board) has_board=1 ;;\n\
             --summary) has_summary=1 ;;\n\
           esac\n\
         done\n\
         while [ \"$#\" -gt 0 ]; do\n\
           case \"$1\" in\n\
             --host|--host-id|--state-dir|--since|--by|--format|--run|--origin|--request-id|--title|--task)\n\
               shift 2 ;;\n\
             --json|--board|--summary)\n\
               shift ;;\n\
             -*)\n\
               shift ;;\n\
             *)\n\
               sub=\"$1\"; break ;;\n\
           esac\n\
         done\n\
         if [ \"$sub\" = \"host\" ]; then\n\
           printf '0194f3a8-0000-7000-8000-0000000000aa\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$sub\" = \"cost\" ]; then\n\
           usd=$(cat \"{cost_path}\")\n\
           printf '{{\"format\":\"af-cost/1\",\"currency\":\"USD\",\"by\":\"run\",\"summary\":{{\"calls\":1,\"usd\":%s,\"known_usd\":%s,\"usd_missing\":0}},\"calls\":[],\"groups\":[]}}\\n' \"$usd\" \"$usd\"\n\
           exit 0\n\
         fi\n\
         if [ \"$sub\" = \"status\" ] && [ \"$has_board\" -eq 1 ]; then\n\
           bm=$(cat \"{mode_path}\")\n\
           if [ \"$bm\" = \"live\" ]; then\n\
             printf '{{\"schema\":\"af-board/1\",\"runs\":[{{\"run\":\"run-777\",\"origin\":\"issue:777\",\"desired\":\"live\",\"waiting\":{{\"kind\":\"none\"}},\"card_state\":\"IDLE\"}}],\"requests\":[],\"prs\":[]}}\\n'\n\
           elif [ \"$bm\" = \"done\" ]; then\n\
             printf '{{\"schema\":\"af-board/1\",\"runs\":[{{\"run\":\"run-777\",\"origin\":\"issue:777\",\"desired\":\"done\",\"waiting\":{{\"kind\":\"none\"}},\"card_state\":\"DONE\"}}],\"requests\":[],\"prs\":[]}}\\n'\n\
           else\n\
             printf '{{\"schema\":\"af-board/1\",\"runs\":[],\"requests\":[],\"prs\":[]}}\\n'\n\
           fi\n\
           exit 0\n\
         fi\n\
         if [ \"$sub\" = \"status\" ] && [ \"$has_summary\" -eq 1 ]; then\n\
           printf '{{\"summary\":{{\"schema\":1,\"run\":\"run-777\",\"outcome\":\"done\",\"sha\":\"{head_sha}\"}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$sub\" = \"start\" ]; then\n\
           printf '{{\"run\":\"run-777\"}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$sub\" = \"publish\" ]; then\n\
           printf '{{\"url\":\"https://github.com/acme/demo/pull/777\",\"number\":777,\"sha\":\"{head_sha}\"}}\\n'\n\
           exit 0\n\
         fi\n\
         printf '{{\"ok\":true}}\\n'\n"
    );
    std::fs::write(&af_bin, script).expect("write fake af");
    std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake af");
    af_bin
}

fn write_fake_gh_script(bin_dir: &Path, issues_file: &Path, head_sha: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin_dir).expect("create bin_dir");
    let gh_bin = bin_dir.join("gh");
    let issues_path = issues_file.display();
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"api\" ] && [ \"$2\" = \"user\" ]; then\n\
           printf '{{\"login\":\"maintainer\"}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"issue\" ] && [ \"$2\" = \"list\" ]; then\n\
           cat \"{issues_path}\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"pr\" ] && [ \"$2\" = \"view\" ]; then\n\
           printf '{{\"number\":777,\"url\":\"https://github.com/acme/demo/pull/777\",\"state\":\"OPEN\",\"headRefOid\":\"{head_sha}\",\"mergeable\":\"MERGEABLE\",\"statusCheckRollup\":[{{\"__typename\":\"CheckRun\",\"name\":\"ci\",\"status\":\"COMPLETED\",\"conclusion\":\"SUCCESS\"}}]}}\\n'\n\
           exit 0\n\
         fi\n\
         printf '[]\\n'\n"
    );
    std::fs::write(&gh_bin, script).expect("write fake gh");
    std::fs::set_permissions(&gh_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake gh");
    gh_bin
}

fn start_isolated_factory_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
    af_bin: &Path,
    gh_bin: Option<&Path>,
    token: &str,
) -> (String, ChildGuard) {
    use std::os::unix::fs::PermissionsExt;
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let tools_lock = json!({
        "schema": 1,
        "af": { "path": af_bin.display().to_string() }
    });
    std::fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::to_vec(&tools_lock).expect("serialize tools.lock"),
    )
    .expect("write tools.lock.json");
    let tok_file = root.join("install-token");
    std::fs::write(&tok_file, format!("{token}\n")).expect("write token file");
    std::fs::set_permissions(&tok_file, std::fs::Permissions::from_mode(0o600))
        .expect("chmod token");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let mut cmd = Command::new(bin);
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        "0",
        "--token-file",
        tok_file.to_str().expect("tok_file utf8"),
        "--lock-home",
        lock_dir.to_str().expect("lock_dir utf8"),
        "--data-dir",
        data_dir.to_str().expect("data_dir utf8"),
        "--migrations-dir",
        migrations_dir.to_str().expect("migrations_dir utf8"),
    ])
    .env("AF_BIN", af_bin)
    .env("AFDESK_HOME", root)
    .env("AF_DESK_HOME", root)
    .env("HOME", fake_host_home)
    .env_remove("AGY_HOME")
    .stdout(Stdio::piped())
    .stderr(Stdio::inherit());
    if let Some(gh_path) = gh_bin {
        cmd.env("AFDESK_TEST_GH_BIN", gh_path);
    }
    let child = cmd.spawn().expect("spawn af-desk-server");
    let mut server_guard = ChildGuard(Some(child));
    let stdout = server_guard
        .0
        .as_mut()
        .expect("spawned child")
        .stdout
        .take()
        .expect("capture af-desk-server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .expect("read af-desk-server ready line");
    assert!(n > 0, "af-desk-server exited before emitting ready JSON");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON line");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"]
        .as_str()
        .expect("ready url missing")
        .to_string();
    (url, server_guard)
}

async fn act_on_incident(
    cx: &mut AsyncApp,
    pane: &Entity<FactoryIncidentsPane>,
    action: &'static str,
    draft: &str,
    typed: &str,
) -> (Option<String>, Option<String>) {
    pane.update(cx, |pane, cx| {
        pane.set_incident_target(typed);
        pane.submit_incident_action(action, Some(draft.to_string()), cx);
    })
    .expect("press an incident action");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let settled = pane
            .read_with(cx, |pane, _| {
                (!pane.is_busy()).then(|| {
                    (
                        pane.status_message().map(str::to_string),
                        pane.error_banner().map(|error| error.message.clone()),
                    )
                })
            })
            .expect("read the incident action result");
        if let Some(result) = settled {
            return result;
        }
        assert!(Instant::now() < deadline, "{action} never finished");
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

async fn check_incident_link_and_merge(
    cx: &mut AsyncApp,
    pane: &Entity<FactoryIncidentsPane>,
    runtime: &Runtime,
    client: &DeskClient,
    draft: &str,
) {
    let read = |id: &str| runtime.block_on(client.get_incident_draft(id));
    let saved_issue = |draft: &Value| draft["tracking"]["issue_reference"]["issue_ref"].clone();

    let (done, refused) = act_on_incident(cx, pane, "link", draft, "owner/repo#77").await;
    let linked = read(draft).expect("read the linked draft");
    assert_eq!(
        saved_issue(&linked),
        json!("owner/repo#77"),
        "the app said {done:?} {refused:?} but the server kept no link"
    );
    assert!(done.is_some() && refused.is_none(), "{done:?} {refused:?}");

    let page = "https://github.com/owner/repo/pull/78";
    act_on_incident(cx, pane, "link", draft, page).await;
    let linked = read(draft).expect("read the draft linked to a pull request");
    assert_eq!(linked["tracking"]["pull_request"]["url"], page);
    assert_eq!(saved_issue(&linked), json!("owner/repo#77"));

    for typed in ["", "77", "owner/repo"] {
        let (done, refused) = act_on_incident(cx, pane, "link", draft, typed).await;
        assert!(done.is_none(), "{typed:?} was reported as linked: {done:?}");
        assert!(refused.is_some(), "{typed:?} must say why it was refused");
    }
    assert_eq!(read(draft).expect("read again"), linked);

    let report = json!({"summary": "합칠 초안"});
    let other = runtime
        .block_on(client.post_incident_action("report", &report))
        .expect("report another draft")
        .id;
    for typed in ["", draft, "no-such-draft"] {
        let (done, refused) = act_on_incident(cx, pane, "merge", draft, typed).await;
        assert!(done.is_none(), "{typed:?} was reported as merged: {done:?}");
        assert!(refused.is_some(), "{typed:?} must say why it was refused");
    }
    assert!(
        read(&other).is_ok(),
        "a refused merge must keep both drafts"
    );
    let (done, refused) = act_on_incident(cx, pane, "merge", draft, &other).await;
    let merged = read(draft).expect("read the merged draft");
    assert!(
        merged["aliases"]
            .as_array()
            .is_some_and(|aliases| aliases.contains(&json!(other))),
        "the app said {done:?} {refused:?} but the server merged nothing: {merged}"
    );
    assert!(read(&other).is_err(), "the merged draft must be gone");
    println!("factory_incidents_layout: link and merge reach the real server PASSED");
}

struct ProbeRoot {
    started: Rc<Cell<bool>>,
    done: Rc<Cell<bool>>,
    measure_pane: Rc<RefCell<Option<Entity<FactoryIncidentsPane>>>>,
    measure_done: Arc<AtomicBool>,
    incidents_measure_ready: Arc<AtomicBool>,
    incidents_measure_done: Arc<AtomicBool>,
    error_banner_measure_ready: Arc<AtomicBool>,
    error_banner_measure_done: Arc<AtomicBool>,
    scout_measure_ready: Arc<AtomicBool>,
    scout_measure_done: Arc<AtomicBool>,
    server_guard: Arc<Mutex<Option<ChildGuard>>>,
    tmp_guard: Arc<Mutex<Option<TempDirGuard>>>,
}

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let started = Rc::clone(&self.started);
        let done = Rc::clone(&self.done);
        let measure_pane = Rc::clone(&self.measure_pane);
        let measure_done = Arc::clone(&self.measure_done);
        let incidents_measure_ready = Arc::clone(&self.incidents_measure_ready);
        let incidents_measure_done = Arc::clone(&self.incidents_measure_done);
        let error_banner_measure_ready = Arc::clone(&self.error_banner_measure_ready);
        let error_banner_measure_done = Arc::clone(&self.error_banner_measure_done);
        let scout_measure_ready = Arc::clone(&self.scout_measure_ready);
        let scout_measure_done = Arc::clone(&self.scout_measure_done);
        let server_guard = Arc::clone(&self.server_guard);
        let tmp_guard = Arc::clone(&self.tmp_guard);
        canvas(
            move |_bounds, window, cx| {
                if !started.get() {
                    started.set(true);
                    let outcome = catch_unwind(AssertUnwindSafe(|| run_checks(window, cx)));
                    match outcome {
                        Ok(failures) if failures.is_empty() => {
                            println!(
                                "factory_incidents_layout: all CoreText/Taffy checks passed across 900x640 & 1280x800 (Dark + Light, 0 overflow, 0 vertical crush, inner headings & soft-wrap verified)"
                            );
                            done.set(true);
                        }
                        Ok(failures) => {
                            for f in &failures {
                                eprintln!("FAIL: {f}");
                            }
                            cleanup_isolated_guards(&server_guard, &tmp_guard);
                            std::process::exit(1);
                        }
                        Err(_) => {
                            eprintln!("FAIL: unexpected panic in factory_incidents_layout");
                            cleanup_isolated_guards(&server_guard, &tmp_guard);
                            std::process::exit(1);
                        }
                    }
                    return;
                }
                if let Some(pane) = measure_pane.borrow().as_ref().cloned()
                    && !measure_done.load(Ordering::Acquire)
                {
                    let mut failures = Vec::new();
                    for theme in [ThemeMode::Dark, ThemeMode::Light] {
                        let palette = ThemePalette::for_mode(theme);
                        let hdr = pane.update(cx, |p, _| p.render_daily_budget_header(palette));
                        let (hdr_outer, hdr_children) =
                            measure_direct_children(hdr, 420.0, window, cx);
                        assert_eq!(hdr_children.len(), 2);
                        assert!(!rects_intersect(hdr_children[0], hdr_children[1]));
                        check_horizontal_bounds(
                            &format!("real_server_spend_header/{theme:?}"),
                            hdr_outer,
                            420.0,
                            &mut failures,
                        );
                        let bsec = pane.update(cx, |p, cx| {
                            p.render_daily_budget_section(window, palette, cx)
                        });
                        let (bsec_outer, bsec_children) =
                            measure_direct_children(bsec, 420.0, window, cx);
                        assert_eq!(bsec_children.len(), 3);
                        check_horizontal_bounds(
                            &format!("real_server_spend_today/{theme:?}"),
                            bsec_outer,
                            420.0,
                            &mut failures,
                        );
                    }
                    if !failures.is_empty() {
                        cleanup_isolated_guards(&server_guard, &tmp_guard);
                        panic!("layout failures: {failures:?}");
                    }
                    measure_done.store(true, Ordering::Release);
                }
                if let Some(pane) = measure_pane.borrow().as_ref().cloned()
                    && incidents_measure_ready.load(Ordering::Acquire)
                    && !incidents_measure_done.load(Ordering::Acquire)
                {
                    let mut failures = Vec::new();
                    for theme in [ThemeMode::Dark, ThemeMode::Light] {
                        let palette = ThemePalette::for_mode(theme);
                        let inc_div =
                            pane.update(cx, |p, cx| p.render_incidents_tab(window, palette, cx));
                        let (inc_outer, inc_children) =
                            measure_direct_children(inc_div, 960.0, window, cx);
                        check_horizontal_bounds(
                            &format!("real_server_incidents_tab/{theme:?}"),
                            inc_outer,
                            960.0,
                            &mut failures,
                        );
                        for (ix, child) in inc_children.iter().enumerate() {
                            let tag = format!("real_server_incidents_child[{ix}]/{theme:?}");
                            check_horizontal_bounds(&tag, *child, 960.0, &mut failures);
                            check_vertical_crush(&tag, *child, &mut failures);
                        }
                    }
                    if !failures.is_empty() {
                        cleanup_isolated_guards(&server_guard, &tmp_guard);
                        panic!("real-server incidents tab layout failures: {failures:?}");
                    }
                    incidents_measure_done.store(true, Ordering::Release);
                }
                if let Some(pane) = measure_pane.borrow().as_ref().cloned()
                    && error_banner_measure_ready.load(Ordering::Acquire)
                    && !error_banner_measure_done.load(Ordering::Acquire)
                {
                    let mut failures = Vec::new();
                    let err_opt = pane.read(cx).error_banner().cloned();
                    let err = err_opt.expect("error_banner must be set before layout probe");
                    for theme in [ThemeMode::Dark, ThemeMode::Light] {
                        let palette = ThemePalette::for_mode(theme);
                        let banner = pane.update(cx, |p, cx| p.render_error_banner(&err, palette, cx));
                        let (banner_outer, banner_children) =
                            measure_direct_children(banner, 960.0, window, cx);
                        check_horizontal_bounds(
                            &format!("real_server_error_banner/{theme:?}"),
                            banner_outer,
                            960.0,
                            &mut failures,
                        );
                        for (ix, child) in banner_children.iter().enumerate() {
                            let tag = format!("real_server_error_banner_child[{ix}]/{theme:?}");
                            check_horizontal_bounds(&tag, *child, 960.0, &mut failures);
                            check_vertical_crush(&tag, *child, &mut failures);
                        }
                    }
                    if !failures.is_empty() {
                        cleanup_isolated_guards(&server_guard, &tmp_guard);
                        panic!("real-server 409 error banner layout failures: {failures:?}");
                    }
                    error_banner_measure_done.store(true, Ordering::Release);
                }
                if let Some(pane) = measure_pane.borrow().as_ref().cloned()
                    && scout_measure_ready.load(Ordering::Acquire)
                    && !scout_measure_done.load(Ordering::Acquire)
                {
                    let mut failures = Vec::new();
                    for theme in [ThemeMode::Dark, ThemeMode::Light] {
                        let palette = ThemePalette::for_mode(theme);
                        let tab_div =
                            pane.update(cx, |p, cx| p.render_factory_tab(window, palette, cx));
                        let (outer, children) = measure_direct_children(tab_div, 960.0, window, cx);
                        check_horizontal_bounds(
                            &format!("real_server_scout_factory_tab/{theme:?}"),
                            outer,
                            960.0,
                            &mut failures,
                        );
                        for (ix, child) in children.iter().enumerate() {
                            let tag = format!("real_server_scout_child[{ix}]/{theme:?}");
                            check_horizontal_bounds(&tag, *child, 960.0, &mut failures);
                            check_vertical_crush(&tag, *child, &mut failures);
                        }
                    }
                    if !failures.is_empty() {
                        cleanup_isolated_guards(&server_guard, &tmp_guard);
                        panic!("scout real-server FactoryIncidentsPane layout failures: {failures:?}");
                    }
                    scout_measure_done.store(true, Ordering::Release);
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-factory-spend-today-e2e-{}-{nanos}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    let fake_host_home = root.join("fake-host-home");
    let repo_dir = root.join("repo");
    let bin_dir = root.join("bin");
    let cost_file = root.join("cost_usd.txt");
    let board_mode_file = root.join("board_mode.txt");
    let gh_issues_file = root.join("gh_issues.json");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&fake_host_home).expect("create fake_host_home");
    std::fs::write(&cost_file, "22.5").expect("write initial cost_usd");
    std::fs::write(&board_mode_file, "empty").expect("write initial board_mode");
    std::fs::write(&gh_issues_file, "[]").expect("write initial gh_issues");
    let repo_head_sha = setup_fake_git_repo(&repo_dir);
    let af_bin = write_fake_af_script(&bin_dir, &cost_file, &board_mode_file, &repo_head_sha);
    let gh_bin = write_fake_gh_script(&bin_dir, &gh_issues_file, &repo_head_sha);

    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));
    let token = "factory-spend-today-real-server-token-0123456789";
    let (base_url, server_guard) = start_isolated_factory_server(
        &root,
        &data_dir,
        &fake_host_home,
        &af_bin,
        Some(&gh_bin),
        token,
    );
    let server_guard = Arc::new(Mutex::new(Some(server_guard)));
    let panic_server_guard = Arc::clone(&server_guard);
    let panic_tmp_guard = Arc::clone(&tmp_guard);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        cleanup_isolated_guards(&panic_server_guard, &panic_tmp_guard);
        default_hook(info);
        std::process::exit(1);
    }));

    let runtime = Arc::new(Runtime::new().expect("tokio runtime"));
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");
    let (proj_status, proj_json) = http_post_json(
        &base_url,
        "/api/projects",
        token,
        &json!({
            "name": "Spend Today Real Server",
            "path": repo_dir.display().to_string()
        }),
    );
    assert_eq!(proj_status, 201, "create project failed: {proj_json}");
    let project_id = proj_json["project"]["id"]
        .as_str()
        .expect("created project id")
        .to_string();

    let (pane_inc_id, split_id) = runtime.block_on(async {
        let health = DeskClient::probe_health(&base_url)
            .await
            .expect("probe_health");
        assert!(health.ok, "server health not ok: {health:?}");

        client
            .patch_settings(&json!({ "factory": { "enabled": true } }))
            .await
            .expect("enable global factory");
        client
            .set_project_autonomy(
                &project_id,
                &json!({
                    "mode": "software_factory",
                    "limits": { "dailyBudgetUsd": 20.0 }
                }),
            )
            .await
            .expect("set autonomy with dailyBudgetUsd");
        let _ = client
            .trigger_factory_control(&project_id, "factory/tick", None)
            .await
            .expect("trigger factory tick");

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut observed_spend = None;
        while Instant::now() < deadline {
            let state = client
                .get_factory_state(&project_id)
                .await
                .expect("get_factory_state");
            if let Some(loop_rec) = state.loop_state.as_ref()
                && loop_rec.spend_today_usd() == Some(22.5)
                && loop_rec.state == "paused"
                && loop_rec.paused_reason() == Some("daily_budget")
            {
                observed_spend = loop_rec.spend_today_usd();
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            observed_spend,
            Some(22.5),
            "real server did not expose spendToday=22.5 via GET /api/projects/:id/factory"
        );

        let reported = client
            .post_incident_action(
                "report",
                &json!({
                    "summary": "실서버 장애 초안 요약 보존 점검",
                    "title": "Inc Title",
                    "projectId": project_id
                }),
            )
            .await
            .expect("post incident report");
        let inc_id = reported.id.clone();
        assert!(!inc_id.is_empty(), "report must return incident id");

        let mut split_id = None;
        for (ix, action) in [
            "forward-diagnostic",
            "reassign",
            "merge",
            "split",
            "link",
            "publish-config",
            "approve",
            "evaluate-reopen",
            "tracking",
        ]
        .into_iter()
        .enumerate()
        {
            let mut payload = json!({
                "id": inc_id,
                "draftId": inc_id,
                "projectId": project_id
            });
            match action {
                "reassign" => payload["target"] = json!("owner/repo#42"),
                "link" => payload["issueRef"] = json!("owner/repo#41"),
                "merge" => {
                    let twin = client
                        .post_incident_action(
                            "report",
                            &json!({"summary": "같은 장애의 다른 초안"}),
                        )
                        .await
                        .expect("report the draft to merge");
                    payload["sourceId"] = json!(twin.id);
                }
                _ => {}
            }
            let ack = client
                .post_incident_action(action, &payload)
                .await
                .expect("post follow-up incident action");
            assert_eq!(ack.id, inc_id, "{action} changed incident id");
            let store = client
                .get_incidents_store()
                .await
                .expect("get_incidents_store");
            if action == "split" {
                assert_eq!(store.drafts.len(), 2);
                let split = store
                    .drafts
                    .values()
                    .find(|d| d.id != inc_id)
                    .expect("split draft");
                assert!(!split.id.is_empty());
                assert_eq!(split.action, "split");
                split_id = Some(split.id.clone());
            }
            let draft = store
                .drafts
                .get(&inc_id)
                .unwrap_or_else(|| panic!("{action}: missing draft {inc_id}"));
            assert_eq!(draft.action, action, "{action}: draft action mismatch");
            assert_eq!(
                draft.data.get("summary").and_then(Value::as_str),
                Some("실서버 장애 초안 요약 보존 점검"),
                "{action}: wiped data.summary (got {:?})",
                draft.data
            );
            assert_eq!(
                draft.data.get("title").and_then(Value::as_str),
                Some("Inc Title"),
                "{action}: wiped data.title"
            );
            if ix >= 1 {
                assert_eq!(
                    draft.data.get("target").and_then(Value::as_str),
                    Some("owner/repo#42"),
                    "{action}: wiped prior data.target"
                );
            }
            assert!(
                store
                    .incidents
                    .iter()
                    .any(|item| item.get("id").and_then(Value::as_str) == Some(inc_id.as_str())),
                "{action}: store.incidents remained empty or missing {inc_id}: {:?}",
                store.incidents
            );
            let single = client
                .get_incident_draft(&inc_id)
                .await
                .expect("get_incident_draft");
            assert_eq!(
                single["data"]["summary"].as_str(),
                Some("실서버 장애 초안 요약 보존 점검"),
                "{action}: single draft lost summary"
            );
            if action == "approve" {
                let error = client
                    .post_incident_action("publish", &payload)
                    .await
                    .expect_err("publishing without an enabled target must fail");
                let DeskError::HttpStatus { status, message } = error else {
                    panic!("expected HTTP conflict, got {error}");
                };
                assert_eq!(status, 409, "{message}");
                let body: Value = serde_json::from_str(&message).expect("publish error JSON");
                assert_eq!(body["error"]["code"], "publish_disabled");
                assert_eq!(body["external_requests_sent"], 0);
                assert_eq!(
                    client.get_incident_draft(&inc_id).await.expect("get draft"),
                    single,
                    "rejected publish changed the approved draft"
                );
            }
        }
        (inc_id, split_id.expect("split must create a second draft"))
    });

    Application::new().run(move |cx: &mut App| {
        let checks_started = Rc::new(Cell::new(false));
        let checks_done = Rc::new(Cell::new(false));
        let measure_pane: Rc<RefCell<Option<Entity<FactoryIncidentsPane>>>> =
            Rc::new(RefCell::new(None));
        let measure_done = Arc::new(AtomicBool::new(false));
        let incidents_measure_ready = Arc::new(AtomicBool::new(false));
        let incidents_measure_done = Arc::new(AtomicBool::new(false));
        let error_banner_measure_ready = Arc::new(AtomicBool::new(false));
        let error_banner_measure_done = Arc::new(AtomicBool::new(false));
        let scout_measure_ready = Arc::new(AtomicBool::new(false));
        let scout_measure_done = Arc::new(AtomicBool::new(false));
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        let win_started = Rc::clone(&checks_started);
        let win_done = Rc::clone(&checks_done);
        let win_measure_pane = Rc::clone(&measure_pane);
        let win_measure_done = Arc::clone(&measure_done);
        let win_inc_ready = Arc::clone(&incidents_measure_ready);
        let win_inc_done = Arc::clone(&incidents_measure_done);
        let win_err_ready = Arc::clone(&error_banner_measure_ready);
        let win_err_done = Arc::clone(&error_banner_measure_done);
        let win_scout_ready = Arc::clone(&scout_measure_ready);
        let win_scout_done = Arc::clone(&scout_measure_done);
        let win_server_guard = Arc::clone(&server_guard);
        let win_tmp_guard = Arc::clone(&tmp_guard);
        let win = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|_| ProbeRoot {
                        started: win_started,
                        done: win_done,
                        measure_pane: win_measure_pane,
                        measure_done: win_measure_done,
                        incidents_measure_ready: win_inc_ready,
                        incidents_measure_done: win_inc_done,
                        error_banner_measure_ready: win_err_ready,
                        error_banner_measure_done: win_err_done,
                        scout_measure_ready: win_scout_ready,
                        scout_measure_done: win_scout_done,
                        server_guard: win_server_guard,
                        tmp_guard: win_tmp_guard,
                    })
                },
            )
            .expect("open hidden layout window");

        let rt_clone = Arc::clone(&runtime);
        let client_clone = client.clone();
        let pid_clone = project_id.clone();
        let cost_file_clone = cost_file.clone();
        let board_mode_file_clone = board_mode_file.clone();
        let server_guard_exit = Arc::clone(&server_guard);
        let tmp_guard_exit = Arc::clone(&tmp_guard);

        cx.spawn(async move |cx| {
            let started = Instant::now();
            while !checks_done.get() {
                assert!(
                    started.elapsed() < Duration::from_secs(10),
                    "layout checks did not run within 10s"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            let factory_stop = cx
                .new(|_| FactoryStopControl::new(|_| false))
                .expect("create factory_stop");
            let pane = cx
                .new(|cx| {
                    let mut p = FactoryIncidentsPane::new(cx, Arc::clone(&rt_clone), factory_stop);
                    p.set_context(
                        Some(client_clone.clone()),
                        Some(pid_clone.clone()),
                        Some("Spend Today Real Server".to_string()),
                        Some("software_factory"),
                        cx,
                    );
                    p.set_tab(FactoryIncidentsTab::Factory, cx);
                    p
                })
                .expect("create FactoryIncidentsPane");

            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let ready = pane
                    .read_with(cx, |p, _| p.spend_today_usd() == Some(22.5))
                    .expect("read pane spendToday");
                if ready {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "FactoryIncidentsPane did not load spendToday=22.5 from real server"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            pane.read_with(cx, |p, _| {
                assert_eq!(p.spend_today_usd(), Some(22.5));
                assert_eq!(
                    p.spend_today_summary_ko().as_deref(),
                    Some("오늘 사용 $22.50 / $20.00")
                );
                assert!(p.is_daily_budget_exceeded());
            })
            .expect("assert initial real server spendToday UI state");

            *measure_pane.borrow_mut() = Some(pane.clone());
            let any_win: AnyWindowHandle = win.into();
            any_win
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("measure real-server daily budget section");
            assert!(
                measure_done.load(Ordering::Acquire),
                "real-server daily budget layout check did not run during window.draw"
            );

            std::fs::write(&cost_file_clone, "24.0").expect("update cost_usd to 24.0");
            rt_clone.block_on(async {
                let _ = client_clone
                    .trigger_factory_control(&pid_clone, "factory/tick", None)
                    .await
                    .expect("trigger second tick");
                let deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < deadline {
                    let state = client_clone
                        .get_factory_state(&pid_clone)
                        .await
                        .expect("poll updated factory state");
                    if state
                        .loop_state
                        .as_ref()
                        .and_then(FactoryLoopRecord::spend_today_usd)
                        == Some(24.0)
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            });

            pane.update(cx, |p, cx| p.reload(cx))
                .expect("reload pane after cost increase");
            let deadline2 = Instant::now() + Duration::from_secs(10);
            loop {
                let updated = pane
                    .read_with(cx, |p, _| p.spend_today_usd() == Some(24.0))
                    .expect("read updated spendToday");
                if updated {
                    break;
                }
                assert!(
                    Instant::now() < deadline2,
                    "FactoryIncidentsPane did not refresh spendToday=24.0"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }
            pane.read_with(cx, |p, _| {
                assert_eq!(
                    p.spend_today_summary_ko().as_deref(),
                    Some("오늘 사용 $24.00 / $20.00")
                );
                assert!(p.is_daily_budget_exceeded());
            })
            .expect("assert updated spendToday=24.0");

            rt_clone.block_on(async {
                client_clone
                    .set_project_autonomy(
                        &pid_clone,
                        &json!({
                            "mode": "software_factory",
                            "limits": { "dailyBudgetUsd": 40.0 }
                        }),
                    )
                    .await
                    .expect("raise dailyBudgetUsd to 40.0");
                let _ = client_clone
                    .trigger_factory_control(&pid_clone, "factory/tick", None)
                    .await
                    .expect("trigger tick after budget raise");
                let deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < deadline {
                    let state = client_clone
                        .get_factory_state(&pid_clone)
                        .await
                        .expect("poll cleared pausedReason");
                    if let Some(loop_rec) = state.loop_state.as_ref()
                        && loop_rec.paused_reason().is_none()
                        && loop_rec.spend_today_usd() == Some(24.0)
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            });

            pane.update(cx, |p, cx| p.reload(cx))
                .expect("reload pane after budget raise");
            let deadline3 = Instant::now() + Duration::from_secs(10);
            loop {
                let cleared = pane
                    .read_with(cx, |p, _| {
                        p.saved_daily_budget_usd() == Some(40.0) && !p.is_daily_budget_exceeded()
                    })
                    .expect("read cleared budget exceeded state");
                if cleared {
                    break;
                }
                assert!(
                    Instant::now() < deadline3,
                    "FactoryIncidentsPane did not clear exceeded state after raising budget to 40.0"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }
            pane.read_with(cx, |p, _| {
                assert_eq!(
                    p.spend_today_summary_ko().as_deref(),
                    Some("오늘 사용 $24.00 / $40.00")
                );
                assert!(!p.is_daily_budget_exceeded());
                let entries = p.incident_entries();
                assert_eq!(entries.len(), 2);
                assert!(entries.iter().any(|e| e.id == split_id && e.action == "split"));
                let original = entries.iter().find(|e| e.id == pane_inc_id).expect("original draft");
                assert_eq!(original.action, "tracking");
                assert_eq!(
                    original.resolved_summary(),
                    Some("실서버 장애 초안 요약 보존 점검")
                );
                assert_eq!(original.resolved_target(), Some("owner/repo#42"));
                assert_eq!(
                    FactoryIncidentsPane::incident_row_summary_text(original),
                    "실서버 장애 초안 요약 보존 점검 · owner/repo#42"
                );
            })
            .expect("assert cleared spendToday=24.0 / 40.0 and preserved incident summary");

            pane.update(cx, |p, cx| {
                p.set_tab(FactoryIncidentsTab::Incidents, cx);
                p.submit_incident_action("approve", Some(pane_inc_id.clone()), cx);
            })
            .expect("submit follow-up approve action from FactoryIncidentsPane");

            let deadline4 = Instant::now() + Duration::from_secs(10);
            loop {
                let approved = pane
                    .read_with(cx, |p, _| {
                        let entries = p.incident_entries();
                        entries.len() == 2
                            && entries.iter().any(|e| e.id == split_id && e.action == "split")
                            && entries.iter().any(|e| {
                                e.id == pane_inc_id
                                    && e.action == "approve"
                                    && e.resolved_summary()
                                        == Some("실서버 장애 초안 요약 보존 점검")
                                    && e.resolved_target() == Some("owner/repo#42")
                            })
                    })
                    .expect("poll pane incident approve update");
                if approved {
                    break;
                }
                assert!(
                    Instant::now() < deadline4,
                    "FactoryIncidentsPane lost incident summary or failed to reload approve action"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            check_incident_link_and_merge(cx, &pane, &rt_clone, &client_clone, &pane_inc_id).await;

            incidents_measure_ready.store(true, Ordering::Release);
            any_win
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("measure real-server incidents tab layout");
            assert!(
                incidents_measure_done.load(Ordering::Acquire),
                "real-server incidents tab layout check did not run during window.draw"
            );

            let admitted_item = rt_clone.block_on(async {
                client_clone
                    .set_project_autonomy(
                        &pid_clone,
                        &json!({
                            "mode": "assisted",
                            "limits": { "dailyBudgetUsd": 40.0 }
                        }),
                    )
                    .await
                    .expect("pause loop in assisted before queuing retry item");
                client_clone
                    .admit_factory_item(
                        &pid_clone,
                        &FactoryAdmitRequest {
                            work_key: "issue:777".to_string(),
                            stage: Some("queued".to_string()),
                            title: Some("Retry mode E2E verification".to_string()),
                            description: None,
                        },
                    )
                    .await
                    .expect("admit issue:777")
            });
            let retry_item_id = admitted_item.id.clone();

            pane.update(cx, |p, cx| {
                p.set_tab(FactoryIncidentsTab::Factory, cx);
                p.reload(cx);
            })
            .expect("switch to factory tab and reload");

            let deadline5 = Instant::now() + Duration::from_secs(10);
            loop {
                let loaded_item = pane
                    .read_with(cx, |p, _| {
                        p.factory_state().is_some_and(|st| {
                            st.items
                                .iter()
                                .any(|it| it.id == retry_item_id && it.stage == "queued")
                        })
                    })
                    .expect("poll admitted item in FactoryIncidentsPane");
                if loaded_item {
                    break;
                }
                assert!(
                    Instant::now() < deadline5,
                    "FactoryIncidentsPane did not load admitted queued item"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            pane.update(cx, |p, cx| {
                p.item_retry(retry_item_id.clone(), "rereview", cx);
            })
            .expect("trigger rereview on queued item without PR");

            let deadline6 = Instant::now() + Duration::from_secs(10);
            loop {
                let got_no_pr = pane
                    .read_with(cx, |p, _| {
                        p.error_banner()
                            .is_some_and(|e| e.conflict == Some(FactoryConflictKind::NoOpenPr))
                    })
                    .expect("poll no_open_pr error banner");
                if got_no_pr {
                    break;
                }
                assert!(
                    Instant::now() < deadline6,
                    "FactoryIncidentsPane did not surface NoOpenPr 409 conflict"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            pane.update(cx, |p, cx| {
                p.item_retry(retry_item_id.clone(), "rebuild", cx);
            })
            .expect("trigger rebuild on already-queued item");

            let deadline7 = Instant::now() + Duration::from_secs(10);
            loop {
                let got_invalid = pane
                    .read_with(cx, |p, _| {
                        p.error_banner().is_some_and(|e| {
                            e.conflict == Some(FactoryConflictKind::InvalidTransition)
                        })
                    })
                    .expect("poll invalid_factory_transition error banner");
                if got_invalid {
                    break;
                }
                assert!(
                    Instant::now() < deadline7,
                    "FactoryIncidentsPane did not surface InvalidTransition 409 conflict"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            error_banner_measure_ready.store(true, Ordering::Release);
            any_win
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("measure real-server 409 error banner layout");
            assert!(
                error_banner_measure_done.load(Ordering::Acquire),
                "real-server 409 error banner layout check did not run during window.draw"
            );

            std::fs::write(&board_mode_file_clone, "live").expect("set board_mode=live");
            rt_clone.block_on(async {
                client_clone
                    .set_project_autonomy(
                        &pid_clone,
                        &json!({
                            "mode": "software_factory",
                            "limits": { "dailyBudgetUsd": 40.0 }
                        }),
                    )
                    .await
                    .expect("re-enable software_factory to start run-777");
                let _ = client_clone
                    .trigger_factory_control(&pid_clone, "factory/tick", None)
                    .await
                    .expect("tick to start run-777");
                let deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < deadline {
                    let st = client_clone
                        .get_factory_state(&pid_clone)
                        .await
                        .expect("poll building state");
                    if st.items.iter().any(|it| {
                        it.id == retry_item_id
                            && it.stage == "building"
                            && it.item.get("data").and_then(|d| d.get("run")).and_then(Value::as_str)
                                == Some("run-777")
                    }) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            });

            pane.update(cx, |p, cx| {
                p.item_retry(retry_item_id.clone(), "rebuild", cx);
            })
            .expect("trigger rebuild while run-777 is live");

            let deadline8 = Instant::now() + Duration::from_secs(10);
            loop {
                let got_live_run = pane
                    .read_with(cx, |p, _| {
                        p.error_banner()
                            .is_some_and(|e| e.conflict == Some(FactoryConflictKind::LiveRunActive))
                    })
                    .expect("poll live_run_active error banner");
                if got_live_run {
                    break;
                }
                assert!(
                    Instant::now() < deadline8,
                    "FactoryIncidentsPane did not surface LiveRunActive 409 conflict"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            std::fs::write(&board_mode_file_clone, "done").expect("set board_mode=done");
            rt_clone.block_on(async {
                let _ = client_clone
                    .trigger_factory_control(&pid_clone, "factory/tick", None)
                    .await
                    .expect("tick to complete and publish PR #777");
                let deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < deadline {
                    let st = client_clone
                        .get_factory_state(&pid_clone)
                        .await
                        .expect("poll verifying/held with PR state");
                    if st.items.iter().any(|it| {
                        let pr_num = it
                            .item
                            .get("data")
                            .and_then(|d| {
                                if it.stage == "held" {
                                    d.get("previous").and_then(|p| p.get("pr"))
                                } else {
                                    d.get("pr")
                                }
                            })
                            .and_then(|pr| pr.get("number"))
                            .and_then(Value::as_u64);
                        it.id == retry_item_id
                            && (it.stage == "verifying" || it.stage == "held")
                            && pr_num == Some(777)
                    }) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                client_clone
                    .set_project_autonomy(
                        &pid_clone,
                        &json!({
                            "mode": "assisted",
                            "limits": { "dailyBudgetUsd": 40.0 }
                        }),
                    )
                    .await
                    .expect("pause loop in assisted before rereview/rebuild round-trip");
            });

            pane.update(cx, |p, cx| {
                p.item_retry(retry_item_id.clone(), "rereview", cx);
            })
            .expect("trigger rereview on item with PR #777");

            let deadline9 = Instant::now() + Duration::from_secs(10);
            loop {
                let rereviewed = pane
                    .read_with(cx, |p, _| {
                        p.error_banner().is_none()
                            && p.status_message() == Some("다시 검토를 요청했습니다.")
                            && p.factory_state().is_some_and(|st| {
                                st.items.iter().any(|it| {
                                    it.id == retry_item_id
                                        && it.stage == "verifying"
                                        && matches!(
                                            it.item
                                                .get("data")
                                                .and_then(|d| d.get("substage"))
                                                .and_then(Value::as_str),
                                            Some("gates" | "ci")
                                        )
                                        && it
                                            .item
                                            .get("retry_count")
                                            .and_then(Value::as_u64)
                                            == Some(1)
                                })
                            })
                    })
                    .expect("poll rereview round-trip");
                if rereviewed {
                    break;
                }
                assert!(
                    Instant::now() < deadline9,
                    "FactoryIncidentsPane rereview round-trip did not reach verifying(gates)"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            pane.update(cx, |p, cx| {
                p.item_retry(retry_item_id.clone(), "rebuild", cx);
            })
            .expect("trigger rebuild on verifying item");

            let deadline10 = Instant::now() + Duration::from_secs(10);
            loop {
                let rebuilt = pane
                    .read_with(cx, |p, _| {
                        p.error_banner().is_none()
                            && p.status_message() == Some("다시 구현 대기열에 올렸습니다.")
                            && p.factory_state().is_some_and(|st| {
                                st.items.iter().any(|it| {
                                    it.id == retry_item_id
                                        && matches!(it.stage.as_str(), "queued" | "building")
                                        && it.item.get("data").and_then(|d| d.get("pr")).is_none()
                                        && it
                                            .item
                                            .get("retry_count")
                                            .and_then(Value::as_u64)
                                            == Some(2)
                                })
                            })
                    })
                    .expect("poll rebuild round-trip");
                if rebuilt {
                    break;
                }
                assert!(
                    Instant::now() < deadline10,
                    "FactoryIncidentsPane rebuild round-trip did not reach queued"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            let scout_repo_dir = root.join("scout-repo");
            let _ = setup_fake_git_repo(&scout_repo_dir);
            std::fs::write(&cost_file_clone, "5.0").expect("reset cost_usd to 5.0");
            std::fs::write(&board_mode_file_clone, "empty").expect("reset board_mode to empty");
            let (scout_proj_status, scout_proj_json) = http_post_json(
                &base_url,
                "/api/projects",
                token,
                &json!({
                    "name": "Scout & Tick Real Server",
                    "path": scout_repo_dir.display().to_string(),
                    "kind": "github",
                    "github": { "owner": "acme", "repo": "demo" }
                }),
            );
            assert_eq!(scout_proj_status, 201, "create scout project failed: {scout_proj_json}");
            let scout_pid = scout_proj_json["project"]["id"]
                .as_str()
                .expect("scout project id")
                .to_string();

            rt_clone.block_on(async {
                client_clone
                    .update_project_vision(&scout_pid, "# 목표\n- Scout 실서버 검증\n# 원칙\n- 안전")
                    .await
                    .expect("set scout vision");
                client_clone
                    .set_project_autonomy(
                        &scout_pid,
                        &json!({
                            "mode": "dark_factory",
                            "limits": { "dailyBudgetUsd": 40.0, "maxConcurrent": 1 }
                        }),
                    )
                    .await
                    .expect("enable dark_factory for scout project");
                let settle_deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < settle_deadline {
                    let st = client_clone
                        .get_factory_state(&scout_pid)
                        .await
                        .expect("poll scout worker attach");
                    if st
                        .worker
                        .as_ref()
                        .is_some_and(|w| w.attached && w.reason.is_empty())
                        && st.loop_state.as_ref().is_some_and(|l| {
                            l.loop_data.get("lastIntakeAt").is_some_and(|v| !v.is_null())
                        })
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            });

            std::fs::write(
                &gh_issues_file,
                serde_json::to_vec(&json!([
                    {
                        "number": 901,
                        "title": "Fix scout intake telemetry",
                        "body": "Body 901",
                        "author": { "login": "maintainer" },
                        "labels": [{ "name": "bug" }, { "name": "af-factory" }],
                        "state": "OPEN",
                        "createdAt": "2027-01-01T00:01:00Z",
                        "updatedAt": "2027-01-01T00:01:00Z",
                        "url": "https://github.com/acme/demo/issues/901"
                    },
                    {
                        "number": 902,
                        "title": "Queue second scout item",
                        "body": "Body 902",
                        "author": { "login": "maintainer" },
                        "labels": [{ "name": "af-factory" }],
                        "state": "OPEN",
                        "createdAt": "2027-01-01T00:02:00Z",
                        "updatedAt": "2027-01-01T00:02:00Z",
                        "url": "https://github.com/acme/demo/issues/902"
                    },
                    {
                        "number": 903,
                        "title": "External untrusted scout item",
                        "body": "Body 903",
                        "author": { "login": "external-contributor" },
                        "labels": [{ "name": "af-factory" }],
                        "state": "OPEN",
                        "createdAt": "2027-01-01T00:03:00Z",
                        "updatedAt": "2027-01-01T00:03:00Z",
                        "url": "https://github.com/acme/demo/issues/903"
                    }
                ]))
                .expect("serialize gh issues"),
            )
            .expect("write gh issues");

            pane.update(cx, |p, cx| {
                p.set_context(
                    Some(client_clone.clone()),
                    Some(scout_pid.clone()),
                    Some("Scout & Tick Real Server".to_string()),
                    Some("dark_factory"),
                    cx,
                );
            })
            .expect("switch pane to scout project");

            let deadline_ctx = Instant::now() + Duration::from_secs(10);
            loop {
                let ctx_ready = pane
                    .read_with(cx, |p, _| {
                        p.factory_state().is_some_and(|st| st.project_id == scout_pid)
                    })
                    .expect("poll scout project context");
                if ctx_ready {
                    break;
                }
                assert!(
                    Instant::now() < deadline_ctx,
                    "FactoryIncidentsPane did not switch to scout project"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            pane.update(cx, |p, cx| {
                p.run_factory_control("factory/scout", cx);
            })
            .expect("trigger factory/scout from FactoryIncidentsPane");

            let deadline_scout = Instant::now() + Duration::from_secs(10);
            loop {
                let scouted = pane
                    .read_with(cx, |p, _| {
                        p.error_banner().is_none()
                            && p.factory_state().is_some_and(|st| {
                                st.project_id == scout_pid
                                    && st.items.len() == 3
                                    && st.loop_state.as_ref().is_some_and(|rec| {
                                        rec.loop_data.get("lastAction").and_then(Value::as_str)
                                            == Some("scout")
                                    })
                            })
                    })
                    .expect("poll factory/scout completion");
                if scouted {
                    break;
                }
                assert!(
                    Instant::now() < deadline_scout,
                    "FactoryIncidentsPane factory/scout did not intake 3 issues"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            pane.read_with(cx, |p, _| {
                let st = p.factory_state().expect("scout factory state");
                let rec = st.loop_state.as_ref().expect("scout loop record");
                assert_eq!(rec.loop_data.get("executed"), Some(&Value::Bool(true)));
                assert_eq!(rec.loop_data.get("intakenQueued").and_then(Value::as_u64), Some(2));
                assert_eq!(rec.loop_data.get("intakenIgnored").and_then(Value::as_u64), Some(1));
                assert_eq!(rec.loop_data.get("buildsStarted").and_then(Value::as_u64), Some(1));
                assert_eq!(rec.loop_data.get("queuedCount").and_then(Value::as_u64), Some(1));
                assert_eq!(rec.loop_data.get("executedCount").and_then(Value::as_u64), Some(4));
                assert_eq!(
                    p.status_message(),
                    Some("할 일 찾기를 실행했습니다 (가져옴 3건 · 대기 1건).")
                );
                assert!(st.items.iter().any(|i| i.work_key == "issue:acme/demo#901" && i.stage == "building"));
                assert!(st.items.iter().any(|i| i.work_key == "issue:acme/demo#902" && i.stage == "queued"));
                assert!(st.items.iter().any(|i| i.work_key == "issue:acme/demo#903" && i.stage == "ignored"));
            })
            .expect("assert FactoryIncidentsPane scout state");

            scout_measure_ready.store(true, Ordering::Release);
            any_win
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("measure FactoryIncidentsPane after scout");
            assert!(
                scout_measure_done.load(Ordering::Acquire),
                "scout real-server FactoryIncidentsPane layout check did not run during window.draw"
            );

            std::fs::write(&board_mode_file_clone, "done").expect("set board_mode=done for tick");
            pane.update(cx, |p, cx| {
                p.run_factory_control("factory/tick", cx);
            })
            .expect("trigger factory/tick from FactoryIncidentsPane");

            let deadline_tick1 = Instant::now() + Duration::from_secs(10);
            loop {
                let ticked = pane
                    .read_with(cx, |p, _| {
                        p.error_banner().is_none()
                            && p.factory_state().is_some_and(|st| {
                                st.items
                                    .iter()
                                    .any(|i| i.work_key == "issue:acme/demo#902" && i.stage == "building")
                                    && st.loop_state.as_ref().is_some_and(|rec| {
                                        rec.loop_data.get("lastAction").and_then(Value::as_str)
                                            == Some("tick")
                                            && rec.loop_data.get("executed") == Some(&Value::Bool(true))
                                    })
                            })
                    })
                    .expect("poll factory/tick execution");
                if ticked {
                    break;
                }
                assert!(
                    Instant::now() < deadline_tick1,
                    "FactoryIncidentsPane factory/tick did not execute queued work"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            pane.read_with(cx, |p, _| {
                let rec = p
                    .factory_state()
                    .and_then(|st| st.loop_state.as_ref())
                    .expect("tick loop record");
                assert_eq!(rec.loop_data.get("executed"), Some(&Value::Bool(true)));
                assert_eq!(rec.loop_data.get("queuedCount").and_then(Value::as_u64), Some(0));
                assert_eq!(rec.loop_data.get("buildsStarted").and_then(Value::as_u64), Some(1));
                let exec_count = rec
                    .loop_data
                    .get("executedCount")
                    .and_then(Value::as_u64)
                    .expect("executedCount");
                assert!(exec_count >= 2, "expected executedCount >= 2, got {exec_count}");
                assert_eq!(
                    p.status_message(),
                    Some(format!("다음 단계를 실행했습니다 (실행 {exec_count}건 · 대기 0건).").as_str())
                );
            })
            .expect("assert FactoryIncidentsPane active tick counts");

            std::fs::write(&board_mode_file_clone, "live").expect("set board_mode=live for settle");
            pane.update(cx, |p, cx| {
                p.run_factory_control("factory/tick", cx);
            })
            .expect("trigger settle factory/tick");

            let deadline_settle = Instant::now() + Duration::from_secs(10);
            loop {
                let settled_901 = pane
                    .read_with(cx, |p, _| {
                        p.error_banner().is_none()
                            && p.factory_state().is_some_and(|st| {
                                st.items.iter().any(|i| {
                                    i.work_key == "issue:acme/demo#901"
                                        && matches!(i.stage.as_str(), "ready" | "held")
                                })
                            })
                    })
                    .expect("poll #901 gates settle");
                if settled_901 {
                    break;
                }
                assert!(
                    Instant::now() < deadline_settle,
                    "FactoryIncidentsPane #901 did not settle to ready/held"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            pane.update(cx, |p, cx| {
                p.run_factory_control("factory/tick", cx);
            })
            .expect("trigger idle factory/tick");

            let deadline_tick2 = Instant::now() + Duration::from_secs(10);
            loop {
                let idle_ticked = pane
                    .read_with(cx, |p, _| {
                        p.error_banner().is_none()
                            && p.factory_state().and_then(|st| st.loop_state.as_ref()).is_some_and(|rec| {
                                rec.loop_data.get("lastAction").and_then(Value::as_str)
                                    == Some("tick")
                                    && rec.loop_data.get("executed") == Some(&Value::Bool(false))
                            })
                    })
                    .expect("poll idle factory/tick");
                if idle_ticked {
                    break;
                }
                assert!(
                    Instant::now() < deadline_tick2,
                    "FactoryIncidentsPane idle factory/tick did not report executed=false"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            pane.read_with(cx, |p, _| {
                let rec = p
                    .factory_state()
                    .and_then(|st| st.loop_state.as_ref())
                    .expect("idle tick loop record");
                assert_eq!(rec.loop_data.get("executed"), Some(&Value::Bool(false)));
                assert_eq!(rec.loop_data.get("executedCount").and_then(Value::as_u64), Some(0));
                assert_eq!(rec.loop_data.get("queuedCount").and_then(Value::as_u64), Some(0));
                assert_eq!(p.status_message(), Some("요청을 받았지만 실행하지 않았습니다."));
            })
            .expect("assert FactoryIncidentsPane idle tick counts");

            rt_clone.block_on(async {
                let _ = client_clone
                    .set_project_autonomy(&scout_pid, &json!({ "mode": "manual" }))
                    .await;
            });

            cleanup_isolated_guards(&server_guard_exit, &tmp_guard_exit);
            println!(
                "factory_incidents_layout: real isolated af-desk-server spendToday & incidents round-trip PASSED"
            );
            std::process::exit(0);
        })
        .detach();
    });
}
