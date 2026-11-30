use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::{
    QaAttempt, QaJobState, QaNodeRecord, QaNodesResponse, QaPlatform, QaRequest, QaRequestState,
    QaVerdict,
};
use gpui::{
    Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, ScrollHandle,
    SharedString, Styled, Window, div, prelude::*, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::qa_state::{
    BindingChainLink, BindingLinkStatus, OverallQaVerdict, QaBindingSummary, QaSessionCapability,
    REAL_DEVICE_MANUAL_NOTICE, REAL_DEVICE_MANUAL_ROWS, artifacts_for_attempt, attempt_reason_code,
    blocked_reason_info, build_binding_chain_links, can_approve_qa_request, can_discard_qa,
    cancel_status_label, compute_qa_overall_verdict, effective_qa_node_online, job_state_label,
    latest_attempt_for_platform,
};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, danger_pill_colors, dashed_unfilled_pill,
    primary_action_style, radius, status_pill, transparent,
};

#[derive(Clone)]
pub struct QaPaneCallbacks {
    pub on_open_browser: Arc<dyn Fn() + Send + Sync>,
    pub on_refresh: Arc<dyn Fn(Option<String>, Option<String>) + Send + Sync>,
    pub on_create_request: Arc<dyn Fn(String, String, Vec<QaPlatform>) + Send + Sync>,
    pub on_approve_request: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_discard_request: Arc<dyn Fn(String) + Send + Sync>,
    pub on_cancel_job: Arc<dyn Fn(String, QaPlatform, u32) + Send + Sync>,
    pub on_rerun_job: Arc<dyn Fn(String, QaPlatform) + Send + Sync>,
}

/// Interactive Task QA Tab rendering requests, platform attempts, binding hashes, and evidence.
///
/// Intentionally exposes ZERO merge, complete, or release buttons (§8.1: QA is never an `af` input).
pub struct QaPane {
    pub theme_mode: ThemeMode,
    pub project_id: Option<String>,
    pub active_af_run: Option<String>,
    pub available_pr_sha: Option<String>,
    pub capability: QaSessionCapability,
    pub connected: bool,
    pub node_online: bool,
    pub nodes: Vec<QaNodeRecord>,
    pub requests: Vec<QaRequest>,
    pub selected_request_id: Option<String>,
    pub selected_attempts: HashMap<(String, QaPlatform), u32>,
    pub busy: bool,
    pub error_message: Option<String>,
    scroll_handle: ScrollHandle,
    callbacks: QaPaneCallbacks,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
}

impl QaPane {
    pub fn new(callbacks: QaPaneCallbacks) -> Self {
        Self {
            theme_mode: ThemeMode::Dark,
            project_id: None,
            active_af_run: None,
            available_pr_sha: None,
            capability: QaSessionCapability::Owner,
            connected: true,
            node_online: true,
            nodes: Vec::new(),
            requests: Vec::new(),
            selected_request_id: None,
            selected_attempts: HashMap::new(),
            busy: false,
            error_message: None,
            scroll_handle: ScrollHandle::new(),
            callbacks,
            layout_probe: None,
        }
    }

    pub fn set_context(
        &mut self,
        project_id: Option<String>,
        af_run: Option<String>,
        pr_sha: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.project_id = project_id;
        self.active_af_run = af_run;
        self.available_pr_sha = pr_sha;
        cx.notify();
    }

    pub fn set_nodes(&mut self, resp: QaNodesResponse, cx: &mut Context<Self>) {
        self.node_online = resp.any_online || resp.nodes.iter().any(|n| n.online);
        self.nodes = resp.nodes;
        cx.notify();
    }

    pub fn set_requests(&mut self, requests: Vec<QaRequest>, cx: &mut Context<Self>) {
        let keep = self
            .selected_request_id
            .as_ref()
            .filter(|id| requests.iter().any(|r| &r.request_id == *id))
            .cloned();
        self.selected_request_id =
            keep.or_else(|| requests.first().map(|r| r.request_id.clone()));
        self.requests = requests;
        self.busy = false;
        cx.notify();
    }

    pub fn active_request(&self) -> Option<&QaRequest> {
        let filtered: Vec<&QaRequest> = self
            .requests
            .iter()
            .filter(|r| {
                self.active_af_run
                    .as_deref()
                    .is_none_or(|run| r.af_run == run)
            })
            .collect();
        self.selected_request_id
            .as_deref()
            .and_then(|id| filtered.iter().copied().find(|r| r.request_id == id))
            .or_else(|| filtered.first().copied())
            .or_else(|| self.requests.first())
    }

    fn resolved_attempt<'a>(
        &self,
        req: &'a QaRequest,
        platform: QaPlatform,
    ) -> Option<&'a QaAttempt> {
        if let Some(&chosen) = self
            .selected_attempts
            .get(&(req.request_id.clone(), platform))
            && let Some(found) = req
                .attempts
                .iter()
                .find(|a| a.platform == platform && a.attempt == chosen)
        {
            return Some(found);
        }
        latest_attempt_for_platform(&req.attempts, platform)
    }

    fn render_empty_state(&self, palette: &'static ThemePalette) -> Div {
        let can_create = self.connected
            && !self.busy
            && self.project_id.is_some()
            && self.active_af_run.is_some()
            && self.available_pr_sha.is_some();
        let (action_bg, action_fg) = primary_action_style(palette, can_create);
        let on_create = self.callbacks.on_create_request.clone();
        let pid = self.project_id.clone();
        let run = self.active_af_run.clone();

        let pr_hint = match &self.available_pr_sha {
            Some(sha) => format!("이 run의 PR 커밋({sha})을 자동으로 사용합니다 — 직접 입력하지 않습니다."),
            None => "PR이 아직 없는 run에는 요청을 만들 수 없습니다. 노드가 가져갈 커밋이 원격에 없기 때문입니다.".to_string(),
        };

        let mut wrapper = div().w_full().flex().flex_col().gap(px(12.0));

        let card = div()
            .relative()
            .w_full()
            .p(px(28.0))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .text_size(px(15.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("이 작업에 모바일 QA 요청이 없습니다"),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(palette.fg3))
                    .child("후보 빌드를 전용 Android AVD와 iOS Simulator에 올려 고정 테스트를 돌립니다. 통과해도 병합·완료는 승인되지 않습니다."),
            )
            .child(
                div()
                    .id("qa-create-request-btn")
                    .mt(px(6.0))
                    .px(px(16.0))
                    .py(px(8.0))
                    .rounded(px(radius::MD))
                    .bg(action_bg)
                    .when(can_create, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.shadow(palette.lift_2()))
                            .active(|s| s.shadow(palette.lift_1()))
                    })
                    .shadow(palette.lift_1())
                    .text_color(action_fg)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_click(move |_, _, _| {
                        if can_create
                            && let (Some(p), Some(r)) = (pid.clone(), run.clone())
                        {
                            on_create(p, r, vec![QaPlatform::Android, QaPlatform::Ios]);
                        }
                    })
                    .child("+ 모바일 QA 요청 만들기"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(palette.fg3))
                    .child("커밋은 이 작업의 PR에서 자동으로 고릅니다 — 직접 입력하지 않습니다."),
            );

        wrapper = wrapper.child(card);

        wrapper.child(
            div()
                .w_full()
                .px(px(14.0))
                .py(px(11.0))
                .rounded(px(radius::LG))
                .bg(transparent())
                .border_1()
                .border_color(rgba(palette.line2))
                .text_size(px(11.5))
                .text_color(rgb(palette.fg3))
                .child(pr_hint),
        )
    }

    fn render_platform_card(
        &self,
        req: &QaRequest,
        platform: QaPlatform,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let attempts: Vec<&QaAttempt> = req
            .attempts
            .iter()
            .filter(|a| a.platform == platform)
            .collect();
        let active_attempt = self.resolved_attempt(req, platform);
        let is_unknown = active_attempt.is_some_and(|a| {
            a.state == QaJobState::Unknown
                || a.result
                    .as_ref()
                    .is_some_and(|r| r.status == QaVerdict::Unknown)
        });

        let (pill_glyph, pill_label, pill_tone, pill_is_unknown) = match active_attempt {
            None => ("○", "대기", StatusTone::Idle, false),
            Some(att) => match att.state {
                QaJobState::Reported => match att.result.as_ref().map(|r| r.status) {
                    Some(QaVerdict::Pass) => ("✓", "통과", StatusTone::Done, false),
                    Some(QaVerdict::Fail) => ("✕", "실패", StatusTone::Failed, false),
                    Some(QaVerdict::Blocked) | None => ("⊘", "판정 못 함", StatusTone::Refusal, false),
                    Some(QaVerdict::Unknown) => ("?", "실행 미확인", StatusTone::Idle, true),
                },
                QaJobState::Running => ("●", "실행 중", StatusTone::Running, false),
                QaJobState::Unknown => ("?", "실행 미확인", StatusTone::Idle, true),
                QaJobState::Cancelled => ("✕", "취소됨", StatusTone::Refusal, false),
                QaJobState::Queued | QaJobState::Leased => {
                    ("○", job_state_label(att.state), StatusTone::Idle, false)
                }
            },
        };

        let mut card = div()
            .relative()
            .flex_1()
            .min_w(px(200.0))
            .max_w_full()
            .p(px(16.0))
            .rounded(px(radius::XL))
            .bg(if is_unknown {
                transparent()
            } else {
                rgb(palette.s1)
            })
            .border_1()
            .when(is_unknown, |d| d.border_dashed())
            .border_color(if is_unknown {
                rgba(palette.border_strong)
            } else {
                rgba(palette.line)
            })
            .when(!is_unknown, |d| d.shadow(palette.lift_1()))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .truncate()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(platform.display_label()),
                    )
                    .child(
                        div().flex_shrink_0().child(if pill_is_unknown {
                            dashed_unfilled_pill(palette, pill_glyph, pill_label)
                        } else {
                            status_pill(palette, pill_glyph, pill_label, pill_tone)
                        }),
                    ),
            );

        if attempts.len() > 1 {
            let mut picker = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .flex_wrap();
            let req_id_owned = req.request_id.clone();
            for att in &attempts {
                let num = att.attempt;
                let selected = active_attempt.is_some_and(|a| a.attempt == num);
                let rid = req_id_owned.clone();
                picker = picker.child(
                    div()
                        .id(SharedString::from(format!(
                            "qa-attempt-{}-{}-{num}",
                            req.request_id,
                            platform.as_str()
                        )))
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(radius::XS))
                        .bg(if selected {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if selected {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(10.0))
                        .text_color(if selected {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg3)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_attempts
                                .insert((rid.clone(), platform), num);
                            cx.notify();
                        }))
                        .child(format!("시도 #{num}")),
                );
            }
            card = card.child(picker);
        }

        let effective_online = effective_qa_node_online(self.node_online, Some(req));
        if let Some(att) = active_attempt {
            if let Some(cancel_label) = cancel_status_label(att, effective_online) {
                let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
                card = card.child(
                    div()
                        .px(px(9.0))
                        .py(px(5.0))
                        .rounded(px(radius::SM))
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(cancel_label),
                );
            }

            if let Some(code) = attempt_reason_code(att) {
                let info = blocked_reason_info(code);
                card = card.child(
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(radius::MD))
                        .bg(palette.tint_bg(palette.refusal))
                        .border_1()
                        .border_color(palette.tint_border(palette.refusal))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.refusal))
                                .child(format!("판정 못 함 사유: {} ({code})", info.label)),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(palette.fg2))
                                .child(info.description),
                        ),
                );
            }

            if let Some(res) = &att.result
                && let Some(step) = res.failed_step.as_deref().filter(|s| !s.trim().is_empty())
            {
                card = card.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(palette.failed))
                        .child(format!("실패 단계: {step}")),
                );
            }

            let chain_links = build_binding_chain_links(req, att);
            card = card.child(render_binding_chain_row(&chain_links, palette));

            if let Some(binding) = QaBindingSummary::from_attempt(req, att) {
                let hash_line = if binding.hashes_match {
                    format!(
                        "산출물 · 설치본 일치 ({})",
                        short_sha(&binding.artifact_sha256)
                    )
                } else {
                    format!(
                        "산출물({}) ≠ 설치본({})",
                        short_sha(&binding.artifact_sha256),
                        short_sha(&binding.installed_sha256)
                    )
                };
                card = card.child(
                    div()
                        .w_full()
                        .p(px(11.0))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(10.5))
                        .text_color(rgb(palette.fg3))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(format!(
                            "기기: {} · {}",
                            binding.device_name, binding.os_version
                        ))
                        .child(format!(
                            "커밋: {} · 시도 #{}",
                            short_sha(&binding.commit_sha),
                            binding.attempt
                        ))
                        .child(
                            div()
                                .text_color(if binding.hashes_match {
                                    rgb(palette.done)
                                } else {
                                    rgb(palette.failed)
                                })
                                .child(hash_line),
                        ),
                );
            }

            let scoped_artifacts = artifacts_for_attempt(req, platform, att.attempt);
            if !scoped_artifacts.is_empty() {
                let mut art_list = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child(format!(
                                "증거 캡처 · 리포트 (시도 #{} 전용, 라이브 아님)",
                                att.attempt
                            )),
                    );
                for art in scoped_artifacts {
                    art_list = art_list.child(
                        div()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(radius::XS))
                            .bg(rgb(palette.s2))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(10.0))
                            .text_color(rgb(palette.fg2))
                            .child(format!("{} · {} ({}B)", art.kind, art.artifact_id, art.bytes)),
                    );
                }
                card = card.child(art_list);
            }

            let mut actions = div().flex().items_center().gap(px(8.0)).pt(px(4.0));
            let can_cancel = self.connected
                && self.capability == QaSessionCapability::Owner
                && matches!(
                    att.state,
                    QaJobState::Queued | QaJobState::Leased | QaJobState::Running | QaJobState::Unknown
                )
                && att.cancel_requested_at.is_none();
            if can_cancel {
                let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
                let on_cancel = self.callbacks.on_cancel_job.clone();
                let rid = req.request_id.clone();
                let att_num = att.attempt;
                actions = actions.child(
                    div()
                        .id(SharedString::from(format!(
                            "qa-cancel-{}-{}-{att_num}",
                            req.request_id,
                            platform.as_str()
                        )))
                        .px(px(10.0))
                        .py(px(4.5))
                        .rounded(px(radius::SM))
                        .bg(danger_bg)
                        .border_1()
                        .border_color(danger_border)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(danger_fg)
                        .cursor_pointer()
                        .on_click(move |_, _, _| on_cancel(rid.clone(), platform, att_num))
                        .child("취소"),
                );
            }

            let can_rerun = self.connected
                && self.capability == QaSessionCapability::Owner
                && req.state == QaRequestState::Approved
                && matches!(
                    att.state,
                    QaJobState::Reported | QaJobState::Unknown | QaJobState::Cancelled
                );
            if can_rerun {
                let on_rerun = self.callbacks.on_rerun_job.clone();
                let rid = req.request_id.clone();
                actions = actions.child(
                    div()
                        .id(SharedString::from(format!(
                            "qa-rerun-{}-{}",
                            req.request_id,
                            platform.as_str()
                        )))
                        .px(px(10.0))
                        .py(px(4.5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .cursor_pointer()
                        .on_click(move |_, _, _| on_rerun(rid.clone(), platform))
                        .child("다시 실행"),
                );
            }
            card = card.child(actions);
        }

        card
    }
}

impl Render for QaPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let on_refresh = self.callbacks.on_refresh.clone();
        let pid_refresh = self.project_id.clone();
        let run_refresh = self.active_af_run.clone();
        let active_req = self.active_request().cloned();
        let effective_online = effective_qa_node_online(self.node_online, active_req.as_ref());

        let (node_fg, node_bg, node_border, node_glyph, node_title, node_sub) = if effective_online
        {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Done);
            (
                fg,
                bg,
                border,
                "✓",
                "QA 노드 연결됨",
                "Android · iOS 후보 빌드를 당겨와 실행합니다",
            )
        } else {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
            (
                fg,
                bg,
                border,
                "○",
                "QA 노드 오프라인",
                "요청은 접수됩니다. 노드가 돌아올 때까지 실행하지 않습니다",
            )
        };

        let mut node_strip_card = div()
            .relative()
            .w_full()
            .px(px(14.0))
            .py(px(11.0))
            .rounded(px(radius::LG))
            .bg(node_bg)
            .border_1()
            .border_color(node_border)
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .min_w(px(140.0))
                            .max_w_full()
                            .flex_grow()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(node_fg)
                                    .child(node_glyph),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(node_title),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.0))
                                            .text_color(rgb(palette.fg3))
                                            .child(node_sub),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("qa-refresh-btn")
                            .relative()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(11.0))
                            .py(px(5.0))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                            .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .shadow(palette.lift_1())
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                on_refresh(pid_refresh.clone(), run_refresh.clone());
                            })
                            .child("새로고침"),
                    ),
            );

        let discovered_sims: Vec<_> = self
            .nodes
            .iter()
            .flat_map(|node| node.simulators.iter())
            .collect();
        if !discovered_sims.is_empty() {
            let mut sims_row = div()
                .w_full()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child("연결된 기기"),
                );
            for (ix, sim) in discovered_sims.into_iter().take(6).enumerate() {
                let tone = if sim.state.eq_ignore_ascii_case("booted")
                    || sim.state.eq_ignore_ascii_case("online")
                    || sim.state.eq_ignore_ascii_case("ready")
                {
                    StatusTone::Done
                } else {
                    StatusTone::Idle
                };
                let short_id = if sim.udid_or_avd.trim().is_empty() {
                    String::new()
                } else {
                    format!(
                        " · {}",
                        crate::ui_components::truncate_utf8_chars(sim.udid_or_avd.trim(), 8)
                    )
                };
                let label = format!(
                    "{} · {}{}",
                    sim.platform_label(),
                    sim.name.trim(),
                    short_id
                );
                sims_row = sims_row.child(
                    div()
                        .id(("qa-node-sim", ix))
                        .child(status_pill(palette, "◉", label, tone)),
                );
            }
            node_strip_card = node_strip_card.child(sims_row);
        }

        let mut content = div()
            .w_full()
            .px(px(18.0))
            .py(px(18.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(node_strip_card);

        if let Some(err) = &self.error_message {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            content = content.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(11.5))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        if let Some(req) = active_req {
            let is_discarded = req.discarded_at.is_some();
            let overall = compute_qa_overall_verdict(&req.required_platforms, &req.attempts);
            let overall_tone = match overall {
                OverallQaVerdict::Pass => StatusTone::Done,
                OverallQaVerdict::Fail => StatusTone::Failed,
                OverallQaVerdict::Blocked => StatusTone::Refusal,
                OverallQaVerdict::Unknown | OverallQaVerdict::Queued => StatusTone::Idle,
            };
            let overall_pill = if is_discarded {
                status_pill(palette, "✕", "초안 버려짐", StatusTone::Refusal)
            } else if overall == OverallQaVerdict::Unknown {
                dashed_unfilled_pill(palette, "?", overall.label())
            } else {
                status_pill(palette, "●", overall.label(), overall_tone)
            };

            let mut header_left = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(format!(
                            "{} · {}",
                            req.suite_id,
                            short_sha(&req.commit_sha)
                        )),
                )
                .child(overall_pill);
            if req.participants.len() > 1 {
                header_left = header_left.child(status_pill(
                    palette,
                    "◈",
                    format!("QA 요청 1 · 봇 {}", req.participants.len()),
                    StatusTone::Idle,
                ));
            }

            let mut summary_card = div()
                .relative()
                .w_full()
                .flex_shrink_0()
                .p(px(16.0))
                .rounded(px(radius::XL))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .shadow(palette.lift_1())
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(header_left)
                        .child(
                            div()
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(px(10.5))
                                .text_color(rgb(palette.fg3))
                                .child(format!(
                                    "run {} · payload {}",
                                    req.af_run,
                                    short_sha(&req.payload_sha256)
                                )),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg3))
                        .child("전체 판정은 필수 플랫폼 최신 시도의 계산값입니다. 통과해도 병합·완료는 승인되지 않습니다."),
                );

            if let Some(note) = req.bot_note.as_deref().filter(|s| !s.trim().is_empty()) {
                summary_card = summary_card.child(
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg4))
                                .child("봇이 쓴 글 (참고용, 판정 입력 아님)"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.fg2))
                                .child(note.to_string()),
                        ),
                );
            }

            let allow_approve = can_approve_qa_request(self.capability, &req, self.connected);
            let allow_discard = can_discard_qa(self.capability, &req, self.connected);
            if allow_approve || allow_discard {
                let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
                let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
                let on_approve = self.callbacks.on_approve_request.clone();
                let on_discard = self.callbacks.on_discard_request.clone();
                let rid_approve = req.request_id.clone();
                let rid_discard = req.request_id.clone();
                let sha = req.payload_sha256.clone();

                let mut btn_row = div().flex().items_center().gap(px(8.0));
                if allow_approve {
                    btn_row = btn_row.child(
                        div()
                            .id("qa-approve-btn")
                            .px(px(14.0))
                            .py(px(7.0))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .hover(|s| s.shadow(palette.lift_2()))
                            .active(|s| s.shadow(palette.lift_1()))
                            .shadow(palette.lift_1())
                            .text_color(action_fg)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_approve(rid_approve.clone(), sha.clone()))
                            .child("승인하고 실행"),
                    );
                }
                if allow_discard {
                    btn_row = btn_row.child(
                        div()
                            .id("qa-discard-btn")
                            .px(px(12.0))
                            .py(px(7.0))
                            .rounded(px(radius::MD))
                            .bg(danger_bg)
                            .border_1()
                            .border_color(danger_border)
                            .hover(|s| s.shadow(palette.lift_2()))
                            .text_color(danger_fg)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_discard(rid_discard.clone()))
                            .child("초안 버리기"),
                    );
                }

                summary_card = summary_card.child(
                    div()
                        .relative()
                        .w_full()
                        .flex_shrink_0()
                        .mt(px(4.0))
                        .p(px(12.0))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(palette.authority_border())
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.fg2))
                                        .child("승인 요약 · 소유자 확인"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg3))
                                        .child("승인하면 위 payload 해시가 고정됩니다. 통과해도 병합·완료는 승인되지 않습니다."),
                                ),
                        )
                        .child(btn_row),
                );
            }

            content = content.child(summary_card);

            let mut platform_row = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(12.0))
                .when_some(self.layout_probe.clone(), |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock()
                            && let Some(b) = children.first().copied()
                        {
                            map.insert("qa-platform-card-0", b);
                        }
                    })
                });
            for &platform in &req.required_platforms {
                platform_row = platform_row.child(self.render_platform_card(&req, platform, palette, cx));
            }
            content = content.child(platform_row);
        } else {
            content = content.child(self.render_empty_state(palette));
        }

        let mut manual_card = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .p(px(16.0))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(icon_svg(
                                IconName::Shield,
                                13.5,
                                Hsla::from(rgb(palette.fg3)),
                            ))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child(REAL_DEVICE_MANUAL_NOTICE),
                            ),
                    )
                    .child(status_pill(palette, "—", "자동 판정 없음", StatusTone::Idle)),
            );

        for row in REAL_DEVICE_MANUAL_ROWS {
            manual_card = manual_card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .child(
                        div()
                            .min_w(px(140.0))
                            .max_w_full()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .child(row.title),
                            )
                            .child(
                                div()
                                    .min_w(px(140.0))
                                    .max_w_full()
                                    .flex_1()
                                    .text_size(px(11.0))
                                    .text_color(rgb(palette.fg3))
                                    .child(row.reason),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(10.5))
                            .text_color(rgb(palette.fg3))
                            .child("실기기 확인 필요"),
                    ),
            );
        }

        content = content.child(manual_card).child(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(radius::LG))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child("통과해도 병합·완료는 승인되지 않습니다"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg4))
                        .child("코딩 완료 판정은 AgentFlow 검증 절차에서만 결정됩니다"),
                ),
        );

        let on_open_browser = self.callbacks.on_open_browser.clone();
        let (action_bg, action_fg) = primary_action_style(palette, true);
        let open_browser = div()
            .id("qa-open-browser")
            .px_2()
            .py_1()
            .mx_3()
            .my_2()
            .rounded(px(radius::SM))
            .bg(action_bg)
            .text_color(action_fg)
            .text_size(px(crate::theme::type_scale::UI))
            .cursor_pointer()
            .on_click(move |_, _, _| on_open_browser())
            .child("우측 패널에서 브라우저 QA 열기");

        let scroll = crate::ui_components::render_block_scroll_viewport(
            "qa-pane-scroll",
            &self.scroll_handle,
            content,
        );

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(palette.bg))
            .child(open_browser)
            .child(scroll)
    }
}

fn render_binding_chain_row(links: &[BindingChainLink], palette: &'static ThemePalette) -> Div {
    let mut chain_row = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0));

    for (ix, link) in links.iter().enumerate() {
        let (fg, bg, border) = match link.status {
            BindingLinkStatus::Matched => (
                rgb(palette.done),
                palette.tint_bg(palette.done),
                palette.tint_border(palette.done),
            ),
            BindingLinkStatus::Mismatch => (
                rgb(palette.failed),
                palette.danger_bg(),
                palette.danger_border(),
            ),
            BindingLinkStatus::Pending => (
                rgb(palette.fg4),
                rgb(palette.s2),
                rgba(palette.line),
            ),
        };
        if ix > 0 {
            chain_row = chain_row.child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(palette.fg4))
                    .child("→"),
            );
        }
        chain_row = chain_row.child(
            div()
                .px(px(6.0))
                .py(px(3.0))
                .rounded(px(radius::XS))
                .bg(bg)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(format!("{} {}", link.step_num, link.label)),
                )
                .child(
                    div()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(9.5))
                        .text_color(rgb(palette.fg3))
                        .child(link.detail.clone()),
                ),
        );
    }

    div()
        .w_full()
        .p(px(10.0))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child("결속 사슬 (1 승인 → 2 체크아웃 → 3 빌드 → 4 설치 → 5 실행 → 6 대조)"),
        )
        .child(chain_row)
}

fn short_sha(raw: &str) -> String {
    crate::ui_components::truncate_utf8_chars(raw.trim(), 12).to_string()
}
