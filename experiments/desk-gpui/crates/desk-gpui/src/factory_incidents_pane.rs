use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    DeskClient, FactoryAdmitRequest, FactoryItemRecord, FactoryProjectState, FactoryScorecard,
    IncidentRecordEntry, IncidentsStoreResponse, ProjectVisionResponse,
};
use gpui::{
    App, Bounds, ContentMask, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, div, prelude::*, px, rgb, rgba, size,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, danger_pill_colors, panel_border,
    primary_action_style, radius, status_pill, type_scale,
};
use crate::ui_components::render_block_scroll_viewport;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FactoryIncidentsTab {
    #[default]
    Factory,
    Vision,
    Incidents,
}

impl FactoryIncidentsTab {
    pub const ALL: [Self; 3] = [Self::Factory, Self::Vision, Self::Incidents];

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Factory => "팩토리 보드",
            Self::Vision => "비전 문서",
            Self::Incidents => "장애 접수",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FiField {
    AdmitWorkKey,
    AdmitTitle,
    VisionText,
    IncidentSummary,
    IncidentTarget,
}

/// Summary of parsed Vision markdown sections for live readiness preview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VisionSectionSummary {
    pub filled_sections: usize,
    pub total_sections: usize,
    pub has_goals: bool,
    pub has_users: bool,
    pub has_principles: bool,
    pub has_out_of_scope: bool,
    pub has_quality_bar: bool,
    pub protected_globs: Vec<String>,
}

/// Inspects a Vision markdown string to count standard sections and protected globs.
pub fn analyze_vision_markdown(markdown: &str) -> VisionSectionSummary {
    let mut summary = VisionSectionSummary {
        total_sections: 5,
        ..Default::default()
    };
    let mut in_protected = false;
    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if trimmed.starts_with('#') {
            in_protected = lower.contains("protected");
            if lower.contains("goal") || trimmed.contains("목표") {
                summary.has_goals = true;
            } else if lower.contains("user") || trimmed.contains("사용자") {
                summary.has_users = true;
            } else if lower.contains("principle") || trimmed.contains("원칙") {
                summary.has_principles = true;
            } else if lower.contains("out of scope") || trimmed.contains("제외") {
                summary.has_out_of_scope = true;
            } else if lower.contains("quality") || trimmed.contains("품질") {
                summary.has_quality_bar = true;
            }
            continue;
        }
        if in_protected && (trimmed.starts_with("- ") || trimmed.starts_with("* ")) {
            let item = trimmed[2..].trim().trim_matches('`').to_string();
            if !item.is_empty() {
                summary.protected_globs.push(item);
            }
        }
    }
    summary.filled_sections = [
        summary.has_goals,
        summary.has_users,
        summary.has_principles,
        summary.has_out_of_scope,
        summary.has_quality_bar,
    ]
    .into_iter()
    .filter(|&v| v)
    .count();
    summary
}

/// Maps a Factory item stage to a Korean label and [`StatusTone`].
pub fn factory_stage_badge(stage: &str) -> (&'static str, StatusTone) {
    match stage.trim().to_ascii_lowercase().as_str() {
        "queued" => ("대기열", StatusTone::Idle),
        "scouting" | "building" | "verifying" => ("진행 중", StatusTone::Running),
        "reviewing" => ("검토 중", StatusTone::Needs),
        "merged" | "shipped" => ("병합됨", StatusTone::Merged),
        "rejected" | "failed" | "reverted" => ("반려·실패", StatusTone::Failed),
        _ => ("대기", StatusTone::Idle),
    }
}

/// Maps an incident action string to a Korean status label and [`StatusTone`].
pub fn incident_action_badge(action: &str) -> (&'static str, StatusTone) {
    match action.trim() {
        "report" => ("초안 접수", StatusTone::Needs),
        "forward-diagnostic" => ("진단 전달", StatusTone::Running),
        "approve" => ("승인됨", StatusTone::Done),
        "publish" => ("게시됨", StatusTone::Merged),
        "tracking" => ("추적 중", StatusTone::Running),
        "evaluate-reopen" => ("재오픈 평가", StatusTone::Needs),
        _ => ("처리 기록", StatusTone::Idle),
    }
}

fn set_composer(buf: &mut ComposerBuffer, value: &str) {
    *buf = ComposerBuffer::new();
    if !value.is_empty() {
        buf.replace_text_in_range(None, value);
    }
}

/// Native GPUI Factory, Vision, and Incidents operations workbench pane.
pub struct FactoryIncidentsPane {
    pub focus_handle: FocusHandle,
    theme_mode: ThemeMode,
    runtime: Arc<Runtime>,
    client: Option<DeskClient>,
    active_project_id: Option<String>,
    active_project_name: Option<String>,
    active_tab: FactoryIncidentsTab,
    factory_state: Option<FactoryProjectState>,
    scorecard: Option<FactoryScorecard>,
    vision_raw: String,
    incidents_store: Option<IncidentsStoreResponse>,
    selected_incident_id: Option<String>,
    global_kill_switch: bool,
    autonomy_mode: Option<String>,
    read_generation: u64,
    loading: bool,
    busy: bool,
    error_message: Option<String>,
    status_message: Option<String>,
    admit_work_key: ComposerBuffer,
    admit_title: ComposerBuffer,
    vision_composer: ComposerBuffer,
    incident_summary: ComposerBuffer,
    incident_target: ComposerBuffer,
    active_field: Option<FiField>,
    cursor_blink: CursorBlink,
    field_bounds: [Option<Bounds<Pixels>>; 5],
    field_caret_x: [Option<Pixels>; 5],
    main_scroll: ScrollHandle,
}

impl FactoryIncidentsPane {
    /// Creates a new [`FactoryIncidentsPane`] bound to the shared Tokio runtime.
    pub fn new(cx: &mut Context<Self>, runtime: Arc<Runtime>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            runtime,
            client: None,
            active_project_id: None,
            active_project_name: None,
            active_tab: FactoryIncidentsTab::Factory,
            factory_state: None,
            scorecard: None,
            vision_raw: String::new(),
            incidents_store: None,
            selected_incident_id: None,
            global_kill_switch: false,
            autonomy_mode: None,
            read_generation: 0,
            loading: false,
            busy: false,
            error_message: None,
            status_message: None,
            admit_work_key: ComposerBuffer::new(),
            admit_title: ComposerBuffer::new(),
            vision_composer: ComposerBuffer::new(),
            incident_summary: ComposerBuffer::new(),
            incident_target: ComposerBuffer::new(),
            active_field: None,
            cursor_blink: CursorBlink::default(),
            field_bounds: [None, None, None, None, None],
            field_caret_x: [None, None, None, None, None],
            main_scroll: ScrollHandle::new(),
        }
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            cx.notify();
        }
    }

    pub fn set_tab(&mut self, tab: FactoryIncidentsTab, cx: &mut Context<Self>) {
        if self.active_tab != tab {
            self.active_tab = tab;
            cx.notify();
        }
    }

    pub fn set_context(
        &mut self,
        client: Option<DeskClient>,
        project_id: Option<String>,
        project_name: Option<String>,
        autonomy_mode: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.active_project_id != project_id {
            self.vision_raw.clear();
            self.vision_composer.clear();
        }
        self.factory_state = None;
        self.scorecard = None;
        self.autonomy_mode = autonomy_mode.map(str::to_owned);
        self.client = client;
        self.active_project_id = project_id;
        self.active_project_name = project_name;
        self.reload(cx);
    }

    /// Seeds fixture state for deterministic layout and unit tests.
    #[allow(dead_code)]
    pub fn seed_fixtures(
        &mut self,
        factory_state: Option<FactoryProjectState>,
        scorecard: Option<FactoryScorecard>,
        vision: &str,
        incidents: Option<IncidentsStoreResponse>,
    ) {
        self.factory_state = factory_state;
        self.scorecard = scorecard;
        self.vision_raw = vision.to_string();
        set_composer(&mut self.vision_composer, vision);
        self.selected_incident_id = incidents
            .as_ref()
            .and_then(|s| s.drafts.keys().next().cloned());
        self.incidents_store = incidents;
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.read_generation = self.read_generation.wrapping_add(1);
        let generation = self.read_generation;
        let Some(client) = self.client.clone() else {
            self.loading = false;
            return;
        };
        let pid = self.active_project_id.clone();
        self.loading = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let incidents = client.get_incidents_store().await;
            let project_bundle = match pid.as_deref() {
                Some(project_id) => {
                    let factory = client.get_factory_state(project_id).await;
                    let scorecard = client.get_factory_scorecard(project_id, 30).await;
                    let vision = client.get_project_vision(project_id).await;
                    Some((factory, scorecard, vision))
                }
                None => None,
            };
            let _ = tx.send((incidents, project_bundle)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((incidents, project_bundle)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.read_generation != generation {
                        return;
                    }
                    pane.loading = false;
                    match incidents {
                        Ok(store) => {
                            if pane.selected_incident_id.is_none() {
                                pane.selected_incident_id = store.drafts.keys().next().cloned();
                            }
                            pane.incidents_store = Some(store);
                        }
                        Err(err) => pane.error_message = Some(err.to_string()),
                    }
                    if let Some((factory_res, sc_res, vision_res)) = project_bundle {
                        match factory_res {
                            Ok(st) if Some(st.project_id.as_str()) == pane.active_project_id.as_deref() => {
                                pane.factory_state = Some(st);
                            }
                            Ok(_) => pane.factory_state = None,
                            Err(err) => {
                                pane.factory_state = None;
                                pane.error_message = Some(err.to_string());
                            }
                        }
                        if let Ok(sc) = sc_res {
                            pane.scorecard = Some(sc);
                        }
                        if let Ok(vis) = vision_res {
                            let text = ProjectVisionResponse::vision_text(&vis);
                            pane.vision_raw = text.clone();
                            set_composer(&mut pane.vision_composer, &text);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn field_index(field: FiField) -> usize {
        match field {
            FiField::AdmitWorkKey => 0,
            FiField::AdmitTitle => 1,
            FiField::VisionText => 2,
            FiField::IncidentSummary => 3,
            FiField::IncidentTarget => 4,
        }
    }

    fn composer_for(&self, field: FiField) -> &ComposerBuffer {
        match field {
            FiField::AdmitWorkKey => &self.admit_work_key,
            FiField::AdmitTitle => &self.admit_title,
            FiField::VisionText => &self.vision_composer,
            FiField::IncidentSummary => &self.incident_summary,
            FiField::IncidentTarget => &self.incident_target,
        }
    }

    fn composer_for_mut(&mut self, field: FiField) -> &mut ComposerBuffer {
        match field {
            FiField::AdmitWorkKey => &mut self.admit_work_key,
            FiField::AdmitTitle => &mut self.admit_title,
            FiField::VisionText => &mut self.vision_composer,
            FiField::IncidentSummary => &mut self.incident_summary,
            FiField::IncidentTarget => &mut self.incident_target,
        }
    }

    fn focus_field(&mut self, field: FiField, window: &mut Window, cx: &mut Context<Self>) {
        self.active_field = Some(field);
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn run_factory_control(&mut self, action: &'static str, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.error_message = Some("활성 프로젝트를 먼저 선택해 주세요.".to_string());
            cx.notify();
            return;
        };
        self.busy = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .trigger_factory_control(&pid, action, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(loop_rec) => {
                            pane.status_message = Some(format!(
                                "팩토리 제어 완료 ({action} → {})",
                                loop_rec.state
                            ));
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn toggle_global_kill_switch(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let next = !self.global_kill_switch;
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .set_global_factory_kill_switch(next)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.global_kill_switch = next;
                            pane.status_message = Some(if next {
                                "모든 자동 작업을 긴급 정지했습니다.".to_string()
                            } else {
                                "전체 긴급 정지를 해제했습니다.".to_string()
                            });
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn update_autonomy(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .set_project_autonomy(&pid, &json!({ "mode": mode }))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send((pid, res)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((pid, res)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    if pane.active_project_id.as_deref() != Some(pid.as_str()) {
                        return;
                    }
                    match res {
                        Ok(_) => {
                            pane.autonomy_mode = Some(mode.to_owned());
                            pane.status_message = Some(format!("자율 수준 변경: {mode}"));
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn admit_work(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        let work_key = self.admit_work_key.text().trim().to_string();
        if work_key.is_empty() {
            self.error_message = Some("작업 키(workKey)를 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        let title_raw = self.admit_title.text().trim().to_string();
        let req = FactoryAdmitRequest {
            work_key,
            stage: Some("queued".to_string()),
            title: if title_raw.is_empty() {
                None
            } else {
                Some(title_raw)
            },
            description: None,
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .admit_factory_item(&pid, &req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(item) => {
                            set_composer(&mut pane.admit_work_key, "");
                            set_composer(&mut pane.admit_title, "");
                            pane.status_message = Some(format!("작업 등록됨 ({})", item.work_key));
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn generate_digest(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .create_factory_digest(&pid, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(digest) => {
                            pane.status_message = Some(format!("다이제스트 생성됨 ({})", digest.day));
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn item_retry(&mut self, item_id: String, mode: &'static str, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .retry_factory_item(&pid, &item_id, mode)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(_) => pane.reload(cx),
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn item_dismiss(&mut self, item_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .dismiss_factory_item(&pid, &item_id, Some("Dismissed from desktop workbench"))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(_) => pane.reload(cx),
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn item_spec(&mut self, item_id: String, decision: &'static str, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .decide_factory_item_spec(&pid, &item_id, decision, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(_) => pane.reload(cx),
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn item_spot_check(&mut self, item_id: String, state: &'static str, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .spot_check_factory_item(&pid, &item_id, state, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.status_message = Some(format!("현장 점검 기록됨 ({state})"));
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn delete_lesson(&mut self, lesson_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .delete_factory_lesson(&pid, &lesson_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(_) => pane.reload(cx),
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn save_vision(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.error_message = Some("활성 프로젝트를 먼저 선택해 주세요.".to_string());
            cx.notify();
            return;
        };
        let next_text = self.vision_composer.text().to_string();
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .update_project_vision(&pid, &next_text)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.vision_raw = pane.vision_composer.text().to_string();
                            pane.status_message = Some("비전 문서를 저장했습니다.".to_string());
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn submit_incident_action(
        &mut self,
        action: &'static str,
        draft_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let summary = self.incident_summary.text().trim().to_string();
        let target = self.incident_target.text().trim().to_string();
        let mut payload = serde_json::Map::new();
        if let Some(id) = draft_id.filter(|s| !s.is_empty()) {
            payload.insert("id".to_string(), Value::String(id.clone()));
            payload.insert("draftId".to_string(), Value::String(id));
        }
        if !summary.is_empty() {
            payload.insert("summary".to_string(), Value::String(summary));
        }
        if !target.is_empty() {
            payload.insert("target".to_string(), Value::String(target));
        }
        if let Some(pid) = self.active_project_id.as_deref() {
            payload.insert("projectId".to_string(), Value::String(pid.to_string()));
        }
        let body = Value::Object(payload);
        self.busy = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .post_incident_action(action, &body)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(ack) => {
                            if action == "report" {
                                set_composer(&mut pane.incident_summary, "");
                            }
                            pane.selected_incident_id = Some(ack.id.clone());
                            pane.status_message =
                                Some(format!("장애 액션 기록됨: {action} ({})", ack.id));
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.active_field else {
            return;
        };
        let ks = &event.keystroke;
        if ks.modifiers.platform || ks.modifiers.control {
            if ks.key.as_str() == "v"
                && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            {
                self.composer_for_mut(field)
                    .replace_text_in_range(None, &text);
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        let buf = self.composer_for_mut(field);
        if buf.is_composing() {
            return;
        }
        match ks.key.as_str() {
            "backspace" => {
                buf.backspace();
                cx.stop_propagation();
                cx.notify();
            }
            "delete" => {
                buf.delete();
                cx.stop_propagation();
                cx.notify();
            }
            "left" => {
                buf.move_left();
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                buf.move_right();
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                buf.move_home();
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                buf.move_end();
                cx.stop_propagation();
                cx.notify();
            }
            "enter" if field == FiField::VisionText => {
                buf.replace_text_in_range(None, "\n");
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn render_input_box(
        &self,
        id: &'static str,
        field: FiField,
        placeholder: &'static str,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let height_px = if field == FiField::VisionText {
            160.0
        } else {
            34.0
        };
        let focused = self.active_field == Some(field) && self.focus_handle.is_focused(window);
        let buf = self.composer_for(field);
        div()
            .id(id)
            .w_full()
            .min_w_0()
            .h(px(height_px))
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(panel_border(palette, focused))
            .overflow_hidden()
            .flex()
            .items_start()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_field(field, window, cx);
                }),
            )
            .child(FiFieldHook {
                pane: cx.entity().clone(),
                field,
                palette,
                placeholder,
                text: buf.text().to_string(),
                selected: buf.selected_range(),
                marked: buf.marked_range(),
                focused,
                caret_visible: focused,
            })
    }

    fn render_top_bar(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> gpui::Div {
        let mut tabs = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .p(px(2.0))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line));

        for (ix, tab) in FactoryIncidentsTab::ALL.into_iter().enumerate() {
            let active = self.active_tab == tab;
            tabs = tabs.child(
                div()
                    .id(("fi-tab", ix))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.surface_card)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if active { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_tab(tab, cx);
                    }))
                    .child(tab.label_ko()),
            );
        }

        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let project_label = self
            .active_project_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("프로젝트 미선택");

        div()
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(10.0))
            .bg(rgb(palette.surface_card))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .min_w(px(180.0))
                    .max_w_full()
                    .flex_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .whitespace_nowrap()
                            .child(format!("팩토리 · 장애 ({project_label})")),
                    )
                    .child(tabs),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("fi-global-kill-btn")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(radius::MD))
                            .bg(if self.global_kill_switch {
                                danger_bg
                            } else {
                                rgb(palette.s2)
                            })
                            .border_1()
                            .border_color(if self.global_kill_switch {
                                danger_border
                            } else {
                                rgba(palette.line)
                            })
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if self.global_kill_switch {
                                danger_fg
                            } else {
                                rgb(palette.fg2)
                            })
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_global_kill_switch(cx);
                            }))
                            .child(if self.global_kill_switch {
                                "전체 긴급 정지: 켜짐"
                            } else {
                                "전체 긴급 정지"
                            }),
                    )
                    .child(
                        div()
                            .id("fi-refresh-btn")
                            .px(px(9.0))
                            .py(px(5.0))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                            .child(icon_svg(
                                IconName::Refresh,
                                12.0,
                                Hsla::from(rgb(palette.fg2)),
                            ))
                            .child("새로고침"),
                    ),
            )
    }

    fn render_factory_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut col = div().w_full().flex().flex_col().gap(px(12.0));
        let loop_record = self.factory_state.as_ref().and_then(|s| s.loop_state.as_ref()
            .filter(|l| l.project_id == s.project_id));
        let (loop_label, loop_tone) = match loop_record.map(|l| l.state.as_str()) {
            Some("running") => ("실행 중", StatusTone::Running),
            Some("discovering") => ("탐색 중", StatusTone::Running),
            Some("building") => ("구현 중", StatusTone::Running),
            Some("verifying") => ("검증 중", StatusTone::Running),
            Some("draining") => ("남은 작업 처리 중", StatusTone::Running),
            Some("stopped") => ("중지됨", StatusTone::Failed),
            Some("paused") => ("일시정지", StatusTone::Needs),
            Some("idle") => ("쉬는 중", StatusTone::Idle),
            _ => ("실행 상태 미확인", StatusTone::Idle),
        };
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut autonomy_chips = div().flex().flex_wrap().items_center().gap(px(4.0))
            .child(div().text_size(px(type_scale::XS2)).text_color(rgb(palette.fg3)).child("실행 방식 설정"));
        for (ix, (mode_id, mode_label)) in [
            ("assisted", "보조"),
            ("supervised", "감독"),
            ("dark_factory", "자율 팩토리"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.autonomy_mode.as_deref() == Some(mode_id);
            autonomy_chips = autonomy_chips.child(
                div()
                    .id(("fi-autonomy", ix))
                    .px(px(9.0))
                    .py(px(4.0))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(if active { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_autonomy(mode_id, cx);
                    }))
                    .child(mode_label),
            );
        }

        col = col.child(
            div()
                .w_full()
                .p(px(14.0))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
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
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child("팩토리 실행 기록"),
                                )
                                .child(
                                    status_pill(palette, "●", loop_label, loop_tone)
                                        .flex_shrink_0(),
                                ),
                        )
                        .child(autonomy_chips),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("fi-ctrl-tick")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(radius::MD))
                                .bg(cta_bg)
                                .text_color(cta_fg)
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_factory_control("factory/tick", cx);
                                }))
                                .child("틱 실행"),
                        )
                        .child(
                            div()
                                .id("fi-ctrl-scout")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_factory_control("factory/scout", cx);
                                }))
                                .child("스카우트"),
                        )
                        .child(
                            div()
                                .id("fi-ctrl-resume")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_factory_control("factory/resume", cx);
                                }))
                                .child("재개"),
                        )
                        .child(
                            div()
                                .id("fi-ctrl-digest")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.generate_digest(cx);
                                }))
                                .child("다이제스트 생성"),
                        )
                        .child(
                            div()
                                .id("fi-ctrl-kill")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(radius::MD))
                                .bg(danger_bg)
                                .border_1()
                                .border_color(danger_border)
                                .text_size(px(type_scale::XS2))
                                .text_color(danger_fg)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_factory_control("kill-switch", cx);
                                }))
                                .child("프로젝트 긴급 정지"),
                        ),
                ),
        );

        let sc = self.scorecard.as_ref();
        let metrics = [
            ("완료", sc.map(|s| s.finished.to_string()).unwrap_or_else(|| "0".to_string())),
            ("병합", sc.map(|s| s.merged.to_string()).unwrap_or_else(|| "0".to_string())),
            ("첫 패스", sc.map(|s| s.first_pass.to_string()).unwrap_or_else(|| "0".to_string())),
            ("실패", sc.map(|s| s.failed.to_string()).unwrap_or_else(|| "0".to_string())),
            (
                "점검 문제",
                sc.map(|s| format!("{}/{}", s.spot_problems, s.spot_checked))
                    .unwrap_or_else(|| "0/0".to_string()),
            ),
            (
                "30일 비용",
                sc.map(|s| format!("${:.2}", s.cost_usd))
                    .unwrap_or_else(|| "$0.00".to_string()),
            ),
        ];
        let mut scorecard_row = div().w_full().flex().flex_wrap().gap(px(8.0));
        for (label, val) in metrics {
            scorecard_row = scorecard_row.child(
                div()
                    .min_w(px(110.0))
                    .flex_1()
                    .p(px(10.0))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(label),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(val),
                    ),
            );
        }
        col = col.child(scorecard_row);

        col = col.child(
            div()
                .w_full()
                .p(px(12.0))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("작업 직접 투입 (Admit)"),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().min_w(px(160.0)).flex_1().child(self.render_input_box(
                            "fi-admit-key",
                            FiField::AdmitWorkKey,
                            "workKey (예: issue:42)",
                            window,
                            palette,
                            cx,
                        )))
                        .child(div().min_w(px(200.0)).flex_1().child(self.render_input_box(
                            "fi-admit-title",
                            FiField::AdmitTitle,
                            "제목 (선택)",
                            window,
                            palette,
                            cx,
                        )))
                        .child(
                            div()
                                .id("fi-admit-btn")
                                .px(px(12.0))
                                .py(px(7.0))
                                .rounded(px(radius::MD))
                                .bg(cta_bg)
                                .text_color(cta_fg)
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.admit_work(cx)))
                                .child("대기열 투입"),
                        ),
                ),
        );

        let items: &[FactoryItemRecord] = self
            .factory_state
            .as_ref()
            .map(|s| s.items.as_slice())
            .unwrap_or(&[]);
        col = col.child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(format!("작업 항목 ({})", items.len())),
        );
        if items.is_empty() {
            col = col.child(
                div()
                    .w_full()
                    .p(px(20.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_center()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 팩토리 작업 항목이 없습니다."),
            );
        } else {
            for (ix, item) in items.iter().enumerate() {
                let (stage_label, tone) = factory_stage_badge(&item.stage);
                let title = item
                    .item
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(&item.work_key)
                    .to_string();
                let spec_pending = item.stage == "building"
                    && item
                        .item
                        .get("specApproval")
                        .and_then(|s| s.get("state"))
                        .and_then(Value::as_str)
                        == Some("pending");
                let id_retry = item.id.clone();
                let id_rebuild = item.id.clone();
                let id_dismiss = item.id.clone();
                let id_spec_ok = item.id.clone();
                let id_spec_req = item.id.clone();
                let id_spot_ok = item.id.clone();
                let id_spot_prob = item.id.clone();

                col = col.child(
                    div()
                        .id(("fi-item", ix))
                        .w_full()
                        .p(px(12.0))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(rgba(palette.border_subtle))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            status_pill(palette, "•", stage_label, tone)
                                                .flex_shrink_0(),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(type_scale::UI))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(title),
                                        ),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("{} · {}", item.work_key, item.updated_at)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.0))
                                .when(spec_pending, |d| {
                                    d.child(
                                        div()
                                            .id(("fi-spec-approve", ix))
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(radius::SM))
                                            .bg(palette.tint_bg(palette.done))
                                            .border_1()
                                            .border_color(palette.tint_border(palette.done))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.done))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.item_spec(id_spec_ok.clone(), "approve", cx);
                                            }))
                                            .child("스펙 승인"),
                                    )
                                    .child(
                                        div()
                                            .id(("fi-spec-changes", ix))
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg2))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.item_spec(
                                                    id_spec_req.clone(),
                                                    "changes_requested",
                                                    cx,
                                                );
                                            }))
                                            .child("수정 요청"),
                                    )
                                })
                                .child(
                                    div()
                                        .id(("fi-retry-review", ix))
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.item_retry(id_retry.clone(), "rereview", cx);
                                        }))
                                        .child("재검토"),
                                )
                                .child(
                                    div()
                                        .id(("fi-retry-rebuild", ix))
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg2))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.item_retry(id_rebuild.clone(), "rebuild", cx);
                                        }))
                                        .child("재빌드"),
                                )
                                .child(
                                    div()
                                        .id(("fi-spot-ok", ix))
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.done))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.item_spot_check(
                                                id_spot_ok.clone(),
                                                "looks_good",
                                                cx,
                                            );
                                        }))
                                        .child("양호"),
                                )
                                .child(
                                    div()
                                        .id(("fi-spot-problem", ix))
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.needs))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.item_spot_check(
                                                id_spot_prob.clone(),
                                                "problem",
                                                cx,
                                            );
                                        }))
                                        .child("문제 보고"),
                                )
                                .child(
                                    div()
                                        .id(("fi-dismiss", ix))
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(radius::SM))
                                        .bg(danger_bg)
                                        .border_1()
                                        .border_color(danger_border)
                                        .text_size(px(type_scale::XS2))
                                        .text_color(danger_fg)
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.item_dismiss(id_dismiss.clone(), cx);
                                        }))
                                        .child("무시"),
                                ),
                        ),
                );
            }
        }

        let lessons = self
            .factory_state
            .as_ref()
            .map(|s| s.lessons.as_slice())
            .unwrap_or(&[]);
        col = col.child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(format!("학습된 교훈 ({})", lessons.len())),
        );
        for (ix, lesson) in lessons.iter().enumerate() {
            let lid = lesson.id.clone();
            let summary = lesson
                .lesson
                .get("summary")
                .or_else(|| lesson.lesson.get("text"))
                .and_then(Value::as_str)
                .unwrap_or(&lesson.key)
                .to_string();
            col = col.child(
                div()
                    .id(("fi-lesson", ix))
                    .w_full()
                    .p(px(10.0))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child(format!("[{}] {}", lesson.key, summary)),
                    )
                    .child(
                        div()
                            .id(("fi-lesson-del", ix))
                            .px(px(8.0))
                            .py(px(3.5))
                            .rounded(px(radius::SM))
                            .bg(danger_bg)
                            .border_1()
                            .border_color(danger_border)
                            .text_size(px(type_scale::XS3))
                            .text_color(danger_fg)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_lesson(lid.clone(), cx);
                            }))
                            .child("제거"),
                    ),
            );
        }

        col
    }

    fn render_vision_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let summary = analyze_vision_markdown(self.vision_composer.text());
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);

        let checks = [
            ("목표 (Goals)", summary.has_goals),
            ("대상 사용자 (Target users)", summary.has_users),
            ("원칙 (Principles)", summary.has_principles),
            ("제외 범위 (Out of scope)", summary.has_out_of_scope),
            ("품질 기준 (Quality bar)", summary.has_quality_bar),
        ];

        let mut check_chips = div().flex().flex_wrap().gap(px(6.0));
        for (label, ok) in checks {
            check_chips = check_chips.child(
                status_pill(
                    palette,
                    if ok { "✓" } else { "!" },
                    label,
                    if ok {
                        StatusTone::Done
                    } else {
                        StatusTone::Needs
                    },
                )
                .flex_shrink_0(),
            );
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .w_full()
                    .p(px(14.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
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
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!(
                                        "비전 섹션 충족도 ({}/{})",
                                        summary.filled_sections, summary.total_sections
                                    )),
                            )
                            .child(
                                div()
                                    .id("fi-vision-save")
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(radius::MD))
                                    .bg(cta_bg)
                                    .text_color(cta_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| this.save_vision(cx)))
                                    .child("비전 저장"),
                            ),
                    )
                    .child(check_chips)
                    .when(!summary.protected_globs.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(format!(
                                    "보호 경로: {}",
                                    summary.protected_globs.join(", ")
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .p(px(14.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("비전 마크다운 편집기"),
                    )
                    .child(self.render_input_box(
                        "fi-vision-editor",
                        FiField::VisionText,
                        "# Goals\n- ...\n# Target users\n# Principles\n# Out of scope\n# Quality bar\n# Protected areas",
                        window,
                        palette,
                        cx,
                    )),
            )
    }

    fn render_incidents_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);
        let drafts: Vec<&IncidentRecordEntry> = self
            .incidents_store
            .as_ref()
            .map(|s| s.drafts.values().collect())
            .unwrap_or_default();
        let selected = self
            .selected_incident_id
            .as_deref()
            .and_then(|id| drafts.iter().copied().find(|d| d.id == id))
            .or_else(|| drafts.first().copied());

        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(radius::LG))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.tint_border(palette.needs))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child("외부 전송은 기본으로 꺼져 있습니다. 이슈 본문은 실행 지시로 취급하지 않으며, 모든 분류·승인·게시는 명시적 사용자 동작으로만 기록됩니다."),
            )
            .child(
                div()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child("새 장애 초안 접수"),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().min_w(px(220.0)).flex_1().child(self.render_input_box(
                                "fi-inc-summary",
                                FiField::IncidentSummary,
                                "장애 요약 또는 재현 증상",
                                window,
                                palette,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("fi-inc-report-btn")
                                    .px(px(12.0))
                                    .py(px(7.0))
                                    .rounded(px(radius::MD))
                                    .bg(cta_bg)
                                    .text_color(cta_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_incident_action("report", None, cx);
                                    }))
                                    .child("초안 접수"),
                            ),
                    ),
            );

        if drafts.is_empty() {
            return col.child(
                div()
                    .w_full()
                    .p(px(24.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_center()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 장애 초안이 없습니다."),
            );
        }

        for (ix, entry) in drafts.iter().enumerate() {
            let is_selected = selected.is_some_and(|s| s.id == entry.id);
            let (action_label, tone) = incident_action_badge(&entry.action);
            let summary = entry
                .data
                .get("summary")
                .or_else(|| entry.data.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("요약 없음")
                .to_string();
            let entry_id = entry.id.clone();

            col = col.child(
                div()
                    .id(("fi-inc-row", ix))
                    .w_full()
                    .p(px(11.0))
                    .rounded(px(radius::LG))
                    .bg(if is_selected {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.surface_card)
                    })
                    .border_1()
                    .border_color(if is_selected {
                        palette.active_border()
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_incident_id = Some(entry_id.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        status_pill(palette, "•", action_label, tone)
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(px(type_scale::XS2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(entry.id.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!("{summary} · {}", entry.updated_at)),
                            ),
                    ),
            );
        }

        if let Some(sel) = selected {
            let sel_id = sel.id.clone();
            let mut action_row = div().flex().flex_wrap().items_center().gap(px(6.0));
            for (ix, (act, label)) in [
                ("forward-diagnostic", "진단 전달"),
                ("reassign", "재할당"),
                ("merge", "병합"),
                ("split", "분할"),
                ("link", "연결"),
                ("approve", "승인"),
                ("publish", "게시"),
                ("tracking", "추적 기록"),
                ("evaluate-reopen", "재오픈 평가"),
            ]
            .into_iter()
            .enumerate()
            {
                let target_id = sel_id.clone();
                action_row = action_row.child(
                    div()
                        .id(("fi-inc-act", ix))
                        .px(px(9.0))
                        .py(px(4.5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.submit_incident_action(act, Some(target_id.clone()), cx);
                        }))
                        .child(label),
                );
            }

            col = col.child(
                div()
                    .w_full()
                    .p(px(14.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(palette.active_border())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("선택 초안 트리아지 · {}", sel.id)),
                    )
                    .child(self.render_input_box(
                        "fi-inc-target",
                        FiField::IncidentTarget,
                        "대상 저장소 / 담당자 / 연결 ID (선택)",
                        window,
                        palette,
                        cx,
                    ))
                    .child(action_row),
            );
        }

        col
    }
}

impl Focusable for FactoryIncidentsPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for FactoryIncidentsPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.active_field?;
        self.composer_for_mut(field)
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let field = self.active_field?;
        Some(UTF16Selection {
            range: self.composer_for(field).selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let field = self.active_field?;
        self.composer_for(field).marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.active_field {
            self.composer_for_mut(field).unmark_text();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.active_field else {
            return;
        };
        let normalized = if field == FiField::VisionText {
            text.to_string()
        } else {
            text.replace('\n', " ")
        };
        self.composer_for_mut(field)
            .replace_text_in_range(range_utf16, &normalized);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.active_field else {
            return;
        };
        self.composer_for_mut(field).replace_and_mark_text_in_range(
            range_utf16,
            new_text,
            new_selected_range,
        );
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let ix = self.active_field.map(Self::field_index).unwrap_or(0);
        let base = self.field_bounds[ix].unwrap_or(element_bounds);
        let x = self.field_caret_x[ix].unwrap_or_else(|| base.left() + px(4.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(4.0)),
            size(px(12.0), px(20.0)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for FactoryIncidentsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let body_content = match self.active_tab {
            FactoryIncidentsTab::Factory => self.render_factory_tab(window, palette, cx),
            FactoryIncidentsTab::Vision => self.render_vision_tab(window, palette, cx),
            FactoryIncidentsTab::Incidents => self.render_incidents_tab(window, palette, cx),
        };

        let padded = div()
            .w_full()
            .max_w(px(980.0))
            .mx_auto()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(body_content);

        let mut root = div()
            .id("factory-incidents-pane")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.fg))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_top_bar(palette, cx));

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(16.0))
                    .py(px(8.0))
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        } else if let Some(msg) = &self.status_message {
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(16.0))
                    .py(px(8.0))
                    .bg(palette.tint_bg(palette.done))
                    .border_b_1()
                    .border_color(palette.tint_border(palette.done))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.done))
                    .child(msg.clone()),
            );
        }

        root.child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(render_block_scroll_viewport(
                    "factory-incidents-scroll",
                    &self.main_scroll,
                    padded,
                )),
        )
    }
}

struct FiFieldHook {
    pane: Entity<FactoryIncidentsPane>,
    field: FiField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
}

impl IntoElement for FiFieldHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for FiFieldHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(24.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let single_line = self.text.replace('\n', " ⏎ ");
        let display: SharedString = if self.text.is_empty() {
            self.placeholder.into()
        } else {
            single_line.clone().into()
        };
        let color = if self.text.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(type_scale::FONT_SANS);
        let mut runs = Vec::new();
        if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = marked.start.min(display.len());
            let m_end = marked.end.min(display.len());
            if m_start > 0 {
                runs.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                runs.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(self.palette.fg).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(2.0),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                runs.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
        } else {
            runs.push(TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        let shaped = window
            .text_system()
            .shape_line(display, px(12.5), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(single_line.len())
        };
        let caret_x = bounds.left() + shaped.x_for_index(cursor_utf8);
        let ix = FactoryIncidentsPane::field_index(self.field);
        self.pane.update(cx, |pane, _| {
            pane.field_bounds[ix] = Some(bounds);
            pane.field_caret_x[ix] = Some(caret_x);
        });
        Some(shaped)
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.pane.read(cx).focus_handle.clone();
        if self.focused {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
                cx,
            );
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(line) = prepaint.take() {
                let origin = gpui::point(bounds.left(), bounds.top() + px(2.0));
                let _ = line.paint(origin, px(18.0), window, cx);
                if self.caret_visible {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(line.len())
                    };
                    let caret_x = bounds.left() + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(caret_x, bounds.top() + px(2.0)),
                            size(px(1.5), px(18.0)),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyze_vision_markdown_counts_sections_and_protected_globs() {
        let doc = "\
# Goals
- Ship reliable desktop parity
# Target users
- Operators
# Principles
- Zero silent failures
# Quality bar
- Tested
# Protected areas
- `server-rs/**`
- auth/*
";
        let summary = analyze_vision_markdown(doc);
        assert_eq!(summary.filled_sections, 4);
        assert!(!summary.has_out_of_scope);
        assert_eq!(
            summary.protected_globs,
            vec!["server-rs/**".to_string(), "auth/*".to_string()]
        );
    }

    #[test]
    fn factory_stage_and_incident_badges_classify_statuses() {
        assert_eq!(factory_stage_badge("merged").1, StatusTone::Merged);
        assert_eq!(factory_stage_badge("building").1, StatusTone::Running);
        assert_eq!(incident_action_badge("approve").1, StatusTone::Done);
        assert_eq!(incident_action_badge("report").1, StatusTone::Needs);
    }
}
