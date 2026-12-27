#[path = "think_recent.rs"]
mod think_recent;

pub(crate) use think_recent::recent_think_sessions;

use crate::theme::dim;
use crate::ui_components::{
    render_empty_state_card, render_fill_column, render_fill_column_compact,
    render_row_title_semibold, render_wrap_row, render_wrap_row_between,
    render_wrap_row_between_fit,
};
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    DeskClient, DeskConfig, StartSessionOutcome, StartThinkSessionRequest, StudioDeliverableRecord,
    StudioRecipeRecord, StudioRecord,
};
use gpui::{
    App, Bounds, ContentMask, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, div, prelude::*, px, rgb, rgba, size,
};
use serde_json::json;
use tokio::runtime::Runtime;

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, border, danger_pill_colors,
    panel_border, primary_action_style, radius, space, status_pill, type_scale,
};
use crate::ui_components::{
    ChildLayoutProbe, probe_div_children, render_centered_block_scroll_viewport,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StudiosThinkTab {
    #[default]
    Think,
    Studios,
    Recipes,
    Vault,
}

impl StudiosThinkTab {
    pub const ALL: [Self; 4] = [Self::Think, Self::Studios, Self::Recipes, Self::Vault];

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Think => "생각 스튜디오",
            Self::Studios => "스튜디오",
            Self::Recipes => "레시피",
            Self::Vault => "결과물 보관함",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EverydaySessionMode {
    #[default]
    Ideation,
    General,
    Doc,
}

impl EverydaySessionMode {
    pub const ALL: [Self; 3] = [Self::Ideation, Self::General, Self::Doc];

    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Ideation => "ideation",
            Self::General => "general",
            Self::Doc => "doc",
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Ideation => "아이디어",
            Self::General => "일반",
            Self::Doc => "문서",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EverydayLensKind {
    #[default]
    FreeBrainstorm,
    DevilsAdvocate,
    Decision2x2,
    WritingPlanning,
    LifeCareerOps,
}

impl EverydayLensKind {
    pub const ALL: [Self; 5] = [
        Self::FreeBrainstorm,
        Self::DevilsAdvocate,
        Self::Decision2x2,
        Self::WritingPlanning,
        Self::LifeCareerOps,
    ];

    pub fn as_wire(self) -> &'static str {
        match self {
            Self::FreeBrainstorm => "free_brainstorm",
            Self::DevilsAdvocate => "devils_advocate",
            Self::Decision2x2 => "decision_2x2",
            Self::WritingPlanning => "writing_planning",
            Self::LifeCareerOps => "life_career_ops",
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::FreeBrainstorm => "자유 브레인스토밍",
            Self::DevilsAdvocate => "반대론자 검증",
            Self::Decision2x2 => "의사결정 2×2",
            Self::WritingPlanning => "글쓰기 · 기획",
            Self::LifeCareerOps => "커리어 · 운영 전략",
        }
    }

    pub fn description_ko(self) -> &'static str {
        match self {
            Self::FreeBrainstorm => "아첨 없이 발산적 관점과 비유를 탐색합니다.",
            Self::DevilsAdvocate => "핵심 전제, 사각지대, 반론 시나리오를 집중 검증합니다.",
            Self::Decision2x2 => "평가 기준, 2×2 트레이드오프 표, 다음 확인 사실을 정리합니다.",
            Self::WritingPlanning => "날카로운 개요, 메모, 실행 가능한 마크다운 계획을 작성합니다.",
            Self::LifeCareerOps => "제1원리 관점의 전략과 48시간 내 다음 행동을 도출합니다.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StField {
    ThinkPrompt,
    StudioName,
    StudioCategory,
    RecipeTitle,
    DeliverableTitle,
    ReviewerName,
}

fn set_composer(buf: &mut ComposerBuffer, value: &str) {
    *buf = ComposerBuffer::new();
    if !value.is_empty() {
        buf.replace_text_in_range(None, value);
    }
}

/// Maps a deliverable verification status string to a Korean badge and [`StatusTone`].
pub fn deliverable_verification_badge(status: &str) -> (&'static str, StatusTone) {
    match status.trim().to_ascii_lowercase().as_str() {
        "signed_off" => ("검수 서명 완료", StatusTone::Done),
        "verified" => ("검증됨", StatusTone::Running),
        "recheck_requested" => ("재검수 요청", StatusTone::Needs),
        _ => ("서명 대기", StatusTone::Idle),
    }
}

/// Callbacks connecting [`StudiosThinkPane`] to host session navigation.
#[derive(Clone)]
pub struct StudiosThinkCallbacks {
    pub on_open_session: Arc<dyn Fn(String) + Send + Sync>,
}

/// Native GPUI Studios (deliverables, sign-off, recipes, vault) and Think lens session starter pane.
pub struct StudiosThinkPane {
    pub focus_handle: FocusHandle,
    theme_mode: ThemeMode,
    runtime: Arc<Runtime>,
    client: Option<DeskClient>,
    active_tab: StudiosThinkTab,
    session_mode: EverydaySessionMode,
    lens: EverydayLensKind,
    studios: Vec<StudioRecord>,
    selected_studio_id: Option<String>,
    deliverables: Vec<StudioDeliverableRecord>,
    recipes: Vec<StudioRecipeRecord>,
    vault_items: Vec<StudioDeliverableRecord>,
    pub(crate) recent_sessions: Vec<think_recent::RecentThinkSession>,
    loading: bool,
    busy: bool,
    pub(crate) context_generation: u64,
    read_generation: u64,
    deliverables_generation: u64,
    loaded_config: Option<DeskConfig>,
    error_message: Option<String>,
    status_message: Option<String>,
    pub(crate) think_prompt: ComposerBuffer,
    studio_name: ComposerBuffer,
    studio_category: ComposerBuffer,
    recipe_title: ComposerBuffer,
    deliverable_title: ComposerBuffer,
    reviewer_name: ComposerBuffer,
    active_field: Option<StField>,
    cursor_blink: CursorBlink,
    field_bounds: [Option<Bounds<Pixels>>; 6],
    field_caret_x: [Option<Pixels>; 6],
    main_scroll: ScrollHandle,
    callbacks: StudiosThinkCallbacks,
    pub(crate) layout_probe: Option<ChildLayoutProbe>,
}

impl StudiosThinkPane {
    /// Creates a new [`StudiosThinkPane`] bound to the shared Tokio runtime.
    pub fn new(
        cx: &mut Context<Self>,
        runtime: Arc<Runtime>,
        callbacks: StudiosThinkCallbacks,
    ) -> Self {
        let mut studio_category = ComposerBuffer::new();
        studio_category.replace_text_in_range(None, "development");
        let mut reviewer_name = ComposerBuffer::new();
        reviewer_name.replace_text_in_range(None, "local-human");
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            runtime,
            client: None,
            active_tab: StudiosThinkTab::Think,
            session_mode: EverydaySessionMode::Ideation,
            lens: EverydayLensKind::FreeBrainstorm,
            studios: Vec::new(),
            selected_studio_id: None,
            deliverables: Vec::new(),
            recipes: Vec::new(),
            vault_items: Vec::new(),
            recent_sessions: Vec::new(),
            loading: false,
            busy: false,
            context_generation: 0,
            read_generation: 0,
            deliverables_generation: 0,
            loaded_config: None,
            error_message: None,
            status_message: None,
            think_prompt: ComposerBuffer::new(),
            studio_name: ComposerBuffer::new(),
            studio_category,
            recipe_title: ComposerBuffer::new(),
            deliverable_title: ComposerBuffer::new(),
            reviewer_name,
            active_field: None,
            cursor_blink: CursorBlink::default(),
            field_bounds: [None, None, None, None, None, None],
            field_caret_x: [None, None, None, None, None, None],
            main_scroll: ScrollHandle::new(),
            callbacks,
            layout_probe: None,
        }
    }

    fn probe_children(&self, tag: &'static str, el: gpui::Div) -> gpui::Div {
        probe_div_children(self.layout_probe.as_ref(), tag, el)
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            cx.notify();
        }
    }

    pub fn set_tab(&mut self, tab: StudiosThinkTab, cx: &mut Context<Self>) {
        if self.active_tab != tab {
            self.active_tab = tab;
            cx.notify();
        }
    }

    pub fn set_context(&mut self, client: Option<DeskClient>, cx: &mut Context<Self>) {
        let next_config = client.as_ref().map(|c| c.config().clone());
        let config_changed = self.loaded_config != next_config;
        if config_changed {
            self.context_generation = self.context_generation.wrapping_add(1);
            self.read_generation = self.read_generation.wrapping_add(1);
            self.deliverables_generation = self.deliverables_generation.wrapping_add(1);
            self.studios.clear();
            self.selected_studio_id = None;
            self.deliverables.clear();
            self.recipes.clear();
            self.vault_items.clear();
            self.error_message = None;
            self.status_message = None;
            self.loading = false;
            self.busy = false;
            self.loaded_config = next_config;
        }
        self.client = client;
        self.reload(cx);
        if config_changed && self.client.is_none() {
            cx.notify();
        }
    }

    /// Seeds fixture records for deterministic tests and measured layout verification.
    #[allow(dead_code)]
    pub fn seed_fixtures(
        &mut self,
        studios: Vec<StudioRecord>,
        deliverables: Vec<StudioDeliverableRecord>,
        recipes: Vec<StudioRecipeRecord>,
        vault_items: Vec<StudioDeliverableRecord>,
    ) {
        self.selected_studio_id = studios.first().map(|s| s.id.clone());
        self.studios = studios;
        self.deliverables = deliverables;
        self.recipes = recipes;
        self.vault_items = vault_items;
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            self.loading = false;
            return;
        };
        let req_config = client.config().clone();
        if self.loaded_config.as_ref() != Some(&req_config) {
            self.studios.clear();
            self.selected_studio_id = None;
            self.deliverables.clear();
            self.recipes.clear();
            self.vault_items.clear();
            self.error_message = None;
            self.status_message = None;
            self.loaded_config = Some(req_config.clone());
        }
        self.read_generation = self.read_generation.wrapping_add(1);
        self.deliverables_generation = self.deliverables_generation.wrapping_add(1);
        let req_gen = self.read_generation;
        let deliv_gen = self.deliverables_generation;
        let selected_sid = self.selected_studio_id.clone();
        self.loading = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let (studios, recipes, vault, delivs) = match selected_sid {
                Some(id) => {
                    let (studios, recipes, vault, deliv_res) = tokio::join!(
                        client.list_studios(),
                        client.list_studio_recipes(),
                        client.list_studio_vault(),
                        client.list_studio_deliverables(&id),
                    );
                    (studios, recipes, vault, Some((id, deliv_res)))
                }
                None => {
                    let ((studios, delivs), recipes, vault) = tokio::join!(
                        async {
                            let studios = client.list_studios().await;
                            let first_id = studios
                                .as_ref()
                                .ok()
                                .and_then(|list| list.first().map(|s| s.id.clone()));
                            let delivs = match first_id {
                                Some(id) => {
                                    let res = client.list_studio_deliverables(&id).await;
                                    Some((id, res))
                                }
                                None => None,
                            };
                            (studios, delivs)
                        },
                        client.list_studio_recipes(),
                        client.list_studio_vault(),
                    );
                    (studios, recipes, vault, delivs)
                }
            };
            let _ = tx.send((studios, recipes, vault, delivs)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((studios, recipes, vault, delivs)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.read_generation != req_gen
                        || pane.client.as_ref().map(DeskClient::config) != Some(&req_config)
                    {
                        return;
                    }
                    pane.loading = false;
                    match studios {
                        Ok(list) => {
                            if pane.selected_studio_id.is_none() {
                                pane.selected_studio_id = list.first().map(|s| s.id.clone());
                            }
                            pane.studios = list;
                        }
                        Err(err) => pane.error_message = Some(err.to_string()),
                    }
                    if let Ok(r) = recipes {
                        pane.recipes = r;
                    }
                    if let Ok(v) = vault {
                        pane.vault_items = v;
                    }
                    if pane.deliverables_generation == deliv_gen
                        && let Some((sid, Ok(d))) = delivs
                    {
                        pane.selected_studio_id = Some(sid);
                        pane.deliverables = d;
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn load_studio_deliverables(&mut self, studio_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            self.loading = false;
            return;
        };
        let req_config = client.config().clone();
        self.deliverables_generation = self.deliverables_generation.wrapping_add(1);
        let deliv_gen = self.deliverables_generation;
        self.error_message = None;
        let sid_for_req = studio_id.clone();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .list_studio_deliverables(&sid_for_req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.deliverables_generation != deliv_gen
                        || pane.client.as_ref().map(DeskClient::config) != Some(&req_config)
                        || pane.selected_studio_id.as_deref() != Some(studio_id.as_str())
                    {
                        return;
                    }
                    match res {
                        Ok(d) => pane.deliverables = d,
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn field_index(field: StField) -> usize {
        match field {
            StField::ThinkPrompt => 0,
            StField::StudioName => 1,
            StField::StudioCategory => 2,
            StField::RecipeTitle => 3,
            StField::DeliverableTitle => 4,
            StField::ReviewerName => 5,
        }
    }

    fn composer_for(&self, field: StField) -> &ComposerBuffer {
        match field {
            StField::ThinkPrompt => &self.think_prompt,
            StField::StudioName => &self.studio_name,
            StField::StudioCategory => &self.studio_category,
            StField::RecipeTitle => &self.recipe_title,
            StField::DeliverableTitle => &self.deliverable_title,
            StField::ReviewerName => &self.reviewer_name,
        }
    }

    fn composer_for_mut(&mut self, field: StField) -> &mut ComposerBuffer {
        match field {
            StField::ThinkPrompt => &mut self.think_prompt,
            StField::StudioName => &mut self.studio_name,
            StField::StudioCategory => &mut self.studio_category,
            StField::RecipeTitle => &mut self.recipe_title,
            StField::DeliverableTitle => &mut self.deliverable_title,
            StField::ReviewerName => &mut self.reviewer_name,
        }
    }

    fn focus_field(&mut self, field: StField, window: &mut Window, cx: &mut Context<Self>) {
        self.active_field = Some(field);
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    pub(crate) fn start_think(&mut self, cx: &mut Context<Self>) {
        let text = self.think_prompt.text().trim().to_string();
        if text.is_empty() {
            self.error_message = Some("탐색할 질문이나 주제를 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error_message = Some("Nara 서버에 연결되지 않았습니다.".to_string());
            cx.notify();
            return;
        };
        let req = StartThinkSessionRequest {
            session_mode: self.session_mode.as_wire().to_string(),
            lens: self.lens.as_wire().to_string(),
            text,
        };
        self.busy = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .start_think_session(&req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(
                            StartSessionOutcome::Started { session_id, .. }
                            | StartSessionOutcome::Queued { session_id, .. }
                            | StartSessionOutcome::Joined { session_id },
                        ) => {
                            set_composer(&mut pane.think_prompt, "");
                            pane.status_message = Some("생각 세션을 시작했습니다.".to_string());
                            (pane.callbacks.on_open_session)(session_id);
                        }
                        Ok(_) => {
                            pane.error_message = Some(
                                "세션을 시작하지 못했습니다. 쓰던 글은 그대로 있습니다. 다시 시도해 주세요."
                                    .to_string(),
                            );
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn create_studio(&mut self, cx: &mut Context<Self>) {
        let name = self.studio_name.text().trim().to_string();
        if name.is_empty() {
            self.error_message = Some("스튜디오 이름을 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let category = self.studio_category.text().trim().to_string();
        let payload = json!({
            "name": name,
            "category": if category.is_empty() { "custom" } else { category.as_str() },
        });
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .create_studio(&payload)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(created) => {
                            set_composer(&mut pane.studio_name, "");
                            pane.selected_studio_id = Some(created.id.clone());
                            pane.status_message =
                                Some(format!("스튜디오 생성됨: {}", created.name));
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

    fn create_deliverable(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.selected_studio_id.clone() else {
            self.error_message = Some("먼저 스튜디오를 선택하거나 만들어 주세요.".to_string());
            cx.notify();
            return;
        };
        let title = self.deliverable_title.text().trim().to_string();
        if title.is_empty() {
            self.error_message = Some("산출물 제목을 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let payload = json!({
            "title": title,
            "filename": title,
            "kind": "deliverable",
        });
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .create_studio_deliverable(&sid, &payload)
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
                            set_composer(&mut pane.deliverable_title, "");
                            pane.status_message = Some("산출물을 등록했습니다.".to_string());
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

    fn sign_off_deliverable(
        &mut self,
        studio_id: String,
        artifact_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let reviewer_raw = self.reviewer_name.text().trim().to_string();
        let reviewer = if reviewer_raw.is_empty() {
            "local-human".to_string()
        } else {
            reviewer_raw
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .sign_off_studio_deliverable(&studio_id, &artifact_id, &reviewer, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(d) => {
                            pane.status_message =
                                Some(format!("검수 서명 완료: {}", d.display_name()));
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

    fn create_recipe(&mut self, cx: &mut Context<Self>) {
        let title = self.recipe_title.text().trim().to_string();
        if title.is_empty() {
            self.error_message = Some("레시피 이름을 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let payload = json!({
            "name": title,
            "title": title,
            "category": "custom",
        });
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .create_studio_recipe(&payload)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(r) => {
                            set_composer(&mut pane.recipe_title, "");
                            pane.status_message =
                                Some(format!("레시피 생성됨: {}", r.display_title()));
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

    fn clone_recipe(&mut self, recipe_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .clone_studio_recipe(&recipe_id, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(cloned) => {
                            pane.status_message =
                                Some(format!("레시피 복제됨: {}", cloned.display_title()));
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
        if (ks.modifiers.platform || ks.modifiers.control)
            && ks.key.as_str() == "enter"
            && field == StField::ThinkPrompt
        {
            self.start_think(cx);
            cx.stop_propagation();
            return;
        }
        if ks.modifiers.platform || ks.modifiers.control {
            if ks.key.as_str() == "v"
                && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            {
                self.composer_for_mut(field)
                    .replace_text_in_range(None, &text);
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
            _ => {}
        }
    }

    fn render_input_box(
        &self,
        id: &'static str,
        field: StField,
        placeholder: &'static str,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let height_px = if field == StField::ThinkPrompt {
            88.0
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
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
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
            .child(StFieldHook {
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
            .gap(px(space::S1U))
            .p(px(space::S0_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line));

        for (ix, tab) in StudiosThinkTab::ALL.into_iter().enumerate() {
            let active = self.active_tab == tab;
            tabs = tabs.child(
                div()
                    .id(("st-tab", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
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

        self.probe_children(
            "st-top-bar",
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S4U))
                .py(px(space::S2_5U))
                .bg(rgb(palette.surface_card))
                .border_b_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    self.probe_children(
                        "st-top-left",
                        div()
                            .min_w(px(dim::legacy::D180))
                            .max_w_full()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2_5U))
                            .child(render_row_title_semibold(palette).child("스튜디오 · 생각"))
                            .child(self.probe_children("st-tabs", tabs)),
                    ),
                )
                .child(
                    div()
                        .id("st-refresh-btn")
                        .px(px(space::legacy::PX9))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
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

    fn render_think_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut mode_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1U))
            .p(px(space::legacy::PX3))
            .rounded(px(radius::PILL))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line));
        for (ix, mode) in EverydaySessionMode::ALL.into_iter().enumerate() {
            let active = self.session_mode == mode;
            mode_bar = mode_bar.child(
                div()
                    .id(("st-think-mode", ix))
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::legacy::PX4_5))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.surface_card)
                    } else {
                        rgb(palette.s2)
                    })
                    .text_size(px(type_scale::XS2))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if active { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.session_mode = mode;
                        cx.notify();
                    }))
                    .child(mode.label_ko()),
            );
        }

        let mut lens_row = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
        for (ix, lens) in EverydayLensKind::ALL.into_iter().enumerate() {
            let active = self.lens == lens;
            lens_row = lens_row.child(
                div()
                    .id(("st-think-lens", ix))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::legacy::PX11))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.surface_card)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX5))
                    .text_size(px(type_scale::XS2))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if active { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lens = lens;
                        cx.notify();
                    }))
                    .child(icon_svg(
                        IconName::Sparkles,
                        12.0,
                        Hsla::from(rgb(if active { palette.fg } else { palette.fg4 })),
                    ))
                    .child(lens.label_ko()),
            );
        }

        let (cta_bg, cta_fg) = primary_action_style(
            palette,
            !self.busy && !self.think_prompt.text().trim().is_empty(),
        );

        div()
            .w_full()
            .max_w(px(dim::legacy::D760))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_wrap_row_between_fit()
                    .child(self.probe_children("st-think-modes", mode_bar))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX3))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .child("저장소 없이 바로 시작"),
                    ),
            )
            .child(self.probe_children("st-think-lenses", lens_row))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(self.lens.description_ko()),
            )
            .child(
                div()
                    .w_full()
                    .p(px(space::S3_5U))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_strong))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2_5U))
                    .child(self.render_input_box(
                        "st-think-prompt-box",
                        StField::ThinkPrompt,
                        "고민 중인 주제, 비교할 선택지, 또는 기획 초안을 입력하세요...",
                        window,
                        palette,
                        cx,
                    ))
                    .child(
                        render_wrap_row_between()
                            .child(
                                div()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg4))
                                    .child(format!(
                                        "모드: {} · 렌즈: {}",
                                        self.session_mode.label_ko(),
                                        self.lens.label_ko()
                                    )),
                            )
                            .child(
                                div()
                                    .id("st-think-start-btn")
                                    .px(px(space::S3_5U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::MD))
                                    .bg(cta_bg)
                                    .text_color(cta_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| this.start_think(cx)))
                                    .child("세션 시작 →"),
                            ),
                    ),
            )
            .children(self.render_recent_sessions(palette, cx))
    }

    fn render_studios_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);
        let mut col = div().w_full().flex().flex_col().gap(px(space::S3U)).child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("새 스튜디오 만들기"),
                )
                .child(
                    render_wrap_row()
                        .child(div().min_w(px(dim::legacy::D180)).flex_1().child(
                            self.render_input_box(
                                "st-studio-name",
                                StField::StudioName,
                                "스튜디오 이름",
                                window,
                                palette,
                                cx,
                            ),
                        ))
                        .child(
                            div()
                                .min_w(px(dim::legacy::D120))
                                .w(px(dim::legacy::D160))
                                .child(self.render_input_box(
                                    "st-studio-cat",
                                    StField::StudioCategory,
                                    "카테고리 (development 등)",
                                    window,
                                    palette,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .id("st-create-studio-btn")
                                .px(px(space::S3U))
                                .py(px(space::legacy::PX7))
                                .rounded(px(radius::MD))
                                .bg(cta_bg)
                                .text_color(cta_fg)
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.create_studio(cx)))
                                .child("+ 스튜디오 생성"),
                        ),
                ),
        );

        if self.studios.is_empty() {
            return col
                .child(render_empty_state_card(palette).child("생성된 스튜디오가 없습니다."));
        }

        for (ix, studio) in self.studios.iter().enumerate() {
            let selected = self.selected_studio_id.as_deref() == Some(studio.id.as_str());
            let sid = studio.id.clone();
            col = col.child(
                div()
                    .id(("st-studio-card", ix))
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(if selected {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.surface_card)
                    })
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_studio_id = Some(sid.clone());
                        this.deliverables = this
                            .studios
                            .iter()
                            .find(|s| s.id == sid)
                            .map(|s| s.deliverables.clone())
                            .unwrap_or_default();
                        this.load_studio_deliverables(sid.clone(), cx);
                    }))
                    .child(
                        render_fill_column_compact()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(studio.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!(
                                        "{} · 세션 {}개 · 산출물 {}개",
                                        studio.category.as_deref().unwrap_or("custom"),
                                        studio.sessions.len(),
                                        studio.deliverables.len()
                                    )),
                            ),
                    ),
            );
        }

        if let Some(sid) = self.selected_studio_id.as_ref() {
            col = col.child(
                div()
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(palette.active_border())
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("선택 스튜디오 산출물 ({sid})")),
                    )
                    .child(
                        render_wrap_row()
                            .child(div().min_w(px(dim::legacy::D180)).flex_1().child(
                                self.render_input_box(
                                    "st-deliv-title",
                                    StField::DeliverableTitle,
                                    "새 산출물 이름 또는 파일명",
                                    window,
                                    palette,
                                    cx,
                                ),
                            ))
                            .child(
                                div()
                                    .min_w(px(dim::legacy::D120))
                                    .w(px(dim::legacy::D150))
                                    .child(self.render_input_box(
                                        "st-reviewer",
                                        StField::ReviewerName,
                                        "검수자 이름",
                                        window,
                                        palette,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .id("st-add-deliv-btn")
                                    .px(px(space::legacy::PX11))
                                    .py(px(space::legacy::PX7))
                                    .rounded(px(radius::MD))
                                    .bg(cta_bg)
                                    .text_color(cta_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.create_deliverable(cx);
                                    }))
                                    .child("+ 산출물 등록"),
                            ),
                    ),
            );

            for (ix, deliv) in self.deliverables.iter().enumerate() {
                let (badge_label, tone) =
                    deliverable_verification_badge(&deliv.verification_status);
                let signed = deliv.verification_status == "signed_off";
                let d_sid = if deliv.studio_id.is_empty() {
                    sid.clone()
                } else {
                    deliv.studio_id.clone()
                };
                let d_aid = deliv.resolved_id().to_string();

                col = col.child(
                    div()
                        .id(("st-deliv-row", ix))
                        .w_full()
                        .p(px(space::legacy::PX11))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(rgba(palette.border_subtle))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(status_pill(palette, "•", badge_label, tone).flex_shrink_0())
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(type_scale::UI))
                                        .text_color(rgb(palette.fg))
                                        .child(deliv.display_name().to_string()),
                                ),
                        )
                        .when(!signed, |d| {
                            d.child(
                                div()
                                    .id(("st-signoff-btn", ix))
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX4_5))
                                    .rounded(px(radius::SM))
                                    .bg(palette.tint_bg(palette.done))
                                    .border_1()
                                    .border_color(palette.tint_border(palette.done))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.done))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.sign_off_deliverable(d_sid.clone(), d_aid.clone(), cx);
                                    }))
                                    .child("사람 확인 서명"),
                            )
                        }),
                );
            }
        }

        col
    }

    fn render_recipes_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);
        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(div().min_w(px(dim::legacy::D200)).flex_1().child(
                        self.render_input_box(
                            "st-recipe-title",
                            StField::RecipeTitle,
                            "새 스튜디오 레시피 제목",
                            window,
                            palette,
                            cx,
                        ),
                    ))
                    .child(
                        div()
                            .id("st-recipe-create-btn")
                            .px(px(space::S3U))
                            .py(px(space::legacy::PX7))
                            .rounded(px(radius::MD))
                            .bg(cta_bg)
                            .text_color(cta_fg)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.create_recipe(cx)))
                            .child("+ 레시피 저장"),
                    ),
            );

        if self.recipes.is_empty() {
            return col.child(render_empty_state_card(palette).child("등록된 레시피가 없습니다."));
        }

        for (ix, recipe) in self.recipes.iter().enumerate() {
            let rid = recipe.recipe_id.clone();
            col = col.child(
                div()
                    .id(("st-recipe-row", ix))
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        render_fill_column_compact()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(recipe.display_title().to_string()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!(
                                        "{} · {}",
                                        recipe.category.as_deref().unwrap_or("custom"),
                                        recipe.recipe_id
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id(("st-recipe-clone", ix))
                            .px(px(space::S2_5U))
                            .py(px(space::legacy::PX4_5))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.clone_recipe(rid.clone(), cx);
                            }))
                            .child("복제"),
                    ),
            );
        }
        col
    }

    fn render_vault_tab(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(format!("결과물 보관함 ({})", self.vault_items.len())),
            );

        if self.vault_items.is_empty() {
            return col.child(render_empty_state_card(palette).child("보관된 결과물이 없습니다."));
        }

        for (ix, item) in self.vault_items.iter().enumerate() {
            let (badge_label, tone) = deliverable_verification_badge(&item.verification_status);
            let signed = item.verification_status == "signed_off";
            let sid = item.studio_id.clone();
            let aid = item.resolved_id().to_string();

            col = col.child(
                div()
                    .id(("st-vault-row", ix))
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(status_pill(palette, "•", badge_label, tone).flex_shrink_0())
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::UI))
                                    .text_color(rgb(palette.fg))
                                    .child(item.display_name().to_string()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg4))
                                    .child(format!("studio:{}", item.studio_id)),
                            ),
                    )
                    .when(!signed && !sid.is_empty(), |d| {
                        d.child(
                            div()
                                .id(("st-vault-signoff", ix))
                                .px(px(space::S2_5U))
                                .py(px(space::legacy::PX4_5))
                                .rounded(px(radius::SM))
                                .bg(palette.tint_bg(palette.done))
                                .border_1()
                                .border_color(palette.tint_border(palette.done))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.done))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.sign_off_deliverable(sid.clone(), aid.clone(), cx);
                                }))
                                .child("서명 완료"),
                        )
                    }),
            );
        }
        col
    }
}

impl Focusable for StudiosThinkPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for StudiosThinkPane {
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
        self.composer_for_mut(field)
            .replace_text_in_range(range_utf16, &text.replace('\n', " "));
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
            &new_text.replace('\n', " "),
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
        let x = self.field_caret_x[ix].unwrap_or_else(|| base.left() + px(space::S1U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S1U)),
            size(px(space::S3U), px(space::S5U)),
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

impl Render for StudiosThinkPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let body_content = match self.active_tab {
            StudiosThinkTab::Think => self.render_think_tab(window, palette, cx),
            StudiosThinkTab::Studios => self.render_studios_tab(window, palette, cx),
            StudiosThinkTab::Recipes => self.render_recipes_tab(window, palette, cx),
            StudiosThinkTab::Vault => self.render_vault_tab(palette, cx),
        };

        let padded = div()
            .w_full()
            .max_w(px(dim::legacy::D960))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(body_content);

        let mut root = div()
            .id("studios-think-pane")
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
                    .px(px(space::S4U))
                    .py(px(space::S2U))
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
                    .px(px(space::S4U))
                    .py(px(space::S2U))
                    .bg(palette.tint_bg(palette.done))
                    .border_b_1()
                    .border_color(palette.tint_border(palette.done))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.done))
                    .child(msg.clone()),
            );
        }

        root.child(
            render_fill_column().child(render_centered_block_scroll_viewport(
                "studios-think-scroll",
                &self.main_scroll,
                16.0,
                16.0,
                16.0,
                padded,
            )),
        )
    }
}

struct StFieldHook {
    pane: Entity<StudiosThinkPane>,
    field: StField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
}

impl IntoElement for StFieldHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for StFieldHook {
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
        style.size.height = px(space::S6U).into();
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
        let display: SharedString = if self.text.is_empty() {
            self.placeholder.into()
        } else {
            self.text.replace('\n', " ").into()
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
                        thickness: px(border::THICK),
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
            .shape_line(display, px(type_scale::UI), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + shaped.x_for_index(cursor_utf8);
        let ix = StudiosThinkPane::field_index(self.field);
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
                let origin = gpui::point(bounds.left(), bounds.top() + px(space::S0_5U));
                let _ = line.paint(origin, px(type_scale::LH_UI), window, cx);
                if self.caret_visible {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(line.len())
                    };
                    let caret_x = bounds.left() + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(caret_x, bounds.top() + px(space::S0_5U)),
                            size(px(space::legacy::PX1_5), px(space::legacy::PX18)),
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
    fn everyday_lenses_and_modes_map_to_canonical_wire_values() {
        assert_eq!(EverydaySessionMode::Ideation.as_wire(), "ideation");
        assert_eq!(EverydaySessionMode::General.as_wire(), "general");
        assert_eq!(EverydaySessionMode::Doc.as_wire(), "doc");
        assert_eq!(EverydayLensKind::Decision2x2.as_wire(), "decision_2x2");
        assert_eq!(EverydayLensKind::ALL.len(), 5);
    }

    #[test]
    fn deliverable_verification_badges_cover_sign_off_states() {
        assert_eq!(
            deliverable_verification_badge("signed_off").1,
            StatusTone::Done
        );
        assert_eq!(
            deliverable_verification_badge("pending").1,
            StatusTone::Idle
        );
    }
}
