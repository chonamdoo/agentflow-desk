use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::{
    QaAttempt, QaJobState, QaNodeRecord, QaNodesResponse, QaPlatform, QaRequest, QaRequestState,
    QaVerdict,
};
use gpui::{
    Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, ScrollHandle,
    SharedString, Stateful, Styled, Window, div, prelude::*, px, rgb, rgba,
};

use super::state::{
    BindingChainLink, BindingLinkStatus, OverallQaVerdict, QaBindingSummary, QaSessionCapability,
    REAL_DEVICE_MANUAL_NOTICE, REAL_DEVICE_MANUAL_ROWS, artifacts_for_attempt, attempt_reason_code,
    blocked_reason_info, build_binding_chain_links, can_approve_qa_request, can_discard_qa,
    cancel_status_label, compute_qa_overall_verdict, effective_qa_node_online, job_state_label,
    latest_attempt_for_platform,
};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, danger_pill_colors, dashed_unfilled_pill,
    primary_action_style, radius, status_pill, transparent,
};

const LOCAL_QA_SECTION_TITLE: &str = "로컬 바로 점검";
const LOCAL_QA_SECTION_BADGE: &str = "PR 없이 즉시 실행";
const LOCAL_QA_PRIMARY_ACTION: &str = "브라우저 · 로컬 기기 점검 열기";
const LOCAL_QA_SUMMARY: &str = "PR을 만들기 전에도 로컬 웹 브라우저와 연결된 Android·iOS 시뮬레이터에서 바로 화면을 점검할 수 있습니다.";
const LOCAL_QA_BOT_TITLE: &str = "대화에서 QA 검증 봇에게 맡기기";
const LOCAL_QA_BOT_GUIDE: &str = "작업 대화나 봇 대화에서 @app-qa-verifier에게 기기 상태 확인, 부팅, 화면 캡처, QA 결과 요약을 맡길 수 있습니다. iOS 시뮬레이터는 부팅·앱 실행·화면 캡처만 지원하며 터치 자동 입력은 지원되지 않습니다.";
const REMOTE_PR_SECTION_TITLE: &str = "원격 PR 검증";
const REMOTE_PR_SECTION_BADGE: &str = "PR 커밋 기준 검증";
const REMOTE_PR_SECTION_SUMMARY: &str = "원격 QA 노드가 PR 커밋을 받아 빌드·설치·실행하고 승인·빌드·설치·실행 일치 여부를 순서대로 확인해 증거를 남깁니다.";
const QA_EVIDENCE_BOUNDARY_TITLE: &str =
    "점검 결과는 참고 증거이며 머지·완료 승인을 대신하지 않습니다";
const QA_EVIDENCE_BOUNDARY_SUBTITLE: &str = "코딩 완료 판정은 AgentFlow 검증 절차에서만 결정됩니다";

pub(crate) fn remote_pr_hint(available_pr_sha: Option<&str>) -> String {
    match available_pr_sha.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sha) => format!(
            "이 작업의 PR 커밋({sha})을 자동으로 사용합니다. 커밋 해시는 직접 입력하지 않습니다."
        ),
        None => "아직 PR이 없어 원격 PR 검증 요청은 만들 수 없습니다. 원격 노드가 가져올 커밋이 저장소에 올라간 뒤에 열리며, PR 전 점검은 위의 로컬 바로 점검에서 지금 바로 시작할 수 있습니다.".to_string(),
    }
}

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
    pub remote_pr_expanded: bool,
    pub manual_checklist_expanded: bool,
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
            remote_pr_expanded: false,
            manual_checklist_expanded: false,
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
        if self.project_id != project_id || self.active_af_run != af_run {
            self.remote_pr_expanded = false;
        }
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
        self.selected_request_id = keep.or_else(|| requests.first().map(|r| r.request_id.clone()));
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

    pub fn can_create_remote_pr_request(&self) -> bool {
        self.connected
            && !self.busy
            && self.project_id.is_some()
            && self.active_af_run.is_some()
            && self.available_pr_sha.is_some()
    }

    pub fn can_collapse_remote_pr(&self) -> bool {
        self.active_request().is_none() && self.remote_pr_expanded
    }

    fn render_remote_pr_toggle(
        &self,
        label: &'static str,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id("qa-toggle-remote-pr")
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line2))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg2))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.remote_pr_expanded = !this.remote_pr_expanded;
                cx.notify();
            }))
            .child(label)
    }

    fn render_local_qa_track(&self, palette: &'static ThemePalette) -> Div {
        let on_open_browser = self.callbacks.on_open_browser.clone();
        let (action_bg, action_fg) = primary_action_style(palette, true);

        div()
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
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(render_step_badge(palette, "1", StatusTone::Done))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(LOCAL_QA_SECTION_TITLE),
                            )
                            .child(div().flex_shrink_0().child(status_pill(
                                palette,
                                "●",
                                LOCAL_QA_SECTION_BADGE,
                                StatusTone::Done,
                            ))),
                    )
                    .child(
                        div()
                            .id("qa-open-browser")
                            .flex_shrink_0()
                            .whitespace_nowrap()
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
                            .on_click(move |_, _, _| on_open_browser())
                            .child(LOCAL_QA_PRIMARY_ACTION),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg2))
                    .child(LOCAL_QA_SUMMARY),
            )
            .child(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(LOCAL_QA_BOT_TITLE),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg3))
                            .child(LOCAL_QA_BOT_GUIDE),
                    ),
            )
    }

    fn render_remote_pr_track_header(
        &self,
        palette: &'static ThemePalette,
        can_collapse: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .w_full()
            .flex_shrink_0()
            .pt(px(4.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(render_step_badge(palette, "2", StatusTone::Idle))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(REMOTE_PR_SECTION_TITLE),
                            )
                            .child(div().flex_shrink_0().child(status_pill(
                                palette,
                                "◈",
                                REMOTE_PR_SECTION_BADGE,
                                StatusTone::Idle,
                            ))),
                    )
                    .when(can_collapse, |row| {
                        row.child(self.render_remote_pr_toggle("접기", palette, cx))
                    }),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(11.5))
                    .text_color(rgb(palette.fg3))
                    .child(REMOTE_PR_SECTION_SUMMARY),
            )
    }

    fn render_empty_state(&self, palette: &'static ThemePalette) -> Div {
        let can_create = self.can_create_remote_pr_request();
        let (action_bg, action_fg) = primary_action_style(palette, can_create);
        let on_create = self.callbacks.on_create_request.clone();
        let pid = self.project_id.clone();
        let run = self.active_af_run.clone();
        let pr_hint = remote_pr_hint(self.available_pr_sha.as_deref());

        let mut wrapper = div().w_full().flex().flex_col().gap(px(12.0));

        let card = div()
            .relative()
            .w_full()
            .p(px(24.0))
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
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("이 작업의 원격 PR 검증 요청이 없습니다"),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child("PR이 올라오면 전용 Android 에뮬레이터와 iOS 시뮬레이터에 후보 빌드를 올려 고정 테스트를 실행합니다. 통과해도 머지·완료는 승인되지 않습니다."),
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
                    .child("+ 원격 PR 검증 요청 만들기"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(palette.fg3))
                    .child("커밋은 이 작업의 PR에서 자동으로 고르며 직접 입력하지 않습니다."),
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
                    Some(QaVerdict::Blocked) | None => {
                        ("⊘", "판정 못 함", StatusTone::Refusal, false)
                    }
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
                    .child(div().flex_shrink_0().child(if pill_is_unknown {
                        dashed_unfilled_pill(palette, pill_glyph, pill_label)
                    } else {
                        status_pill(palette, pill_glyph, pill_label, pill_tone)
                    })),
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
                            this.selected_attempts.insert((rid.clone(), platform), num);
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
                                .child(format!("판정 못 함 사유: {}", info.label)),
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
                let mut art_list = div().flex().flex_col().gap(px(4.0)).child(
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
                            .child(format!(
                                "{} · {} ({}B)",
                                art.kind, art.artifact_id, art.bytes
                            )),
                    );
                }
                card = card.child(art_list);
            }

            let mut actions = div().flex().items_center().gap(px(8.0)).pt(px(4.0));
            let can_cancel = self.connected
                && self.capability == QaSessionCapability::Owner
                && matches!(
                    att.state,
                    QaJobState::Queued
                        | QaJobState::Leased
                        | QaJobState::Running
                        | QaJobState::Unknown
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
                let label = format!("{} · {}{}", sim.platform_label(), sim.name.trim(), short_id);
                sims_row = sims_row.child(
                    div()
                        .id(("qa-node-sim", ix))
                        .child(status_pill(palette, "◉", label, tone)),
                );
            }
            node_strip_card = node_strip_card.child(sims_row);
        }

        let show_remote_pr_detail = active_req.is_some() || self.remote_pr_expanded;
        let mut content = div()
            .w_full()
            .px(px(18.0))
            .py(px(18.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_local_qa_track(palette));

        if show_remote_pr_detail {
            content = content
                .child(self.render_remote_pr_track_header(
                    palette,
                    active_req.is_none() && self.remote_pr_expanded,
                    cx,
                ))
                .child(node_strip_card);
        } else {
            let status_summary = if self.available_pr_sha.is_some() {
                "PR 커밋 준비됨"
            } else if effective_qa_node_online(self.node_online, active_req.as_ref()) {
                "PR 생성 후 자동 활성화"
            } else {
                "PR 없음 · 원격 노드 대기"
            };
            content = content.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(14.0))
                    .py(px(12.0))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(render_step_badge(palette, "2", StatusTone::Idle))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(REMOTE_PR_SECTION_TITLE),
                            )
                            .child(status_pill(
                                palette,
                                "◈",
                                status_summary,
                                StatusTone::Idle,
                            )),
                    )
                    .child(self.render_remote_pr_toggle("고급 설정 보기", palette, cx)),
            );
        }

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
                        .child(format!("{} · {}", req.suite_id, short_sha(&req.commit_sha))),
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
                                    "실행 {} · 검증 {}",
                                    req.af_run,
                                    short_sha(&req.payload_sha256)
                                )),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg3))
                        .child("전체 판정은 필수 플랫폼 최신 시도의 계산값입니다. 통과해도 머지·완료는 승인되지 않습니다."),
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
                                        .child("승인 요약 · 사람 승인"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg3))
                                        .child("승인하면 현재 검증 정보가 고정됩니다. 통과해도 머지·완료는 자동 승인되지 않습니다."),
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
                platform_row =
                    platform_row.child(self.render_platform_card(&req, platform, palette, cx));
            }
            content = content.child(platform_row);
        } else if show_remote_pr_detail {
            content = content.child(self.render_empty_state(palette));
        }

        let mut manual_card = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .px(px(14.0))
            .py(px(12.0))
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
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(status_pill(
                                palette,
                                "—",
                                "자동 판정 없음",
                                StatusTone::Idle,
                            ))
                            .child(
                                div()
                                    .id("qa-toggle-manual-checklist")
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(11.0))
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.manual_checklist_expanded =
                                            !this.manual_checklist_expanded;
                                        cx.notify();
                                    }))
                                    .child(if self.manual_checklist_expanded {
                                        "접기"
                                    } else {
                                        "항목 보기"
                                    }),
                            ),
                    ),
            );

        if self.manual_checklist_expanded {
            for row in REAL_DEVICE_MANUAL_ROWS {
                manual_card = manual_card.child(
                    div()
                        .w_full()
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
                        .child(QA_EVIDENCE_BOUNDARY_TITLE),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg4))
                        .child(QA_EVIDENCE_BOUNDARY_SUBTITLE),
                ),
        );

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
            BindingLinkStatus::Pending => (rgb(palette.fg4), rgb(palette.s2), rgba(palette.line)),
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
                .child("검증 단계 (1 승인 → 2 체크아웃 → 3 빌드 → 4 설치 → 5 실행 → 6 대조)"),
        )
        .child(chain_row)
}

fn render_step_badge(palette: &'static ThemePalette, step: &'static str, tone: StatusTone) -> Div {
    let (badge_fg, badge_bg, badge_border) = palette.badge_colors(tone);
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(radius::PILL))
        .bg(badge_bg)
        .border_1()
        .border_color(badge_border)
        .text_size(px(10.5))
        .font_weight(FontWeight::BOLD)
        .text_color(badge_fg)
        .child(step)
}

fn short_sha(raw: &str) -> String {
    crate::ui_components::truncate_utf8_chars(raw.trim(), 12).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noop_callbacks() -> QaPaneCallbacks {
        QaPaneCallbacks {
            on_open_browser: Arc::new(|| {}),
            on_refresh: Arc::new(|_, _| {}),
            on_create_request: Arc::new(|_, _, _| {}),
            on_approve_request: Arc::new(|_, _| {}),
            on_discard_request: Arc::new(|_| {}),
            on_cancel_job: Arc::new(|_, _, _| {}),
            on_rerun_job: Arc::new(|_, _| {}),
        }
    }

    #[test]
    fn qa_pane_two_track_copy_explains_local_qa_without_pr_and_evidence_boundary() {
        assert_eq!(LOCAL_QA_SECTION_TITLE, "로컬 바로 점검");
        assert_eq!(LOCAL_QA_SECTION_BADGE, "PR 없이 즉시 실행");
        assert_eq!(LOCAL_QA_PRIMARY_ACTION, "브라우저 · 로컬 기기 점검 열기");
        assert!(LOCAL_QA_SUMMARY.contains("Android"));
        assert!(LOCAL_QA_SUMMARY.contains("iOS"));
        assert!(LOCAL_QA_BOT_GUIDE.contains("@app-qa-verifier"));
        assert!(LOCAL_QA_BOT_GUIDE.contains("부팅·앱 실행·화면 캡처만 지원"));
        assert_eq!(REMOTE_PR_SECTION_BADGE, "PR 커밋 기준 검증");
        assert!(!REMOTE_PR_SECTION_BADGE.contains("결속"));
        assert!(!REMOTE_PR_SECTION_SUMMARY.contains("해시 대조"));

        let no_pr = remote_pr_hint(None);
        assert!(no_pr.contains("아직 PR이 없어 원격 PR 검증 요청은 만들 수 없습니다"));
        assert!(no_pr.contains("로컬 바로 점검"));
        assert!(!no_pr.contains("run에는"));

        let with_pr = remote_pr_hint(Some("7c1e4d9a"));
        assert!(with_pr.contains("7c1e4d9a"));
        assert!(with_pr.contains("직접 입력하지 않습니다"));

        assert!(QA_EVIDENCE_BOUNDARY_TITLE.contains("머지·완료"));
        assert!(QA_EVIDENCE_BOUNDARY_TITLE.contains("대신하지 않습니다"));
        assert!(QA_EVIDENCE_BOUNDARY_SUBTITLE.contains("AgentFlow"));

        let forbidden: Vec<String> = [
            ("e2", "e"),
            ("mo", "ru"),
            ("arte", "mis"),
            ("mae", "stro"),
            ("or", "ca"),
            ("open", "bot"),
            ("gr", "ok"),
            ("code", "den"),
            ("open", "design"),
        ]
        .into_iter()
        .map(|(a, b)| format!("{a}{b}"))
        .collect();

        for copy in [
            LOCAL_QA_SECTION_TITLE,
            LOCAL_QA_SECTION_BADGE,
            LOCAL_QA_PRIMARY_ACTION,
            LOCAL_QA_SUMMARY,
            LOCAL_QA_BOT_TITLE,
            LOCAL_QA_BOT_GUIDE,
            REMOTE_PR_SECTION_TITLE,
            REMOTE_PR_SECTION_BADGE,
            REMOTE_PR_SECTION_SUMMARY,
            QA_EVIDENCE_BOUNDARY_TITLE,
            QA_EVIDENCE_BOUNDARY_SUBTITLE,
            no_pr.as_str(),
            with_pr.as_str(),
        ] {
            let lower = copy.to_ascii_lowercase();
            for term in &forbidden {
                assert!(
                    !lower.contains(term.as_str()),
                    "forbidden term '{term}' found in copy: {copy}"
                );
            }
            assert!(!copy.contains("상태 뿌리"));
            assert!(!copy.contains("병합"));
        }

        let prod_src = include_str!("pane.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap_or("");
        for stale in [
            "소유자 확인",
            "payload 해시",
            "병합",
            "Android AVD",
            "iOS Simulator",
            "({code})",
        ] {
            assert!(!prod_src.contains(stale), "stale QA copy found: {stale}");
        }
    }

    #[test]
    fn qa_pane_remote_pr_creation_gate_tracks_connection_busy_and_pr_sha() {
        let mut pane = QaPane::new(noop_callbacks());
        assert!(!pane.can_create_remote_pr_request());

        pane.project_id = Some("proj-1".to_string());
        pane.active_af_run = Some("run-1".to_string());
        assert!(!pane.can_create_remote_pr_request());

        pane.available_pr_sha = Some("abcdef123456".to_string());
        assert!(pane.can_create_remote_pr_request());

        pane.busy = true;
        assert!(!pane.can_create_remote_pr_request());

        pane.busy = false;
        pane.connected = false;
        assert!(!pane.can_create_remote_pr_request());
    }

    #[test]
    fn qa_pane_empty_remote_pr_section_is_collapsible_when_expanded() {
        let mut pane = QaPane::new(noop_callbacks());
        assert!(!pane.can_collapse_remote_pr());

        pane.remote_pr_expanded = true;
        assert!(pane.can_collapse_remote_pr());

        pane.requests.push(QaRequest {
            request_id: "req-1".to_string(),
            project_id: "proj-1".to_string(),
            af_run: "run-1".to_string(),
            card_key: None,
            af_request_id: None,
            commit_sha: "abcdef123456".to_string(),
            suite_id: "af-mobile-smoke".to_string(),
            suite_version: "v4".to_string(),
            required_platforms: vec![QaPlatform::Android],
            payload_sha256: String::new(),
            state: QaRequestState::Draft,
            approved_by: None,
            approved_at: None,
            participants: Vec::new(),
            requested_by_bot_id: None,
            bot_note: None,
            discarded_at: None,
            node_online: false,
            attempts: Vec::new(),
            is_af_run_done: false,
        });
        assert!(!pane.can_collapse_remote_pr());
    }
}
