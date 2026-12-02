#![forbid(unsafe_code)]

#[path = "../src/factory_incidents_pane.rs"]
mod factory_incidents_pane;
#[path = "../src/ui_components/factory_stop.rs"]
mod factory_stop_impl;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/theme.rs"]
mod theme;

mod composer {
    use std::ops::Range;

    use gpui::Context;

    #[derive(Default)]
    pub struct CursorBlink {
        active: bool,
    }

    impl CursorBlink {
        pub fn touch<V: 'static>(
            view: &mut V,
            accessor: fn(&mut V) -> &mut Self,
            _cx: &mut Context<V>,
        ) {
            accessor(view).active = true;
        }
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct ComposerBuffer {
        text: String,
        selected_range: Range<usize>,
        marked_range: Option<Range<usize>>,
    }

    impl ComposerBuffer {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn text(&self) -> &str {
            &self.text
        }

        pub fn selected_range(&self) -> Range<usize> {
            self.selected_range.clone()
        }

        pub fn marked_range(&self) -> Option<Range<usize>> {
            self.marked_range.clone()
        }

        pub fn is_composing(&self) -> bool {
            self.marked_range.is_some()
        }

        pub fn text_for_range(
            &self,
            range_utf16: Range<usize>,
            adjusted_range: &mut Option<Range<usize>>,
        ) -> Option<String> {
            let start = range_utf16.start.min(self.text.len());
            let end = range_utf16.end.min(self.text.len()).max(start);
            *adjusted_range = Some(start..end);
            Some(self.text[start..end].to_string())
        }

        pub fn selected_text_range_utf16(&self) -> Range<usize> {
            self.selected_range.clone()
        }

        pub fn marked_text_range_utf16(&self) -> Option<Range<usize>> {
            self.marked_range.clone()
        }

        pub fn unmark_text(&mut self) {
            if let Some(m) = self.marked_range.take() {
                self.selected_range = m.end..m.end;
            }
        }

        pub fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, new_text: &str) {
            let range = range_utf16.unwrap_or_else(|| self.selected_range.clone());
            let start = range.start.min(self.text.len());
            let end = range.end.min(self.text.len()).max(start);
            self.text.replace_range(start..end, new_text);
            let next = start + new_text.len();
            self.selected_range = next..next;
            self.marked_range = None;
        }

        pub fn replace_and_mark_text_in_range(
            &mut self,
            range_utf16: Option<Range<usize>>,
            new_text: &str,
            _new_selected_range: Option<Range<usize>>,
        ) {
            let range = range_utf16.unwrap_or_else(|| self.selected_range.clone());
            let start = range.start.min(self.text.len());
            let end = range.end.min(self.text.len()).max(start);
            self.text.replace_range(start..end, new_text);
            let marked_end = start + new_text.len();
            self.marked_range = (!new_text.is_empty()).then_some(start..marked_end);
            self.selected_range = marked_end..marked_end;
        }

        pub fn insert_newline(&mut self) {
            self.replace_text_in_range(None, "\n");
        }

        pub fn backspace(&mut self) -> bool {
            if !self.selected_range.is_empty() {
                let r = self.selected_range.clone();
                self.text.replace_range(r.clone(), "");
                self.selected_range = r.start..r.start;
                return true;
            }
            if self.selected_range.start == 0 {
                return false;
            }
            let prev = self.text[..self.selected_range.start]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.text.replace_range(prev..self.selected_range.start, "");
            self.selected_range = prev..prev;
            true
        }

        pub fn delete(&mut self) -> bool {
            if self.selected_range.end >= self.text.len() {
                return false;
            }
            let next = self.text[self.selected_range.end..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| self.selected_range.end + i)
                .unwrap_or(self.text.len());
            self.text.replace_range(self.selected_range.end..next, "");
            true
        }

        pub fn move_left(&mut self) {
            let pos = self.text[..self.selected_range.start]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.selected_range = pos..pos;
        }

        pub fn move_right(&mut self) {
            let pos = self.text[self.selected_range.end..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| self.selected_range.end + i)
                .unwrap_or(self.text.len());
            self.selected_range = pos..pos;
        }

        pub fn move_home(&mut self) {
            self.selected_range = 0..0;
        }

        pub fn move_end(&mut self) {
            let end = self.text.len();
            self.selected_range = end..end;
        }

        pub fn select_all(&mut self) {
            self.selected_range = 0..self.text.len();
        }

        pub fn selected_text(&self) -> Option<String> {
            let start = self.selected_range.start.min(self.text.len());
            let end = self.selected_range.end.min(self.text.len());
            (start < end).then(|| self.text[start..end].to_string())
        }

        pub fn clear(&mut self) {
            self.text.clear();
            self.selected_range = 0..0;
            self.marked_range = None;
        }
    }
}

mod ui_components {
    use gpui::{Div, IntoElement, ParentElement, ScrollHandle, Styled, div, prelude::*, px};

    pub(crate) use crate::factory_stop_impl as factory_stop;

    pub fn render_centered_block_scroll_viewport(
        id: impl Into<gpui::ElementId>,
        scroll_handle: &ScrollHandle,
        pad_x: f32,
        pad_top: f32,
        pad_bottom: f32,
        inner: impl IntoElement,
    ) -> gpui::Stateful<Div> {
        let centered_row = div()
            .w_full()
            .min_w_0()
            .px(px(pad_x))
            .pt(px(pad_top))
            .pb(px(pad_bottom))
            .flex()
            .justify_center()
            .child(inner);
        div()
            .id(id)
            .block()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(scroll_handle)
            .child(centered_row)
    }
}

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{
    FactoryItemRecord, FactoryLoopRecord, FactoryProjectState, FactoryScorecard,
    IncidentRecordEntry, IncidentsStoreResponse, KillSwitchResponse, ScorecardParticipantRow,
};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};
use serde_json::json;
use tokio::runtime::Runtime;

use crate::factory_incidents_pane::{
    FactoryErrorKind, FactoryIncidentsPane, FactoryIncidentsTab, VISION_STARTER_TEMPLATE,
    analyze_vision_markdown, format_factory_error,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::factory_stop::{
    FactoryCommand, FactoryRequest, FactoryStopControl, StopState,
};

fn px_f(v: Pixels) -> f32 {
    f32::from(v)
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

    factory_stop.update(cx, |ctrl, cx| {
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
        assert_eq!(ctrl.state(), StopState::Off);
        assert_eq!(ctrl.state().label(), "자동 실행 켜짐");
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
        assert_eq!(ctrl.state(), StopState::On(2));
        assert_eq!(ctrl.state().label(), "전체 자동 실행 멈춤 상태");
        ctrl.lost_transport(cx);
        assert_eq!(ctrl.state(), StopState::Unknown);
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
    pane.update(cx, |p, cx| {
        p.set_context(
            None,
            Some("p0".to_string()),
            Some("초기 프로젝트".to_string()),
            Some("manual"),
            cx,
        );
        p.set_context(
            None,
            Some("p1".to_string()),
            Some("팩토리 테스트 프로젝트".to_string()),
            Some("assisted"),
            cx,
        );
    });

    let raw_409 = r#"http error 409: {"error":{"code":"vision_required","message":"A non-empty VISION.md document is required before enabling software_factory or dark_factory mode"}}"#;
    let formatted = format_factory_error(raw_409);
    if formatted.kind != FactoryErrorKind::VisionRequired {
        failures.push("vision_required error was not classified as VisionRequired".to_string());
    }
    if formatted.message.contains("http error") || formatted.message.contains('{') {
        failures.push(format!("raw JSON leaked into error banner: {}", formatted.message));
    }

    pane.update(cx, |p, cx| {
        p.record_error(raw_409, cx);
    });
    if pane.read(cx).error_banner().is_none() {
        failures.push("expected error banner after record_error".to_string());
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

            let top_children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let top_cap = Rc::clone(&top_children_slot);
            let top_bar = pane.update(cx, |p, cx| {
                p.render_top_bar(palette, cx)
                    .on_children_prepainted(move |children, _, _| *top_cap.borrow_mut() = children)
            });
            let (top_outer, _) = measure_div_children(
                top_bar.into_any_element(),
                width,
                AvailableSpace::MinContent,
                window,
                cx,
            );
            for (ix, child) in top_children_slot.borrow().iter().enumerate() {
                let tag = format!("top_bar[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, width, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            let err_children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let err_cap = Rc::clone(&err_children_slot);
            let err_banner = pane.update(cx, |p, cx| {
                p.render_error_banner(&formatted, palette, cx)
                    .on_children_prepainted(move |children, _, _| *err_cap.borrow_mut() = children)
            });
            let (err_outer, _) = measure_div_children(
                err_banner.into_any_element(),
                width,
                AvailableSpace::MinContent,
                window,
                cx,
            );
            for (ix, child) in err_children_slot.borrow().iter().enumerate() {
                let tag = format!("error_banner[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, width, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }
            let err_children = err_children_slot.borrow();
            if let (Some(min_top), Some(max_bottom)) = (
                err_children.iter().map(|b| px_f(b.top())).reduce(f32::min),
                err_children
                    .iter()
                    .map(|b| px_f(b.bottom()))
                    .reduce(f32::max),
            ) {
                let top_pad = min_top - px_f(err_outer.top());
                let bottom_pad = px_f(err_outer.bottom()) - max_bottom;
                if (top_pad - bottom_pad).abs() > 1.5 {
                    failures.push(format!(
                        "error_banner asymmetric padding ({theme:?}@{width:.0}): top={top_pad:.2} bottom={bottom_pad:.2}"
                    ));
                }
            }

            let content_w = (width - 40.0).min(960.0);
            let mode_div = pane.update(cx, |p, cx| p.render_autonomy_chips(palette, cx));
            let (_, mode_chips) = measure_direct_children(mode_div, content_w - 32.0, window, cx);
            if mode_chips.len() != 4 {
                failures.push(format!("expected 4 autonomy chips, got {}", mode_chips.len()));
            }
            for (ix, chip) in mode_chips.iter().enumerate() {
                let tag = format!("autonomy_chip[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *chip, content_w - 32.0, &mut failures);
                check_vertical_crush(&tag, *chip, &mut failures);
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
                failures.push("apply_vision_template did not populate VISION_STARTER_TEMPLATE".to_string());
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
            let inc_pop_div =
                pane.update(cx, |p, cx| p.render_incidents_tab(window, palette, cx));
            let (inc_pop_outer, inc_pop_children) =
                measure_direct_children(inc_pop_div, content_w, window, cx);
            for (ix, child) in inc_pop_children.iter().enumerate() {
                let tag = format!("incidents_populated_section[{ix}]/{theme:?}@{width:.0}");
                check_horizontal_bounds(&tag, *child, content_w, &mut failures);
                check_vertical_crush(&tag, *child, &mut failures);
            }

            println!(
                "MEASURED factory_incidents/{theme:?}@{width:.0}x{height:.0} | top={:.1}x{:.1} err={:.1}x{:.1} factory_empty={:.1}x{:.1} factory_pop={:.1}x{:.1} vision_empty={:.1}x{:.1}(ed={:.1}) vision_tpl={:.1}x{:.1}(ed={:.1}) inc_empty={:.1}x{:.1} inc_pop={:.1}x{:.1}",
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
                px_f(inc_empty_outer.size.width),
                px_f(inc_empty_outer.size.height),
                px_f(inc_pop_outer.size.width),
                px_f(inc_pop_outer.size.height),
            );
        }
    }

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
                            "factory_incidents_layout: all CoreText/Taffy checks passed across 900x640 & 1280x800 (Dark + Light, 0 overflow, 0 vertical crush)"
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
