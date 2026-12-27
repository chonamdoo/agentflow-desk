use crate::theme::dim;
use crate::ui_components::{
    render_fill_column_compact, render_row_title_semibold, render_truncated_ui_title,
    render_wrap_row_between, render_wrap_row_between_clamped, render_wrap_row_between_fit,
    render_wrap_row_tight,
};
use std::collections::HashMap;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use desk_protocol::qa::{QaArtifactDownload, is_valid_qa_commit_sha};
use desk_protocol::{
    DeskClient, QaArtifact, QaAttempt, QaJobState, QaNodeRecord, QaNodesResponse, QaPlatform,
    QaRequest, QaRequestState, QaVerdict,
};
use gpui::{
    App, Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    RenderImage, ScrollHandle, SharedString, Stateful, Styled, StyledImage, Window, div, img,
    prelude::*, px, rgb, rgba,
};
use image::{Frame, ImageFormat, ImageReader, Limits};
use tokio::runtime::Runtime;

use super::state::{
    BindingChainLink, BindingLinkStatus, OverallQaVerdict, QaBindingSummary, QaNodeStatus,
    QaSessionCapability, REAL_DEVICE_MANUAL_NOTICE, REAL_DEVICE_MANUAL_ROWS, artifacts_for_attempt,
    attempt_reason_code, blocked_reason_info, build_binding_chain_links, can_approve_qa_request,
    can_discard_qa, cancel_status_label_for_status, compute_qa_overall_verdict,
    effective_qa_node_status, job_state_label, latest_attempt_for_platform,
};
use crate::icons::{IconName, icon_svg};
use crate::media_preview::{
    INLINE_THUMB_STAGE_HEIGHT_PX, MAX_DECODE_ALLOC_BYTES, MAX_IMAGE_DIMENSION,
};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, danger_pill_colors, dashed_unfilled_pill,
    primary_action_style, radius, space, status_pill, transparent, type_scale,
};
use crate::ui_components::truncate_utf8_chars;

const LOCAL_QA_SECTION_TITLE: &str = "로컬 바로 점검";
const LOCAL_QA_SECTION_BADGE: &str = "점검 패널 열기";
const LOCAL_QA_PRIMARY_ACTION: &str = "브라우저 · 로컬 기기 점검 열기";
const LOCAL_QA_SUMMARY: &str = "PR을 만들기 전에도 점검 패널을 열어 로컬 웹 브라우저와 연결된 Android·iOS 시뮬레이터 화면을 확인할 수 있습니다. 로컬 점검 결과는 저장되지 않습니다.";
const LOCAL_QA_BOT_TITLE: &str = "대화에서 QA 검증 봇에게 맡기기";
const LOCAL_QA_BOT_GUIDE: &str = "작업 대화나 봇 대화에서 @app-qa-verifier에게 기기 상태 확인, 부팅, 화면 캡처, QA 결과 요약을 맡길 수 있습니다. iOS 시뮬레이터는 macOS에 입력 도구가 준비된 경우 좌표 터치와 텍스트 입력도 지원합니다. 입력 도구가 없으면 부팅·앱 실행·화면 캡처만 지원합니다.";
const REMOTE_PR_SECTION_TITLE: &str = "원격 PR 검증";
const REMOTE_PR_SECTION_BADGE: &str = "PR 커밋 기준 검증";
const REMOTE_PR_SECTION_SUMMARY: &str = "원격 QA 노드가 PR 커밋을 받아 빌드·설치·실행하고 승인·빌드·설치·실행 일치 여부를 순서대로 확인해 증거를 남깁니다.";
const QA_EVIDENCE_BOUNDARY_TITLE: &str =
    "점검 결과는 참고 증거이며 머지·완료 승인을 대신하지 않습니다";
const QA_EVIDENCE_BOUNDARY_SUBTITLE: &str = "코딩 완료 판정은 Nara 검증 절차에서만 결정됩니다";
const QA_ARTIFACT_PREVIEW_MAX_TEXT_CHARS: usize = 16_384;

pub(crate) fn remote_pr_hint(available_pr_sha: Option<&str>) -> String {
    match available_pr_sha
        .map(str::trim)
        .filter(|s| is_valid_qa_commit_sha(s))
    {
        Some(sha) => format!(
            "이 작업의 PR 커밋({sha})을 자동으로 사용합니다. 커밋 해시는 직접 입력하지 않습니다."
        ),
        None => "아직 PR이 없어 원격 PR 검증 요청은 만들 수 없습니다. 원격 노드가 가져올 커밋이 저장소에 올라간 뒤에 열리며, PR 전에는 위의 로컬 바로 점검에서 점검 패널을 열 수 있습니다.".to_string(),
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QaArtifactTarget {
    pub request_id: String,
    pub platform: QaPlatform,
    pub attempt: u32,
    pub artifact: QaArtifact,
}

#[derive(Debug, Clone)]
pub enum QaArtifactPreviewState {
    Loading,
    Text {
        content_type: String,
        text: String,
        bytes: usize,
        truncated: bool,
    },
    Image {
        content_type: String,
        image: Arc<RenderImage>,
        width: u32,
        height: u32,
        bytes: usize,
    },
    Binary {
        content_type: String,
        bytes: usize,
        sha256: String,
    },
    Error(String),
}

#[cfg(any(test, feature = "test-support"))]
use gpui::{Bounds, Pixels};
#[cfg(any(test, feature = "test-support"))]
use std::cell::RefCell;

pub(crate) type QaClickHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Default)]
struct RenderedClickRecorder {
    #[cfg(any(test, feature = "test-support"))]
    clicks: Rc<RefCell<HashMap<String, QaClickHandler>>>,
}

impl RenderedClickRecorder {
    fn clear(&self) {
        #[cfg(any(test, feature = "test-support"))]
        self.clicks.borrow_mut().clear();
    }
}

fn attach_rendered_click(
    el: Stateful<Div>,
    _id: &str,
    _recorder: &RenderedClickRecorder,
    handler: QaClickHandler,
) -> Stateful<Div> {
    #[cfg(any(test, feature = "test-support"))]
    _recorder
        .clicks
        .borrow_mut()
        .insert(_id.to_string(), Rc::clone(&handler));
    el.on_click(move |_, window, cx| handler(window, cx))
}

#[derive(Clone, Default)]
struct RenderedBoundsRecorder {
    #[cfg(any(test, feature = "test-support"))]
    bounds: Arc<Mutex<HashMap<String, Bounds<Pixels>>>>,
}

impl RenderedBoundsRecorder {
    fn clear(&self) {
        #[cfg(any(test, feature = "test-support"))]
        if let Ok(mut map) = self.bounds.lock() {
            map.clear();
        }
    }

    fn record_children(&self, _ids: Vec<String>, el: Div) -> Div {
        #[cfg(any(test, feature = "test-support"))]
        {
            let map = Arc::clone(&self.bounds);
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut guard) = map.lock() {
                    for (id, bounds) in _ids.iter().zip(children.iter().skip(1)) {
                        guard.insert(id.clone(), *bounds);
                    }
                }
            })
        }
        #[cfg(not(any(test, feature = "test-support")))]
        el
    }

    fn record_child_at(&self, _id: &'static str, _idx: usize, el: Div) -> Div {
        #[cfg(any(test, feature = "test-support"))]
        {
            let map = Arc::clone(&self.bounds);
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut guard) = map.lock()
                    && let Some(bounds) = children.get(_idx).copied()
                {
                    guard.insert(_id.to_string(), bounds);
                }
            })
        }
        #[cfg(not(any(test, feature = "test-support")))]
        el
    }
}

pub struct QaPane {
    pub theme_mode: ThemeMode,
    pub project_id: Option<String>,
    pub active_af_run: Option<String>,
    pub available_pr_sha: Option<String>,
    pub capability: QaSessionCapability,
    pub connected: bool,
    pub node_status: QaNodeStatus,
    pub has_qa_verifier_bot: bool,
    pub nodes: Vec<QaNodeRecord>,
    pub requests: Vec<QaRequest>,
    pub selected_request_id: Option<String>,
    pub selected_attempts: HashMap<(String, QaPlatform), u32>,
    pub selected_artifact: Option<QaArtifactTarget>,
    pub artifact_preview: Option<QaArtifactPreviewState>,
    artifact_fetch_gen: u64,
    client_slot: Option<Arc<Mutex<Option<DeskClient>>>>,
    runtime: Option<Arc<Runtime>>,
    pub busy: bool,
    pub error_message: Option<String>,
    pub remote_pr_expanded: bool,
    pub manual_checklist_expanded: bool,
    scroll_handle: ScrollHandle,
    callbacks: QaPaneCallbacks,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
    rendered_bounds: RenderedBoundsRecorder,
    rendered_clicks: RenderedClickRecorder,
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
            node_status: QaNodeStatus::Unknown,
            has_qa_verifier_bot: false,
            nodes: Vec::new(),
            requests: Vec::new(),
            selected_request_id: None,
            selected_attempts: HashMap::new(),
            selected_artifact: None,
            artifact_preview: None,
            artifact_fetch_gen: 0,
            client_slot: None,
            runtime: None,
            busy: false,
            error_message: None,
            remote_pr_expanded: false,
            manual_checklist_expanded: false,
            scroll_handle: ScrollHandle::new(),
            callbacks,
            layout_probe: None,
            rendered_bounds: RenderedBoundsRecorder::default(),
            rendered_clicks: RenderedClickRecorder::default(),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn rendered_bounds_snapshot(&self) -> HashMap<String, Bounds<Pixels>> {
        self.rendered_bounds
            .bounds
            .lock()
            .map(|map| map.clone())
            .unwrap_or_default()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn rendered_click_if_in_bounds(
        &self,
        id: &str,
        expected_bounds: Bounds<Pixels>,
    ) -> Option<QaClickHandler> {
        let bounds = self.rendered_bounds.bounds.lock().ok()?.get(id).copied()?;
        if bounds != expected_bounds
            || f32::from(bounds.size.width) <= 0.0
            || f32::from(bounds.size.height) <= 0.0
        {
            return None;
        }
        self.rendered_clicks.clicks.borrow().get(id).cloned()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn artifact_preview_summary(&self) -> Option<String> {
        match self.artifact_preview.as_ref()? {
            QaArtifactPreviewState::Loading => Some("loading".to_string()),
            QaArtifactPreviewState::Error(msg) => Some(format!("error:{msg}")),
            QaArtifactPreviewState::Image {
                content_type,
                width,
                height,
                bytes,
                ..
            } => Some(format!("image:{content_type}:{width}x{height}:{bytes}")),
            QaArtifactPreviewState::Text {
                content_type,
                text,
                bytes,
                truncated,
            } => Some(format!(
                "text:{content_type}:{bytes}:truncated={truncated}:{text}"
            )),
            QaArtifactPreviewState::Binary {
                content_type,
                bytes,
                sha256,
            } => Some(format!("binary:{content_type}:{bytes}:{sha256}")),
        }
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<Runtime>,
        cx: &mut Context<Self>,
    ) {
        self.client_slot = Some(client_slot);
        self.runtime = Some(runtime);
        cx.notify();
    }

    fn clear_artifact_preview_state(&mut self) {
        self.artifact_fetch_gen = self.artifact_fetch_gen.wrapping_add(1);
        self.selected_artifact = None;
        self.artifact_preview = None;
    }

    pub fn close_artifact_preview(&mut self, cx: &mut Context<Self>) {
        self.clear_artifact_preview_state();
        cx.notify();
    }

    pub fn open_artifact(
        &mut self,
        request_id: String,
        platform: QaPlatform,
        attempt: u32,
        artifact: QaArtifact,
        cx: &mut Context<Self>,
    ) {
        self.artifact_fetch_gen = self.artifact_fetch_gen.wrapping_add(1);
        let req_gen = self.artifact_fetch_gen;
        let expected_sha = artifact.sha256.trim().to_ascii_lowercase();
        let artifact_id = artifact.artifact_id.clone();
        self.selected_artifact = Some(QaArtifactTarget {
            request_id: request_id.clone(),
            platform,
            attempt,
            artifact,
        });
        if !self.connected {
            self.artifact_preview = Some(QaArtifactPreviewState::Error(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            ));
            cx.notify();
            return;
        }
        let Some(client) = self
            .client_slot
            .as_ref()
            .and_then(|slot| slot.lock().ok())
            .and_then(|guard| guard.clone())
        else {
            self.artifact_preview = Some(QaArtifactPreviewState::Error(
                "증거를 불러올 Nara 클라이언트가 연결되지 않았습니다.".to_string(),
            ));
            cx.notify();
            return;
        };
        let Some(runtime) = self.runtime.clone() else {
            self.artifact_preview = Some(QaArtifactPreviewState::Error(
                "백엔드 런타임이 준비되지 않았습니다.".to_string(),
            ));
            cx.notify();
            return;
        };
        self.artifact_preview = Some(QaArtifactPreviewState::Loading);
        cx.notify();

        let (tx, rx) = async_channel::bounded::<QaArtifactPreviewState>(1);
        runtime.spawn(async move {
            let preview = match client
                .download_qa_artifact(&request_id, platform, attempt, &artifact_id)
                .await
            {
                Ok(downloaded) => tokio::task::spawn_blocking(move || {
                    decode_artifact_preview(&downloaded, &expected_sha)
                })
                .await
                .unwrap_or_else(|_| {
                    QaArtifactPreviewState::Error(
                        "증거 아티팩트 디코딩 작업에 실패했습니다.".to_string(),
                    )
                }),
                Err(err) => QaArtifactPreviewState::Error(format!(
                    "증거 아티팩트({artifact_id})를 불러오지 못했습니다: {err}"
                )),
            };
            let _ = tx.send(preview).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(preview) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    if view.artifact_fetch_gen != req_gen {
                        return;
                    }
                    view.artifact_preview = Some(preview);
                    cx.notify();
                });
            }
        })
        .detach();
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
            self.clear_artifact_preview_state();
        }
        self.project_id = project_id;
        self.active_af_run = af_run;
        self.available_pr_sha = pr_sha;
        cx.notify();
    }

    pub fn set_nodes(&mut self, resp: QaNodesResponse, cx: &mut Context<Self>) {
        let online = resp.any_online || resp.nodes.iter().any(|n| n.online);
        self.node_status = if online {
            QaNodeStatus::Online
        } else {
            QaNodeStatus::Offline
        };
        self.nodes = resp.nodes;
        cx.notify();
    }

    pub fn set_nodes_error(&mut self, cx: &mut Context<Self>) {
        self.node_status = QaNodeStatus::Unknown;
        self.nodes.clear();
        cx.notify();
    }

    pub fn set_has_qa_verifier_bot(&mut self, present: bool, cx: &mut Context<Self>) {
        if self.has_qa_verifier_bot != present {
            self.has_qa_verifier_bot = present;
            cx.notify();
        }
    }

    pub fn apply_requests_update(&mut self, requests: Vec<QaRequest>) {
        let keep = self
            .selected_request_id
            .as_ref()
            .filter(|id| requests.iter().any(|r| &r.request_id == *id))
            .cloned();
        let next_selected = keep.or_else(|| requests.first().map(|r| r.request_id.clone()));
        let keep_preview = self.selected_artifact.as_ref().is_some_and(|target| {
            next_selected.as_deref() == Some(target.request_id.as_str())
                && requests
                    .iter()
                    .find(|r| r.request_id == target.request_id)
                    .is_some_and(|req| {
                        self.resolved_attempt(req, target.platform)
                            .is_some_and(|att| {
                                att.attempt == target.attempt
                                    && artifacts_for_attempt(req, target.platform, att.attempt)
                                        .iter()
                                        .any(|a| a.artifact_id == target.artifact.artifact_id)
                            })
                    })
        });
        if !keep_preview {
            self.clear_artifact_preview_state();
        }
        self.selected_request_id = next_selected;
        self.requests = requests;
        self.busy = false;
    }

    pub fn set_requests(&mut self, requests: Vec<QaRequest>, cx: &mut Context<Self>) {
        self.apply_requests_update(requests);
        cx.notify();
    }

    pub fn select_attempt(&mut self, request_id: &str, platform: QaPlatform, attempt: u32) -> bool {
        let prev = self
            .selected_attempts
            .insert((request_id.to_string(), platform), attempt);
        if prev != Some(attempt) {
            if self.selected_artifact.as_ref().is_some_and(|sel| {
                sel.request_id == request_id && sel.platform == platform && sel.attempt != attempt
            }) {
                self.clear_artifact_preview_state();
            }
            return true;
        }
        false
    }

    pub fn artifact_preview_matches_active(&self, req: &QaRequest) -> bool {
        let Some(target) = self.selected_artifact.as_ref() else {
            return false;
        };
        if target.request_id != req.request_id {
            return false;
        }
        self.resolved_attempt(req, target.platform)
            .is_some_and(|att| att.attempt == target.attempt)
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
            && self
                .available_pr_sha
                .as_deref()
                .is_some_and(is_valid_qa_commit_sha)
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
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX5))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line2))
            .text_size(px(type_scale::legacy::T11_5))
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
            .p(px(space::S4U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(render_step_badge(palette, "1", StatusTone::Done))
                            .child(render_row_title_semibold(palette).child(LOCAL_QA_SECTION_TITLE))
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
                            .px(px(space::S3_5U))
                            .py(px(space::legacy::PX7))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .hover(|s| s.shadow(palette.lift_2()))
                            .active(|s| s.shadow(palette.lift_1()))
                            .shadow(palette.lift_1())
                            .text_color(action_fg)
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_open_browser())
                            .child(LOCAL_QA_PRIMARY_ACTION),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg2))
                    .child(LOCAL_QA_SUMMARY),
            )
            .when(self.has_qa_verifier_bot, |card| {
                card.child(
                    div()
                        .w_full()
                        .px(px(space::S3U))
                        .py(px(space::legacy::PX9))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX3))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg2))
                                .child(LOCAL_QA_BOT_TITLE),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(LOCAL_QA_BOT_GUIDE),
                        ),
                )
            })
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
            .pt(px(space::S1U))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                render_wrap_row_between()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(render_step_badge(palette, "2", StatusTone::Idle))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::legacy::T13_5))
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
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child(REMOTE_PR_SECTION_SUMMARY),
            )
    }

    fn render_empty_state(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> Div {
        let can_create = self.can_create_remote_pr_request();
        let (action_bg, action_fg) = primary_action_style(palette, can_create);
        let pr_hint = remote_pr_hint(self.available_pr_sha.as_deref());

        let mut wrapper = div().w_full().flex().flex_col().gap(px(space::S3U));

        let card = div()
            .relative()
            .w_full()
            .p(px(space::S6U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T15))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("이 작업의 원격 PR 검증 요청이 없습니다"),
            )
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("PR이 올라오면 전용 Android 에뮬레이터와 iOS 시뮬레이터에 후보 빌드를 올려 고정 테스트를 실행합니다. 통과해도 머지·완료는 승인되지 않습니다."),
            )
            .child(
                div()
                    .id("qa-create-request-btn")
                    .mt(px(space::S1_5U))
                    .px(px(space::S4U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(action_bg)
                    .when(can_create, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.shadow(palette.lift_2()))
                            .active(|s| s.shadow(palette.lift_1()))
                    })
                    .shadow(palette.lift_1())
                    .text_color(action_fg)
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.can_create_remote_pr_request() {
                            if this.connected
                                && !this.busy
                                && this.project_id.is_some()
                                && this.active_af_run.is_some()
                                && !this
                                    .available_pr_sha
                                    .as_deref()
                                    .is_some_and(is_valid_qa_commit_sha)
                            {
                                this.error_message = Some(
                                    "유효한 non-zero 커밋 SHA가 없어 원격 PR 검증 요청을 만들 수 없습니다."
                                        .to_string(),
                                );
                                cx.notify();
                            }
                            return;
                        }
                        if let (Some(p), Some(r)) =
                            (this.project_id.clone(), this.active_af_run.clone())
                        {
                            this.busy = true;
                            this.error_message = None;
                            cx.notify();
                            (this.callbacks.on_create_request)(
                                p,
                                r,
                                vec![QaPlatform::Android, QaPlatform::Ios],
                            );
                        }
                    }))
                    .child("+ 원격 PR 검증 요청 만들기"),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("커밋은 이 작업의 PR에서 자동으로 고르며 직접 입력하지 않습니다."),
            );

        wrapper = wrapper.child(card);

        wrapper.child(
            div()
                .w_full()
                .px(px(space::S3_5U))
                .py(px(space::legacy::PX11))
                .rounded(px(radius::LG))
                .bg(transparent())
                .border_1()
                .border_color(rgba(palette.line2))
                .text_size(px(type_scale::legacy::T11_5))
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
            .min_w(px(dim::legacy::D200))
            .max_w_full()
            .p(px(space::S4U))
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
            .gap(px(space::S2_5U))
            .child(
                render_wrap_row_between_clamped()
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .truncate()
                            .text_size(px(type_scale::legacy::T13))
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
                .gap(px(space::S1_5U))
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
                        .px(px(space::legacy::PX7))
                        .py(px(space::S0_5U))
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
                        .text_size(px(type_scale::XS3))
                        .text_color(if selected {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg3)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.select_attempt(&rid, platform, num) {
                                cx.notify();
                            }
                        }))
                        .child(format!("시도 #{num}")),
                );
            }
            card = card.child(picker);
        }

        let effective_status = effective_qa_node_status(self.node_status, Some(req));
        if let Some(att) = active_attempt {
            if let Some(cancel_label) = cancel_status_label_for_status(att, effective_status) {
                let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
                card = card.child(
                    div()
                        .px(px(space::legacy::PX9))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::SM))
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .text_size(px(type_scale::XS2))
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
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX7))
                        .rounded(px(radius::MD))
                        .bg(palette.tint_bg(palette.refusal))
                        .border_1()
                        .border_color(palette.tint_border(palette.refusal))
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.refusal))
                                .child(format!("판정 못 함 사유: {}", info.label)),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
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
                        .text_size(px(type_scale::XS2))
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
                        .p(px(space::legacy::PX11))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.fg3))
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX3))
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
                let mut art_list = div().flex().flex_col().gap(px(space::S1U)).child(
                    div()
                        .text_size(px(type_scale::legacy::T10_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child(format!(
                            "증거 캡처 · 리포트 (시도 #{} 전용, 클릭하여 보기)",
                            att.attempt
                        )),
                );
                let mut row_ids = Vec::with_capacity(scoped_artifacts.len());
                for art in scoped_artifacts {
                    let rid = req.request_id.clone();
                    let att_num = att.attempt;
                    let art_owned = art.clone();
                    let is_selected = self.selected_artifact.as_ref().is_some_and(|sel| {
                        sel.request_id == req.request_id
                            && sel.platform == platform
                            && sel.attempt == att_num
                            && sel.artifact.artifact_id == art.artifact_id
                    });
                    let row_id_str = format!(
                        "qa-artifact-{}-{}-{}-{}",
                        req.request_id,
                        platform.as_str(),
                        att_num,
                        art.artifact_id
                    );
                    row_ids.push(row_id_str.clone());
                    let row_id = SharedString::from(row_id_str.clone());
                    let view = cx.weak_entity();
                    let row_click: QaClickHandler = Rc::new(move |_, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.open_artifact(
                                rid.clone(),
                                platform,
                                att_num,
                                art_owned.clone(),
                                cx,
                            );
                        });
                    });
                    let row_el = attach_rendered_click(
                        div()
                            .id(row_id)
                            .w_full()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::XS))
                            .bg(if is_selected {
                                palette.tint_bg(palette.ember)
                            } else {
                                rgb(palette.s2)
                            })
                            .border_1()
                            .border_color(if is_selected {
                                palette.tint_border(palette.ember)
                            } else {
                                rgba(palette.line)
                            })
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .cursor_pointer()
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg2))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U)),
                        &row_id_str,
                        &self.rendered_clicks,
                        row_click,
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(format!("{} · {}", art.kind, art.artifact_id)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(rgb(palette.fg3))
                            .child(format!("{}B · 열기", art.bytes)),
                    );
                    art_list = art_list.child(row_el);
                }
                art_list = self.rendered_bounds.record_children(row_ids, art_list);
                card = card.child(art_list);
            }

            let mut actions = div()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .pt(px(space::S1U));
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
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::SM))
                        .bg(danger_bg)
                        .border_1()
                        .border_color(danger_border)
                        .text_size(px(type_scale::XS2))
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
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::XS2))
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
        self.rendered_clicks.clear();
        self.rendered_bounds.clear();
        let palette = ThemePalette::for_mode(self.theme_mode);
        let on_refresh = self.callbacks.on_refresh.clone();
        let pid_refresh = self.project_id.clone();
        let run_refresh = self.active_af_run.clone();
        let active_req = self.active_request().cloned();
        let effective_status = effective_qa_node_status(self.node_status, active_req.as_ref());

        let (node_fg, node_bg, node_border, node_glyph, node_title, node_sub) =
            match effective_status {
                QaNodeStatus::Online => {
                    let (fg, bg, border) = palette.badge_colors(StatusTone::Done);
                    (
                        fg,
                        bg,
                        border,
                        "✓",
                        "QA 노드 연결됨",
                        "Android · iOS 후보 빌드를 당겨와 실행합니다",
                    )
                }
                QaNodeStatus::Offline => {
                    let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
                    (
                        fg,
                        bg,
                        border,
                        "○",
                        "QA 노드 오프라인",
                        "요청은 접수됩니다. 노드가 돌아올 때까지 실행하지 않습니다",
                    )
                }
                QaNodeStatus::Unknown => {
                    let (fg, bg, border) = palette.badge_colors(StatusTone::Idle);
                    (
                        fg,
                        bg,
                        border,
                        "?",
                        "QA 노드 상태 알 수 없음",
                        "노드 상태를 확인하지 못했습니다. 새로고침해 다시 확인해 주세요",
                    )
                }
            };

        let mut node_strip_card = div()
            .relative()
            .w_full()
            .px(px(space::S3_5U))
            .py(px(space::legacy::PX11))
            .rounded(px(radius::LG))
            .bg(node_bg)
            .border_1()
            .border_color(node_border)
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2_5U))
                            .min_w(px(dim::legacy::D140))
                            .max_w_full()
                            .flex_grow()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(type_scale::legacy::T13))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(node_fg)
                                    .child(node_glyph),
                            )
                            .child(
                                render_fill_column_compact()
                                    .child(render_truncated_ui_title(palette).child(node_title))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(type_scale::XS2))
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
                            .px(px(space::legacy::PX11))
                            .py(px(space::legacy::PX5))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                            .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .shadow(palette.lift_1())
                            .text_size(px(type_scale::legacy::T11_5))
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
            let mut sims_row = render_wrap_row_tight().child(
                div()
                    .text_size(px(type_scale::legacy::T10_5))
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
            .px(px(space::legacy::PX18))
            .py(px(space::legacy::PX18))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U))
            .child(self.render_local_qa_track(palette));

        if show_remote_pr_detail {
            content = content
                .child(self.render_remote_pr_track_header(
                    palette,
                    self.can_collapse_remote_pr(),
                    cx,
                ))
                .child(node_strip_card);
        } else {
            let status_summary = if self
                .available_pr_sha
                .as_deref()
                .is_some_and(is_valid_qa_commit_sha)
            {
                "PR 커밋 준비됨"
            } else {
                match effective_qa_node_status(self.node_status, active_req.as_ref()) {
                    QaNodeStatus::Online => "PR 생성 후 자동 활성화",
                    QaNodeStatus::Offline => "PR 없음 · 원격 노드 대기",
                    QaNodeStatus::Unknown => "PR 없음 · 노드 상태 알 수 없음",
                }
            };
            content = content.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S3_5U))
                    .py(px(space::S3U))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(render_step_badge(palette, "2", StatusTone::Idle))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T13))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(REMOTE_PR_SECTION_TITLE),
                            )
                            .child(status_pill(palette, "◈", status_summary, StatusTone::Idle)),
                    )
                    .child(self.render_remote_pr_toggle("고급 설정 보기", palette, cx)),
            );
        }

        if let Some(err) = &self.error_message {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            content = content.child(
                div()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T11_5))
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
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13))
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
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .shadow(palette.lift_1())
                .flex()
                .flex_col()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2_5U))
                        .child(header_left)
                        .child(
                            div()
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(px(type_scale::legacy::T10_5))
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
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("전체 판정은 필수 플랫폼 최신 시도의 계산값입니다. 통과해도 머지·완료는 승인되지 않습니다."),
                );

            if let Some(note) = req.bot_note.as_deref().filter(|s| !s.trim().is_empty()) {
                summary_card = summary_card.child(
                    div()
                        .w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg4))
                                .child("봇이 쓴 글 (참고용, 판정 입력 아님)"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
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

                let mut btn_row = div().flex().items_center().gap(px(space::S2U));
                if allow_approve {
                    btn_row = btn_row.child(
                        div()
                            .id("qa-approve-btn")
                            .px(px(space::S3_5U))
                            .py(px(space::legacy::PX7))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .hover(|s| s.shadow(palette.lift_2()))
                            .active(|s| s.shadow(palette.lift_1()))
                            .shadow(palette.lift_1())
                            .text_color(action_fg)
                            .text_size(px(type_scale::legacy::T12))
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
                            .px(px(space::S3U))
                            .py(px(space::legacy::PX7))
                            .rounded(px(radius::MD))
                            .bg(danger_bg)
                            .border_1()
                            .border_color(danger_border)
                            .hover(|s| s.shadow(palette.lift_2()))
                            .text_color(danger_fg)
                            .text_size(px(type_scale::legacy::T12))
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
                        .mt(px(space::S1U))
                        .p(px(space::S3U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(palette.authority_border())
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(space::S2_5U))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T10_5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.fg2))
                                        .child("승인 요약 · 사람 승인"),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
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
                .gap(px(space::S3U))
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
            if let (Some(target), Some(preview)) = (&self.selected_artifact, &self.artifact_preview)
                && self.artifact_preview_matches_active(&req)
            {
                content = content.child(render_artifact_preview_card(
                    target,
                    preview,
                    palette,
                    &self.rendered_bounds,
                    &self.rendered_clicks,
                    cx,
                ));
            }
        } else if show_remote_pr_detail {
            content = content.child(self.render_empty_state(palette, cx));
        }

        let mut manual_card = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S3_5U))
            .py(px(space::S3U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                render_wrap_row_between_fit()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(icon_svg(
                                IconName::Shield,
                                13.5,
                                Hsla::from(rgb(palette.fg3)),
                            ))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child(REAL_DEVICE_MANUAL_NOTICE),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(status_pill(
                                palette,
                                "—",
                                "자동 판정 없음",
                                StatusTone::Idle,
                            ))
                            .child(
                                div()
                                    .id("qa-toggle-manual-checklist")
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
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
                        .gap(px(space::S2U))
                        .px(px(space::S2_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .child(
                            div()
                                .min_w(px(dim::legacy::D140))
                                .max_w_full()
                                .flex_1()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .child(row.title),
                                )
                                .child(
                                    div()
                                        .min_w(px(dim::legacy::D140))
                                        .max_w_full()
                                        .flex_1()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(row.reason),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(type_scale::legacy::T10_5))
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
                .px(px(space::S3_5U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child(QA_EVIDENCE_BOUNDARY_TITLE),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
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
        .gap(px(space::S1U));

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
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg4))
                    .child("→"),
            );
        }
        chain_row = chain_row.child(
            div()
                .px(px(space::S1_5U))
                .py(px(space::legacy::PX3))
                .rounded(px(radius::XS))
                .bg(bg)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(format!("{} {}", link.step_num, link.label)),
                )
                .child(
                    div()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T9_5))
                        .text_color(rgb(palette.fg3))
                        .child(link.detail.clone()),
                ),
        );
    }

    div()
        .w_full()
        .p(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(
            div()
                .text_size(px(type_scale::legacy::T10_5))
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
        .px(px(space::legacy::PX7))
        .py(px(space::S0_5U))
        .rounded(px(radius::PILL))
        .bg(badge_bg)
        .border_1()
        .border_color(badge_border)
        .text_size(px(type_scale::legacy::T10_5))
        .font_weight(FontWeight::BOLD)
        .text_color(badge_fg)
        .child(step)
}

fn short_sha(raw: &str) -> String {
    truncate_utf8_chars(raw.trim(), 12).to_string()
}

fn is_text_artifact_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    [
        ".json", ".txt", ".log", ".md", ".xml", ".yaml", ".yml", ".csv", ".html", ".htm", ".svg",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn decode_artifact_preview(
    downloaded: &QaArtifactDownload,
    expected_sha256: &str,
) -> QaArtifactPreviewState {
    if !expected_sha256.is_empty() && !downloaded.sha256.eq_ignore_ascii_case(expected_sha256) {
        return QaArtifactPreviewState::Error(format!(
            "증거 SHA-256 검증 실패: 기대값 {}, 수신값 {}",
            short_sha(expected_sha256),
            short_sha(&downloaded.sha256)
        ));
    }

    let bytes = &downloaded.bytes;
    let total_bytes = bytes.len();
    if let Ok(reader) = ImageReader::new(Cursor::new(bytes)).with_guessed_format()
        && matches!(
            reader.format(),
            Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif)
        )
    {
        let mut limited = reader;
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
        limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
        limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
        limited.limits(limits);
        match limited.decode() {
            Ok(decoded) => {
                let mut pixels = decoded.into_rgba8();
                let (width, height) = pixels.dimensions();
                if width > 0 && height > 0 {
                    for pixel in pixels.as_chunks_mut::<4>().0 {
                        pixel.swap(0, 2);
                    }
                    let render_image = Arc::new(RenderImage::new([Frame::new(pixels)]));
                    return QaArtifactPreviewState::Image {
                        content_type: downloaded.content_type.clone(),
                        image: render_image,
                        width,
                        height,
                        bytes: total_bytes,
                    };
                }
                return QaArtifactPreviewState::Error(
                    "이미지 크기가 올바르지 않아 미리볼 수 없습니다.".to_string(),
                );
            }
            Err(_) => {
                return QaArtifactPreviewState::Error(
                    "증거 이미지를 디코딩하지 못했습니다.".to_string(),
                );
            }
        }
    }

    if let Ok(raw_text) = std::str::from_utf8(bytes) {
        let looks_textual = is_text_artifact_name(&downloaded.artifact_id)
            || !raw_text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
        if looks_textual {
            let formatted = if downloaded
                .artifact_id
                .trim()
                .to_ascii_lowercase()
                .ends_with(".json")
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_text)
                && let Ok(pretty) = serde_json::to_string_pretty(&val)
            {
                pretty
            } else {
                raw_text.to_string()
            };
            let truncated_str = truncate_utf8_chars(&formatted, QA_ARTIFACT_PREVIEW_MAX_TEXT_CHARS);
            let truncated = truncated_str.len() < formatted.len();
            return QaArtifactPreviewState::Text {
                content_type: downloaded.content_type.clone(),
                text: truncated_str.to_string(),
                bytes: total_bytes,
                truncated,
            };
        }
    }

    QaArtifactPreviewState::Binary {
        content_type: downloaded.content_type.clone(),
        bytes: total_bytes,
        sha256: downloaded.sha256.clone(),
    }
}

fn render_artifact_preview_card(
    target: &QaArtifactTarget,
    preview: &QaArtifactPreviewState,
    palette: &'static ThemePalette,
    rendered_bounds: &RenderedBoundsRecorder,
    rendered_clicks: &RenderedClickRecorder,
    cx: &mut Context<QaPane>,
) -> Stateful<Div> {
    let close_view = cx.weak_entity();
    let close_click: QaClickHandler = Rc::new(move |_, cx| {
        let _ = close_view.update(cx, |this, cx| {
            this.close_artifact_preview(cx);
        });
    });
    let header_row = render_wrap_row_between()
        .child(
            render_fill_column_compact()
                .child(
                    div()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .truncate()
                        .child(format!(
                            "{} · {} ({})",
                            target.artifact.kind,
                            target.artifact.artifact_id,
                            target.platform.display_label()
                        )),
                )
                .child(
                    div()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .truncate()
                        .child(format!(
                            "시도 #{} · {}B · {}",
                            target.attempt,
                            target.artifact.bytes,
                            if target.artifact.rel_path.is_empty() {
                                target.artifact.artifact_id.as_str()
                            } else {
                                target.artifact.rel_path.as_str()
                            }
                        )),
                ),
        )
        .child(
            attach_rendered_click(
                div()
                    .id("qa-artifact-preview-close")
                    .flex_shrink_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s3))),
                "qa-artifact-preview-close",
                rendered_clicks,
                close_click,
            )
            .child("닫기"),
        );
    let header_row = rendered_bounds.record_child_at("qa-artifact-preview-close", 1, header_row);
    let mut card = div()
        .id("qa-artifact-preview")
        .relative()
        .w_full()
        .flex_shrink_0()
        .p(px(space::S3U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(header_row);

    let body = match preview {
        QaArtifactPreviewState::Loading => div()
            .w_full()
            .p(px(space::S3U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .text_size(px(type_scale::XS2))
            .text_color(rgb(palette.fg3))
            .child("증거 아티팩트를 불러오는 중…")
            .into_any_element(),
        QaArtifactPreviewState::Error(msg) => {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            div()
                .id("qa-artifact-preview-error")
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(msg.clone())
                .into_any_element()
        }
        QaArtifactPreviewState::Image {
            content_type,
            image,
            width,
            height,
            bytes,
        } => div()
            .w_full()
            .p(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(format!("{width}×{height}px · {bytes}B · {content_type}")),
            )
            .child(
                img(image.clone())
                    .w_full()
                    .max_h(px(INLINE_THUMB_STAGE_HEIGHT_PX))
                    .object_fit(ObjectFit::Contain)
                    .rounded(px(radius::SM)),
            )
            .into_any_element(),
        QaArtifactPreviewState::Text {
            content_type,
            text,
            bytes,
            truncated,
        } => div()
            .w_full()
            .p(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(if *truncated {
                        format!("{bytes}B · {content_type} (앞부분만 표시)")
                    } else {
                        format!("{bytes}B · {content_type}")
                    }),
            )
            .child(
                div()
                    .id("qa-artifact-preview-text")
                    .w_full()
                    .max_h(px(INLINE_THUMB_STAGE_HEIGHT_PX))
                    .overflow_y_scroll()
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg2))
                    .child(text.clone()),
            )
            .into_any_element(),
        QaArtifactPreviewState::Binary {
            content_type,
            bytes,
            sha256,
        } => div()
            .w_full()
            .p(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .font_family(crate::theme::MONO_FONT_FAMILY)
            .text_size(px(type_scale::XS3))
            .text_color(rgb(palette.fg3))
            .child(format!(
                "바이너리 증거 ({bytes}B · {content_type} · SHA-256 {})",
                short_sha(sha256)
            ))
            .into_any_element(),
    };

    card = card.child(body);
    card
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
        assert_eq!(LOCAL_QA_SECTION_BADGE, "점검 패널 열기");
        assert!(!LOCAL_QA_SECTION_BADGE.contains("즉시 실행"));
        assert_eq!(LOCAL_QA_PRIMARY_ACTION, "브라우저 · 로컬 기기 점검 열기");
        assert!(LOCAL_QA_SUMMARY.contains("Android"));
        assert!(LOCAL_QA_SUMMARY.contains("iOS"));
        assert!(LOCAL_QA_SUMMARY.contains("저장되지 않습니다"));
        assert!(LOCAL_QA_BOT_GUIDE.contains("@app-qa-verifier"));
        assert!(LOCAL_QA_BOT_GUIDE.contains("좌표 터치와 텍스트 입력도 지원"));
        assert!(LOCAL_QA_BOT_GUIDE.contains("입력 도구가 없으면"));
        assert!(!LOCAL_QA_BOT_GUIDE.contains("터치 자동 입력은 지원되지 않습니다"));
        assert_eq!(REMOTE_PR_SECTION_BADGE, "PR 커밋 기준 검증");
        assert!(!REMOTE_PR_SECTION_BADGE.contains("결속"));
        assert!(!REMOTE_PR_SECTION_SUMMARY.contains("해시 대조"));

        let no_pr = remote_pr_hint(None);
        assert!(no_pr.contains("아직 PR이 없어 원격 PR 검증 요청은 만들 수 없습니다"));
        assert!(no_pr.contains("로컬 바로 점검"));
        assert!(no_pr.contains("점검 패널을 열 수 있습니다"));
        assert!(!no_pr.contains("지금 바로 시작"));
        assert!(!no_pr.contains("run에는"));

        let with_pr = remote_pr_hint(Some("7c1e4d9a"));
        assert!(with_pr.contains("7c1e4d9a"));
        assert!(with_pr.contains("직접 입력하지 않습니다"));

        assert!(QA_EVIDENCE_BOUNDARY_TITLE.contains("머지·완료"));
        assert!(QA_EVIDENCE_BOUNDARY_TITLE.contains("대신하지 않습니다"));
        assert!(QA_EVIDENCE_BOUNDARY_SUBTITLE.contains("Nara"));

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

    #[test]
    fn qa_pane_rejects_zero_or_invalid_commit_sha_and_decodes_artifact_previews() {
        let mut pane = QaPane::new(noop_callbacks());
        pane.project_id = Some("proj-1".to_string());
        pane.active_af_run = Some("run-1".to_string());
        pane.available_pr_sha = Some("0000000".to_string());
        assert!(!pane.can_create_remote_pr_request());
        assert!(remote_pr_hint(Some("0000000")).contains("아직 PR이 없어"));

        pane.available_pr_sha = Some("d18341d852a0".to_string());
        assert!(pane.can_create_remote_pr_request());

        let json_download = QaArtifactDownload {
            artifact_id: "summary.json".to_string(),
            content_type: "application/octet-stream".to_string(),
            sha256: "deadbeef1234".to_string(),
            bytes: br#"{"status":"PASS","tests":2}"#.to_vec(),
        };
        match decode_artifact_preview(&json_download, "deadbeef1234") {
            QaArtifactPreviewState::Text { text, bytes, .. } => {
                assert_eq!(bytes, json_download.bytes.len());
                assert!(text.contains("\"status\": \"PASS\""));
            }
            other => panic!("expected Text preview, got {other:?}"),
        }

        match decode_artifact_preview(&json_download, "0000ffff") {
            QaArtifactPreviewState::Error(msg) => {
                assert!(msg.contains("SHA-256"));
            }
            other => panic!("expected SHA-256 Error preview, got {other:?}"),
        }

        let mut png_bytes = Vec::new();
        let rgba = image::RgbaImage::from_raw(2, 2, vec![255; 16]).expect("rgba");
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .expect("encode png");
        let img_download = QaArtifactDownload {
            artifact_id: "screen.png".to_string(),
            content_type: "application/octet-stream".to_string(),
            sha256: String::new(),
            bytes: png_bytes,
        };
        match decode_artifact_preview(&img_download, "") {
            QaArtifactPreviewState::Image { width, height, .. } => {
                assert_eq!((width, height), (2, 2));
            }
            other => panic!("expected Image preview, got {other:?}"),
        }

        let bin_download = QaArtifactDownload {
            artifact_id: "trace.bin".to_string(),
            content_type: "application/octet-stream".to_string(),
            sha256: "abc123def456".to_string(),
            bytes: vec![0xff, 0x00, 0xfe, 0x01],
        };
        match decode_artifact_preview(&bin_download, "abc123def456") {
            QaArtifactPreviewState::Binary { bytes, sha256, .. } => {
                assert_eq!(bytes, 4);
                assert_eq!(sha256, "abc123def456");
            }
            other => panic!("expected Binary preview, got {other:?}"),
        }
    }

    #[test]
    fn qa_pane_clears_stale_artifact_preview_on_request_or_attempt_change() {
        let mut pane = QaPane::new(noop_callbacks());
        let make_req = |rid: &str| -> QaRequest {
            serde_json::from_value(serde_json::json!({
                "requestId": rid,
                "projectId": "proj-1",
                "afRun": "run-1",
                "commitSha": "abcdef12",
                "suiteId": "smoke",
                "suiteVersion": "1",
                "requiredPlatforms": ["android"],
                "state": "approved",
                "payloadSha256": "sha1",
                "attempts": [
                    {
                        "platform": "android",
                        "attempt": 1,
                        "state": "reported",
                        "artifacts": [
                            {
                                "artifactId": "summary.json",
                                "kind": "summary_json",
                                "relPath": "summary.json",
                                "bytes": 16,
                                "sha256": "deadbeef"
                            }
                        ]
                    },
                    {
                        "platform": "android",
                        "attempt": 2,
                        "state": "reported",
                        "artifacts": []
                    }
                ]
            }))
            .expect("parse QaRequest")
        };
        let req1 = make_req("req-1");
        let req2 = make_req("req-2");
        let art = req1.attempts[0].artifacts[0].clone();

        pane.apply_requests_update(vec![req1.clone()]);
        assert!(pane.select_attempt("req-1", QaPlatform::Android, 1));
        pane.selected_artifact = Some(QaArtifactTarget {
            request_id: "req-1".to_string(),
            platform: QaPlatform::Android,
            attempt: 1,
            artifact: art.clone(),
        });
        pane.artifact_preview = Some(QaArtifactPreviewState::Loading);
        assert!(pane.artifact_preview_matches_active(&req1));
        assert!(!pane.artifact_preview_matches_active(&req2));

        let gen_before = pane.artifact_fetch_gen;
        assert!(pane.select_attempt("req-1", QaPlatform::Android, 2));
        assert!(pane.selected_artifact.is_none());
        assert!(pane.artifact_preview.is_none());
        assert!(pane.artifact_fetch_gen > gen_before);
        assert!(!pane.artifact_preview_matches_active(&req1));

        pane.selected_artifact = Some(QaArtifactTarget {
            request_id: "req-1".to_string(),
            platform: QaPlatform::Android,
            attempt: 2,
            artifact: art,
        });
        pane.artifact_preview = Some(QaArtifactPreviewState::Loading);
        assert_eq!(pane.artifact_preview_summary().as_deref(), Some("loading"));
        assert!(pane.rendered_bounds_snapshot().is_empty());
        assert!(
            pane.rendered_click_if_in_bounds("missing", Bounds::default())
                .is_none()
        );
        let gen_before_req = pane.artifact_fetch_gen;
        pane.apply_requests_update(vec![req2]);
        assert_eq!(pane.selected_request_id.as_deref(), Some("req-2"));
        assert!(pane.selected_artifact.is_none());
        assert!(pane.artifact_preview.is_none());
        assert!(pane.artifact_preview_summary().is_none());
        assert!(pane.artifact_fetch_gen > gen_before_req);
    }

    #[test]
    fn qa_pane_defaults_node_status_unknown_and_hides_bot_guide_until_present() {
        let pane = QaPane::new(noop_callbacks());
        assert_eq!(pane.node_status, QaNodeStatus::Unknown);
        assert!(!pane.has_qa_verifier_bot);
    }
}
