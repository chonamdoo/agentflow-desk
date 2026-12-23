use crate::theme::dim;
use crate::ui_components::{
    render_fixed_row_between, render_fixed_wrap_row_tight, render_wrap_row_between_clamped,
    render_wrap_row_between_fit,
};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    McpCatalogEntry, McpMarketplaceInstallRequest, McpMarketplaceInstallView,
    McpMarketplacePreviewRequest, McpMarketplacePreviewResponse, McpMarketplacePreviewTestRequest,
    McpMarketplaceProviderTarget, McpServerTestResult, ProviderRegistry,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::mcp_marketplace_pane::{risk_tier_tone, trust_tier_badge};
use crate::theme::{
    ThemeMode, ThemePalette, border, danger_pill_colors, primary_action_style, radius, space,
    status_pill, type_scale,
};

actions!(desk_mcp_install, [McpInstallPaste]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum McpInstallStep {
    #[default]
    Configure,
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalInputKey {
    Config(String),
    Secret(String),
}

pub fn mask_secret_display(raw: &str) -> String {
    let char_count = raw.chars().count();
    "•".repeat(char_count)
}

pub fn masked_cursor_byte_index(raw: &str, utf8_cursor: usize) -> usize {
    let clamped = utf8_cursor.min(raw.len());
    let char_offset = raw[..clamped].chars().count();
    char_offset * '•'.len_utf8()
}

pub fn host_incompat_warning(preview: &McpMarketplacePreviewResponse) -> Option<&'static str> {
    if preview.host_compatible {
        return None;
    }
    Some(
        "현재 호스트 환경과 서버 권장 호스트(로컬/클라우드 VM)가 다릅니다. 동작 여부를 확인한 뒤 승인하세요.",
    )
}

#[derive(Clone)]
pub struct McpInstallCallbacks {
    pub on_request_preview: Arc<dyn Fn(McpMarketplacePreviewRequest) + Send + Sync>,
    pub on_test_preview: Arc<dyn Fn(McpMarketplacePreviewTestRequest) + Send + Sync>,
    pub on_confirm_install: Arc<dyn Fn(McpMarketplaceInstallRequest) + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Debug, Clone, Default)]
pub struct McpInstallModalState {
    pub registry: ProviderRegistry,
    pub entry: Option<McpCatalogEntry>,
    pub existing_install: Option<McpMarketplaceInstallView>,
    pub bot_options: Vec<(String, String)>,
    pub config_composers: BTreeMap<String, ComposerBuffer>,
    pub secret_composers: BTreeMap<String, ComposerBuffer>,
    pub target_providers: Vec<McpMarketplaceProviderTarget>,
    pub target_bot_ids: Vec<String>,
    pub sync_native_files: bool,
    pub confirmed_by_owner: bool,
    pub preview: Option<McpMarketplacePreviewResponse>,
    pub preview_test_result: Option<McpServerTestResult>,
    pub step: McpInstallStep,
    pub active_field: Option<ModalInputKey>,
    pub submitting_preview: bool,
    pub testing_connection: bool,
    pub installing: bool,
    pub error_message: Option<String>,
}

impl McpInstallModalState {
    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
    }

    pub fn native_sync_label(&self) -> String {
        let names = McpMarketplaceProviderTarget::ALL.map(|target| target.label(&self.registry));
        format!("네이티브 설정 파일 동기화 ({})", names.join(" / "))
    }

    pub fn open(
        &mut self,
        entry: McpCatalogEntry,
        existing: Option<McpMarketplaceInstallView>,
        bot_options: Vec<(String, String)>,
    ) {
        self.reset();
        self.bot_options = bot_options;
        for field in &entry.config_fields {
            let mut buf = ComposerBuffer::new();
            if let Some(def) = &field.default_value {
                buf.replace_text_in_range(None, def);
            }
            self.config_composers.insert(field.key.clone(), buf);
        }
        for sec in &entry.required_secrets {
            self.secret_composers
                .insert(sec.env_or_header.clone(), ComposerBuffer::new());
        }
        if let Some(first_cfg) = entry.config_fields.first() {
            self.active_field = Some(ModalInputKey::Config(first_cfg.key.clone()));
        } else if let Some(first_sec) = entry.required_secrets.first() {
            self.active_field = Some(ModalInputKey::Secret(first_sec.env_or_header.clone()));
        }
        if let Some(ref inst) = existing {
            self.target_providers = inst.target_providers.clone();
            self.target_bot_ids = inst.target_bot_ids.clone();
        } else {
            self.target_providers = vec![McpMarketplaceProviderTarget::Claude];
        }
        self.sync_native_files = true;
        self.entry = Some(entry);
        self.existing_install = existing;
    }

    pub fn reset(&mut self) {
        self.entry = None;
        self.existing_install = None;
        self.config_composers.clear();
        self.secret_composers.clear();
        self.target_providers.clear();
        self.target_bot_ids.clear();
        self.sync_native_files = true;
        self.confirmed_by_owner = false;
        self.preview = None;
        self.preview_test_result = None;
        self.step = McpInstallStep::Configure;
        self.active_field = None;
        self.submitting_preview = false;
        self.testing_connection = false;
        self.installing = false;
        self.error_message = None;
    }

    pub fn active_composer(&self) -> Option<&ComposerBuffer> {
        match self.active_field.as_ref()? {
            ModalInputKey::Config(k) => self.config_composers.get(k),
            ModalInputKey::Secret(k) => self.secret_composers.get(k),
        }
    }

    pub fn active_composer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        match self.active_field.as_ref()? {
            ModalInputKey::Config(k) => self.config_composers.get_mut(k),
            ModalInputKey::Secret(k) => self.secret_composers.get_mut(k),
        }
    }

    pub fn ordered_input_keys(&self) -> Vec<ModalInputKey> {
        let mut keys = Vec::new();
        if let Some(entry) = &self.entry {
            for field in &entry.config_fields {
                keys.push(ModalInputKey::Config(field.key.clone()));
            }
            for sec in &entry.required_secrets {
                keys.push(ModalInputKey::Secret(sec.env_or_header.clone()));
            }
        }
        keys
    }

    pub fn collect_config_values(&self) -> BTreeMap<String, String> {
        self.config_composers
            .iter()
            .filter_map(|(k, v)| {
                let trimmed = v.text().trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some((k.clone(), trimmed.to_string()))
                }
            })
            .collect()
    }

    pub fn collect_secrets(&self) -> BTreeMap<String, String> {
        self.secret_composers
            .iter()
            .filter_map(|(k, v)| {
                let trimmed = v.text().trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some((k.clone(), trimmed.to_string()))
                }
            })
            .collect()
    }

    pub fn missing_required_inputs(&self) -> Option<String> {
        let entry = self.entry.as_ref()?;
        for field in &entry.config_fields {
            if field.required {
                let val = self
                    .config_composers
                    .get(&field.key)
                    .map(|b| b.text().trim())
                    .unwrap_or("");
                if val.is_empty() {
                    return Some(format!(
                        "필수 설정 항목이 비어 있습니다: {}",
                        field.label_ko
                    ));
                }
            }
        }
        for sec in &entry.required_secrets {
            if sec.required {
                let has_existing = self
                    .existing_install
                    .as_ref()
                    .map(|i| i.vault_refs.contains_key(&sec.env_or_header))
                    .unwrap_or(false);
                let val = self
                    .secret_composers
                    .get(&sec.env_or_header)
                    .map(|b| b.text().trim())
                    .unwrap_or("");
                if val.is_empty() && !has_existing {
                    return Some(format!("필수 자격 증명을 입력해 주세요: {}", sec.label_ko));
                }
            }
        }
        None
    }

    pub fn can_confirm_install(&self) -> bool {
        self.preview.is_some()
            && self.confirmed_by_owner
            && !self.installing
            && !self.submitting_preview
            && self.missing_required_inputs().is_none()
    }

    pub fn build_preview_request(&self) -> Result<McpMarketplacePreviewRequest, String> {
        let entry = self
            .entry
            .as_ref()
            .ok_or_else(|| "선택된 MCP 항목이 없습니다.".to_string())?;
        if let Some(missing) = self.missing_required_inputs() {
            return Err(missing);
        }
        Ok(McpMarketplacePreviewRequest {
            catalog_id: entry.id.clone(),
            install_id: self.existing_install.as_ref().map(|i| i.install_id.clone()),
            config_values: self.collect_config_values(),
            target_providers: self.target_providers.clone(),
            target_bot_ids: self.target_bot_ids.clone(),
        })
    }

    pub fn build_preview_test_request(&self) -> Result<McpMarketplacePreviewTestRequest, String> {
        let entry = self
            .entry
            .as_ref()
            .ok_or_else(|| "선택된 MCP 항목이 없습니다.".to_string())?;
        if !self.confirmed_by_owner {
            return Err("연결 테스트 전에 소유자 확인에 체크해 주세요.".to_string());
        }
        Ok(McpMarketplacePreviewTestRequest {
            catalog_id: entry.id.clone(),
            config_values: self.collect_config_values(),
            secrets: self.collect_secrets(),
            confirmed_by_owner: true,
        })
    }

    pub fn build_install_request(&self) -> Result<McpMarketplaceInstallRequest, String> {
        let preview = self
            .preview
            .as_ref()
            .ok_or_else(|| "먼저 1단계 미리보기를 실행해 주세요.".to_string())?;
        if !self.confirmed_by_owner {
            return Err("실행 명령과 권한을 확인하고 소유자 승인에 체크해 주세요.".to_string());
        }
        Ok(McpMarketplaceInstallRequest {
            intent_id: preview.intent_id.clone(),
            expected_intent_hash: preview.intent_hash.clone(),
            confirmed_by_owner: true,
            secrets: self.collect_secrets(),
            sync_native_files: self.sync_native_files,
            target_providers: Some(self.target_providers.clone()),
            target_bot_ids: Some(self.target_bot_ids.clone()),
            config_values: Some(self.collect_config_values()),
        })
    }
}

pub struct McpInstallModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: McpInstallModalState,
    cursor_blink: CursorBlink,
    field_bounds: BTreeMap<String, (Bounds<Pixels>, Pixels)>,
    pub(crate) body_scroll: ScrollHandle,
    callbacks: McpInstallCallbacks,
}

impl McpInstallModal {
    pub fn new(cx: &mut Context<Self>, callbacks: McpInstallCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: McpInstallModalState::default(),
            cursor_blink: CursorBlink::default(),
            field_bounds: BTreeMap::new(),
            body_scroll: ScrollHandle::new(),
            callbacks,
        }
    }

    fn field_storage_key(key: &ModalInputKey) -> String {
        match key {
            ModalInputKey::Config(k) => format!("cfg:{k}"),
            ModalInputKey::Secret(k) => format!("sec:{k}"),
        }
    }

    fn switch_field(&mut self, target: ModalInputKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.active_field.as_ref() != Some(&target) {
            if let Some(prev) = self.state.active_composer_mut() {
                prev.unmark_text();
            }
            self.state.active_field = Some(target);
        }
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn request_preview(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting_preview {
            return;
        }
        match self.state.build_preview_request() {
            Ok(req) => {
                self.state.submitting_preview = true;
                self.state.error_message = None;
                (self.callbacks.on_request_preview)(req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn request_preview_test(&mut self, cx: &mut Context<Self>) {
        if self.state.testing_connection {
            return;
        }
        match self.state.build_preview_test_request() {
            Ok(req) => {
                self.state.testing_connection = true;
                self.state.error_message = None;
                (self.callbacks.on_test_preview)(req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn submit_install(&mut self, cx: &mut Context<Self>) {
        if self.state.installing {
            return;
        }
        match self.state.build_install_request() {
            Ok(req) => {
                self.state.installing = true;
                self.state.error_message = None;
                (self.callbacks.on_confirm_install)(req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
        let is_composing = self
            .state
            .active_composer()
            .map(ComposerBuffer::is_composing)
            .unwrap_or(false);
        match ks.key.as_str() {
            "escape" => {
                if is_composing {
                    return;
                }
                if let Some(c) = self.state.active_composer_mut() {
                    c.unmark_text();
                }
                self.state.reset();
                (self.callbacks.on_close)();
                cx.stop_propagation();
                cx.notify();
            }
            "tab" => {
                if is_composing {
                    return;
                }
                let keys = self.state.ordered_input_keys();
                if !keys.is_empty() {
                    if let Some(c) = self.state.active_composer_mut() {
                        c.unmark_text();
                    }
                    let next_idx = self
                        .state
                        .active_field
                        .as_ref()
                        .and_then(|cur| keys.iter().position(|k| k == cur))
                        .map(|idx| (idx + 1) % keys.len())
                        .unwrap_or(0);
                    self.state.active_field = Some(keys[next_idx].clone());
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if is_composing {
                    return;
                }
                if self
                    .state
                    .active_composer_mut()
                    .map(ComposerBuffer::backspace)
                    .unwrap_or(false)
                {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if is_composing {
                    return;
                }
                if self
                    .state
                    .active_composer_mut()
                    .map(ComposerBuffer::delete)
                    .unwrap_or(false)
                {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if is_composing {
                    return;
                }
                if let Some(c) = self.state.active_composer_mut() {
                    c.move_left();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "right" => {
                if is_composing {
                    return;
                }
                if let Some(c) = self.state.active_composer_mut() {
                    c.move_right();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "home" => {
                if is_composing {
                    return;
                }
                if let Some(c) = self.state.active_composer_mut() {
                    c.move_home();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "end" => {
                if is_composing {
                    return;
                }
                if let Some(c) = self.state.active_composer_mut() {
                    c.move_end();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &McpInstallPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let single_line = text.replace(['\r', '\n'], "");
            if let Some(c) = self.state.active_composer_mut() {
                c.replace_text_in_range(None, &single_line);
                self.state.error_message = None;
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
            }
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for McpInstallModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for McpInstallModal {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.state
            .active_composer_mut()?
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.state.active_composer()?.selected_text_range_utf16();
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.state.active_composer()?.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.state.active_composer_mut() {
            c.unmark_text();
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
        if let Some(c) = self.state.active_composer_mut() {
            c.replace_text_in_range(range_utf16, text);
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(c) = self.state.active_composer_mut() {
            c.replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let key = self
            .state
            .active_field
            .as_ref()
            .map(Self::field_storage_key);
        let (base, caret_x) = key
            .and_then(|k| self.field_bounds.get(&k).copied())
            .unwrap_or((element_bounds, element_bounds.left() + px(space::S3U)));
        Some(Bounds::new(
            gpui::point(caret_x, base.top() + px(space::S2_5U)),
            size(px(space::S3U), px(space::legacy::PX18)),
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

struct ModalInputHook {
    modal: Entity<McpInstallModal>,
    storage_key: String,
    palette: &'static ThemePalette,
    placeholder: String,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_secret: bool,
    is_active: bool,
    modal_focused: bool,
}

impl IntoElement for ModalInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for ModalInputHook {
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
        style.size.height = px(space::legacy::PX38).into();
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
        let visible_text = if self.is_secret {
            mask_secret_display(&self.text)
        } else {
            self.text.replace('\n', " ")
        };
        let display: SharedString = if visible_text.is_empty() {
            self.placeholder.clone().into()
        } else {
            visible_text.clone().into()
        };
        let color = if visible_text.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !self.is_secret
            && !self.text.is_empty()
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
                        thickness: px(border::THICK),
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
            .shape_line(display, px(type_scale::UI), &runs, None);
        let cursor_idx = if self.text.is_empty() {
            0
        } else if self.is_secret {
            masked_cursor_byte_index(&self.text, self.selected.end)
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(space::S3U) + shaped.x_for_index(cursor_idx);
        let key = self.storage_key.clone();
        self.modal.update(cx, |m, _| {
            m.field_bounds.insert(key, (bounds, caret_x));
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
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let origin = gpui::point(
                    bounds.left() + px(space::S3U),
                    bounds.top() + px(space::S2_5U),
                );
                let _ = line.paint(origin, px(type_scale::LH_UI), window, cx);
                if self.is_active && self.modal_focused {
                    let cursor_idx = if self.text.is_empty() {
                        0
                    } else if self.is_secret {
                        masked_cursor_byte_index(&self.text, self.selected.end)
                    } else {
                        self.selected.end.min(self.text.len())
                    };
                    let cx_pos = origin.x + line.x_for_index(cursor_idx);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(cx_pos, origin.y),
                            size(px(space::S0_5U), px(space::S4U)),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            });
        }
    }
}

impl Render for McpInstallModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window);
        let busy =
            self.state.submitting_preview || self.state.testing_connection || self.state.installing;
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !busy && window.is_window_active(),
            cx,
        );
        let on_close_header = self.callbacks.on_close.clone();
        let on_close_footer = self.callbacks.on_close.clone();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let Some(entry) = self.state.entry.clone() else {
            return div()
                .id("mcp-install-modal-empty")
                .w_full()
                .max_w(px(dim::legacy::D640))
                .max_h(
                    (window.viewport_size().height - px(space::S8U))
                        .clamp(px(dim::legacy::D240), px(dim::legacy::D680)),
                )
                .overflow_hidden()
                .p(px(space::S5U))
                .rounded(px(radius::XXL))
                .bg(rgb(palette.s3))
                .child("선택된 항목이 없습니다.");
        };
        let (trust_label, trust_tone) = trust_tier_badge(entry.trust_tier);

        let mut body = div().flex().flex_col().gap(px(space::S3U));

        match self.state.step {
            McpInstallStep::Configure => {
                if !entry.config_fields.is_empty() {
                    let mut cfg_col = div().flex().flex_col().gap(px(space::S2U));
                    for field in &entry.config_fields {
                        let key = ModalInputKey::Config(field.key.clone());
                        let is_active = self.state.active_field.as_ref() == Some(&key);
                        let composer = self
                            .state
                            .config_composers
                            .get(&field.key)
                            .cloned()
                            .unwrap_or_default();
                        let click_key = key.clone();
                        cfg_col = cfg_col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg2))
                                        .child(if field.required {
                                            format!("{} (필수)", field.label_ko)
                                        } else {
                                            field.label_ko.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("mcp-cfg-{}", field.key)))
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .rounded(px(radius::MD))
                                        .bg(rgb(palette.sunk))
                                        .border_1()
                                        .border_color(if is_active {
                                            palette.active_border()
                                        } else {
                                            rgba(palette.line)
                                        })
                                        .cursor_text()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, window, cx| {
                                                this.switch_field(click_key.clone(), window, cx);
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(ModalInputHook {
                                            modal: cx.entity(),
                                            storage_key: Self::field_storage_key(&key),
                                            palette,
                                            placeholder: field
                                                .placeholder
                                                .clone()
                                                .unwrap_or_else(|| "값 입력".to_string()),
                                            text: composer.text().to_string(),
                                            selected: composer.selected_range(),
                                            marked: composer.marked_range(),
                                            is_secret: false,
                                            is_active,
                                            modal_focused: caret_visible,
                                        }),
                                ),
                        );
                    }
                    body = body.child(cfg_col);
                }

                if !entry.required_secrets.is_empty() {
                    let mut sec_col = div().flex().flex_col().gap(px(space::S2U)).child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg2))
                            .child("자격 증명 (쓰기 전용 · Vault 0600 암호화 저장)"),
                    );
                    for sec in &entry.required_secrets {
                        let key = ModalInputKey::Secret(sec.env_or_header.clone());
                        let is_active = self.state.active_field.as_ref() == Some(&key);
                        let composer = self
                            .state
                            .secret_composers
                            .get(&sec.env_or_header)
                            .cloned()
                            .unwrap_or_default();
                        let click_key = key.clone();
                        let saved_in_vault = self
                            .state
                            .existing_install
                            .as_ref()
                            .map(|i| i.vault_refs.contains_key(&sec.env_or_header))
                            .unwrap_or(false);
                        let placeholder = if saved_in_vault {
                            "저장된 시크릿 유지 (교체할 때만 입력)".to_string()
                        } else {
                            format!("{} 입력 (저장 후 다시 표시되지 않음)", sec.env_or_header)
                        };
                        sec_col = sec_col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg2))
                                        .child(format!("{} · {}", sec.label_ko, sec.env_or_header)),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "mcp-sec-{}",
                                            sec.env_or_header
                                        )))
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .rounded(px(radius::MD))
                                        .bg(rgb(palette.sunk))
                                        .border_1()
                                        .border_color(if is_active {
                                            palette.active_border()
                                        } else {
                                            rgba(palette.line)
                                        })
                                        .cursor_text()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, window, cx| {
                                                this.switch_field(click_key.clone(), window, cx);
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(ModalInputHook {
                                            modal: cx.entity(),
                                            storage_key: Self::field_storage_key(&key),
                                            palette,
                                            placeholder,
                                            text: composer.text().to_string(),
                                            selected: composer.selected_range(),
                                            marked: composer.marked_range(),
                                            is_secret: true,
                                            is_active,
                                            modal_focused: caret_visible,
                                        }),
                                ),
                        );
                    }
                    body = body.child(sec_col);
                }

                let mut providers_row = render_fixed_wrap_row_tight();
                for (idx, target) in McpMarketplaceProviderTarget::ALL.iter().enumerate() {
                    let active = self.state.target_providers.contains(target);
                    let chosen = *target;
                    providers_row = providers_row.child(
                        div()
                            .id(("mcp-target-provider", idx))
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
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
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if active {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg3)
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(pos) = this
                                    .state
                                    .target_providers
                                    .iter()
                                    .position(|p| *p == chosen)
                                {
                                    this.state.target_providers.remove(pos);
                                } else {
                                    this.state.target_providers.push(chosen);
                                }
                                cx.notify();
                            }))
                            .child(target.label(&self.state.registry)),
                    );
                }

                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg2))
                                .child("연결할 코딩 에이전트"),
                        )
                        .child(providers_row),
                );

                if !self.state.bot_options.is_empty() {
                    let mut bots_row = render_fixed_wrap_row_tight();
                    for (idx, (bot_id, bot_title)) in self.state.bot_options.iter().enumerate() {
                        let active = self.state.target_bot_ids.iter().any(|id| id == bot_id);
                        let id_clone = bot_id.clone();
                        bots_row = bots_row.child(
                            div()
                                .id(("mcp-target-bot", idx))
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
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
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if active {
                                    rgb(palette.fg)
                                } else {
                                    rgb(palette.fg3)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(pos) = this
                                        .state
                                        .target_bot_ids
                                        .iter()
                                        .position(|id| *id == id_clone)
                                    {
                                        this.state.target_bot_ids.remove(pos);
                                    } else {
                                        this.state.target_bot_ids.push(id_clone.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(format!("이 봇에 연결 · {bot_title}")),
                        );
                    }
                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("봇 연결 선택"),
                            )
                            .child(bots_row),
                    );
                }

                body = body.child(
                    div()
                        .id("mcp-sync-native-toggle")
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.sync_native_files = !this.state.sync_native_files;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(space::S1_5U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::legacy::R4))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(if self.state.sync_native_files {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.fg))
                                .child(if self.state.sync_native_files {
                                    "✓"
                                } else {
                                    " "
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.fg2))
                                .child(self.state.native_sync_label()),
                        ),
                );
            }
            McpInstallStep::Confirm => {
                if let Some(preview) = &self.state.preview {
                    let mut authority_card = div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .p(px(space::S3_5U))
                        .rounded(px(radius::XL))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(palette.authority_border())
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .child(
                            render_wrap_row_between_fit()
                                .child(
                                    div()
                                        .min_w(px(dim::legacy::D140))
                                        .max_w_full()
                                        .flex_1()
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.fg))
                                        .child("실행 내용 및 권한 확인"),
                                )
                                .child(status_pill(
                                    palette,
                                    "◈",
                                    preview.risk_tier.label_ko(),
                                    risk_tier_tone(preview.risk_tier),
                                )),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .p(px(space::S2U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .child(preview.resolved_spec_without_secrets.command_preview()),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex_shrink_0()
                                .flex()
                                .flex_wrap()
                                .gap(px(space::S2U))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .child(format!("고정 버전: {}", preview.pinned_version))
                                .child("·")
                                .child(format!(
                                    "허용 작업: {}",
                                    preview.default_action_classes.join(", ")
                                )),
                        );

                    if let Some(warn) = host_incompat_warning(preview) {
                        authority_card = authority_card.child(
                            div()
                                .p(px(space::S2U))
                                .rounded(px(radius::SM))
                                .bg(palette.tint_bg(palette.needs))
                                .border_1()
                                .border_color(palette.needs_rim_border())
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .child(warn),
                        );
                    }
                    body = body.child(authority_card);
                }

                let mut untrusted_tools = div()
                    .w_full()
                    .min_w_0()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(palette.bot_prose_bg())
                    .border_1()
                    .border_color(palette.bot_prose_border())
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        render_wrap_row_between_clamped()
                            .child(
                                div()
                                    .min_w(px(dim::legacy::D140))
                                    .max_w_full()
                                    .flex_1()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("외부 서버가 보고한 도구 목록"),
                            )
                            .child(
                                div()
                                    .id("mcp-preview-test-btn")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2U))
                                    .py(px(space::legacy::PX3))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.request_preview_test(cx);
                                    }))
                                    .child(if self.state.testing_connection {
                                        "테스트 중…"
                                    } else {
                                        "연결 테스트"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(if entry.expected_tools_preview.is_empty() {
                                "사전 등록된 도구 예시가 없습니다.".to_string()
                            } else {
                                entry.expected_tools_preview.join(", ")
                            }),
                    );

                if let Some(test_res) = &self.state.preview_test_result {
                    match test_res {
                        McpServerTestResult::Ok {
                            tool_count, tools, ..
                        } => {
                            let names = tools
                                .iter()
                                .take(8)
                                .map(|t| t.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ");
                            untrusted_tools = untrusted_tools.child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.done))
                                    .child(format!("연결 확인됨 ({tool_count}개 도구): {names}")),
                            );
                        }
                        McpServerTestResult::Err { error, .. } => {
                            untrusted_tools = untrusted_tools.child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.failed))
                                    .child(format!("연결 테스트 실패: {error}")),
                            );
                        }
                    }
                }
                body = body.child(untrusted_tools);

                body = body.child(
                    div()
                        .id("mcp-owner-confirm-check")
                        .w_full()
                        .min_w_0()
                        .p(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(if self.state.confirmed_by_owner {
                            palette.active_border()
                        } else {
                            rgba(palette.line2)
                        })
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.confirmed_by_owner = !this.state.confirmed_by_owner;
                            this.state.error_message = None;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(space::S1_5U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::legacy::R4))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(if self.state.confirmed_by_owner {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .child(if self.state.confirmed_by_owner {
                                    "✓"
                                } else {
                                    " "
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child("위 실행 명령, 고정 버전, 권한 범위를 확인했으며 설치를 승인합니다."),
                        ),
                );
            }
        }

        let can_install = self.state.can_confirm_install();
        let (cta_bg, cta_fg) = match self.state.step {
            McpInstallStep::Configure => primary_action_style(palette, !busy),
            McpInstallStep::Confirm => primary_action_style(palette, can_install),
        };

        let footer = match self.state.step {
            McpInstallStep::Configure => div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .pt(px(space::S1U))
                .child(
                    div()
                        .id("mcp-install-cancel")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.reset();
                            on_close_footer();
                            cx.notify();
                        }))
                        .child("취소"),
                )
                .child(
                    div()
                        .id("mcp-install-next-preview")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(cta_bg)
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cta_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_preview(cx);
                        }))
                        .child(if self.state.submitting_preview {
                            "미리보기 생성 중…"
                        } else {
                            "1단계 · 실행 미리보기"
                        }),
                ),
            McpInstallStep::Confirm => div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .pt(px(space::S1U))
                .child(
                    div()
                        .id("mcp-install-back")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.step = McpInstallStep::Configure;
                            this.state.confirmed_by_owner = false;
                            cx.notify();
                        }))
                        .child("이전"),
                )
                .child(
                    div()
                        .id("mcp-install-confirm-cta")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(cta_bg)
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cta_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if can_install {
                                this.submit_install(cx);
                            } else {
                                this.state.error_message = Some(
                                    "실행 미리보기 확인과 소유자 승인 체크가 필요합니다."
                                        .to_string(),
                                );
                                cx.notify();
                            }
                        }))
                        .child(if self.state.installing {
                            "설치 중…"
                        } else {
                            "2단계 · 설치 확정"
                        }),
                ),
        };

        let mut modal = div()
            .id("mcp-install-modal")
            .relative()
            .key_context("McpInstallModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D660))
            .max_h(
                (window.viewport_size().height - px(space::S8U))
                    .clamp(px(dim::legacy::D240), px(dim::legacy::D680)),
            )
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s3))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U))
            .child(
                render_fixed_row_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .max_w_full()
                                    .truncate()
                                    .text_size(px(type_scale::legacy::T15))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("{} 설치", entry.title_ko)),
                            )
                            .child(status_pill(palette, "✓", trust_label, trust_tone)),
                    )
                    .child(
                        div()
                            .id("mcp-install-close-x")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX3))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.reset();
                                on_close_header();
                                cx.notify();
                            }))
                            .child("닫기"),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg2))
                    .child(entry.summary_ko),
            )
            .child(crate::ui_components::render_block_scroll_viewport(
                "mcp-install-body-scroll",
                &self.body_scroll,
                div()
                    .w_full()
                    .py(px(space::S2U))
                    .flex()
                    .flex_col()
                    .child(body.flex_shrink_0()),
            ));

        if let Some(err) = &self.state.error_message {
            modal = modal.child(
                div()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        modal.child(footer.flex_shrink_0())
    }
}

#[cfg(test)]
mod tests {
    use desk_protocol::{
        McpMarketplaceCategory, McpMarketplaceHostCompat, McpMarketplaceHostKind,
        McpMarketplaceRequiredSecret, McpMarketplaceRiskTier, McpMarketplaceTransport,
        McpMarketplaceTrustTier, McpServerSpec, ProviderDescriptorDto,
    };

    use super::*;

    fn sample_entry_with_secret() -> McpCatalogEntry {
        McpCatalogEntry {
            id: "github".to_string(),
            name: "github".to_string(),
            title_ko: "GitHub".to_string(),
            summary_ko: "GitHub 연동".to_string(),
            publisher: "GitHub".to_string(),
            trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
            category: McpMarketplaceCategory::DevCode,
            transport: McpMarketplaceTransport::Stdio,
            host_compat: McpMarketplaceHostCompat::LocalMac,
            risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
            default_action_classes: vec!["read_remote_verified".to_string()],
            pinned_package: None,
            command_template: None,
            url_template: None,
            required_secrets: vec![McpMarketplaceRequiredSecret {
                env_or_header: "GITHUB_TOKEN".to_string(),
                label_ko: "GitHub 토큰".to_string(),
                kind: "bearer".to_string(),
                header_name: None,
                required: true,
                help_url: None,
            }],
            config_fields: Vec::new(),
            expected_tools_preview: vec!["get_issue".to_string()],
            tags: Vec::new(),
        }
    }

    fn sample_preview(host_compatible: bool) -> McpMarketplacePreviewResponse {
        McpMarketplacePreviewResponse {
            intent_id: "mcpi_1".to_string(),
            intent_hash: "a".repeat(64),
            expires_at: 2_000_000_000,
            catalog_id: "github".to_string(),
            install_id: "github".to_string(),
            pinned_version: "npm:@pkg/github@1.0.0".to_string(),
            transport: McpMarketplaceTransport::Stdio,
            host_compat: McpMarketplaceHostCompat::LocalMac,
            current_host_kind: if host_compatible {
                McpMarketplaceHostKind::LocalMac
            } else {
                McpMarketplaceHostKind::CloudVm
            },
            host_compatible,
            risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
            default_action_classes: vec!["read_remote_verified".to_string()],
            resolved_spec_without_secrets: McpServerSpec::Stdio {
                command: "npx".to_string(),
                args: vec!["-y".to_string(), "@pkg/github@1.0.0".to_string()],
                env: None,
                cwd: None,
                enabled: None,
            },
            required_secrets: Vec::new(),
            target_providers: vec![McpMarketplaceProviderTarget::Claude],
            target_bot_ids: Vec::new(),
            policy_epoch: 1,
        }
    }

    #[test]
    fn native_sync_label_shows_the_names_the_server_sent() {
        let provider = |id: &str, name: &str| ProviderDescriptorDto {
            id: id.to_string(),
            display_name: name.to_string(),
            ..Default::default()
        };
        let mut state = McpInstallModalState::default();
        for (name, wanted) in [
            (
                "Antigravity",
                "네이티브 설정 파일 동기화 (Claude / Codex / Antigravity)",
            ),
            (
                "서버가 바꾼 이름",
                "네이티브 설정 파일 동기화 (Claude / Codex / 서버가 바꾼 이름)",
            ),
        ] {
            state.set_registry(ProviderRegistry::new(vec![
                provider("claude", "Claude"),
                provider("codex", "Codex"),
                provider("agy", name),
            ]));
            assert_eq!(state.native_sync_label(), wanted);
        }
        assert_eq!(McpMarketplaceProviderTarget::Agy.id(), "agy");
    }

    #[test]
    fn can_confirm_install_requires_preview_and_owner_checkbox() {
        let mut state = McpInstallModalState::default();
        state.open(sample_entry_with_secret(), None, Vec::new());
        if let Some(buf) = state.secret_composers.get_mut("GITHUB_TOKEN") {
            buf.replace_text_in_range(None, "ghp_secret12345");
        }
        assert!(!state.can_confirm_install());
        assert!(state.build_install_request().is_err());

        state.preview = Some(sample_preview(true));
        state.step = McpInstallStep::Confirm;
        assert!(!state.can_confirm_install());

        state.confirmed_by_owner = true;
        assert!(state.can_confirm_install());
        assert!(state.build_install_request().is_ok());

        state.installing = true;
        assert!(!state.can_confirm_install());
    }

    #[test]
    fn secret_masking_never_exposes_plaintext_and_resets_cleanly() {
        let masked = mask_secret_display("ghp_secret123");
        assert!(!masked.contains("ghp"));
        assert_eq!(masked.chars().count(), "ghp_secret123".chars().count());
        assert!(masked.chars().all(|c| c == '•'));
        assert_eq!(masked_cursor_byte_index("ab", 1), '•'.len_utf8());

        let mut state = McpInstallModalState::default();
        state.open(sample_entry_with_secret(), None, Vec::new());
        if let Some(buf) = state.secret_composers.get_mut("GITHUB_TOKEN") {
            buf.replace_text_in_range(None, "ghp_secret123");
        }
        state.reset();
        assert!(state.secret_composers.is_empty());
        assert!(state.preview.is_none());
        assert!(!state.confirmed_by_owner);
    }

    #[test]
    fn host_compatibility_and_risk_labels_detect_mismatch_without_forbidden_copy() {
        let compat = sample_preview(true);
        assert!(host_incompat_warning(&compat).is_none());

        let incompat = sample_preview(false);
        let warn = host_incompat_warning(&incompat).expect("incompat warning");
        assert!(warn.contains("호스트"));
        for token in ["비상정지", "L0", "L1", "L2", "L3", "Arbiter", "Class B"] {
            assert!(!warn.contains(token));
        }
    }
}
