use std::ops::Range;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::CreateBotRequest;
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::bot_import_views::{
    AddBotImportHandlers, AddBotTab, GalleryImportState, ImportInputMode, render_gallery_tab,
    render_import_tab,
};
use crate::composer::{ComposerBuffer, CursorBlink};
use crate::theme::{
    ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius,
    top_highlight_hairline,
};

actions!(desk_add_bot, [AddBotPaste]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotQuickPreset {
    pub slug_base: &'static str,
    pub display_name: &'static str,
    pub role: &'static str,
}

pub const BOT_QUICK_PRESETS: [BotQuickPreset; 7] = [
    BotQuickPreset {
        slug_base: "coding-lead",
        display_name: "코딩 조정 봇",
        role: "등록된 저장소를 점검하고 수정 계획과 작업 맡기기를 돕습니다.",
    },
    BotQuickPreset {
        slug_base: "research-brief",
        display_name: "리서치 브리프 봇",
        role: "주제별 자료를 조사하고 출처가 분명한 핵심 브리프를 정리합니다.",
    },
    BotQuickPreset {
        slug_base: "email-inbox",
        display_name: "이메일·인박스 봇",
        role: "받은 메일과 메시지를 분류하고 답장 초안을 준비합니다.",
    },
    BotQuickPreset {
        slug_base: "incident-ops",
        display_name: "장애 대응 봇",
        role: "로그와 알림을 요약해 장애 원인과 즉시 대응 체크리스트를 정리합니다.",
    },
    BotQuickPreset {
        slug_base: "content-studio",
        display_name: "콘텐츠 스튜디오 봇",
        role: "문서·공지·릴리즈 노트 초안을 일관된 어조로 작성하고 다듬습니다.",
    },
    BotQuickPreset {
        slug_base: "data-audit",
        display_name: "데이터 정합 봇",
        role: "표·지표·데이터 정합성을 점검하고 이상 항목을 보고합니다.",
    },
    BotQuickPreset {
        slug_base: "routine-doctor",
        display_name: "자동 점검 봇",
        role: "모델 호출 없이 주기 점검과 상태 확인을 수행합니다.",
    },
];

pub const DEFAULT_BOT_ROLE: &str = "사용자의 요청을 정리하고 안전하게 처리하는 업무 도우미입니다.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddBotField {
    #[default]
    Name,
    Role,
    TemplateSearch,
    ImportUrl,
    ImportSha256,
    ImportBundleText,
}

impl AddBotField {
    const fn index(self) -> usize {
        match self {
            Self::Name => 0,
            Self::Role => 1,
            Self::TemplateSearch => 2,
            Self::ImportUrl => 3,
            Self::ImportSha256 => 4,
            Self::ImportBundleText => 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ApprovalTier {
    #[default]
    AskEveryTime,
    RiskOnly,
    RunImmediately,
}

impl ApprovalTier {
    pub const ALL: [Self; 3] = [Self::AskEveryTime, Self::RiskOnly, Self::RunImmediately];

    pub fn label(self) -> &'static str {
        match self {
            Self::AskEveryTime => "매번 확인",
            Self::RiskOnly => "위험할 때만 확인",
            Self::RunImmediately => "바로 실행",
        }
    }

    pub fn autonomy_level(self) -> u8 {
        match self {
            Self::AskEveryTime => 0,
            Self::RiskOnly => 1,
            Self::RunImmediately => 2,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AddBotModalState {
    pub active_tab: AddBotTab,
    pub import_state: GalleryImportState,
    pub name_composer: ComposerBuffer,
    pub role_composer: ComposerBuffer,
    pub active_field: AddBotField,
    pub selected_preset: Option<usize>,
    pub approval_tier: ApprovalTier,
    pub submitting: bool,
    pub error_message: Option<String>,
}

impl AddBotModalState {
    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            AddBotField::Name => &self.name_composer,
            AddBotField::Role => &self.role_composer,
            AddBotField::TemplateSearch => &self.import_state.search_composer,
            AddBotField::ImportUrl => &self.import_state.url_composer,
            AddBotField::ImportSha256 => &self.import_state.sha256_composer,
            AddBotField::ImportBundleText => &self.import_state.bundle_composer,
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            AddBotField::Name => &mut self.name_composer,
            AddBotField::Role => &mut self.role_composer,
            AddBotField::TemplateSearch => &mut self.import_state.search_composer,
            AddBotField::ImportUrl => &mut self.import_state.url_composer,
            AddBotField::ImportSha256 => &mut self.import_state.sha256_composer,
            AddBotField::ImportBundleText => &mut self.import_state.bundle_composer,
        }
    }

    pub fn apply_preset(&mut self, idx: usize) {
        let Some(preset) = BOT_QUICK_PRESETS.get(idx) else {
            return;
        };
        self.selected_preset = Some(idx);
        self.name_composer.clear();
        self.name_composer
            .replace_text_in_range(None, preset.display_name);
        self.role_composer.clear();
        self.role_composer.replace_text_in_range(None, preset.role);
        self.error_message = None;
    }

    pub fn reset(&mut self) {
        self.active_tab = AddBotTab::Gallery;
        self.import_state.reset();
        self.name_composer.clear();
        self.role_composer.clear();
        self.active_field = AddBotField::TemplateSearch;
        self.selected_preset = None;
        self.approval_tier = ApprovalTier::AskEveryTime;
        self.submitting = false;
        self.error_message = None;
    }

    pub fn build_request(&mut self) -> Result<CreateBotRequest, String> {
        self.name_composer.unmark_text();
        self.role_composer.unmark_text();
        let display_name = self.name_composer.text().trim().to_string();
        if display_name.is_empty() {
            return Err("봇 이름을 입력해 주세요.".to_string());
        }
        let role_raw = self.role_composer.text().trim();
        let role = if role_raw.is_empty() {
            DEFAULT_BOT_ROLE.to_string()
        } else {
            role_raw.to_string()
        };
        let preset_base = self
            .selected_preset
            .and_then(|idx| BOT_QUICK_PRESETS.get(idx))
            .map(|p| p.slug_base);
        let slug = generate_bot_slug(&display_name, preset_base, current_epoch_millis());
        Ok(CreateBotRequest {
            slug,
            display_name,
            kind: "specialist".to_string(),
            role,
            autonomy_level: self.approval_tier.autonomy_level(),
            instructions_md: None,
            origin_template_id: None,
        })
    }
}

fn current_epoch_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn generate_bot_slug(display_name: &str, preset_base: Option<&str>, nonce: u128) -> String {
    let raw_base = preset_base
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| slugify_ascii(display_name));
    let clean_base = slugify_ascii(&raw_base);
    let prefix = if clean_base.is_empty() {
        "bot".to_string()
    } else {
        clean_base
    };
    let suffix = format!("{:04x}", (nonce & 0xFFFF) as u16);
    let max_prefix = 30usize.saturating_sub(suffix.len() + 1);
    let truncated: String = prefix
        .chars()
        .take(max_prefix)
        .collect::<String>()
        .trim_end_matches('-')
        .to_string();
    let final_prefix = if truncated.is_empty() {
        "bot".to_string()
    } else {
        truncated
    };
    format!("{final_prefix}-{suffix}")
}

fn slugify_ascii(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

pub type SubmitBotHandler = Arc<dyn Fn(CreateBotRequest) + Send + Sync>;
pub type CloseAddBotHandler = Arc<dyn Fn() + Send + Sync>;

pub struct AddBotModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: AddBotModalState,
    cursor_blink: CursorBlink,
    field_bounds: [Option<Bounds<Pixels>>; 6],
    field_caret_x: [Option<Pixels>; 6],
    on_submit: SubmitBotHandler,
    on_close: CloseAddBotHandler,
    import_handlers: AddBotImportHandlers,
}

impl AddBotModal {
    pub fn new(
        cx: &mut Context<Self>,
        on_submit: SubmitBotHandler,
        on_close: CloseAddBotHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: AddBotModalState::default(),
            cursor_blink: CursorBlink::default(),
            field_bounds: [None; 6],
            field_caret_x: [None; 6],
            on_submit,
            on_close,
            import_handlers: AddBotImportHandlers::default(),
        }
    }

    pub fn set_import_handlers(&mut self, handlers: AddBotImportHandlers) {
        self.import_handlers = handlers;
    }

    pub(crate) fn update_field_bounds(
        &mut self,
        field: AddBotField,
        bounds: Bounds<Pixels>,
        caret_x: Pixels,
    ) {
        let idx = field.index();
        self.field_bounds[idx] = Some(bounds);
        self.field_caret_x[idx] = Some(caret_x);
    }

    pub(crate) fn trigger_load_templates(&mut self, cx: &mut Context<Self>) {
        self.state.import_state.loading_templates = true;
        self.state.import_state.error_message = None;
        if let Some(cb) = &self.import_handlers.on_load_templates {
            cb();
        }
        cx.notify();
    }

    pub(crate) fn trigger_template_preview(
        &mut self,
        template_id: String,
        pack_version: u32,
        cx: &mut Context<Self>,
    ) {
        self.state.import_state.selected_template_id = Some(template_id.clone());
        self.state.import_state.preview_loading = true;
        self.state.import_state.error_message = None;
        if let Some(cb) = &self.import_handlers.on_preview_template {
            cb(template_id, pack_version);
        }
        cx.notify();
    }

    pub(crate) fn trigger_import_preview(
        &mut self,
        selected_agent_slug: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.state.active_composer_mut().unmark_text();
        let slug = selected_agent_slug.or_else(|| self.state.import_state.selected_agent_slug.clone());
        self.state.import_state.selected_agent_slug = slug.clone();
        self.state.import_state.preview_loading = true;
        self.state.import_state.error_message = None;
        match self.state.import_state.import_mode {
            ImportInputMode::Link => {
                let url = self.state.import_state.url_composer.text().trim().to_string();
                if url.is_empty() {
                    self.state.import_state.preview_loading = false;
                    self.state.import_state.error_message =
                        Some("가져올 링크 URL을 입력해 주세요.".to_string());
                    cx.notify();
                    return;
                }
                let sha = self
                    .state
                    .import_state
                    .sha256_composer
                    .text()
                    .trim()
                    .to_string();
                let expected = if sha.is_empty() { None } else { Some(sha) };
                if let Some(cb) = &self.import_handlers.on_preview_link {
                    cb(url, expected, slug);
                }
            }
            ImportInputMode::PasteBundle => {
                let raw = self.state.import_state.bundle_composer.text().to_string();
                if raw.trim().is_empty() {
                    self.state.import_state.preview_loading = false;
                    self.state.import_state.error_message =
                        Some("YAML 또는 BOT.md 본문을 붙여넣어 주세요.".to_string());
                    cx.notify();
                    return;
                }
                if let Some(cb) = &self.import_handlers.on_preview_bundle {
                    cb(raw, None, slug);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn trigger_import_commit(&mut self, cx: &mut Context<Self>) {
        if !self.state.import_state.can_approve() {
            return;
        }
        let Some(outcome) = &self.state.import_state.active_preview else {
            return;
        };
        let preview = outcome.install_preview.clone();
        let files = outcome.files.clone();
        let policy_epoch = outcome.policy_epoch;
        self.state.import_state.committing = true;
        self.state.import_state.error_message = None;
        if let Some(cb) = &self.import_handlers.on_commit_import {
            cb(preview, files, policy_epoch);
        }
        cx.notify();
    }

    pub(crate) fn switch_tab(
        &mut self,
        tab: AddBotTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.active_tab == tab {
            return;
        }
        self.state.active_composer_mut().unmark_text();
        self.state.active_tab = tab;
        self.state.error_message = None;
        self.state.import_state.error_message = None;
        self.state.active_field = match tab {
            AddBotTab::Gallery => AddBotField::TemplateSearch,
            AddBotTab::Import => match self.state.import_state.import_mode {
                ImportInputMode::Link => AddBotField::ImportUrl,
                ImportInputMode::PasteBundle => AddBotField::ImportBundleText,
            },
            AddBotTab::Create => AddBotField::Name,
        };
        if tab == AddBotTab::Gallery
            && self.state.import_state.templates.is_empty()
            && !self.state.import_state.loading_templates
        {
            self.trigger_load_templates(cx);
        }
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub(crate) fn render_input_box(
        &self,
        field: AddBotField,
        placeholder: &'static str,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let composer = match field {
            AddBotField::Name => &self.state.name_composer,
            AddBotField::Role => &self.state.role_composer,
            AddBotField::TemplateSearch => &self.state.import_state.search_composer,
            AddBotField::ImportUrl => &self.state.import_state.url_composer,
            AddBotField::ImportSha256 => &self.state.import_state.sha256_composer,
            AddBotField::ImportBundleText => &self.state.import_state.bundle_composer,
        };
        let is_active = self.state.active_field == field;
        div()
            .id(gpui::SharedString::from(format!("add-bot-field-{field:?}")))
            .w_full()
            .flex_shrink_0()
            .rounded_xl()
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(if is_active && is_focused {
                palette.active_border()
            } else {
                rgba(palette.line2)
            })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.switch_field(field, window, cx);
                }),
            )
            .child(BotFieldInputHook {
                modal: cx.entity().clone(),
                field,
                palette,
                placeholder,
                text: composer.text().to_string(),
                selected: composer.selected_range(),
                marked: composer.marked_range(),
                is_active,
                modal_focused: caret_visible,
            })
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        match self.state.build_request() {
            Ok(req) => {
                self.state.submitting = true;
                self.state.error_message = None;
                (self.on_submit)(req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    pub(crate) fn switch_field(
        &mut self,
        target: AddBotField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.active_field != target {
            self.state.active_composer_mut().unmark_text();
            self.state.active_field = target;
        }
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().unmark_text();
                (self.on_close)();
                cx.stop_propagation();
                cx.notify();
            }
            "tab" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().unmark_text();
                self.state.active_field = match self.state.active_tab {
                    AddBotTab::Create => match self.state.active_field {
                        AddBotField::Name => AddBotField::Role,
                        _ => AddBotField::Name,
                    },
                    AddBotTab::Import => match self.state.import_state.import_mode {
                        ImportInputMode::Link => match self.state.active_field {
                            AddBotField::ImportUrl => AddBotField::ImportSha256,
                            _ => AddBotField::ImportUrl,
                        },
                        ImportInputMode::PasteBundle => AddBotField::ImportBundleText,
                    },
                    AddBotTab::Gallery => AddBotField::TemplateSearch,
                };
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                match self.state.active_tab {
                    AddBotTab::Create => self.submit(cx),
                    AddBotTab::Import => self.trigger_import_preview(None, cx),
                    AddBotTab::Gallery => {}
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().backspace() {
                    if self.state.active_field == AddBotField::Name {
                        self.state.selected_preset = None;
                    }
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().delete() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_home();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &AddBotPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let single_line = text.replace(['\r', '\n'], " ");
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &single_line);
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for AddBotModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for AddBotModal {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.state
            .active_composer_mut()
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.state.active_composer().selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.state.active_composer().marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.active_composer_mut().unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state
            .active_composer_mut()
            .replace_text_in_range(range_utf16, text);
        self.state.error_message = None;
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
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
        self.state
            .active_composer_mut()
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        self.state.error_message = None;
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let idx = self.state.active_field.index();
        let (bounds, caret_x) = (self.field_bounds[idx], self.field_caret_x[idx]);
        let base = bounds.unwrap_or(element_bounds);
        let x = caret_x.unwrap_or_else(|| base.left() + px(12.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(10.0)),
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

pub(crate) struct BotFieldInputHook {
    pub modal: Entity<AddBotModal>,
    pub field: AddBotField,
    pub palette: &'static ThemePalette,
    pub placeholder: &'static str,
    pub text: String,
    pub selected: Range<usize>,
    pub marked: Option<Range<usize>>,
    pub is_active: bool,
    pub modal_focused: bool,
}

impl IntoElement for BotFieldInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for BotFieldInputHook {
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
        style.size.height = px(40.0).into();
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
        let single_line = self.text.replace('\n', " ");
        let display: SharedString = if single_line.is_empty() {
            self.placeholder.into()
        } else {
            single_line.clone().into()
        };
        let color = if single_line.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = marked.start.min(display.len());
            let m_end = marked.end.min(display.len());
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                r.push(TextRun {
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
                r.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let shaped = window
            .text_system()
            .shape_line(display, px(13.0), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(12.0) + shaped.x_for_index(cursor_utf8);
        let field = self.field;
        self.modal.update(cx, |m, _| {
            m.update_field_bounds(field, bounds, caret_x);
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
        if self.is_active {
            let focus_handle = self.modal.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.modal.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            let origin = gpui::point(bounds.left() + px(12.0), bounds.top() + px(10.0));
            let _ = line.paint(origin, px(20.0), window, cx);
            if self.is_active && self.modal_focused {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(self.text.len())
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(gpui::point(cx_pos, origin.y), size(px(2.0), px(18.0))),
                    rgb(self.palette.term_cursor),
                ));
            }
        }
    }
}

impl Render for AddBotModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let active_tab = self.state.active_tab;
        let submitting = match active_tab {
            AddBotTab::Create => self.state.submitting,
            AddBotTab::Gallery | AddBotTab::Import => self.state.import_state.committing,
        };
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !submitting && window.is_window_active(),
            cx,
        );
        let palette = ThemePalette::for_mode(self.theme_mode);
        let can_submit = match active_tab {
            AddBotTab::Create => !submitting && !self.state.name_composer.text().trim().is_empty(),
            AddBotTab::Gallery | AddBotTab::Import => self.state.import_state.can_approve(),
        };
        let on_close_header = self.on_close.clone();
        let on_close_footer = self.on_close.clone();
        let (action_bg, action_fg) = primary_action_style(palette, can_submit);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut tab_bar = div()
            .flex()
            .items_center()
            .gap_1p5()
            .p_1()
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line));
        for tab in AddBotTab::ALL {
            let is_tab_active = active_tab == tab;
            tab_bar = tab_bar.child(
                div()
                    .id(gpui::SharedString::from(format!("add-bot-tab-{tab:?}")))
                    .flex_1()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(radius::SM))
                    .bg(if is_tab_active {
                        rgb(palette.s2)
                    } else {
                        rgba(0x0000_0000)
                    })
                    .border_1()
                    .border_color(if is_tab_active {
                        rgba(palette.line2)
                    } else {
                        rgba(0x0000_0000)
                    })
                    .text_xs()
                    .font_weight(if is_tab_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if is_tab_active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.switch_tab(tab, window, cx);
                    }))
                    .child(tab.label()),
            );
        }

        let mut card = div()
            .id("add-bot-modal")
            .relative()
            .overflow_hidden()
            .key_context("AddBotModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w(px(680.0))
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(top_highlight_hairline(palette, true))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("새 봇 추가"),
                    )
                    .child(
                        div()
                            .id("add-bot-close")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_xs()
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_close_header())
                            .child("✕"),
                    ),
            )
            .child(tab_bar);

        match active_tab {
            AddBotTab::Gallery => {
                card = card.child(render_gallery_tab(
                    self,
                    palette,
                    is_focused,
                    caret_visible,
                    cx,
                ));
            }
            AddBotTab::Import => {
                card = card.child(render_import_tab(
                    self,
                    palette,
                    is_focused,
                    caret_visible,
                    cx,
                ));
            }
            AddBotTab::Create => {
                let mut presets_row = div().w_full().flex_shrink_0().flex().flex_wrap().gap_1p5();
                for (idx, preset) in BOT_QUICK_PRESETS.iter().enumerate() {
                    let active = self.state.selected_preset == Some(idx);
                    presets_row = presets_row.child(
                        div()
                            .id(("add-bot-preset", idx))
                            .flex_shrink_0()
                            .px_2p5()
                            .py_1()
                            .rounded(px(radius::PILL))
                            .bg(if active {
                                rgb(palette.s3)
                            } else {
                                rgb(palette.s2)
                            })
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(if active {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg2)
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.state.apply_preset(idx);
                                this.focus_handle.focus(window);
                                cx.notify();
                            }))
                            .child(preset.display_name),
                    );
                }

                let mut tier_row = div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .p_1()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line));
                for (idx, tier) in ApprovalTier::ALL.iter().enumerate() {
                    let active = self.state.approval_tier == *tier;
                    let chosen = *tier;
                    tier_row = tier_row.child(
                        div()
                            .id(("add-bot-tier", idx))
                            .flex_1()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(radius::SM))
                            .bg(if active {
                                rgb(palette.s2)
                            } else {
                                rgba(0x0000_0000)
                            })
                            .border_1()
                            .border_color(if active {
                                rgba(palette.line2)
                            } else {
                                rgba(0x0000_0000)
                            })
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if active {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg3)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.approval_tier = chosen;
                                cx.notify();
                            }))
                            .child(tier.label()),
                    );
                }

                card = card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg3))
                                    .child("빠른 역할 프리셋"),
                            )
                            .child(presets_row),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("봇 이름"),
                            )
                            .child(self.render_input_box(
                                AddBotField::Name,
                                "예: 리서치 브리프 봇",
                                palette,
                                is_focused,
                                caret_visible,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("역할 설명 (선택)"),
                            )
                            .child(self.render_input_box(
                                AddBotField::Role,
                                "예: 받은 자료를 요약하고 핵심 할 일을 정리합니다.",
                                palette,
                                is_focused,
                                caret_visible,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("확인 기준"),
                            )
                            .child(tier_row),
                    );
            }
        }

        let active_err = match active_tab {
            AddBotTab::Create => self.state.error_message.as_ref(),
            AddBotTab::Gallery | AddBotTab::Import => self.state.import_state.error_message.as_ref(),
        };
        if let Some(err) = active_err {
            card = card.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        let footer_hint = match active_tab {
            AddBotTab::Create => "Tab 칸 이동 · Enter 봇 추가 · Esc 닫기",
            AddBotTab::Import => "안전 미리보기 후 차단 항목이 없을 때만 승인할 수 있습니다",
            AddBotTab::Gallery => "카드를 선택하면 읽기 전용 안전 요약이 표시됩니다 · Esc 닫기",
        };
        let submit_label = match active_tab {
            AddBotTab::Create => {
                if submitting {
                    "추가 중…"
                } else {
                    "봇 추가"
                }
            }
            AddBotTab::Gallery | AddBotTab::Import => {
                if submitting {
                    "설치 중…"
                } else {
                    "승인"
                }
            }
        };

        card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pt_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.fg4))
                        .child(footer_hint),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("add-bot-cancel")
                                .px_3()
                                .py_1p5()
                                .rounded_lg()
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_xs()
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .on_click(move |_, _, _| on_close_footer())
                                .child("취소"),
                        )
                        .child(
                            div()
                                .id("add-bot-submit")
                                .px_3p5()
                                .py_1p5()
                                .rounded_lg()
                                .bg(action_bg)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    match this.state.active_tab {
                                        AddBotTab::Create => this.submit(cx),
                                        AddBotTab::Gallery | AddBotTab::Import => {
                                            this.trigger_import_commit(cx);
                                        }
                                    }
                                }))
                                .child(submit_label),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_valid_server_slug(slug: &str) -> bool {
        let bytes = slug.as_bytes();
        if bytes.len() < 2 || bytes.len() > 31 {
            return false;
        }
        let first = bytes[0];
        if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
            return false;
        }
        bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }

    #[test]
    fn add_bot_modal_state_validates_required_name_and_defaults_role() {
        let mut state = AddBotModalState::default();
        assert!(state.build_request().is_err());

        state.name_composer.replace_text_in_range(None, "내 리서치 봇");
        let req = state.build_request().expect("valid request");
        assert_eq!(req.display_name, "내 리서치 봇");
        assert_eq!(req.role, DEFAULT_BOT_ROLE);
        assert_eq!(req.kind, "specialist");
        assert_eq!(req.autonomy_level, 0);
        assert!(is_valid_server_slug(&req.slug), "invalid slug: {}", req.slug);
    }

    #[test]
    fn quick_presets_populate_korean_fields_and_valid_slugs() {
        assert_eq!(BOT_QUICK_PRESETS.len(), 7);
        for (idx, preset) in BOT_QUICK_PRESETS.iter().enumerate() {
            let mut state = AddBotModalState::default();
            state.apply_preset(idx);
            state.approval_tier = ApprovalTier::RiskOnly;
            let req = state.build_request().expect("preset request");
            assert_eq!(req.display_name, preset.display_name);
            assert_eq!(req.role, preset.role);
            assert_eq!(req.autonomy_level, 1);
            assert!(is_valid_server_slug(&req.slug), "invalid slug: {}", req.slug);
            assert!(req.slug.starts_with(preset.slug_base));
        }
    }

    #[test]
    fn generate_bot_slug_handles_korean_long_and_ascii_names() {
        for slug in [
            generate_bot_slug("한글 전용 봇", None, 0x1234),
            generate_bot_slug("My Very Long Custom Bot Display Name 2026!!!", None, 0xABCD),
            generate_bot_slug("qa", Some("incident-ops"), 0x00FF),
        ] {
            assert!(is_valid_server_slug(&slug), "invalid slug: {slug}");
        }
    }
}
