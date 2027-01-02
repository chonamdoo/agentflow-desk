use crate::theme::dim;
use crate::ui_components::nara::NaraDisplayLang;
use crate::ui_components::{render_fixed_column_sm, render_fixed_row_between};
use desk_ui_kit::lang_format;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    CreateProviderAccountRequest, HostDeploymentKind, ProviderAccountAuthMode,
    ProviderAccountWithStatus, ProviderRegistry,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, Styled, UTF16Selection, Window,
    actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{
    ComposerBuffer, CursorBlink, SingleLineInputContent, SingleLineInputStyle,
    paint_single_line_input, request_single_line_input_layout, shape_single_line_input,
};
use crate::provider_accounts_view::{
    ACCOUNT_ENDPOINT_PROVIDER_KINDS, localized_provider_name, preview_new_account_badge,
    validate_account_alias, validate_new_account_name,
};
use crate::theme::{
    ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius, space, type_scale,
};

actions!(desk_add_account, [AddAccountPaste]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddAccountField {
    #[default]
    Label,
    ApiKey,
    Endpoint,
}

#[derive(Debug, Clone)]
pub struct RenameAliasTarget {
    pub account_id: String,
    pub provider_kind: String,
}

#[derive(Debug, Clone)]
pub struct AddAccountModalState {
    pub display_lang: NaraDisplayLang,
    pub registry: ProviderRegistry,
    pub provider_idx: usize,
    pub host_kind: HostDeploymentKind,
    pub auth_mode: ProviderAccountAuthMode,
    pub label_composer: ComposerBuffer,
    pub api_key_composer: ComposerBuffer,
    pub endpoint_composer: ComposerBuffer,
    pub active_field: AddAccountField,
    pub submitting: bool,
    pub label_touched: bool,
    pub error_message: Option<String>,
    pub existing_accounts: Vec<ProviderAccountWithStatus>,
    pub account_capabilities:
        std::collections::BTreeMap<String, desk_protocol::ProviderAccountCapabilities>,
    pub login_mode: bool,
    pub rename_target: Option<RenameAliasTarget>,
}

impl Default for AddAccountModalState {
    fn default() -> Self {
        Self {
            display_lang: NaraDisplayLang::Ko,
            registry: ProviderRegistry::default(),
            provider_idx: 0,
            host_kind: HostDeploymentKind::LocalOther,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            label_composer: ComposerBuffer::default(),
            api_key_composer: ComposerBuffer::default(),
            endpoint_composer: ComposerBuffer::default(),
            active_field: AddAccountField::Label,
            submitting: false,
            label_touched: false,
            error_message: None,
            existing_accounts: Vec::new(),
            account_capabilities: std::collections::BTreeMap::new(),
            login_mode: false,
            rename_target: None,
        }
    }
}

impl AddAccountModalState {
    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
        let count = self.available_provider_kinds().len();
        if count == 0 {
            self.provider_idx = 0;
        } else {
            self.provider_idx %= count;
        }
    }

    pub fn available_provider_kinds(&self) -> Vec<String> {
        let mut kinds: Vec<String> = self
            .registry
            .ids()
            .into_iter()
            .map(ToString::to_string)
            .collect();
        for kind in ACCOUNT_ENDPOINT_PROVIDER_KINDS {
            if !kinds
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(kind))
            {
                kinds.push(kind.to_string());
            }
        }
        kinds
    }

    pub fn reset(&mut self, host_kind: HostDeploymentKind) {
        self.reset_with_accounts(host_kind, Vec::new());
    }

    pub fn reset_with_accounts(
        &mut self,
        host_kind: HostDeploymentKind,
        existing_accounts: Vec<ProviderAccountWithStatus>,
    ) {
        self.provider_idx = 0;
        self.host_kind = host_kind;
        self.existing_accounts = existing_accounts;
        self.account_capabilities.clear();
        self.login_mode = false;
        self.rename_target = None;
        self.sync_auth_mode_for_selected_provider();
        self.label_composer.clear();
        self.api_key_composer.clear();
        self.endpoint_composer.clear();
        self.active_field = AddAccountField::Label;
        self.submitting = false;
        self.label_touched = false;
        self.error_message = None;
    }

    pub fn preset_for_login(&mut self, provider_kind: &str, auth_mode: ProviderAccountAuthMode) {
        let target_norm = self.registry.normalize_or_raw(provider_kind);
        let kinds = self.available_provider_kinds();
        if let Some(pos) = kinds.iter().position(|k| {
            k.eq_ignore_ascii_case(provider_kind)
                || self
                    .registry
                    .normalize_or_raw(k)
                    .eq_ignore_ascii_case(&target_norm)
        }) {
            self.provider_idx = pos;
        }
        self.sync_auth_mode_for_selected_provider();
        if !self.is_local_http() {
            self.auth_mode = auth_mode;
            self.login_mode = auth_mode == ProviderAccountAuthMode::SubscriptionCli;
        } else {
            self.login_mode = false;
        }
        self.label_composer.clear();
        self.label_touched = false;
        self.error_message = None;
    }

    pub fn open_rename_alias(
        &mut self,
        account_id: String,
        provider_kind: String,
        current_alias: Option<&str>,
        existing_accounts: Vec<ProviderAccountWithStatus>,
    ) {
        self.existing_accounts = existing_accounts;
        self.login_mode = false;
        self.rename_target = Some(RenameAliasTarget {
            account_id,
            provider_kind,
        });
        self.label_composer.clear();
        if let Some(alias) = current_alias.map(str::trim).filter(|s| !s.is_empty()) {
            self.label_composer.replace_text_in_range(None, alias);
        }
        self.api_key_composer.clear();
        self.endpoint_composer.clear();
        self.active_field = AddAccountField::Label;
        self.submitting = false;
        self.label_touched = false;
        self.error_message = None;
    }

    pub fn is_rename_mode(&self) -> bool {
        self.rename_target.is_some()
    }

    fn same_provider_accounts(&self, provider_kind: &str) -> Vec<&ProviderAccountWithStatus> {
        let target = self.registry.normalize_or_raw(provider_kind);
        self.existing_accounts
            .iter()
            .filter(|item| {
                item.account.archived_at.is_none()
                    && self
                        .registry
                        .normalize_or_raw(&item.account.provider_kind)
                        .eq_ignore_ascii_case(&target)
            })
            .collect()
    }

    fn sync_auth_mode_for_selected_provider(&mut self) {
        if self.is_local_http() {
            self.auth_mode = ProviderAccountAuthMode::LocalNone;
        } else if self.provider_kind() == "openai_compat"
            || self.host_kind == HostDeploymentKind::CloudVm
        {
            self.auth_mode = ProviderAccountAuthMode::ApiKey;
        } else {
            self.auth_mode = ProviderAccountAuthMode::SubscriptionCli;
        }
    }

    pub fn provider_kind(&self) -> String {
        let kinds = self.available_provider_kinds();
        kinds
            .get(self.provider_idx % kinds.len())
            .cloned()
            .unwrap_or_default()
    }

    pub fn is_local_http(&self) -> bool {
        matches!(self.provider_kind().as_str(), "ollama" | "lmstudio")
    }

    pub fn needs_endpoint(&self) -> bool {
        self.is_local_http() || self.provider_kind() == "openai_compat"
    }

    pub fn cycle_provider(&mut self) {
        if self.submitting || self.login_mode {
            return;
        }
        let kinds = self.available_provider_kinds();
        self.provider_idx = (self.provider_idx + 1) % kinds.len();
        if self.is_local_http() {
            self.auth_mode = ProviderAccountAuthMode::LocalNone;
        } else if self.provider_kind() == "openai_compat" {
            self.auth_mode = ProviderAccountAuthMode::ApiKey;
        } else if self.auth_mode == ProviderAccountAuthMode::LocalNone {
            self.auth_mode = if self.host_kind == HostDeploymentKind::CloudVm {
                ProviderAccountAuthMode::ApiKey
            } else {
                ProviderAccountAuthMode::SubscriptionCli
            };
        }
        self.error_message = None;
    }

    pub fn set_auth_mode(&mut self, mode: ProviderAccountAuthMode) {
        if self.submitting {
            return;
        }
        if self.login_mode && mode != ProviderAccountAuthMode::SubscriptionCli {
            return;
        }
        let lang = self.display_lang;
        if self.is_local_http() {
            self.auth_mode = ProviderAccountAuthMode::LocalNone;
            return;
        }
        if !self.login_mode
            && self.host_kind == HostDeploymentKind::CloudVm
            && mode == ProviderAccountAuthMode::SubscriptionCli
        {
            self.error_message = Some(
                lang.text(
                    "원격 클라우드 호스트에서는 API 키 방식을 사용해 주세요.",
                    "On a remote cloud host, use an API key.",
                )
                .to_string(),
            );
            return;
        }
        self.auth_mode = mode;
        self.error_message = None;
    }

    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            AddAccountField::Label => &self.label_composer,
            AddAccountField::ApiKey => &self.api_key_composer,
            AddAccountField::Endpoint => &self.endpoint_composer,
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            AddAccountField::Label => &mut self.label_composer,
            AddAccountField::ApiKey => &mut self.api_key_composer,
            AddAccountField::Endpoint => &mut self.endpoint_composer,
        }
    }

    pub fn build_rename_request(&mut self) -> Result<(String, Option<String>), String> {
        let lang = self.display_lang;
        self.label_composer.unmark_text();
        let target = self.rename_target.as_ref().ok_or_else(|| {
            lang.text(
                "별칭을 바꿀 계정을 찾지 못했습니다.",
                "Couldn't find the account to rename.",
            )
            .to_string()
        })?;
        let same_provider = self.same_provider_accounts(&target.provider_kind);
        let target_item = same_provider
            .iter()
            .copied()
            .find(|item| item.account.id == target.account_id);
        let (validated_alias, _) = validate_account_alias(
            self.label_composer.text(),
            target_item,
            &same_provider,
            lang,
        )?;
        Ok((target.account_id.clone(), validated_alias))
    }

    pub fn build_request(&mut self) -> Result<CreateProviderAccountRequest, String> {
        let lang = self.display_lang;
        self.label_composer.unmark_text();
        self.api_key_composer.unmark_text();
        self.endpoint_composer.unmark_text();
        let kind = self.provider_kind();
        let same_provider = self.same_provider_accounts(&kind);
        let validated_name =
            validate_new_account_name(self.label_composer.text(), &same_provider, lang)?;
        let auth_mode = if self.is_local_http() {
            ProviderAccountAuthMode::LocalNone
        } else {
            self.auth_mode
        };
        let api_key = if auth_mode == ProviderAccountAuthMode::ApiKey {
            let trimmed = self.api_key_composer.text().trim().to_string();
            if trimmed.is_empty() {
                return Err(lang
                    .text("API 키를 입력해 주세요.", "Enter an API key.")
                    .to_string());
            }
            Some(trimmed)
        } else {
            None
        };
        let endpoint_url = if self.needs_endpoint() {
            let trimmed = self.endpoint_composer.text().trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        } else {
            None
        };
        let profile_isolation = if auth_mode == ProviderAccountAuthMode::SubscriptionCli {
            let norm_kind = self.registry.normalize_or_raw(&kind);
            let iso = match self.account_capabilities.get(&norm_kind) {
                Some(caps) if !caps.supports_multi_account() => "host_default",
                _ => "isolated_dir",
            };
            Some(iso.to_string())
        } else {
            None
        };
        Ok(CreateProviderAccountRequest {
            provider_kind: kind,
            label: Some(validated_name.clone()),
            display_alias: Some(validated_name),
            auth_mode,
            profile_isolation,
            api_key,
            endpoint_url,
            default_model: None,
            default_effort: None,
        })
    }

    pub fn clear_secrets(&mut self) {
        self.api_key_composer.clear();
    }
}

pub(crate) struct NamedLogin(pub CreateProviderAccountRequest);

impl gpui::EventEmitter<NamedLogin> for AddAccountModal {}

pub type SubmitAccountHandler = Arc<dyn Fn(CreateProviderAccountRequest) + Send + Sync>;
pub type RenameAccountHandler = Arc<dyn Fn(String, Option<String>) + Send + Sync>;
pub type CloseAddAccountHandler = Arc<dyn Fn() + Send + Sync>;

pub struct AddAccountModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: AddAccountModalState,
    cursor_blink: CursorBlink,
    pub(crate) body_scroll: ScrollHandle,
    label_bounds: Option<Bounds<Pixels>>,
    label_caret_x: Option<Pixels>,
    api_key_bounds: Option<Bounds<Pixels>>,
    api_key_caret_x: Option<Pixels>,
    endpoint_bounds: Option<Bounds<Pixels>>,
    endpoint_caret_x: Option<Pixels>,
    on_submit: SubmitAccountHandler,
    on_rename: Option<RenameAccountHandler>,
    on_close: CloseAddAccountHandler,
}

impl AddAccountModal {
    pub fn new(
        cx: &mut Context<Self>,
        on_submit: SubmitAccountHandler,
        on_close: CloseAddAccountHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: AddAccountModalState::default(),
            cursor_blink: CursorBlink::default(),
            body_scroll: ScrollHandle::new(),
            label_bounds: None,
            label_caret_x: None,
            api_key_bounds: None,
            api_key_caret_x: None,
            endpoint_bounds: None,
            endpoint_caret_x: None,
            on_submit,
            on_rename: None,
            on_close,
        }
    }

    pub fn with_rename_handler(mut self, on_rename: RenameAccountHandler) -> Self {
        self.on_rename = Some(on_rename);
        self
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting || self.state.active_composer().is_composing() {
            return;
        }
        if self.state.is_rename_mode() {
            match self.state.build_rename_request() {
                Ok((account_id, alias)) => {
                    self.state.submitting = true;
                    self.state.error_message = None;
                    if let Some(cb) = &self.on_rename {
                        cb(account_id, alias);
                    }
                    cx.notify();
                }
                Err(err) => {
                    self.state.error_message = Some(err);
                    cx.notify();
                }
            }
            return;
        }
        match self.state.build_request() {
            Ok(req) => {
                self.state.clear_secrets();
                self.state.submitting = true;
                self.state.error_message = None;
                if self.state.login_mode {
                    cx.emit(NamedLogin(req));
                } else {
                    (self.on_submit)(req);
                }
                cx.notify();
            }
            Err(err) => {
                self.state.label_touched = true;
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn switch_field(
        &mut self,
        field: AddAccountField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.submitting {
            return;
        }
        if self.state.active_field != field {
            self.state.active_composer_mut().unmark_text();
            self.state.active_field = field;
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
                self.state.clear_secrets();
                (self.on_close)();
                cx.stop_propagation();
                cx.notify();
            }
            "tab" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().unmark_text();
                let needs_api_key = self.state.auth_mode == ProviderAccountAuthMode::ApiKey
                    && !self.state.is_local_http();
                let needs_endpoint = self.state.needs_endpoint();
                self.state.active_field = if ks.modifiers.shift {
                    match self.state.active_field {
                        AddAccountField::Label => {
                            if needs_endpoint {
                                AddAccountField::Endpoint
                            } else if needs_api_key {
                                AddAccountField::ApiKey
                            } else {
                                AddAccountField::Label
                            }
                        }
                        AddAccountField::ApiKey => AddAccountField::Label,
                        AddAccountField::Endpoint => {
                            if needs_api_key {
                                AddAccountField::ApiKey
                            } else {
                                AddAccountField::Label
                            }
                        }
                    }
                } else {
                    match self.state.active_field {
                        AddAccountField::Label => {
                            if needs_api_key {
                                AddAccountField::ApiKey
                            } else if needs_endpoint {
                                AddAccountField::Endpoint
                            } else {
                                AddAccountField::Label
                            }
                        }
                        AddAccountField::ApiKey => {
                            if needs_endpoint {
                                AddAccountField::Endpoint
                            } else {
                                AddAccountField::Label
                            }
                        }
                        AddAccountField::Endpoint => AddAccountField::Label,
                    }
                };
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.submit(cx);
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().backspace() {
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
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_left();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "right" => {
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_right();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "home" => {
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_home();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "end" if !self.state.active_composer().is_composing() => {
                self.state.active_composer_mut().move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &AddAccountPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let single = text.replace(['\r', '\n'], "");
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &single);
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

impl Focusable for AddAccountModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for AddAccountModal {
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
        let (bounds, caret_x) = match self.state.active_field {
            AddAccountField::Label => (self.label_bounds, self.label_caret_x),
            AddAccountField::ApiKey => (self.api_key_bounds, self.api_key_caret_x),
            AddAccountField::Endpoint => (self.endpoint_bounds, self.endpoint_caret_x),
        };
        let base = bounds.unwrap_or(element_bounds);
        let x = caret_x.unwrap_or_else(|| base.left() + px(space::S3U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S2_5U)),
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

struct AccountFieldInputHook {
    modal: Entity<AddAccountModal>,
    field: AddAccountField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    masked: bool,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    modal_focused: bool,
}

impl IntoElement for AccountFieldInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

const ACCOUNT_FIELD_INPUT_STYLE: SingleLineInputStyle = SingleLineInputStyle {
    height: space::legacy::PX40,
    font_size: type_scale::legacy::T13,
    line_height: type_scale::legacy::LH_20,
    pad_x: space::S3U,
    pad_y: space::S2_5U,
    caret_height: space::legacy::PX18,
};

impl gpui::Element for AccountFieldInputHook {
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
        (
            request_single_line_input_layout(ACCOUNT_FIELD_INPUT_STYLE.height, window, cx),
            (),
        )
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
        let (shaped, caret_x) = shape_single_line_input(
            bounds,
            SingleLineInputContent {
                palette: self.palette,
                placeholder: self.placeholder,
                text: &self.text,
                masked: self.masked,
                selected: &self.selected,
                marked: self.marked.as_ref(),
            },
            ACCOUNT_FIELD_INPUT_STYLE,
            window,
        );
        let field = self.field;
        self.modal.update(cx, |m, _| match field {
            AddAccountField::Label => {
                m.label_bounds = Some(bounds);
                m.label_caret_x = Some(caret_x);
            }
            AddAccountField::ApiKey => {
                m.api_key_bounds = Some(bounds);
                m.api_key_caret_x = Some(caret_x);
            }
            AddAccountField::Endpoint => {
                m.endpoint_bounds = Some(bounds);
                m.endpoint_caret_x = Some(caret_x);
            }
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
            paint_single_line_input(
                bounds,
                line,
                &self.text,
                self.masked,
                self.selected.end,
                self.is_active && self.modal_focused,
                self.palette,
                ACCOUNT_FIELD_INPUT_STYLE,
                window,
                cx,
            );
        }
    }
}

impl Render for AddAccountModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.state.display_lang;
        let is_focused = self.focus_handle.is_focused(window);
        let submitting = self.state.submitting;
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !submitting && window.is_window_active(),
            cx,
        );
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_rename = self.state.is_rename_mode();
        let label_composing = self.state.label_composer.is_composing();
        let current_kind = self.state.provider_kind();
        let same_provider = self.state.same_provider_accounts(&current_kind);
        let enabled_same_provider: Vec<&ProviderAccountWithStatus> = same_provider
            .iter()
            .copied()
            .filter(|item| item.account.enabled)
            .collect();
        let locked_for_login = self.state.login_mode;
        let controls_locked = submitting || locked_for_login;
        let name_validation = if is_rename || label_composing {
            None
        } else {
            Some(validate_new_account_name(
                self.state.label_composer.text(),
                &same_provider,
                lang,
            ))
        };
        let can_submit = if is_rename {
            !submitting && !label_composing
        } else {
            !submitting && !label_composing && matches!(name_validation.as_ref(), Some(Ok(_)))
        };
        let (action_bg, action_fg) = primary_action_style(palette, can_submit);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_close_header = self.on_close.clone();
        let on_close_footer = self.on_close.clone();
        let provider_label = localized_provider_name(&self.state.registry, &current_kind, lang);
        let is_cloud = self.state.host_kind == HostDeploymentKind::CloudVm;

        let card = div()
            .id("add-account-modal")
            .relative()
            .key_context("AddAccountModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D560))
            .max_h(
                (window.viewport_size().height - px(space::S8U))
                    .clamp(px(dim::legacy::D240), px(dim::legacy::D680)),
            )
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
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
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(if is_rename {
                                lang.text("계정 별칭 바꾸기", "Change account alias")
                            } else {
                                lang.text("프로바이더 계정 추가", "Add provider account")
                            }),
                    )
                    .child(
                        crate::ui_components::render_modal_close_button(
                            "add-account-close",
                            lang.text("닫기", "Close"),
                            palette,
                        )
                        .on_click(move |_, _, _| on_close_header()),
                    ),
            );

        let mut body = div()
            .w_full()
            .min_w_0()
            .py(px(space::S1U))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U));

        if is_rename {
            body = body.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg2))
                    .child(lang.text("표시 이름만 바뀌며 로그인·계정 ID·초안에는 영향을 주지 않습니다. 비워 두고 저장하면 기본 이름으로 돌아갑니다.", "Only the display name changes. Sign-in, account ID, and drafts aren't affected. Save it empty to go back to the default name.")),
            );
        } else {
            body = body.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .text_size(px(type_scale::legacy::T12))
                    .child(
                        div()
                            .id("add-account-cycle-provider")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_color(if controls_locked {
                                rgb(palette.fg2)
                            } else {
                                rgb(palette.running)
                            })
                            .when(!controls_locked, |d| {
                                d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                    this.state.cycle_provider();
                                    cx.notify();
                                }))
                            })
                            .child(lang_format!(
                                lang,
                                "프로바이더: {provider_label}",
                                "Provider: {provider_label}"
                            )),
                    )
                    .when(!self.state.is_local_http(), |row| {
                        row.child(
                            div()
                                .id("add-account-auth-cli")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S2_5U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::legacy::R6))
                                .bg(
                                    if self.state.auth_mode
                                        == ProviderAccountAuthMode::SubscriptionCli
                                    {
                                        palette.tint_bg(palette.done)
                                    } else {
                                        rgb(palette.s2)
                                    },
                                )
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_color(if is_cloud && !locked_for_login {
                                    rgb(palette.fg4)
                                } else {
                                    rgb(palette.fg)
                                })
                                .when(!controls_locked, |d| {
                                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        this.state.set_auth_mode(
                                            ProviderAccountAuthMode::SubscriptionCli,
                                        );
                                        cx.notify();
                                    }))
                                })
                                .child(if locked_for_login {
                                    lang.text("CLI 로그인", "CLI sign-in")
                                } else if is_cloud {
                                    lang.text("CLI 로그인 (로컬 전용)", "CLI sign-in (local only)")
                                } else {
                                    lang.text("CLI 로그인 (격리)", "CLI sign-in (isolated)")
                                }),
                        )
                        .when(!locked_for_login, |row| {
                            row.child(
                                div()
                                    .id("add-account-auth-key")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::legacy::R6))
                                    .bg(
                                        if self.state.auth_mode == ProviderAccountAuthMode::ApiKey {
                                            palette.tint_bg(palette.done)
                                        } else {
                                            rgb(palette.s2)
                                        },
                                    )
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_color(rgb(palette.fg))
                                    .when(!submitting, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.state
                                                    .set_auth_mode(ProviderAccountAuthMode::ApiKey);
                                                cx.notify();
                                            },
                                        ))
                                    })
                                    .child(lang.text(
                                        "API 키 (시크릿 저장)",
                                        "API key (stored as secret)",
                                    )),
                            )
                        })
                    }),
            );
        }

        if !is_rename && is_cloud && !locked_for_login {
            body = body.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::legacy::R6))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("클라우드 서버에서는 API 키 방식을 권장합니다. 소유자 전용(0600) 시크릿 저장소에 별도로 보관됩니다.", "On a cloud server, an API key is recommended. It is kept in a separate secret store that only the owner can read (0600).")),
            );
        }

        let label_active = self.state.active_field == AddAccountField::Label;
        let label_hint = if is_rename {
            None
        } else if label_composing {
            Some((
                lang.text(
                    "이 계정을 구분할 이름을 14자 이내로 입력해 주세요.",
                    "Enter a name up to 14 characters to tell this account apart.",
                )
                .to_string(),
                false,
            ))
        } else {
            match &name_validation {
                Some(Ok(name)) => {
                    let badge = preview_new_account_badge(name, &enabled_same_provider);
                    let text = if !badge.is_empty() {
                        match lang {
                            NaraDisplayLang::Ko => format!("아이콘에 표시할 글자 · {badge}"),
                            NaraDisplayLang::En => format!("Badge on icon · {badge}"),
                        }
                    } else {
                        match lang {
                            NaraDisplayLang::Ko => {
                                format!("모델 선택기에서 '{name}' 이름으로 표시돼요.")
                            }
                            NaraDisplayLang::En => {
                                format!("Shown as '{name}' in the model picker.")
                            }
                        }
                    };
                    Some((text, false))
                }
                Some(Err(msg)) => {
                    let empty = self.state.label_composer.text().is_empty();
                    if empty && !self.state.label_touched {
                        Some((
                            lang.text(
                                "이 계정을 구분할 이름을 14자 이내로 입력해 주세요.",
                                "Enter a name up to 14 characters to tell this account apart.",
                            )
                            .to_string(),
                            false,
                        ))
                    } else {
                        Some((msg.clone(), true))
                    }
                }
                None => None,
            }
        };
        body = body.child(
            render_fixed_column_sm()
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child(if is_rename {
                            lang.text("계정 이름", "Account name")
                        } else {
                            lang.text("계정 이름 (필수)", "Account name (required)")
                        }),
                )
                .child(
                    div()
                        .id("add-account-label-field")
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(if label_active && is_focused {
                            palette.active_border()
                        } else {
                            rgba(palette.line2)
                        })
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.switch_field(AddAccountField::Label, window, cx);
                            }),
                        )
                        .child(AccountFieldInputHook {
                            modal: cx.entity().clone(),
                            field: AddAccountField::Label,
                            palette,
                            placeholder: if is_rename {
                                lang.text(
                                    "예) 업무용 (비워 두면 기본 이름)",
                                    "e.g. Work (leave empty for default name)",
                                )
                            } else {
                                lang.text("예) 업무용", "e.g. Work")
                            },
                            text: self.state.label_composer.text().to_string(),
                            masked: false,
                            selected: self.state.label_composer.selected_range(),
                            marked: self.state.label_composer.marked_range(),
                            is_active: label_active,
                            modal_focused: caret_visible,
                        }),
                )
                .when_some(label_hint, |col, (hint_text, is_warn)| {
                    col.child(
                        div()
                            .id("add-account-label-hint")
                            .w_full()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(if is_warn { palette.amb } else { palette.fg3 }))
                            .child(hint_text),
                    )
                }),
        );

        if !is_rename
            && self.state.auth_mode == ProviderAccountAuthMode::ApiKey
            && !self.state.is_local_http()
        {
            let key_active = self.state.active_field == AddAccountField::ApiKey;
            body =
                body.child(
                    render_fixed_column_sm()
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg2))
                                .child(lang.text(
                                    "API 키 (저장 후 비공개)",
                                    "API key (hidden after saving)",
                                )),
                        )
                        .child(
                            div()
                                .id("add-account-key-field")
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(if key_active && is_focused {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line2)
                                })
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.switch_field(AddAccountField::ApiKey, window, cx);
                                    }),
                                )
                                .child(AccountFieldInputHook {
                                    modal: cx.entity().clone(),
                                    field: AddAccountField::ApiKey,
                                    palette,
                                    placeholder: lang.text("키 붙여넣기", "Paste key"),
                                    text: self.state.api_key_composer.text().to_string(),
                                    masked: true,
                                    selected: self.state.api_key_composer.selected_range(),
                                    marked: self.state.api_key_composer.marked_range(),
                                    is_active: key_active,
                                    modal_focused: caret_visible,
                                }),
                        ),
                );
        }

        if !is_rename && self.state.needs_endpoint() {
            let ep_active = self.state.active_field == AddAccountField::Endpoint;
            body = body.child(
                render_fixed_column_sm()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(lang.text("엔드포인트 URL (선택)", "Endpoint URL (optional)")),
                    )
                    .child(
                        div()
                            .id("add-account-endpoint-field")
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if ep_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(AddAccountField::Endpoint, window, cx);
                                }),
                            )
                            .child(AccountFieldInputHook {
                                modal: cx.entity().clone(),
                                field: AddAccountField::Endpoint,
                                palette,
                                placeholder: "http://127.0.0.1:11434",
                                text: self.state.endpoint_composer.text().to_string(),
                                masked: false,
                                selected: self.state.endpoint_composer.selected_range(),
                                marked: self.state.endpoint_composer.marked_range(),
                                is_active: ep_active,
                                modal_focused: caret_visible,
                            }),
                    ),
            );
        }

        if let Some(err) = &self.state.error_message {
            body = body.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::legacy::R8))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        let body_scroll = crate::ui_components::render_block_scroll_viewport(
            "add-account-body",
            &self.body_scroll,
            body,
        );

        card.child(body_scroll).child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(space::S2U))
                .text_size(px(type_scale::legacy::T12))
                .child(
                    div()
                        .id("add-account-cancel")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::legacy::R6))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(move |_, _, _| on_close_footer())
                        .child(lang.text("취소", "Cancel")),
                )
                .child(
                    div()
                        .id("add-account-submit")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::legacy::R6))
                        .bg(action_bg)
                        .text_color(action_fg)
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit(cx);
                        }))
                        .child(if submitting {
                            if is_rename {
                                lang.text("저장 중…", "Saving…")
                            } else {
                                lang.text("추가 중…", "Adding…")
                            }
                        } else if is_rename {
                            lang.text("저장", "Save")
                        } else {
                            lang.text("추가", "Add")
                        }),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_vm_defaults_to_api_key_and_wipes_secret_after_build() {
        let mut state = AddAccountModalState::default();
        state.set_registry(ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                ..Default::default()
            },
        ]));
        state.reset(HostDeploymentKind::CloudVm);
        assert_eq!(state.auth_mode, ProviderAccountAuthMode::ApiKey);
        state.set_auth_mode(ProviderAccountAuthMode::SubscriptionCli);
        assert_eq!(state.auth_mode, ProviderAccountAuthMode::ApiKey);
        assert!(state.error_message.is_some());

        state
            .label_composer
            .replace_text_in_range(None, "Cloud Claude");
        assert!(state.build_request().is_err());

        state
            .api_key_composer
            .replace_text_in_range(None, "sk-ant-synthetic-999");
        let req = state.build_request().unwrap();
        assert_eq!(req.label.as_deref(), Some("Cloud Claude"));
        assert_eq!(req.display_alias.as_deref(), Some("Cloud Claude"));
        assert_eq!(req.api_key.as_deref(), Some("sk-ant-synthetic-999"));
        state.clear_secrets();
        assert_eq!(state.api_key_composer.text(), "");
    }

    #[test]
    fn add_requires_name_and_rename_validates_nfc_length_and_duplicates() {
        let mut state = AddAccountModalState::default();
        state.set_registry(ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                ..Default::default()
            },
        ]));
        let existing = vec![ProviderAccountWithStatus {
            account: desk_protocol::ProviderAccount {
                id: "cx-1".to_string(),
                provider_kind: "codex".to_string(),
                label: "계정 1".to_string(),
                default_display_number: Some(1),
                display_alias: Some("새벽".to_string()),
                auth_generation: Some(1),
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: desk_protocol::ProfileIsolation::IsolatedDir,
                profile_dir: None,
                vault_secret_ref: None,
                endpoint_url: None,
                enabled: true,
                priority: 0,
                default_model: None,
                default_effort: None,
                created_at: String::new(),
                updated_at: String::new(),
                archived_at: None,
            },
            status: desk_protocol::ProviderAccountStatus {
                account_id: "cx-1".to_string(),
                auth_state: desk_protocol::AccountAuthState::Ready,
                verification_state: Some(desk_protocol::AccountVerificationState::Verified),
                isolation_status: None,
                identity_source: None,
                identity_subject: None,
                identity_org: None,
                auth_generation: Some(1),
                failure_class: None,
                usage: None,
                account_email: None,
                login_expires_at: None,
                quota_snapshot: Default::default(),
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: desk_protocol::HostCompatibility::LocalOnly,
                error_message: None,
            },
        }];

        state.reset_with_accounts(HostDeploymentKind::LocalMac, existing.clone());
        assert_eq!(
            state.build_request().unwrap_err(),
            "계정 이름을 입력해 주세요."
        );

        state
            .label_composer
            .replace_text_in_range(None, "123456789012345");
        assert!(state.build_request().is_err());

        state.label_composer.clear();
        state
            .label_composer
            .replace_text_in_range(None, "\u{1109}\u{1162}\u{1107}\u{1167}\u{11A8}");
        assert!(state.build_request().is_err());

        state.open_rename_alias(
            "cx-1".to_string(),
            "codex".to_string(),
            Some("새벽"),
            existing,
        );
        state.label_composer.clear();
        state
            .label_composer
            .replace_text_in_range(None, "  \u{1102}\u{1169}\u{110B}\u{1173}\u{11AF}   1  ");
        let (id, alias) = state.build_rename_request().unwrap();
        assert_eq!(id, "cx-1");
        assert_eq!(alias.as_deref(), Some("노을 1"));
    }

    #[test]
    fn build_request_sets_isolated_dir_only_for_subscription_cli() {
        let mut state = AddAccountModalState::default();
        state.set_registry(ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                ..Default::default()
            },
        ]));
        state.reset(HostDeploymentKind::LocalMac);

        for (idx, kind) in [(0usize, "claude"), (1usize, "codex"), (2usize, "agy")] {
            state.provider_idx = idx;
            state.set_auth_mode(ProviderAccountAuthMode::SubscriptionCli);
            state.label_composer.clear();
            state
                .label_composer
                .replace_text_in_range(None, &format!("CLI {kind}"));
            let req = state.build_request().unwrap();
            assert_eq!(req.provider_kind, kind);
            assert_eq!(req.profile_isolation.as_deref(), Some("isolated_dir"));
        }

        state.provider_idx = 0;
        state.set_auth_mode(ProviderAccountAuthMode::ApiKey);
        state.label_composer.clear();
        state.label_composer.replace_text_in_range(None, "API Key");
        state
            .api_key_composer
            .replace_text_in_range(None, "sk-ant-synthetic-g17");
        let api_req = state.build_request().unwrap();
        assert_eq!(api_req.profile_isolation, None);

        let ollama_idx = state
            .available_provider_kinds()
            .iter()
            .position(|k| k == "ollama")
            .unwrap();
        state.provider_idx = ollama_idx;
        state.label_composer.clear();
        state.label_composer.replace_text_in_range(None, "Ollama");
        let local_req = state.build_request().unwrap();
        assert_eq!(local_req.profile_isolation, None);
    }

    struct TempDirGuard(std::path::PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct ChildGuard(Option<std::process::Child>);

    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    async fn start_local_provider_account_server(
        server_bin: &std::path::Path,
        migrations_dir: &std::path::Path,
        root: &std::path::Path,
        data_dir: &std::path::Path,
        fake_host_home: &std::path::Path,
        token: &str,
    ) -> (String, ChildGuard) {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};

        use serde_json::Value;

        let lock_dir = root.join("lock");
        std::fs::create_dir_all(&lock_dir).unwrap();
        let mut child = Command::new(server_bin)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--lock-home",
                lock_dir.to_str().unwrap(),
                "--data-dir",
                data_dir.to_str().unwrap(),
                "--migrations-dir",
                migrations_dir.to_str().unwrap(),
            ])
            .env("AFDESK_TOKEN", token)
            .env("AFDESK_HOME", root)
            .env("AF_DESK_HOME", root)
            .env("HOME", fake_host_home)
            .env_remove("AGY_HOME")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        assert!(
            n > 0,
            "af-desk-server exited before emitting ready JSON line"
        );
        let ready: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(ready["ready"], true);
        let url = ready["url"].as_str().unwrap().to_string();
        (url, ChildGuard(Some(child)))
    }

    #[tokio::test]
    async fn subscription_cli_build_request_and_client_round_trip_uses_isolated_dir() {
        use std::time::{SystemTime, UNIX_EPOCH};

        use desk_protocol::{DeskClient, DeskConfig, ProfileIsolation, ProviderDescriptorDto};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("af-g17-modal-test-{}-{nanos}", std::process::id()));
        let data_dir = root.join("data");
        let fake_host_home = root.join("fake-host-home");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&fake_host_home).unwrap();
        let _tmp_guard = TempDirGuard(root.clone());

        let token = "g17-isolated-cli-test-token-0123456789abcdef";
        let (base_url, _server_guard) = start_local_provider_account_server(
            &crate::test_server_bin::af_desk_server_bin(),
            &crate::test_server_bin::migrations_dir(),
            &root,
            &data_dir,
            &fake_host_home,
            token,
        )
        .await;
        let client = DeskClient::new(DeskConfig::new(base_url, token).unwrap()).unwrap();

        let mut state = AddAccountModalState::default();
        state.set_registry(ProviderRegistry::new(vec![
            ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                ..Default::default()
            },
            ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                ..Default::default()
            },
            ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                ..Default::default()
            },
        ]));
        state.reset(HostDeploymentKind::LocalMac);

        let fake_host_home_str = fake_host_home.display().to_string();
        for (idx, kind, expected_env_key) in [
            (0usize, "claude", "CLAUDE_CONFIG_DIR"),
            (1usize, "codex", "CODEX_HOME"),
            (2usize, "agy", "AGY_HOME"),
        ] {
            state.provider_idx = idx;
            state.set_auth_mode(ProviderAccountAuthMode::SubscriptionCli);
            state.label_composer.clear();
            state
                .label_composer
                .replace_text_in_range(None, &format!("Iso {kind}"));
            let req = state.build_request().unwrap();
            assert_eq!(req.provider_kind, kind);
            assert_eq!(req.auth_mode, ProviderAccountAuthMode::SubscriptionCli);

            let created = client.create_provider_account(&req).await.unwrap();
            assert_eq!(
                created.account.profile_isolation,
                ProfileIsolation::IsolatedDir
            );
            let expected_rel = format!("profiles/{}", created.account.id);
            assert_eq!(
                created.account.profile_dir.as_deref(),
                Some(expected_rel.as_str())
            );
            let expected_abs = data_dir.join(&expected_rel);
            assert!(expected_abs.is_dir());
            let expected_abs_str = expected_abs.display().to_string();

            let login_cmd = client
                .account_login_command(&created.account.id)
                .await
                .unwrap();
            let expected_env_keys = if kind == "agy" {
                vec!["AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "AGY_HOME", "HOME"]
            } else {
                vec![expected_env_key]
            };
            let actual_env_key_list: Vec<&str> =
                login_cmd.env_keys.iter().map(String::as_str).collect();
            assert_eq!(actual_env_key_list, expected_env_keys);
            let mut actual_env_keys: Vec<&str> = login_cmd.env.keys().map(String::as_str).collect();
            actual_env_keys.sort_unstable();
            assert_eq!(actual_env_keys, expected_env_keys);
            assert_eq!(
                login_cmd.env.get(expected_env_key).map(String::as_str),
                Some(expected_abs_str.as_str())
            );
            assert_eq!(login_cmd.profile_dir, expected_abs_str);
            assert_eq!(login_cmd.cwd, expected_abs_str);
            assert!(!login_cmd.profile_dir.starts_with(&fake_host_home_str));
            if let Ok(real_home) = std::env::var("HOME") {
                let real_home = real_home.trim();
                if !real_home.is_empty() && real_home != "/" {
                    assert!(!std::path::Path::new(&login_cmd.profile_dir).starts_with(real_home));
                }
            }
            if kind == "agy" {
                assert_eq!(
                    login_cmd
                        .env
                        .get("AGY_CLI_FORCE_FILE_TOKEN_STORAGE")
                        .map(String::as_str),
                    Some("1")
                );
                assert_eq!(
                    login_cmd.env.get("HOME").map(String::as_str),
                    Some(expected_abs_str.as_str())
                );
            }
        }

        state.provider_idx = 0;
        state.set_auth_mode(ProviderAccountAuthMode::ApiKey);
        state.label_composer.clear();
        state
            .label_composer
            .replace_text_in_range(None, "API Key Claude");
        state.api_key_composer.clear();
        state
            .api_key_composer
            .replace_text_in_range(None, "sk-ant-synthetic-g17");
        let api_req = state.build_request().unwrap();
        let api_created = client.create_provider_account(&api_req).await.unwrap();
        assert_eq!(
            api_created.account.profile_isolation,
            ProfileIsolation::HostDefault
        );
        assert_eq!(api_created.account.profile_dir, None);

        let ollama_idx = state
            .available_provider_kinds()
            .iter()
            .position(|k| k == "ollama")
            .unwrap();
        state.provider_idx = ollama_idx;
        state.label_composer.clear();
        state
            .label_composer
            .replace_text_in_range(None, "Local Ollama");
        let local_req = state.build_request().unwrap();
        let local_created = client.create_provider_account(&local_req).await.unwrap();
        assert_eq!(
            local_created.account.profile_isolation,
            ProfileIsolation::HostDefault
        );
        assert_eq!(local_created.account.profile_dir, None);
    }
}
