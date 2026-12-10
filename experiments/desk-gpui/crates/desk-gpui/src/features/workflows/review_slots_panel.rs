use std::sync::Arc;

use desk_protocol::{
    AfBoardRunReview, AfReviewDeclaredSlot, AfReviewMutationResponse, AfReviewPreflightSummary,
    AfReviewStatusResponse, AfReviewUnit, UpdateAfReviewConfigRequest, UpdateAfReviewFloorRequest,
};
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, div, prelude::*, px, rgb, rgba,
};

use crate::theme::{StatusTone, ThemePalette, radius, space, status_pill, type_scale};

#[derive(Clone)]
pub struct ReviewPanelCallbacks {
    pub on_refresh: Arc<dyn Fn(u64, String) + Send + Sync>,
    pub on_save_config: Arc<dyn Fn(u64, UpdateAfReviewConfigRequest) + Send + Sync>,
    pub on_set_floor: Arc<dyn Fn(u64, UpdateAfReviewFloorRequest) + Send + Sync>,
}

#[derive(Debug, Clone, Default)]
pub struct ReviewSlotsState {
    pub status: Option<AfReviewStatusResponse>,
    pub loading: bool,
    pub saving: bool,
    pub error_ko: Option<String>,
    pub pending_floor_confirm: Option<String>,
    pub slots: Vec<AfReviewDeclaredSlot>,
    pub max_parallel: u64,
}

impl ReviewSlotsState {
    pub fn apply_status_result(&mut self, result: Result<AfReviewStatusResponse, String>) {
        self.loading = false;
        match result {
            Ok(status) => {
                self.slots = status.declared.slots.clone();
                self.max_parallel = clamp_parallel(
                    status.declared.max_parallel,
                    self.slots.len(),
                    status.usable_count,
                );
                self.error_ko = None;
                self.pending_floor_confirm = None;
                self.status = Some(status);
            }
            Err(err) => {
                self.error_ko = Some(format!("리뷰 상태를 불러오지 못했습니다: {err}"));
            }
        }
    }

    pub fn apply_mutation_result(&mut self, result: Result<AfReviewMutationResponse, String>) {
        self.saving = false;
        match result {
            Ok(res) => self.apply_status_result(Ok(res.status)),
            Err(err) => {
                self.error_ko = Some(format!("리뷰 설정 저장에 실패했습니다: {err}"));
                self.pending_floor_confirm = None;
            }
        }
    }

    fn build_save_req(&mut self, st: &AfReviewStatusResponse) -> UpdateAfReviewConfigRequest {
        self.saving = true;
        self.error_ko = None;
        UpdateAfReviewConfigRequest {
            project_id: st.project_id.clone(),
            slots: self.slots.clone(),
            max_parallel: self.max_parallel,
        }
    }

    pub fn toggle_slot(&mut self, provider: &str) -> Option<UpdateAfReviewConfigRequest> {
        let st = self.status.as_ref()?.clone();
        if !st.supports_review_config {
            return None;
        }
        if let Some(pos) = self.slots.iter().position(|s| s.provider == provider) {
            if self.slots.len() <= 1 {
                return None;
            }
            self.slots.remove(pos);
        } else {
            let unit = st.units.iter().find(|u| u.provider == provider)?;
            if !unit.usable || self.slots.len() >= 2 {
                return None;
            }
            self.slots.push(AfReviewDeclaredSlot {
                provider: provider.to_string(),
                model: None,
                effort: None,
            });
        }
        self.max_parallel = clamp_parallel(self.max_parallel, self.slots.len(), st.usable_count);
        Some(self.build_save_req(&st))
    }

    pub fn set_max_parallel(&mut self, target: u64) -> Option<UpdateAfReviewConfigRequest> {
        let st = self.status.as_ref()?.clone();
        if !st.supports_review_config {
            return None;
        }
        let next = clamp_parallel(target, self.slots.len(), st.usable_count);
        if next == self.max_parallel {
            return None;
        }
        self.max_parallel = next;
        Some(self.build_save_req(&st))
    }

    pub fn cycle_slot_model(&mut self, provider: &str) -> Option<UpdateAfReviewConfigRequest> {
        let st = self.status.as_ref()?.clone();
        if !st.supports_review_config {
            return None;
        }
        let ids: Vec<String> = st
            .available_models
            .get(provider)
            .map(|v| v.iter().map(|m| m.id.clone()).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            return None;
        }
        let slot = self.slots.iter_mut().find(|s| s.provider == provider)?;
        slot.model = cycle_next(slot.model.as_deref(), &ids);
        if slot.model.is_none() {
            slot.effort = None;
        }
        Some(self.build_save_req(&st))
    }

    pub fn cycle_slot_effort(
        &mut self,
        provider: &str,
        allow_effort_max: bool,
    ) -> Option<UpdateAfReviewConfigRequest> {
        let st = self.status.as_ref()?.clone();
        if !st.supports_review_config || !st.supports_effort.get(provider).copied().unwrap_or(false)
        {
            return None;
        }
        let slot = self.slots.iter_mut().find(|s| s.provider == provider)?;
        let model_efforts = slot
            .model
            .as_deref()
            .and_then(|mid| {
                st.available_models
                    .get(provider)?
                    .iter()
                    .find(|m| m.id == mid)
            })
            .map(|m| m.efforts.clone())
            .unwrap_or_default();
        let fallback = vec!["low".into(), "medium".into(), "high".into()];
        let raw_choices = if model_efforts.is_empty() {
            fallback
        } else {
            model_efforts
        };
        let choices: Vec<String> = raw_choices
            .into_iter()
            .filter(|e| allow_effort_max || e.trim() != "max")
            .collect();
        slot.effort = cycle_next(slot.effort.as_deref(), &choices);
        Some(self.build_save_req(&st))
    }

    pub fn request_floor_toggle(&mut self) {
        if let Some(st) = &self.status {
            self.pending_floor_confirm =
                Some(if st.floor == "single" { "2" } else { "single" }.into());
        }
    }

    pub fn confirm_floor_change(&mut self) -> Option<UpdateAfReviewFloorRequest> {
        let st = self.status.as_ref()?;
        let floor = self.pending_floor_confirm.take()?;
        self.saving = true;
        self.error_ko = None;
        Some(UpdateAfReviewFloorRequest {
            project_id: st.project_id.clone(),
            floor,
            confirm: true,
        })
    }

    pub fn stage_summary_ko(&self) -> Option<String> {
        let st = self.status.as_ref()?;
        if !st.supports_review_config {
            return Some("af 갱신 필요".to_string());
        }
        if st.usable_count == 0 {
            return Some("구독 리뷰 0명".to_string());
        }
        let names = if self.slots.is_empty() {
            "미설정".to_string()
        } else {
            self.slots
                .iter()
                .map(|s| s.provider.as_str())
                .collect::<Vec<_>>()
                .join("+")
        };
        if st.floor == "single" || self.max_parallel <= 1 {
            Some(format!("리뷰 {}명 · 순차 · {names}", self.slots.len()))
        } else {
            Some(format!(
                "리뷰 {}명 · 동시 {} · {names}",
                self.slots.len(),
                self.max_parallel
            ))
        }
    }
}

fn cycle_next(current: Option<&str>, options: &[String]) -> Option<String> {
    match current {
        None => options.first().cloned(),
        Some(cur) => match options.iter().position(|o| o == cur) {
            Some(i) if i + 1 < options.len() => Some(options[i + 1].clone()),
            _ => None,
        },
    }
}

fn clamp_parallel(requested: u64, slot_count: usize, usable_count: usize) -> u64 {
    let cap = slot_count.min(usable_count).max(1) as u64;
    requested.clamp(1, cap).min(2)
}

fn chip_button(
    active: bool,
    disabled: bool,
    palette: &'static ThemePalette,
    label: impl Into<SharedString>,
) -> Div {
    let (fg, bg, border) = if active {
        palette.badge_colors(StatusTone::Running)
    } else if disabled {
        (
            rgb(palette.fg4).into(),
            rgb(palette.s2).into(),
            rgba(palette.line).into(),
        )
    } else {
        (
            rgb(palette.fg2).into(),
            rgb(palette.s2).into(),
            rgba(palette.line2).into(),
        )
    };
    let el = div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(type_scale::XS2))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .child(label.into());
    if disabled {
        el
    } else {
        el.cursor_pointer().hover(|s| s.bg(rgb(palette.s3)))
    }
}

fn notice_box(
    id: Option<&'static str>,
    tone: StatusTone,
    palette: &'static ThemePalette,
    msg: impl Into<SharedString>,
) -> Div {
    let (fg, bg, border) = palette.badge_colors(tone);
    let box_el = div()
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(type_scale::XS2))
        .text_color(fg)
        .child(msg.into());
    let _ = id;
    box_el
}

pub fn preflight_summary_text(pf: &AfReviewPreflightSummary) -> String {
    if !pf.supports_review_config {
        return "구독 리뷰 설정 미지원 (af 갱신 필요)".to_string();
    }
    let slots = pf
        .declared
        .slots
        .iter()
        .map(|s| s.provider.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mode = if pf.floor == "single" {
        "단일 리뷰"
    } else if pf.declared.max_parallel > 1 && pf.usable_count >= 2 {
        "동시 리뷰"
    } else {
        "순차 리뷰"
    };
    format!(
        "리뷰어 {}/{} 사용 가능 · {} ({})",
        pf.usable_count,
        pf.required,
        mode,
        if slots.is_empty() {
            "미지정"
        } else {
            &slots
        }
    )
}

pub fn render_preflight_banner(
    status: Option<&AfReviewStatusResponse>,
    preflight: Option<&AfReviewPreflightSummary>,
    palette: &'static ThemePalette,
) -> Option<AnyElement> {
    let text = if let Some(pf) = preflight {
        preflight_summary_text(pf)
    } else if let Some(st) = status {
        if !st.supports_review_config {
            "af를 갱신해야 합니다".to_string()
        } else {
            let names = st
                .declared
                .slots
                .iter()
                .map(|s| s.provider.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let mode = if st.floor == "single" {
                "단일 리뷰"
            } else if st.declared.max_parallel > 1 && st.usable_count >= 2 {
                "동시 리뷰"
            } else {
                "순차 리뷰"
            };
            format!(
                "리뷰 사전 점검 · 사용 가능 구독 {}개 · {} ({})",
                st.usable_count,
                mode,
                if names.is_empty() {
                    "미지정"
                } else {
                    &names
                }
            )
        }
    } else {
        return None;
    };
    let degraded = preflight
        .is_some_and(|p| !p.supports_review_config || p.drift == "fewer" || p.usable_count == 0)
        || status.is_some_and(|s| {
            !s.supports_review_config || s.drift == "fewer" || s.usable_count == 0
        });
    let (fg, bg, border) = palette.badge_colors(if degraded {
        StatusTone::Needs
    } else {
        StatusTone::Idle
    });
    Some(
        div()
            .id("af-review-preflight-banner")
            .w_full()
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
            .rounded(px(radius::MD))
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_size(px(type_scale::XS2))
            .text_color(fg)
            .child(text)
            .into_any_element(),
    )
}

pub fn render_run_reviewers(
    review: Option<&AfBoardRunReview>,
    palette: &'static ThemePalette,
) -> Option<AnyElement> {
    let review = review?;
    let is_single = review.independence.as_deref() == Some("single");
    if review.slots.is_empty() && !is_single {
        return None;
    }
    let mut row = div()
        .id("af-run-reviewers")
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1U));
    if is_single {
        row = row.child(
            div()
                .id("af-run-review-independence")
                .flex_shrink_0()
                .child(status_pill(palette, "!", "단일 리뷰", StatusTone::Needs)),
        );
    }
    for slot in &review.slots {
        let model = slot
            .model_observed
            .as_deref()
            .or(slot.model_requested.as_deref())
            .unwrap_or("기본");
        let (tone, mark) = match slot.verdict.as_deref() {
            Some("approve") => (StatusTone::Done, "✓"),
            Some("changes_requested") | Some("reject") => (StatusTone::Failed, "!"),
            _ => (StatusTone::Idle, "•"),
        };
        let label = match slot.effort.as_deref() {
            Some(eff) => format!("{} · {model} · {eff}", slot.reviewer),
            None => format!("{} · {model}", slot.reviewer),
        };
        row = row.child(status_pill(palette, mark, label, tone));
    }
    Some(row.into_any_element())
}

fn unit_reason_label(unit: &AfReviewUnit) -> &'static str {
    if unit.usable {
        return "사용 가능";
    }
    match unit.reason.as_deref() {
        Some("disabled") => "비활성",
        Some("not_logged_in") => "미로그인",
        Some("binary_missing") => "CLI 없음",
        _ => "사용 불가",
    }
}

pub struct ReviewPanelRenderInput<'a> {
    pub state: &'a ReviewSlotsState,
    pub connection: u64,
    pub project_id: String,
    pub callbacks: Option<&'a ReviewPanelCallbacks>,
    pub palette: &'static ThemePalette,
}

pub fn render_review_panel<T: 'static>(
    input: ReviewPanelRenderInput<'_>,
    cx: &mut Context<T>,
    access_state: impl Fn(&mut T) -> &mut ReviewSlotsState + Copy + 'static,
    allow_effort_max: impl Fn(&T) -> bool + Copy + 'static,
) -> AnyElement {
    let ReviewPanelRenderInput {
        state,
        connection,
        project_id,
        callbacks,
        palette,
    } = input;
    let mut card = div()
        .id("af-review-panel")
        .w_full()
        .mt(px(space::S1U))
        .p(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S2U));

    let refresh_cb = callbacks.map(|c| c.on_refresh.clone());
    let refresh_pid = project_id.clone();
    let header_summary = match &state.status {
        Some(st) if !st.supports_review_config => "af를 갱신해야 합니다".to_string(),
        Some(st) => {
            let accounts = st
                .units
                .iter()
                .filter(|u| !u.account_labels.is_empty())
                .map(|u| format!("{}: {}", u.provider, u.account_labels.join("/")))
                .collect::<Vec<_>>()
                .join(" · ");
            if accounts.is_empty() {
                format!(
                    "사용 가능 구독 {}개 · 권장 병렬 {}",
                    st.usable_count, st.recommended_max_parallel
                )
            } else {
                format!("사용 가능 구독 {}개 ({accounts})", st.usable_count)
            }
        }
        None if state.loading => "구독 리뷰 상태 확인 중...".to_string(),
        None => "구독 리뷰 정보 없음".to_string(),
    };

    card = card.child(
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .id("af-review-subscription-summary")
                    .min_w_0()
                    .flex_1()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child(header_summary),
            )
            .child(
                chip_button(
                    false,
                    state.loading || refresh_cb.is_none(),
                    palette,
                    if state.loading {
                        "확인 중"
                    } else {
                        "새로고침"
                    },
                )
                .id("af-review-refresh-status")
                .when_some(refresh_cb, |el, cb| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        access_state(this).loading = true;
                        cb(connection, refresh_pid.clone());
                        cx.notify();
                    }))
                }),
            ),
    );

    if let Some(err) = &state.error_ko {
        card = card.child(notice_box(None, StatusTone::Failed, palette, err.clone()));
    }

    let Some(st) = &state.status else {
        return card.into_any_element();
    };
    if !st.supports_review_config {
        return card
            .child(
                notice_box(None, StatusTone::Needs, palette, "af를 갱신해야 합니다")
                    .id("af-review-degraded-notice"),
            )
            .into_any_element();
    }

    if st.drift == "fewer" || st.floor == "single" || st.usable_count == 0 {
        let msg = if st.usable_count == 0 {
            "사용 가능한 구독 리뷰어가 없습니다. 공급자 설정에서 로그인해 주세요."
        } else if st.floor == "single" {
            "단일 리뷰 하한이 적용 중입니다. 단일 리뷰로 진행됩니다."
        } else {
            "사용 가능한 구독이 줄어 순차(1개씩) 리뷰로 전환되었습니다."
        };
        card = card.child(
            notice_box(None, StatusTone::Needs, palette, msg).id("af-review-degraded-notice"),
        );
    }

    let save_cb_p1 = callbacks.map(|c| c.on_save_config.clone());
    let save_cb_p2 = callbacks.map(|c| c.on_save_config.clone());
    card = card.child(
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                chip_button(
                    state.max_parallel <= 1,
                    state.saving || save_cb_p1.is_none(),
                    palette,
                    "1개씩 차례대로",
                )
                .id("af-review-parallel-1")
                .when_some(save_cb_p1, |el, cb| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(req) = access_state(this).set_max_parallel(1) {
                            cb(connection, req);
                        }
                        cx.notify();
                    }))
                }),
            )
            .when(st.usable_count >= 2 && state.slots.len() >= 2, |row| {
                row.child(
                    chip_button(
                        state.max_parallel >= 2,
                        state.saving || save_cb_p2.is_none(),
                        palette,
                        "2개 동시",
                    )
                    .id("af-review-parallel-2")
                    .when_some(save_cb_p2, |el, cb| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(req) = access_state(this).set_max_parallel(2) {
                                cb(connection, req);
                            }
                            cx.notify();
                        }))
                    }),
                )
            }),
    );

    for unit in &st.units {
        let active_slot = state.slots.iter().find(|s| s.provider == unit.provider);
        let is_selected = active_slot.is_some();
        let can_toggle = if is_selected {
            state.slots.len() > 1
        } else {
            unit.usable && state.slots.len() < 2
        };
        let p_toggle = unit.provider.clone();
        let p_model = unit.provider.clone();
        let p_effort = unit.provider.clone();
        let cb_toggle = callbacks.map(|c| c.on_save_config.clone());
        let cb_model = callbacks.map(|c| c.on_save_config.clone());
        let cb_effort = callbacks.map(|c| c.on_save_config.clone());
        let model_label = active_slot
            .and_then(|s| s.model.as_deref())
            .map(|m| format!("모델: {m}"))
            .unwrap_or_else(|| "모델: 기본".to_string());
        let effort_label = active_slot
            .and_then(|s| s.effort.as_deref())
            .map(|e| format!("강도: {e}"))
            .unwrap_or_else(|| "강도: 기본".to_string());
        let slot_label = format!(
            "{} {} ({})",
            if is_selected { "✓" } else { "□" },
            unit.provider,
            unit_reason_label(unit)
        );
        let has_models = st
            .available_models
            .get(&unit.provider)
            .is_some_and(|v| !v.is_empty());

        card = card.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U))
                .child(
                    chip_button(
                        is_selected,
                        !can_toggle || state.saving || cb_toggle.is_none(),
                        palette,
                        slot_label,
                    )
                    .id(SharedString::from(format!(
                        "af-review-slot-{}",
                        unit.provider
                    )))
                    .when(can_toggle, |el| {
                        el.when_some(cb_toggle, |el, cb| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(req) = access_state(this).toggle_slot(&p_toggle) {
                                    cb(connection, req);
                                }
                                cx.notify();
                            }))
                        })
                    }),
                )
                .when(is_selected && has_models, |row| {
                    row.child(
                        chip_button(
                            false,
                            state.saving || cb_model.is_none(),
                            palette,
                            model_label,
                        )
                        .id(SharedString::from(format!(
                            "af-review-slot-model-{}",
                            unit.provider
                        )))
                        .when_some(cb_model, |el, cb| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(req) = access_state(this).cycle_slot_model(&p_model) {
                                    cb(connection, req);
                                }
                                cx.notify();
                            }))
                        }),
                    )
                })
                .when(is_selected && unit.supports_effort, |row| {
                    row.child(
                        chip_button(
                            false,
                            state.saving || cb_effort.is_none(),
                            palette,
                            effort_label,
                        )
                        .id(SharedString::from(format!(
                            "af-review-slot-effort-{}",
                            unit.provider
                        )))
                        .when_some(cb_effort, |el, cb| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                let allow_max = allow_effort_max(this);
                                if let Some(req) =
                                    access_state(this).cycle_slot_effort(&p_effort, allow_max)
                                {
                                    cb(connection, req);
                                }
                                cx.notify();
                            }))
                        }),
                    )
                }),
        );
    }

    let floor_cb = callbacks.map(|c| c.on_set_floor.clone());
    let floor_label = if st.floor == "single" {
        "기본 복수 리뷰(2개) 복원"
    } else {
        "단일 리뷰만 사용"
    };
    card = card.child(
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                chip_button(
                    st.floor == "single",
                    state.saving || floor_cb.is_none(),
                    palette,
                    floor_label,
                )
                .id("af-review-floor-toggle")
                .on_click(cx.listener(move |this, _, _, cx| {
                    access_state(this).request_floor_toggle();
                    cx.notify();
                })),
            )
            .when_some(state.pending_floor_confirm.clone(), |row, _| {
                let confirm_cb = floor_cb.clone();
                row.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("최소 기준을 바꿀까요?"),
                )
                .child(
                    chip_button(true, state.saving || confirm_cb.is_none(), palette, "확인")
                        .id("af-review-floor-confirm")
                        .when_some(confirm_cb, |el, cb| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(req) = access_state(this).confirm_floor_change() {
                                    cb(connection, req);
                                }
                                cx.notify();
                            }))
                        }),
                )
                .child(
                    chip_button(false, state.saving, palette, "취소")
                        .id("af-review-floor-cancel")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            access_state(this).pending_floor_confirm = None;
                            cx.notify();
                        })),
                )
            }),
    );

    card.into_any_element()
}

#[cfg(test)]
mod tests {
    #[test]
    fn adr35_pr10_r1_review_slot_effort_cycle_excludes_max_when_disabled_and_preserves_stored_max()
    {
        use std::collections::HashMap;

        use desk_protocol::{AfReviewDeclaredConfig, AfReviewModelOption};

        use super::*;

        let mut available_models = HashMap::new();
        available_models.insert(
            "claude".to_string(),
            vec![AfReviewModelOption {
                id: "claude-opus-5-5".to_string(),
                label: Some("Opus".to_string()),
                efforts: vec!["medium".to_string(), "high".to_string(), "max".to_string()],
                default_effort: Some("high".to_string()),
            }],
        );
        let mut supports_effort = HashMap::new();
        supports_effort.insert("claude".to_string(), true);

        let status = AfReviewStatusResponse {
            project_id: "p1".to_string(),
            supports_review_config: true,
            degraded_reason: None,
            kit_capabilities: vec!["afdesk/6".to_string()],
            profile: Some("2".to_string()),
            backend: Some("local".to_string()),
            floor: "single".to_string(),
            required: 1,
            usable_count: 1,
            max_parallel_cap: 1,
            recommended_max_parallel: 1,
            drift: "none".to_string(),
            declared: AfReviewDeclaredConfig {
                slots: vec![AfReviewDeclaredSlot {
                    provider: "claude".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("max".to_string()),
                }],
                max_parallel: 1,
            },
            units: Vec::new(),
            available_models,
            supports_effort,
            checked_at: "2026-12-10T00:00:00Z".to_string(),
        };

        let mut state = ReviewSlotsState::default();
        state.apply_status_result(Ok(status));
        assert_eq!(state.slots[0].effort.as_deref(), Some("max"));

        let mut seen_disabled = Vec::new();
        for _ in 0..5 {
            let req = state
                .cycle_slot_effort("claude", false)
                .expect("cycle when disabled");
            seen_disabled.push(req.slots[0].effort.clone());
        }
        assert!(
            !seen_disabled
                .iter()
                .any(|effort| effort.as_deref() == Some("max"))
        );

        let mut seen_enabled = Vec::new();
        for _ in 0..5 {
            let req = state
                .cycle_slot_effort("claude", true)
                .expect("cycle when enabled");
            seen_enabled.push(req.slots[0].effort.clone());
        }
        assert!(
            seen_enabled
                .iter()
                .any(|effort| effort.as_deref() == Some("max"))
        );
    }
}
