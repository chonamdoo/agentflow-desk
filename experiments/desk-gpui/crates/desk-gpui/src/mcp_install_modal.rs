use crate::theme::dim;
use crate::ui_components::{
    render_fixed_row_between, render_fixed_wrap_row_tight, render_wrap_row_between_clamped,
    render_wrap_row_between_fit,
};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    McpCatalogEntry, McpCustomInstallRequest, McpCustomPreviewTestRequest,
    McpMarketplaceInstallRequest, McpMarketplaceInstallView, McpMarketplacePreviewRequest,
    McpMarketplacePreviewResponse, McpMarketplacePreviewTestRequest, McpMarketplaceProviderTarget,
    McpMarketplaceTransport, McpOAuthSaveTokenRequest, McpOAuthTokenPayload, McpServerSpec,
    McpServerTestResult, ProviderRegistry, is_valid_mcp_install_id, is_valid_mcp_secret_key,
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
    StatusTone, ThemeMode, ThemePalette, border, component_size, danger_pill_colors,
    primary_action_style, radius, space, status_pill, type_scale,
};

actions!(desk_mcp_install, [McpInstallPaste]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum McpInstallStep {
    #[default]
    Configure,
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum McpInstallModalMode {
    #[default]
    Catalog,
    Custom,
    OAuth {
        install_id: String,
        name: String,
        has_existing: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalInputKey {
    Config(String),
    Secret(String),
    CustomName,
    CustomInstallId,
    CustomCommand,
    CustomArgs,
    CustomUrl,
    CustomSecretKey(u64),
    CustomSecretValue(u64),
    OAuthAccessToken,
    OAuthRefreshToken,
    OAuthTokenEndpoint,
    OAuthClientId,
    OAuthClientSecret,
    OAuthExpiresIn,
}

pub fn parse_custom_args(raw: &str) -> Vec<String> {
    raw.split(|c: char| c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn parse_oauth_expiry_seconds(raw: &str) -> Result<Option<u64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err("만료 시간(초)은 0 이상의 정수만 입력해 주세요.".to_string());
    }
    trimmed
        .parse::<u64>()
        .map(Some)
        .map_err(|_| "만료 시간(초) 값이 너무 큽니다.".to_string())
}

fn validate_custom_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("서버 URL을 입력해 주세요.".to_string());
    }
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("서버 URL은 https:// 또는 http://로 시작해야 합니다.".to_string());
    }
    Ok(trimmed.to_string())
}

fn custom_spec_for(
    transport: McpMarketplaceTransport,
    command: &str,
    args: &str,
    url: &str,
) -> McpServerSpec {
    match transport {
        McpMarketplaceTransport::Stdio => McpServerSpec::Stdio {
            command: command.trim().to_string(),
            args: parse_custom_args(args),
            env: None,
            cwd: None,
            enabled: None,
        },
        McpMarketplaceTransport::StreamableHttp => McpServerSpec::Http {
            url: url.trim().to_string(),
            headers: None,
            enabled: None,
        },
        McpMarketplaceTransport::Sse => McpServerSpec::Sse {
            url: url.trim().to_string(),
            headers: None,
            enabled: None,
        },
    }
}

fn clear_composer(buf: &mut ComposerBuffer) {
    buf.unmark_text();
    let end_utf16 = buf.utf8_to_utf16_offset(buf.text().len());
    if end_utf16 > 0 {
        buf.replace_text_in_range(Some(0..end_utf16), "");
    }
}

fn trim_non_empty(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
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
    pub on_request_preview: Arc<dyn Fn(u64, McpMarketplacePreviewRequest) + Send + Sync>,
    pub on_test_preview: Arc<dyn Fn(u64, McpMarketplacePreviewTestRequest) + Send + Sync>,
    pub on_confirm_install: Arc<dyn Fn(u64, McpMarketplaceInstallRequest) + Send + Sync>,
    pub on_test_custom: Arc<dyn Fn(u64, McpCustomPreviewTestRequest) + Send + Sync>,
    pub on_confirm_custom_install: Arc<dyn Fn(u64, McpCustomInstallRequest) + Send + Sync>,
    pub on_save_oauth_token: Arc<dyn Fn(u64, String, McpOAuthSaveTokenRequest) + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
pub struct CustomSecretRow {
    pub id: u64,
    pub key: ComposerBuffer,
    pub value: ComposerBuffer,
}

impl std::fmt::Debug for CustomSecretRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomSecretRow")
            .field("id", &self.id)
            .field("key", &self.key.text())
            .field("value", &"[REDACTED]")
            .finish()
    }
}

#[derive(Clone, Default)]
pub struct McpInstallModalState {
    pub mode: McpInstallModalMode,
    pub registry: ProviderRegistry,
    pub entry: Option<McpCatalogEntry>,
    pub existing_install: Option<McpMarketplaceInstallView>,
    pub existing_install_ids: Vec<String>,
    pub bot_options: Vec<(String, String)>,
    pub config_composers: BTreeMap<String, ComposerBuffer>,
    pub secret_composers: BTreeMap<String, ComposerBuffer>,
    pub custom_name: ComposerBuffer,
    pub custom_install_id: ComposerBuffer,
    pub custom_transport: Option<McpMarketplaceTransport>,
    pub custom_command: ComposerBuffer,
    pub custom_args: ComposerBuffer,
    pub custom_url: ComposerBuffer,
    pub custom_secrets: Vec<CustomSecretRow>,
    pub next_custom_secret_id: u64,
    pub remember_secrets: bool,
    pub oauth_access_token: ComposerBuffer,
    pub oauth_refresh_token: ComposerBuffer,
    pub oauth_token_endpoint: ComposerBuffer,
    pub oauth_client_id: ComposerBuffer,
    pub oauth_client_secret: ComposerBuffer,
    pub oauth_expires_in: ComposerBuffer,
    pub target_providers: Vec<McpMarketplaceProviderTarget>,
    pub target_providers_touched: bool,
    pub target_bot_ids: Vec<String>,
    pub sync_native_files: bool,
    pub confirmed_by_owner: bool,
    pub preview: Option<McpMarketplacePreviewResponse>,
    pub preview_test_result: Option<McpServerTestResult>,
    pub step: McpInstallStep,
    pub active_field: Option<ModalInputKey>,
    pub cleared_catalog_secret_keys: Vec<String>,
    pub cleared_oauth_fields: Vec<String>,
    pub form_rev: u64,
    pub in_flight_preview_id: Option<u64>,
    pub in_flight_test_rev: Option<u64>,
    pub in_flight_submit_id: Option<u64>,
    next_request_id: u64,
    pub submitting_preview: bool,
    pub testing_connection: bool,
    pub installing: bool,
    pub error_message: Option<String>,
}

impl std::fmt::Debug for McpInstallModalState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpInstallModalState")
            .field("mode", &self.mode)
            .field("entry_id", &self.entry.as_ref().map(|e| e.id.as_str()))
            .field(
                "secret_keys",
                &self.secret_composers.keys().collect::<Vec<_>>(),
            )
            .field("custom_name", &self.custom_name.text())
            .field("custom_install_id", &self.custom_install_id.text())
            .field("custom_transport", &self.custom_transport)
            .field("custom_secrets", &self.custom_secrets)
            .field("remember_secrets", &self.remember_secrets)
            .field(
                "oauth_access_token_len",
                &self.oauth_access_token.text().len(),
            )
            .field("oauth_access_token", &"[REDACTED]")
            .field("oauth_refresh_token", &"[REDACTED]")
            .field("oauth_client_secret", &"[REDACTED]")
            .field("oauth_client_id", &self.oauth_client_id.text())
            .field("target_providers", &self.target_providers)
            .field("target_bot_ids", &self.target_bot_ids)
            .field("confirmed_by_owner", &self.confirmed_by_owner)
            .field("step", &self.step)
            .field("form_rev", &self.form_rev)
            .field("in_flight_preview_id", &self.in_flight_preview_id)
            .field(
                "cleared_catalog_secret_keys",
                &self.cleared_catalog_secret_keys,
            )
            .field("cleared_oauth_fields", &self.cleared_oauth_fields)
            .field("in_flight_test_rev", &self.in_flight_test_rev)
            .field("in_flight_submit_id", &self.in_flight_submit_id)
            .field("submitting_preview", &self.submitting_preview)
            .field("testing_connection", &self.testing_connection)
            .field("installing", &self.installing)
            .finish()
    }
}

impl McpInstallModalState {
    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
        if matches!(
            self.mode,
            McpInstallModalMode::Catalog | McpInstallModalMode::Custom
        ) && self.existing_install.is_none()
            && self.target_providers.is_empty()
            && !self.target_providers_touched
        {
            self.target_providers = McpMarketplaceProviderTarget::from_registry(&self.registry)
                .into_iter()
                .take(1)
                .collect();
        }
    }

    pub fn native_sync_label(&self) -> String {
        let targets = McpMarketplaceProviderTarget::from_registry(&self.registry);
        if targets.is_empty() {
            "네이티브 설정 파일 동기화".to_string()
        } else {
            let names: Vec<String> = targets
                .iter()
                .map(|target| target.label(&self.registry))
                .collect();
            format!("네이티브 설정 파일 동기화 ({})", names.join(" / "))
        }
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
            self.target_providers = McpMarketplaceProviderTarget::from_registry(&self.registry)
                .into_iter()
                .take(1)
                .collect();
        }
        self.sync_native_files = true;
        self.mode = McpInstallModalMode::Catalog;
        self.entry = Some(entry);
        self.existing_install = existing;
    }

    pub fn open_custom(
        &mut self,
        existing_install_ids: Vec<String>,
        bot_options: Vec<(String, String)>,
    ) {
        self.reset();
        self.mode = McpInstallModalMode::Custom;
        self.existing_install_ids = existing_install_ids;
        self.bot_options = bot_options;
        self.custom_transport = Some(McpMarketplaceTransport::Stdio);
        self.target_providers = McpMarketplaceProviderTarget::from_registry(&self.registry)
            .into_iter()
            .take(1)
            .collect();
        self.active_field = Some(ModalInputKey::CustomName);
    }

    pub fn is_busy(&self) -> bool {
        self.submitting_preview || self.testing_connection || self.installing
    }

    pub fn mark_form_edited(&mut self) {
        self.form_rev = self.form_rev.wrapping_add(1);
        self.confirmed_by_owner = false;
        self.preview_test_result = None;
        self.in_flight_test_rev = None;
        self.error_message = None;
    }

    pub fn clear_target_bots(&mut self) {
        self.target_bot_ids.clear();
        self.mark_form_edited();
    }

    pub fn toggle_target_bot(&mut self, bot_id: &str) {
        if let Some(pos) = self.target_bot_ids.iter().position(|id| id == bot_id) {
            self.target_bot_ids.remove(pos);
        } else {
            self.target_bot_ids.push(bot_id.to_string());
        }
        self.mark_form_edited();
    }

    pub fn begin_submit(&mut self) -> u64 {
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        let id = self.next_request_id;
        self.in_flight_submit_id = Some(id);
        self.installing = true;
        self.error_message = None;
        id
    }

    pub fn begin_test(&mut self) -> u64 {
        let rev = self.form_rev;
        self.in_flight_test_rev = Some(rev);
        self.testing_connection = true;
        self.error_message = None;
        rev
    }

    pub fn apply_test_result(
        &mut self,
        form_rev: u64,
        result: Result<McpServerTestResult, String>,
    ) -> bool {
        if self.in_flight_test_rev != Some(form_rev) || self.form_rev != form_rev {
            return false;
        }
        self.in_flight_test_rev = None;
        self.testing_connection = false;
        match result {
            Ok(res) => {
                self.preview_test_result = Some(res);
                self.error_message = None;
            }
            Err(err) => {
                self.error_message = Some(err);
            }
        }
        true
    }

    pub fn begin_preview(&mut self) -> u64 {
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        let id = self.next_request_id;
        self.in_flight_preview_id = Some(id);
        self.submitting_preview = true;
        self.error_message = None;
        id
    }

    pub fn is_preview_current(&self, request_id: u64) -> bool {
        self.in_flight_preview_id == Some(request_id)
    }

    pub fn apply_preview_result(
        &mut self,
        request_id: u64,
        result: Result<McpMarketplacePreviewResponse, String>,
    ) -> bool {
        if !self.is_preview_current(request_id) {
            return false;
        }
        self.in_flight_preview_id = None;
        self.submitting_preview = false;
        match result {
            Ok(preview) => {
                self.preview = Some(preview);
                self.step = McpInstallStep::Confirm;
                self.confirmed_by_owner = false;
                self.error_message = None;
            }
            Err(err) => {
                self.error_message = Some(err);
            }
        }
        true
    }

    pub fn clear_catalog_secrets_for_submit(&mut self) {
        self.cleared_catalog_secret_keys.clear();
        for (key, buf) in &mut self.secret_composers {
            if !buf.text().trim().is_empty() {
                self.cleared_catalog_secret_keys.push(key.clone());
            }
            clear_composer(buf);
        }
    }

    pub fn clear_oauth_secrets_for_submit(&mut self) {
        self.cleared_oauth_fields.clear();
        if !self.oauth_refresh_token.text().trim().is_empty() {
            self.cleared_oauth_fields.push("refresh_token".to_string());
        }
        if !self.oauth_client_secret.text().trim().is_empty() {
            self.cleared_oauth_fields.push("client_secret".to_string());
        }
        clear_composer(&mut self.oauth_access_token);
        clear_composer(&mut self.oauth_refresh_token);
        clear_composer(&mut self.oauth_client_secret);
    }

    pub fn dismiss_cleared_catalog_secret(&mut self, key: &str) {
        self.cleared_catalog_secret_keys.retain(|k| k != key);
        self.mark_form_edited();
    }

    pub fn dismiss_cleared_oauth_field(&mut self, field: &str) {
        self.cleared_oauth_fields.retain(|f| f != field);
        self.mark_form_edited();
    }

    pub fn pending_cleared_oauth_error(&self) -> Option<String> {
        let field = self.cleared_oauth_fields.first()?;
        let label = match field.as_str() {
            "refresh_token" => "리프레시 토큰",
            "client_secret" => "클라이언트 시크릿",
            other => other,
        };
        Some(format!(
            "이전 요청에서 비워진 OAuth 항목({label})을 다시 입력하거나 제외해 주세요."
        ))
    }

    pub fn is_submit_current(&self, request_id: u64) -> bool {
        self.in_flight_submit_id == Some(request_id)
    }

    pub fn on_submit_error(&mut self, request_id: u64, err: String) -> bool {
        if !self.is_submit_current(request_id) {
            return false;
        }
        self.in_flight_submit_id = None;
        self.installing = false;
        self.confirmed_by_owner = false;
        let extra = match self.mode {
            McpInstallModalMode::Catalog => {
                if !self.cleared_catalog_secret_keys.is_empty() {
                    self.step = McpInstallStep::Configure;
                    Some(format!(
                        "비워진 자격 증명({})을 다시 입력하거나 제외해 주세요.",
                        self.cleared_catalog_secret_keys.join(", ")
                    ))
                } else {
                    None
                }
            }
            McpInstallModalMode::OAuth { .. } => self.pending_cleared_oauth_error(),
            McpInstallModalMode::Custom => None,
        };
        self.error_message = Some(match extra {
            Some(hint) => format!("{err}\n{hint}"),
            None => err,
        });
        true
    }

    pub fn edit_active_input(&mut self, op: impl FnOnce(&mut ComposerBuffer) -> bool) -> bool {
        if self.is_busy() {
            return false;
        }
        let active = self.active_field.clone();
        let changed = self.active_composer_mut().map(op).unwrap_or(false);
        if changed {
            if let Some(key) = active {
                match key {
                    ModalInputKey::Secret(sec_key) => {
                        if self
                            .secret_composers
                            .get(&sec_key)
                            .is_some_and(|b| !b.text().trim().is_empty())
                        {
                            self.cleared_catalog_secret_keys.retain(|k| k != &sec_key);
                        }
                    }
                    ModalInputKey::OAuthRefreshToken => {
                        if !self.oauth_refresh_token.text().trim().is_empty() {
                            self.cleared_oauth_fields.retain(|f| f != "refresh_token");
                        }
                    }
                    ModalInputKey::OAuthClientSecret => {
                        if !self.oauth_client_secret.text().trim().is_empty() {
                            self.cleared_oauth_fields.retain(|f| f != "client_secret");
                        }
                    }
                    _ => {}
                }
            }
            self.mark_form_edited();
        }
        changed
    }

    pub fn open_oauth(&mut self, install: &McpMarketplaceInstallView) {
        self.reset();
        self.mode = McpInstallModalMode::OAuth {
            install_id: install.install_id.clone(),
            name: install.title_ko.clone(),
            has_existing: install.oauth.is_some(),
        };
        if let Some(meta) = &install.oauth
            && let Some(cid) = &meta.client_id
        {
            self.oauth_client_id.replace_text_in_range(None, cid);
        }
        self.active_field = Some(ModalInputKey::OAuthAccessToken);
    }

    pub fn clear_secret_inputs(&mut self) {
        for buf in self.secret_composers.values_mut() {
            clear_composer(buf);
        }
        for row in &mut self.custom_secrets {
            clear_composer(&mut row.value);
        }
        clear_composer(&mut self.oauth_access_token);
        clear_composer(&mut self.oauth_refresh_token);
        clear_composer(&mut self.oauth_client_secret);
    }

    pub fn add_custom_secret_row(&mut self) -> u64 {
        let id = self.next_custom_secret_id;
        self.next_custom_secret_id = self.next_custom_secret_id.saturating_add(1);
        self.custom_secrets.push(CustomSecretRow {
            id,
            key: ComposerBuffer::new(),
            value: ComposerBuffer::new(),
        });
        self.mark_form_edited();
        id
    }

    pub fn remove_custom_secret_row(&mut self, row_id: u64) {
        if let Some(pos) = self.custom_secrets.iter().position(|r| r.id == row_id) {
            clear_composer(&mut self.custom_secrets[pos].value);
            self.custom_secrets.remove(pos);
        }
        if matches!(
            self.active_field,
            Some(ModalInputKey::CustomSecretKey(id) | ModalInputKey::CustomSecretValue(id))
                if id == row_id
        ) {
            self.active_field = Some(ModalInputKey::CustomName);
        }
        self.mark_form_edited();
    }

    pub fn set_custom_transport(&mut self, transport: McpMarketplaceTransport) {
        if self.custom_transport == Some(transport) {
            return;
        }
        for row in &mut self.custom_secrets {
            clear_composer(&mut row.value);
        }
        self.custom_secrets.clear();
        self.remember_secrets = false;
        self.custom_transport = Some(transport);
        self.mark_form_edited();
        self.active_field = Some(match transport {
            McpMarketplaceTransport::Stdio => ModalInputKey::CustomCommand,
            McpMarketplaceTransport::StreamableHttp | McpMarketplaceTransport::Sse => {
                ModalInputKey::CustomUrl
            }
        });
    }

    pub fn reset(&mut self) {
        self.clear_secret_inputs();
        self.mode = McpInstallModalMode::Catalog;
        self.entry = None;
        self.existing_install = None;
        self.existing_install_ids.clear();
        self.config_composers.clear();
        self.secret_composers.clear();
        self.custom_name = ComposerBuffer::new();
        self.custom_install_id = ComposerBuffer::new();
        self.custom_transport = None;
        self.custom_command = ComposerBuffer::new();
        self.custom_args = ComposerBuffer::new();
        self.custom_url = ComposerBuffer::new();
        self.custom_secrets.clear();
        self.remember_secrets = false;
        self.oauth_token_endpoint = ComposerBuffer::new();
        self.oauth_client_id = ComposerBuffer::new();
        self.oauth_expires_in = ComposerBuffer::new();
        self.target_providers.clear();
        self.target_providers_touched = false;
        self.target_bot_ids.clear();
        self.sync_native_files = true;
        self.confirmed_by_owner = false;
        self.preview = None;
        self.preview_test_result = None;
        self.cleared_catalog_secret_keys.clear();
        self.cleared_oauth_fields.clear();
        self.step = McpInstallStep::Configure;
        self.active_field = None;
        self.form_rev = self.form_rev.wrapping_add(1);
        self.in_flight_preview_id = None;
        self.in_flight_test_rev = None;
        self.in_flight_submit_id = None;
        self.submitting_preview = false;
        self.testing_connection = false;
        self.installing = false;
        self.error_message = None;
    }

    pub fn active_composer(&self) -> Option<&ComposerBuffer> {
        match self.active_field.as_ref()? {
            ModalInputKey::Config(k) => self.config_composers.get(k),
            ModalInputKey::Secret(k) => self.secret_composers.get(k),
            ModalInputKey::CustomName => Some(&self.custom_name),
            ModalInputKey::CustomInstallId => Some(&self.custom_install_id),
            ModalInputKey::CustomCommand => Some(&self.custom_command),
            ModalInputKey::CustomArgs => Some(&self.custom_args),
            ModalInputKey::CustomUrl => Some(&self.custom_url),
            ModalInputKey::CustomSecretKey(id) => self
                .custom_secrets
                .iter()
                .find(|r| r.id == *id)
                .map(|r| &r.key),
            ModalInputKey::CustomSecretValue(id) => self
                .custom_secrets
                .iter()
                .find(|r| r.id == *id)
                .map(|r| &r.value),
            ModalInputKey::OAuthAccessToken => Some(&self.oauth_access_token),
            ModalInputKey::OAuthRefreshToken => Some(&self.oauth_refresh_token),
            ModalInputKey::OAuthTokenEndpoint => Some(&self.oauth_token_endpoint),
            ModalInputKey::OAuthClientId => Some(&self.oauth_client_id),
            ModalInputKey::OAuthClientSecret => Some(&self.oauth_client_secret),
            ModalInputKey::OAuthExpiresIn => Some(&self.oauth_expires_in),
        }
    }

    pub fn active_composer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        match self.active_field.as_ref()? {
            ModalInputKey::Config(k) => self.config_composers.get_mut(k),
            ModalInputKey::Secret(k) => self.secret_composers.get_mut(k),
            ModalInputKey::CustomName => Some(&mut self.custom_name),
            ModalInputKey::CustomInstallId => Some(&mut self.custom_install_id),
            ModalInputKey::CustomCommand => Some(&mut self.custom_command),
            ModalInputKey::CustomArgs => Some(&mut self.custom_args),
            ModalInputKey::CustomUrl => Some(&mut self.custom_url),
            ModalInputKey::CustomSecretKey(id) => self
                .custom_secrets
                .iter_mut()
                .find(|r| r.id == *id)
                .map(|r| &mut r.key),
            ModalInputKey::CustomSecretValue(id) => self
                .custom_secrets
                .iter_mut()
                .find(|r| r.id == *id)
                .map(|r| &mut r.value),
            ModalInputKey::OAuthAccessToken => Some(&mut self.oauth_access_token),
            ModalInputKey::OAuthRefreshToken => Some(&mut self.oauth_refresh_token),
            ModalInputKey::OAuthTokenEndpoint => Some(&mut self.oauth_token_endpoint),
            ModalInputKey::OAuthClientId => Some(&mut self.oauth_client_id),
            ModalInputKey::OAuthClientSecret => Some(&mut self.oauth_client_secret),
            ModalInputKey::OAuthExpiresIn => Some(&mut self.oauth_expires_in),
        }
    }

    pub fn ordered_input_keys(&self) -> Vec<ModalInputKey> {
        let mut keys = Vec::new();
        match &self.mode {
            McpInstallModalMode::Catalog => {
                if let Some(entry) = &self.entry {
                    for field in &entry.config_fields {
                        keys.push(ModalInputKey::Config(field.key.clone()));
                    }
                    for sec in &entry.required_secrets {
                        keys.push(ModalInputKey::Secret(sec.env_or_header.clone()));
                    }
                }
            }
            McpInstallModalMode::Custom => {
                keys.push(ModalInputKey::CustomName);
                keys.push(ModalInputKey::CustomInstallId);
                match self
                    .custom_transport
                    .unwrap_or(McpMarketplaceTransport::Stdio)
                {
                    McpMarketplaceTransport::Stdio => {
                        keys.push(ModalInputKey::CustomCommand);
                        keys.push(ModalInputKey::CustomArgs);
                    }
                    McpMarketplaceTransport::StreamableHttp | McpMarketplaceTransport::Sse => {
                        keys.push(ModalInputKey::CustomUrl);
                    }
                }
                for row in &self.custom_secrets {
                    keys.push(ModalInputKey::CustomSecretKey(row.id));
                    keys.push(ModalInputKey::CustomSecretValue(row.id));
                }
            }
            McpInstallModalMode::OAuth { .. } => {
                keys.push(ModalInputKey::OAuthAccessToken);
                keys.push(ModalInputKey::OAuthRefreshToken);
                keys.push(ModalInputKey::OAuthTokenEndpoint);
                keys.push(ModalInputKey::OAuthClientId);
                keys.push(ModalInputKey::OAuthClientSecret);
                keys.push(ModalInputKey::OAuthExpiresIn);
            }
        }
        keys
    }

    pub fn collect_custom_secrets(&self) -> Result<BTreeMap<String, String>, String> {
        let mut out = BTreeMap::new();
        for row in &self.custom_secrets {
            let key = row.key.text().trim();
            let val = row.value.text().trim();
            if key.is_empty() && val.is_empty() {
                continue;
            }
            if key.is_empty() {
                return Err("비밀 값 항목의 변수·헤더 이름을 입력해 주세요.".to_string());
            }
            if !is_valid_mcp_secret_key(key) {
                return Err(format!("올바르지 않은 변수·헤더 이름입니다: {key}"));
            }
            if val.is_empty() {
                return Err(format!(
                    "'{key}' 항목의 비밀 값을 다시 입력하거나 행을 삭제해 주세요."
                ));
            }
            out.insert(key.to_string(), val.to_string());
        }
        Ok(out)
    }

    pub fn custom_missing_required_inputs(&self) -> Option<String> {
        let name = self.custom_name.text().trim();
        if name.is_empty() {
            return Some("표시 이름을 입력해 주세요.".to_string());
        }
        let install_id = self.custom_install_id.text().trim();
        if !is_valid_mcp_install_id(install_id) {
            return Some(
                "설치 ID는 영문 소문자·숫자·하이픈만 사용할 수 있습니다 (2~63자).".to_string(),
            );
        }
        if self.existing_install_ids.iter().any(|id| id == install_id) {
            return Some(format!("이미 등록된 설치 ID입니다: {install_id}"));
        }
        let transport = self
            .custom_transport
            .unwrap_or(McpMarketplaceTransport::Stdio);
        match transport {
            McpMarketplaceTransport::Stdio => {
                let cmd = self.custom_command.text().trim();
                if cmd.is_empty() {
                    return Some("실행 명령을 입력해 주세요.".to_string());
                }
                if cmd.bytes().any(|b| b.is_ascii_whitespace()) {
                    return Some(
                        "실행 명령은 공백 없는 단일 실행 파일이어야 합니다. 인자는 아래 칸에 적어 주세요."
                            .to_string(),
                    );
                }
            }
            McpMarketplaceTransport::StreamableHttp | McpMarketplaceTransport::Sse => {
                if let Err(msg) = validate_custom_url(self.custom_url.text()) {
                    return Some(msg);
                }
            }
        }
        if let Err(msg) = self.collect_custom_secrets() {
            return Some(msg);
        }
        if self.target_providers.is_empty() {
            return Some("연결할 코딩 에이전트를 하나 이상 선택해 주세요.".to_string());
        }
        None
    }

    pub fn can_confirm_custom_install(&self) -> bool {
        self.custom_missing_required_inputs().is_none()
            && self.confirmed_by_owner
            && !self.installing
            && !self.testing_connection
            && !matches!(
                self.preview_test_result,
                Some(McpServerTestResult::Err { .. })
            )
    }

    pub fn build_custom_preview_test_request(&self) -> Result<McpCustomPreviewTestRequest, String> {
        if let Some(msg) = self.custom_missing_required_inputs() {
            return Err(msg);
        }
        if !self.confirmed_by_owner {
            return Err("연결 테스트 전에 소유자 확인에 체크해 주세요.".to_string());
        }
        let transport = self
            .custom_transport
            .unwrap_or(McpMarketplaceTransport::Stdio);
        let spec = custom_spec_for(
            transport,
            self.custom_command.text(),
            self.custom_args.text(),
            self.custom_url.text(),
        );
        let secrets = self.collect_custom_secrets()?;
        Ok(McpCustomPreviewTestRequest {
            catalog_id: "custom".to_string(),
            transport,
            spec,
            secrets,
            confirmed_by_owner: true,
        })
    }

    pub fn build_custom_install_request(&self) -> Result<McpCustomInstallRequest, String> {
        if let Some(msg) = self.custom_missing_required_inputs() {
            return Err(msg);
        }
        if !self.confirmed_by_owner {
            return Err("직접 등록하려면 소유자 확인에 체크해 주세요.".to_string());
        }
        let transport = self
            .custom_transport
            .unwrap_or(McpMarketplaceTransport::Stdio);
        let name = self.custom_name.text().trim().to_string();
        let install_id = self.custom_install_id.text().trim().to_string();
        let spec = custom_spec_for(
            transport,
            self.custom_command.text(),
            self.custom_args.text(),
            self.custom_url.text(),
        );
        let secrets = self.collect_custom_secrets()?;
        let remember_secrets = (self.remember_secrets && !secrets.is_empty()).then_some(true);
        Ok(McpCustomInstallRequest {
            catalog_id: "custom".to_string(),
            install_id,
            name: name.clone(),
            title_ko: Some(name),
            transport,
            pinned_version: "custom".to_string(),
            spec_without_secrets: spec,
            secrets,
            confirmed_by_owner: true,
            target_providers: self.target_providers.clone(),
            target_bot_ids: self.target_bot_ids.clone(),
            remember_secrets,
            oauth: None,
        })
    }

    pub fn can_save_oauth_token(&self) -> bool {
        matches!(self.mode, McpInstallModalMode::OAuth { .. })
            && !self.oauth_access_token.text().trim().is_empty()
            && self.pending_cleared_oauth_error().is_none()
            && self.confirmed_by_owner
            && parse_oauth_expiry_seconds(self.oauth_expires_in.text()).is_ok()
            && !self.is_busy()
    }

    pub fn build_oauth_save_request(&self) -> Result<(String, McpOAuthSaveTokenRequest), String> {
        let McpInstallModalMode::OAuth { install_id, .. } = &self.mode else {
            return Err("OAuth 등록 대상 MCP 서버가 선택되지 않았습니다.".to_string());
        };
        let access_token = self.oauth_access_token.text().trim().to_string();
        if access_token.is_empty() {
            return Err("액세스 토큰을 입력해 주세요.".to_string());
        }
        if let Some(err) = self.pending_cleared_oauth_error() {
            return Err(err);
        }
        let expires_in = parse_oauth_expiry_seconds(self.oauth_expires_in.text())?;
        if !self.confirmed_by_owner {
            return Err("OAuth 토큰을 저장하려면 소유자 확인에 체크해 주세요.".to_string());
        }
        let req = McpOAuthSaveTokenRequest {
            confirmed_by_owner: true,
            oauth: McpOAuthTokenPayload {
                access_token,
                refresh_token: trim_non_empty(self.oauth_refresh_token.text()),
                token_endpoint: trim_non_empty(self.oauth_token_endpoint.text()),
                client_id: trim_non_empty(self.oauth_client_id.text()),
                client_secret: trim_non_empty(self.oauth_client_secret.text()),
                expires_in,
                expires_at: None,
                scope: None,
                token_type: None,
            },
            remember_secrets: self.remember_secrets.then_some(true),
        };
        Ok((install_id.clone(), req))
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
        if self.target_providers.is_empty() {
            return Some("연결할 코딩 에이전트를 하나 이상 선택해 주세요.".to_string());
        }
        for key in &self.cleared_catalog_secret_keys {
            let val = self
                .secret_composers
                .get(key)
                .map(|b| b.text().trim())
                .unwrap_or("");
            if val.is_empty() {
                return Some(format!(
                    "이전 요청에서 비워진 자격 증명을 다시 입력하거나 제외해 주세요: {key}"
                ));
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

struct LabeledInputSpec<'a> {
    id: SharedString,
    label: String,
    key: ModalInputKey,
    composer: &'a ComposerBuffer,
    placeholder: String,
    is_secret: bool,
    caret_visible: bool,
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
            ModalInputKey::CustomName => "custom:name".to_string(),
            ModalInputKey::CustomInstallId => "custom:id".to_string(),
            ModalInputKey::CustomCommand => "custom:command".to_string(),
            ModalInputKey::CustomArgs => "custom:args".to_string(),
            ModalInputKey::CustomUrl => "custom:url".to_string(),
            ModalInputKey::CustomSecretKey(id) => format!("custom:skey:{id}"),
            ModalInputKey::CustomSecretValue(id) => format!("custom:sval:{id}"),
            ModalInputKey::OAuthAccessToken => "oauth:access".to_string(),
            ModalInputKey::OAuthRefreshToken => "oauth:refresh".to_string(),
            ModalInputKey::OAuthTokenEndpoint => "oauth:endpoint".to_string(),
            ModalInputKey::OAuthClientId => "oauth:client_id".to_string(),
            ModalInputKey::OAuthClientSecret => "oauth:client_secret".to_string(),
            ModalInputKey::OAuthExpiresIn => "oauth:expires_in".to_string(),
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
        if self.state.is_busy() {
            return;
        }
        match self.state.build_preview_request() {
            Ok(req) => {
                let request_id = self.state.begin_preview();
                (self.callbacks.on_request_preview)(request_id, req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn request_preview_test(&mut self, cx: &mut Context<Self>) {
        if self.state.is_busy() {
            return;
        }
        match self.state.build_preview_test_request() {
            Ok(req) => {
                let rev = self.state.begin_test();
                (self.callbacks.on_test_preview)(rev, req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn submit_install(&mut self, cx: &mut Context<Self>) {
        if self.state.is_busy() {
            return;
        }
        match self.state.build_install_request() {
            Ok(req) => {
                self.state.clear_catalog_secrets_for_submit();
                let request_id = self.state.begin_submit();
                (self.callbacks.on_confirm_install)(request_id, req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn request_custom_test(&mut self, cx: &mut Context<Self>) {
        if self.state.is_busy() {
            return;
        }
        match self.state.build_custom_preview_test_request() {
            Ok(req) => {
                let rev = self.state.begin_test();
                (self.callbacks.on_test_custom)(rev, req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn submit_custom_install(&mut self, cx: &mut Context<Self>) {
        if self.state.is_busy() {
            return;
        }
        match self.state.build_custom_install_request() {
            Ok(req) => {
                self.state.clear_secret_inputs();
                let request_id = self.state.begin_submit();
                (self.callbacks.on_confirm_custom_install)(request_id, req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn submit_oauth_token(&mut self, cx: &mut Context<Self>) {
        if self.state.is_busy() {
            return;
        }
        match self.state.build_oauth_save_request() {
            Ok((install_id, req)) => {
                self.state.clear_oauth_secrets_for_submit();
                let request_id = self.state.begin_submit();
                (self.callbacks.on_save_oauth_token)(request_id, install_id, req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn render_labeled_input(
        &self,
        spec: LabeledInputSpec<'_>,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let is_active = self.state.active_field.as_ref() == Some(&spec.key);
        let click_key = spec.key.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child(spec.label),
            )
            .child(
                div()
                    .id(spec.id)
                    .w_full()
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
                        storage_key: Self::field_storage_key(&spec.key),
                        palette,
                        placeholder: spec.placeholder,
                        text: spec.composer.text().to_string(),
                        selected: spec.composer.selected_range(),
                        marked: spec.composer.marked_range(),
                        is_secret: spec.is_secret,
                        is_active,
                        modal_focused: spec.caret_visible,
                    }),
            )
    }

    fn render_target_bot_scope_section(
        &self,
        id_prefix: &'static str,
        busy: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if self.state.bot_options.is_empty() {
            return None;
        }
        let bot_scope =
            crate::connections_hub::McpBotScope::from_target_bot_ids(&self.state.target_bot_ids);
        let all_allowed_active = self.state.target_bot_ids.is_empty();
        let mut bots_row = render_fixed_wrap_row_tight().child(
            div()
                .id(SharedString::from(format!("{id_prefix}-all-allowed")))
                .px(px(space::S2_5U))
                .py(px(space::S1U))
                .rounded(px(radius::PILL))
                .bg(if all_allowed_active {
                    rgb(palette.s3)
                } else {
                    rgb(palette.s2)
                })
                .border_1()
                .border_color(if all_allowed_active {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if busy {
                    rgb(palette.fg4)
                } else if all_allowed_active {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg3)
                })
                .when(!busy, |d| d.cursor_pointer())
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.state.is_busy() {
                        return;
                    }
                    this.state.clear_target_bots();
                    cx.notify();
                }))
                .child(crate::connections_hub::MCP_SCOPE_ALL_ALLOWED_LABEL),
        );
        for (idx, (bot_id, bot_title)) in self.state.bot_options.iter().enumerate() {
            let active = self.state.target_bot_ids.iter().any(|id| id == bot_id);
            let id_clone = bot_id.clone();
            bots_row = bots_row.child(
                div()
                    .id(SharedString::from(format!("{id_prefix}-{idx}")))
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
                    .text_color(if busy {
                        rgb(palette.fg4)
                    } else if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .when(!busy, |d| d.cursor_pointer())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.state.is_busy() {
                            return;
                        }
                        this.state.toggle_target_bot(&id_clone);
                        cx.notify();
                    }))
                    .child(format!("선택한 봇 · {bot_title}")),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg2))
                                .child("적용 봇 범위"),
                        )
                        .child(status_pill(
                            palette,
                            "●",
                            bot_scope.label(),
                            StatusTone::Idle,
                        )),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(bot_scope.detail()),
                )
                .child(bots_row),
        )
    }

    fn render_custom_modal(
        &mut self,
        palette: &'static ThemePalette,
        caret_visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let transport = self
            .state
            .custom_transport
            .unwrap_or(McpMarketplaceTransport::Stdio);
        let busy = self.state.testing_connection || self.state.installing;
        let can_submit = self.state.can_confirm_custom_install();
        let test_ok_or_none = !matches!(
            self.state.preview_test_result,
            Some(McpServerTestResult::Err { .. })
        );
        let can_test = self.state.custom_missing_required_inputs().is_none()
            && self.state.confirmed_by_owner
            && !busy;
        let (cta_bg, cta_fg) = primary_action_style(palette, can_submit);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_close_header = self.callbacks.on_close.clone();
        let on_close_footer = self.callbacks.on_close.clone();

        let mut body = div().flex().flex_col().gap(px(space::S3U));
        body = body
            .child(self.render_labeled_input(
                LabeledInputSpec {
                    id: SharedString::from("mcp-custom-name"),
                    label: "표시 이름 (필수)".to_string(),
                    key: ModalInputKey::CustomName,
                    composer: &self.state.custom_name,
                    placeholder: "예: 사내 검색 MCP".to_string(),
                    is_secret: false,
                    caret_visible,
                },
                palette,
                cx,
            ))
            .child(self.render_labeled_input(
                LabeledInputSpec {
                    id: SharedString::from("mcp-custom-id"),
                    label: "설치 ID (영문 소문자·숫자·하이픈)".to_string(),
                    key: ModalInputKey::CustomInstallId,
                    composer: &self.state.custom_install_id,
                    placeholder: "예: internal-search".to_string(),
                    is_secret: false,
                    caret_visible,
                },
                palette,
                cx,
            ));

        let mut transport_row = render_fixed_wrap_row_tight();
        for (idx, (t, label)) in [
            (McpMarketplaceTransport::Stdio, "stdio"),
            (McpMarketplaceTransport::StreamableHttp, "streamable-http"),
            (McpMarketplaceTransport::Sse, "sse"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = transport == t;
            transport_row = transport_row.child(
                div()
                    .id(("mcp-custom-transport", idx))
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
                        if this.state.is_busy() {
                            return;
                        }
                        this.state.set_custom_transport(t);
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg2))
                        .child("전송 방식"),
                )
                .child(transport_row),
        );

        match transport {
            McpMarketplaceTransport::Stdio => {
                body = body
                    .child(self.render_labeled_input(
                        LabeledInputSpec {
                            id: SharedString::from("mcp-custom-command"),
                            label: "실행 명령 (필수)".to_string(),
                            key: ModalInputKey::CustomCommand,
                            composer: &self.state.custom_command,
                            placeholder: "예: npx".to_string(),
                            is_secret: false,
                            caret_visible,
                        },
                        palette,
                        cx,
                    ))
                    .child(self.render_labeled_input(
                        LabeledInputSpec {
                            id: SharedString::from("mcp-custom-args"),
                            label: "실행 인자 (공백 구분 · 선택)".to_string(),
                            key: ModalInputKey::CustomArgs,
                            composer: &self.state.custom_args,
                            placeholder: "예: -y @scope/mcp-server@1.0.0".to_string(),
                            is_secret: false,
                            caret_visible,
                        },
                        palette,
                        cx,
                    ));
            }
            McpMarketplaceTransport::StreamableHttp | McpMarketplaceTransport::Sse => {
                body = body.child(self.render_labeled_input(
                    LabeledInputSpec {
                        id: SharedString::from("mcp-custom-url"),
                        label: "서버 URL (필수)".to_string(),
                        key: ModalInputKey::CustomUrl,
                        composer: &self.state.custom_url,
                        placeholder: "https://mcp.example.com/mcp".to_string(),
                        is_secret: false,
                        caret_visible,
                    },
                    palette,
                    cx,
                ));
            }
        }

        let secret_header = if transport == McpMarketplaceTransport::Stdio {
            "환경 변수 · 시크릿 (Vault 분리 보관)"
        } else {
            "HTTP 헤더 · 시크릿 (Vault 분리 보관)"
        };
        let key_placeholder = if transport == McpMarketplaceTransport::Stdio {
            "변수명 (예: API_KEY)"
        } else {
            "헤더명 (예: Authorization)"
        };
        let mut secrets_col = div().flex().flex_col().gap(px(space::S2U)).child(
            render_fixed_row_between()
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg2))
                        .child(secret_header),
                )
                .child(
                    div()
                        .id("mcp-custom-secret-add")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.state.is_busy() {
                                return;
                            }
                            let new_id = this.state.add_custom_secret_row();
                            this.switch_field(ModalInputKey::CustomSecretKey(new_id), window, cx);
                        }))
                        .child("+ 항목 추가"),
                ),
        );
        for row in &self.state.custom_secrets {
            let row_id = row.id;
            let key_field = ModalInputKey::CustomSecretKey(row_id);
            let val_field = ModalInputKey::CustomSecretValue(row_id);
            let key_active = self.state.active_field.as_ref() == Some(&key_field);
            let val_active = self.state.active_field.as_ref() == Some(&val_field);
            let key_click = key_field.clone();
            let val_click = val_field.clone();
            secrets_col = secrets_col.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .id(SharedString::from(format!("mcp-custom-skey-{row_id}")))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if key_active {
                                palette.active_border()
                            } else {
                                rgba(palette.line)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.switch_field(key_click.clone(), window, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(ModalInputHook {
                                modal: cx.entity(),
                                storage_key: Self::field_storage_key(&key_field),
                                palette,
                                placeholder: key_placeholder.to_string(),
                                text: row.key.text().to_string(),
                                selected: row.key.selected_range(),
                                marked: row.key.marked_range(),
                                is_secret: false,
                                is_active: key_active,
                                modal_focused: caret_visible,
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("mcp-custom-sval-{row_id}")))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if val_active {
                                palette.active_border()
                            } else {
                                rgba(palette.line)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.switch_field(val_click.clone(), window, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(ModalInputHook {
                                modal: cx.entity(),
                                storage_key: Self::field_storage_key(&val_field),
                                palette,
                                placeholder: "비밀 값 (제출 후 즉시 지움)".to_string(),
                                text: row.value.text().to_string(),
                                selected: row.value.selected_range(),
                                marked: row.value.marked_range(),
                                is_secret: true,
                                is_active: val_active,
                                modal_focused: caret_visible,
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("mcp-custom-sdel-{row_id}")))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(danger_bg)
                            .border_1()
                            .border_color(danger_border)
                            .text_size(px(type_scale::XS2))
                            .text_color(danger_fg)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.is_busy() {
                                    return;
                                }
                                this.state.remove_custom_secret_row(row_id);
                                cx.notify();
                            }))
                            .child("삭제"),
                    ),
            );
        }
        if !self.state.custom_secrets.is_empty() {
            secrets_col = secrets_col.child(
                div()
                    .id("mcp-custom-remember-secrets")
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.state.is_busy() {
                            return;
                        }
                        this.state.remember_secrets = !this.state.remember_secrets;
                        this.state.mark_form_edited();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::XS))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(if self.state.remember_secrets {
                                palette.active_border()
                            } else {
                                rgba(palette.line)
                            })
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .child(if self.state.remember_secrets {
                                "✓"
                            } else {
                                " "
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child("재시작 후에도 Vault에 암호화 보관 (기본: 메모리 전용)"),
                    ),
            );
        }
        body = body.child(secrets_col);

        let mut providers_row = render_fixed_wrap_row_tight();
        for (idx, target) in McpMarketplaceProviderTarget::from_registry(&self.state.registry)
            .into_iter()
            .enumerate()
        {
            let active = self.state.target_providers.contains(&target);
            let chosen = target.clone();
            providers_row = providers_row.child(
                div()
                    .id(("mcp-custom-provider", idx))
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
                        if this.state.is_busy() {
                            return;
                        }
                        if let Some(pos) = this
                            .state
                            .target_providers
                            .iter()
                            .position(|p| *p == chosen)
                        {
                            this.state.target_providers.remove(pos);
                        } else {
                            this.state.target_providers.push(chosen.clone());
                        }
                        this.state.target_providers_touched = true;
                        this.state.mark_form_edited();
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
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg2))
                        .child("연결할 코딩 에이전트"),
                )
                .child(providers_row),
        );

        if let Some(bot_scope_section) = self.render_target_bot_scope_section(
            "mcp-custom-target-bot",
            self.state.is_busy(),
            palette,
            cx,
        ) {
            body = body.child(bot_scope_section);
        }

        if let Some(test_res) = &self.state.preview_test_result {
            body = body.child(match test_res {
                McpServerTestResult::Ok { tool_count, .. } => div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.done))
                    .child(format!("연결 확인됨 ({tool_count}개 도구)")),
                McpServerTestResult::Err { error, .. } => div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.failed))
                    .child(format!("연결 테스트 실패: {error}")),
            });
        }

        body = body.child(
            div()
                .id("mcp-custom-owner-confirm")
                .w_full()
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
                    if this.state.is_busy() {
                        return;
                    }
                    this.state.confirmed_by_owner = !this.state.confirmed_by_owner;
                    this.state.error_message = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::XS))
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
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("직접 추가한 명령·URL·비밀 보관 방식을 확인했으며 소유자로 등록을 승인합니다."),
                ),
        );

        let footer = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .pt(px(space::S1U))
            .child(
                div()
                    .id("mcp-custom-cancel")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(if busy {
                        rgb(palette.fg4)
                    } else {
                        rgb(palette.fg2)
                    })
                    .when(!busy, |d| d.cursor_pointer())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.state.is_busy() {
                            return;
                        }
                        this.state.reset();
                        on_close_footer();
                        cx.notify();
                    }))
                    .child("취소"),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("mcp-custom-test-btn")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if can_test {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg4)
                            })
                            .when(can_test, |d| d.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if can_test {
                                    this.request_custom_test(cx);
                                } else {
                                    this.state.error_message =
                                        this.state.custom_missing_required_inputs().or_else(|| {
                                            (!this.state.confirmed_by_owner).then(|| {
                                                "연결 테스트 전에 소유자 확인에 체크해 주세요."
                                                    .to_string()
                                            })
                                        });
                                    cx.notify();
                                }
                            }))
                            .child(if self.state.testing_connection {
                                "테스트 중…"
                            } else {
                                "연결 테스트"
                            }),
                    )
                    .child(
                        div()
                            .id("mcp-custom-submit")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S3_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(cta_bg)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cta_fg)
                            .when(can_submit, |d| d.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if can_submit && test_ok_or_none {
                                    this.submit_custom_install(cx);
                                } else {
                                    this.state.error_message =
                                        this.state.custom_missing_required_inputs().or_else(|| {
                                            (!this.state.confirmed_by_owner).then(|| {
                                                "직접 등록하려면 소유자 확인에 체크해 주세요."
                                                    .to_string()
                                            })
                                        });
                                    cx.notify();
                                }
                            }))
                            .child(if self.state.installing {
                                "등록 중…"
                            } else {
                                "직접 등록"
                            }),
                    ),
            );

        let mut modal = div()
            .id("mcp-custom-modal")
            .relative()
            .key_context("McpInstallModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(component_size::COMPOSER_MAX_WIDTH))
            .max_h(
                (window.viewport_size().height - px(space::S8U)).clamp(
                    px(component_size::COMPOSER_PANEL),
                    px(component_size::COMPOSER_MAX_WIDTH),
                ),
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
            .gap(px(space::S3U))
            .child(
                render_fixed_row_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::TITLE))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("직접 추가 (Custom MCP)"),
                    )
                    .child(
                        div()
                            .id("mcp-custom-close-x")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS2))
                            .text_color(if busy {
                                rgb(palette.fg4)
                            } else {
                                rgb(palette.fg3)
                            })
                            .when(!busy, |d| d.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.is_busy() {
                                    return;
                                }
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
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child("로컬 소유자 확인과 연결 테스트 통과 후에만 세션·봇에 첨부됩니다. 비밀 값은 Vault에 분리 보관합니다."),
            )
            .child(crate::ui_components::render_block_scroll_viewport(
                "mcp-custom-body-scroll",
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
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        modal.child(footer.flex_shrink_0())
    }

    fn render_oauth_modal(
        &mut self,
        name: String,
        has_existing: bool,
        palette: &'static ThemePalette,
        caret_visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let can_save = self.state.can_save_oauth_token();
        let expiry_err = parse_oauth_expiry_seconds(self.state.oauth_expires_in.text()).err();
        let (cta_bg, cta_fg) = primary_action_style(palette, can_save);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_close_header = self.callbacks.on_close.clone();
        let on_close_footer = self.callbacks.on_close.clone();
        let title = if has_existing {
            format!("{name} · OAuth 재등록")
        } else {
            format!("{name} · OAuth 등록")
        };

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(self.render_labeled_input(
                LabeledInputSpec {
                    id: SharedString::from("mcp-oauth-access-token"),
                    label: "액세스 토큰 (필수)".to_string(),
                    key: ModalInputKey::OAuthAccessToken,
                    composer: &self.state.oauth_access_token,
                    placeholder: "토큰 입력 (제출 후 즉시 지움)".to_string(),
                    is_secret: true,
                    caret_visible,
                },
                palette,
                cx,
            ))
            .child(self.render_labeled_input(
                LabeledInputSpec {
                    id: SharedString::from("mcp-oauth-refresh-token"),
                    label: "리프레시 토큰 (선택)".to_string(),
                    key: ModalInputKey::OAuthRefreshToken,
                    composer: &self.state.oauth_refresh_token,
                    placeholder: "자동 갱신용 토큰 (선택)".to_string(),
                    is_secret: true,
                    caret_visible,
                },
                palette,
                cx,
            ))
            .child(self.render_labeled_input(
                LabeledInputSpec {
                    id: SharedString::from("mcp-oauth-token-endpoint"),
                    label: "토큰 엔드포인트 URL (선택)".to_string(),
                    key: ModalInputKey::OAuthTokenEndpoint,
                    composer: &self.state.oauth_token_endpoint,
                    placeholder: "https://auth.example.com/oauth/token".to_string(),
                    is_secret: false,
                    caret_visible,
                },
                palette,
                cx,
            ))
            .child(self.render_labeled_input(
                LabeledInputSpec {
                    id: SharedString::from("mcp-oauth-client-id"),
                    label: "클라이언트 ID (선택)".to_string(),
                    key: ModalInputKey::OAuthClientId,
                    composer: &self.state.oauth_client_id,
                    placeholder: "OAuth client_id".to_string(),
                    is_secret: false,
                    caret_visible,
                },
                palette,
                cx,
            ))
            .child(self.render_labeled_input(
                LabeledInputSpec {
                    id: SharedString::from("mcp-oauth-client-secret"),
                    label: "클라이언트 시크릿 (선택)".to_string(),
                    key: ModalInputKey::OAuthClientSecret,
                    composer: &self.state.oauth_client_secret,
                    placeholder: "OAuth client_secret (제출 후 즉시 지움)".to_string(),
                    is_secret: true,
                    caret_visible,
                },
                palette,
                cx,
            ))
            .child(self.render_labeled_input(
                LabeledInputSpec {
                    id: SharedString::from("mcp-oauth-expires-in"),
                    label: "만료 시간(초 · 선택)".to_string(),
                    key: ModalInputKey::OAuthExpiresIn,
                    composer: &self.state.oauth_expires_in,
                    placeholder: "예: 3600".to_string(),
                    is_secret: false,
                    caret_visible,
                },
                palette,
                cx,
            ));

        if let Some(msg) = expiry_err {
            body = body.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.failed))
                    .child(msg),
            );
        }

        body = body.child(
            div()
                .id("mcp-oauth-remember-secrets")
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.state.is_busy() {
                        return;
                    }
                    this.state.remember_secrets = !this.state.remember_secrets;
                    this.state.mark_form_edited();
                    cx.notify();
                }))
                .child(
                    div()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::XS))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(if self.state.remember_secrets {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg))
                        .child(if self.state.remember_secrets {
                            "✓"
                        } else {
                            " "
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child("재시작 후에도 Vault에 암호화 보관 (기본: 메모리 전용)"),
                ),
        );

        for field in self.state.cleared_oauth_fields.clone() {
            let field_label = match field.as_str() {
                "refresh_token" => "리프레시 토큰",
                "client_secret" => "클라이언트 시크릿",
                other => other,
            };
            body = body.child(
                div()
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::SM))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.needs_rim_border())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .child(format!(
                                "이전 제출에서 비워진 {field_label} 항목을 다시 입력하거나 제외해 주세요."
                            )),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("mcp-oauth-skip-{field}")))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.is_busy() {
                                    return;
                                }
                                this.state.dismiss_cleared_oauth_field(&field);
                                cx.notify();
                            }))
                            .child("제외하고 진행"),
                    ),
            );
        }

        body = body.child(
            div()
                .id("mcp-oauth-owner-confirm")
                .w_full()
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
                    if this.state.is_busy() {
                        return;
                    }
                    this.state.confirmed_by_owner = !this.state.confirmed_by_owner;
                    this.state.error_message = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::XS))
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
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("원격 MCP OAuth 자격 증명 저장을 소유자로 승인합니다."),
                ),
        );

        let footer = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .pt(px(space::S1U))
            .child(
                div()
                    .id("mcp-oauth-cancel")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(if self.state.is_busy() {
                        rgb(palette.fg4)
                    } else {
                        rgb(palette.fg2)
                    })
                    .when(!self.state.is_busy(), |d| d.cursor_pointer())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.state.is_busy() {
                            return;
                        }
                        this.state.reset();
                        on_close_footer();
                        cx.notify();
                    }))
                    .child("취소"),
            )
            .child(
                div()
                    .id("mcp-oauth-submit")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S3_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(cta_bg)
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cta_fg)
                    .when(can_save, |d| d.cursor_pointer())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if can_save {
                            this.submit_oauth_token(cx);
                        } else {
                            this.state.error_message = Some(
                                "액세스 토큰 입력, 만료 시간 형식 확인, 소유자 승인 체크가 필요합니다."
                                    .to_string(),
                            );
                            cx.notify();
                        }
                    }))
                    .child(if self.state.installing {
                        "저장 중…"
                    } else {
                        "OAuth 토큰 저장"
                    }),
            );

        let mut modal = div()
            .id("mcp-oauth-modal")
            .relative()
            .key_context("McpInstallModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(component_size::COMPOSER_MAX_WIDTH))
            .max_h((window.viewport_size().height - px(space::S8U)).clamp(
                px(component_size::COMPOSER_PANEL),
                px(component_size::COMPOSER_MAX_WIDTH),
            ))
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s3))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_fixed_row_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::TITLE))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(title),
                    )
                    .child(
                        div()
                            .id("mcp-oauth-close-x")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS2))
                            .text_color(if self.state.is_busy() {
                                rgb(palette.fg4)
                            } else {
                                rgb(palette.fg3)
                            })
                            .when(!self.state.is_busy(), |d| d.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.is_busy() {
                                    return;
                                }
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
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child("토큰 원문은 저장 후 다시 표시되지 않으며 Vault에 격리 보관됩니다."),
            )
            .child(crate::ui_components::render_block_scroll_viewport(
                "mcp-oauth-body-scroll",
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
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        modal.child(footer.flex_shrink_0())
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
                if is_composing || self.state.is_busy() {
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
                if self.state.edit_active_input(ComposerBuffer::backspace) {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if is_composing {
                    return;
                }
                if self.state.edit_active_input(ComposerBuffer::delete) {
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
            if self.state.edit_active_input(|c| {
                let before = c.text().to_string();
                c.replace_text_in_range(None, &single_line);
                c.text() != before
            }) {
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
        if self.state.edit_active_input(|c| {
            let before = c.text().to_string();
            c.replace_text_in_range(range_utf16, text);
            c.text() != before
        }) {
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
        if self.state.edit_active_input(|c| {
            let before = c.text().to_string();
            let before_mark = c.marked_range();
            c.replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
            c.text() != before || c.marked_range() != before_mark
        }) {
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

        match self.state.mode.clone() {
            McpInstallModalMode::Custom => {
                return self
                    .render_custom_modal(palette, caret_visible, window, cx)
                    .into_any_element();
            }
            McpInstallModalMode::OAuth {
                name, has_existing, ..
            } => {
                return self
                    .render_oauth_modal(name, has_existing, palette, caret_visible, window, cx)
                    .into_any_element();
            }
            McpInstallModalMode::Catalog => {}
        }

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
                .child("선택된 항목이 없습니다.")
                .into_any_element();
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

                for key in self.state.cleared_catalog_secret_keys.clone() {
                    body = body.child(
                        div()
                            .w_full()
                            .p(px(space::S2U))
                            .rounded(px(radius::SM))
                            .bg(palette.tint_bg(palette.needs))
                            .border_1()
                            .border_color(palette.needs_rim_border())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg))
                                    .child(format!(
                                        "이전 제출에서 비워진 자격 증명({key})을 다시 입력하거나 제외해 주세요."
                                    )),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-sec-skip-{key}")))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.state.is_busy() {
                                            return;
                                        }
                                        this.state.dismiss_cleared_catalog_secret(&key);
                                        cx.notify();
                                    }))
                                    .child("제외하고 진행"),
                            ),
                    );
                }

                let mut providers_row = render_fixed_wrap_row_tight();
                for (idx, target) in
                    McpMarketplaceProviderTarget::from_registry(&self.state.registry)
                        .into_iter()
                        .enumerate()
                {
                    let active = self.state.target_providers.contains(&target);
                    let chosen = target.clone();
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
                            .text_color(if busy {
                                rgb(palette.fg4)
                            } else if active {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg3)
                            })
                            .when(!busy, |d| d.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.is_busy() {
                                    return;
                                }
                                if let Some(pos) = this
                                    .state
                                    .target_providers
                                    .iter()
                                    .position(|p| *p == chosen)
                                {
                                    this.state.target_providers.remove(pos);
                                } else {
                                    this.state.target_providers.push(chosen.clone());
                                }
                                this.state.target_providers_touched = true;
                                this.state.mark_form_edited();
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

                if let Some(bot_scope_section) =
                    self.render_target_bot_scope_section("mcp-target-bot", busy, palette, cx)
                {
                    body = body.child(bot_scope_section);
                }

                body = body.child(
                    div()
                        .id("mcp-sync-native-toggle")
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .when(!busy, |d| d.cursor_pointer())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.state.is_busy() {
                                return;
                            }
                            this.state.sync_native_files = !this.state.sync_native_files;
                            this.state.mark_form_edited();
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
                        .when(!busy, |d| d.cursor_pointer())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.state.is_busy() {
                                return;
                            }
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
                        .text_color(if busy {
                            rgb(palette.fg4)
                        } else {
                            rgb(palette.fg2)
                        })
                        .when(!busy, |d| d.cursor_pointer())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.state.is_busy() {
                                return;
                            }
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
                        .when(!busy, |d| d.cursor_pointer())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.state.is_busy() {
                                return;
                            }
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
                            .when(!busy, |d| d.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.is_busy() {
                                    return;
                                }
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

        modal.child(footer.flex_shrink_0()).into_any_element()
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
            target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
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
        assert_eq!(
            McpMarketplaceProviderTarget::from_registry(&state.registry)
                .into_iter()
                .map(|target| target.id().to_string())
                .collect::<Vec<_>>(),
            vec!["claude", "codex", "agy"]
        );

        state.set_registry(ProviderRegistry::new(vec![
            provider("acme-ai", "Acme AI"),
            provider("beta-cli", "Beta CLI"),
        ]));
        assert_eq!(
            state.native_sync_label(),
            "네이티브 설정 파일 동기화 (Acme AI / Beta CLI)"
        );
        state.open(sample_entry_with_secret(), None, Vec::new());
        assert_eq!(
            state.target_providers,
            vec![McpMarketplaceProviderTarget::new("acme-ai")]
        );
        state.open_custom(Vec::new(), Vec::new());
        assert_eq!(
            state.target_providers,
            vec![McpMarketplaceProviderTarget::new("acme-ai")]
        );
    }

    #[test]
    fn can_confirm_install_requires_preview_and_owner_checkbox() {
        let mut state = McpInstallModalState::default();
        state.set_registry(ProviderRegistry::new(vec![ProviderDescriptorDto {
            id: "acme-ai".to_string(),
            display_name: "Acme AI".to_string(),
            enabled: true,
            ..Default::default()
        }]));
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
    fn late_registry_backfills_default_target_and_catalog_blocks_empty_targets() {
        let mut state = McpInstallModalState::default();
        state.open(sample_entry_with_secret(), None, Vec::new());
        if let Some(buf) = state.secret_composers.get_mut("GITHUB_TOKEN") {
            buf.replace_text_in_range(None, "ghp_secret12345");
        }
        assert!(state.target_providers.is_empty());
        assert!(state.missing_required_inputs().is_some());
        state.preview = Some(sample_preview(true));
        state.step = McpInstallStep::Confirm;
        state.confirmed_by_owner = true;
        assert!(!state.can_confirm_install());

        state.set_registry(ProviderRegistry::new(vec![ProviderDescriptorDto {
            id: "acme-ai".to_string(),
            display_name: "Acme AI".to_string(),
            enabled: true,
            ..Default::default()
        }]));
        assert_eq!(
            state.target_providers,
            vec![McpMarketplaceProviderTarget::new("acme-ai")]
        );
        assert!(state.can_confirm_install());

        state.target_providers.clear();
        state.target_providers_touched = true;
        state.set_registry(ProviderRegistry::new(vec![ProviderDescriptorDto {
            id: "beta-cli".to_string(),
            display_name: "Beta CLI".to_string(),
            enabled: true,
            ..Default::default()
        }]));
        assert!(state.target_providers.is_empty());
        assert!(!state.can_confirm_install());

        let existing = McpMarketplaceInstallView {
            install_id: "existing-empty".to_string(),
            catalog_id: "github".to_string(),
            name: "GitHub".to_string(),
            title_ko: "GitHub".to_string(),
            publisher: "GitHub".to_string(),
            trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
            category: McpMarketplaceCategory::DevCode,
            transport: McpMarketplaceTransport::StreamableHttp,
            risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
            pinned_version: "1.0.0".to_string(),
            enabled: true,
            spec_without_secrets: McpServerSpec::Http {
                url: "https://mcp.example.com/mcp".to_string(),
                headers: None,
                enabled: None,
            },
            vault_refs: BTreeMap::new(),
            target_providers: Vec::new(),
            target_bot_ids: Vec::new(),
            tool_manifest_sha256: None,
            last_test_ok: None,
            last_test_error: None,
            last_tool_count: None,
            discovered_tools: Vec::new(),
            installed_at: 1,
            updated_at: 2,
            owner_confirmed: true,
            oauth: None,
        };
        let mut edit_state = McpInstallModalState::default();
        edit_state.open(sample_entry_with_secret(), Some(existing), Vec::new());
        edit_state.set_registry(ProviderRegistry::new(vec![ProviderDescriptorDto {
            id: "acme-ai".to_string(),
            display_name: "Acme AI".to_string(),
            enabled: true,
            ..Default::default()
        }]));
        assert!(edit_state.target_providers.is_empty());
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

    #[test]
    fn custom_mcp_validation_and_secret_clearing() {
        let mut state = McpInstallModalState::default();
        state.set_registry(ProviderRegistry::new(vec![ProviderDescriptorDto {
            id: "acme-ai".to_string(),
            display_name: "Acme AI".to_string(),
            enabled: true,
            ..Default::default()
        }]));
        state.open_custom(vec!["taken-id".to_string()], Vec::new());

        assert!(state.custom_missing_required_inputs().is_some());
        assert!(!state.can_confirm_custom_install());
        assert!(state.build_custom_install_request().is_err());

        state.custom_name.replace_text_in_range(None, "사내 검색");
        state
            .custom_install_id
            .replace_text_in_range(None, "taken-id");
        state.custom_command.replace_text_in_range(None, "npx");
        assert!(
            state
                .custom_missing_required_inputs()
                .expect("duplicate id")
                .contains("taken-id")
        );

        state.custom_install_id = ComposerBuffer::new();
        state
            .custom_install_id
            .replace_text_in_range(None, "internal-search");
        state
            .custom_args
            .replace_text_in_range(None, "-y @scope/pkg@1.0.0");
        let row_id = state.add_custom_secret_row();
        state.custom_secrets[0]
            .key
            .replace_text_in_range(None, "API_KEY");
        state.custom_secrets[0]
            .value
            .replace_text_in_range(None, "sk-test-secret-value");
        state.remember_secrets = true;
        assert!(!state.can_confirm_custom_install());
        state.confirmed_by_owner = true;
        assert!(state.can_confirm_custom_install());

        let req = state
            .build_custom_install_request()
            .expect("build custom request");
        assert_eq!(req.catalog_id, "custom");
        assert!(req.confirmed_by_owner);
        assert_eq!(req.transport, McpMarketplaceTransport::Stdio);
        assert_eq!(req.remember_secrets, Some(true));
        assert_eq!(
            req.secrets.get("API_KEY").map(String::as_str),
            Some("sk-test-secret-value")
        );
        assert_eq!(
            req.spec_without_secrets,
            McpServerSpec::Stdio {
                command: "npx".to_string(),
                args: vec!["-y".to_string(), "@scope/pkg@1.0.0".to_string()],
                env: None,
                cwd: None,
                enabled: None,
            }
        );

        state.set_custom_transport(McpMarketplaceTransport::StreamableHttp);
        assert!(state.custom_secrets.is_empty());
        assert!(!state.remember_secrets);
        assert!(!state.confirmed_by_owner);
        assert!(state.custom_missing_required_inputs().is_some());

        state
            .custom_url
            .replace_text_in_range(None, "ftp://invalid.example.com/mcp");
        assert!(state.custom_missing_required_inputs().is_some());
        state.custom_url = ComposerBuffer::new();
        state
            .custom_url
            .replace_text_in_range(None, "https://mcp.example.com/v1");
        let row2 = state.add_custom_secret_row();
        assert_ne!(row_id, row2);
        state.custom_secrets[0]
            .key
            .replace_text_in_range(None, "Authorization");
        state.custom_secrets[0]
            .value
            .replace_text_in_range(None, "Bearer hidden");
        state.clear_secret_inputs();
        assert!(state.custom_secrets[0].value.text().is_empty());

        state.confirmed_by_owner = true;
        state.preview_test_result = Some(McpServerTestResult::Err {
            ok: false,
            duration_ms: 5,
            stage: "connect".to_string(),
            error: "boom".to_string(),
            timed_out: false,
            stderr_tail: None,
            note: None,
        });
        assert!(!state.can_confirm_custom_install());
    }

    #[test]
    fn oauth_modal_validation_and_secret_clearing() {
        let install = McpMarketplaceInstallView {
            install_id: "remote-mcp".to_string(),
            catalog_id: "custom".to_string(),
            name: "Remote".to_string(),
            title_ko: "원격 MCP".to_string(),
            publisher: "custom".to_string(),
            trust_tier: McpMarketplaceTrustTier::CommunityPinned,
            category: McpMarketplaceCategory::DevCode,
            transport: McpMarketplaceTransport::StreamableHttp,
            risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
            pinned_version: "custom".to_string(),
            enabled: true,
            spec_without_secrets: McpServerSpec::Http {
                url: "https://mcp.example.com/mcp".to_string(),
                headers: None,
                enabled: None,
            },
            vault_refs: BTreeMap::new(),
            target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
            target_bot_ids: Vec::new(),
            tool_manifest_sha256: None,
            last_test_ok: None,
            last_test_error: None,
            last_tool_count: None,
            discovered_tools: Vec::new(),
            installed_at: 1,
            updated_at: 2,
            owner_confirmed: true,
            oauth: None,
        };

        let mut state = McpInstallModalState::default();
        state.open_oauth(&install);
        assert!(!state.can_save_oauth_token());

        state
            .oauth_access_token
            .replace_text_in_range(None, "tok-access-123");
        state
            .oauth_refresh_token
            .replace_text_in_range(None, "tok-refresh-456");
        state
            .oauth_client_secret
            .replace_text_in_range(None, "tok-secret-789");
        state.oauth_expires_in.replace_text_in_range(None, "bad");
        state.confirmed_by_owner = true;
        assert!(!state.can_save_oauth_token());
        assert!(state.build_oauth_save_request().is_err());

        state.oauth_expires_in = ComposerBuffer::new();
        state.oauth_expires_in.replace_text_in_range(None, "3600");
        assert!(state.can_save_oauth_token());
        let (id, req) = state
            .build_oauth_save_request()
            .expect("build oauth request");
        assert_eq!(id, "remote-mcp");
        assert!(req.confirmed_by_owner);
        assert_eq!(req.oauth.expires_in, Some(3600));
        let dbg = format!("{req:?}");
        assert!(!dbg.contains("tok-access-123"));
        assert!(!dbg.contains("tok-refresh-456"));
        assert!(!dbg.contains("tok-secret-789"));

        state.clear_secret_inputs();
        assert!(state.oauth_access_token.text().is_empty());
        assert!(state.oauth_refresh_token.text().is_empty());
        assert!(state.oauth_client_secret.text().is_empty());
    }

    #[test]
    fn r2_edit_invalidation_revision_guard_empty_secret_and_masked_debug() {
        let mut state = McpInstallModalState::default();
        state.open_custom(Vec::new(), Vec::new());
        state.custom_name.replace_text_in_range(None, "테스트");
        state
            .custom_install_id
            .replace_text_in_range(None, "test-mcp");
        state.custom_command.replace_text_in_range(None, "npx");
        state.add_custom_secret_row();
        state.custom_secrets[0]
            .key
            .replace_text_in_range(None, "API_KEY");
        assert!(
            state
                .collect_custom_secrets()
                .expect_err("empty secret value with key must error")
                .contains("API_KEY")
        );
        state.custom_secrets[0]
            .value
            .replace_text_in_range(None, "super-secret-plain-999");
        let dbg = format!("{state:?}");
        assert!(!dbg.contains("super-secret-plain-999"));
        assert!(dbg.contains("[REDACTED]"));

        state.confirmed_by_owner = true;
        let stale_rev = state.begin_test();
        state.active_field = Some(ModalInputKey::CustomName);
        assert!(!state.edit_active_input(|c| {
            c.replace_text_in_range(None, "!");
            true
        }));
        assert!(state.is_busy());
        assert!(state.apply_test_result(
            stale_rev,
            Ok(McpServerTestResult::Err {
                ok: false,
                duration_ms: 1,
                stage: "probe".to_string(),
                error: "err".to_string(),
                timed_out: false,
                stderr_tail: None,
                note: None,
            }),
        ));
        assert!(state.edit_active_input(|c| {
            c.replace_text_in_range(None, "!");
            true
        }));
        assert!(!state.confirmed_by_owner);
        assert!(state.preview_test_result.is_none());
        assert!(!state.apply_test_result(
            stale_rev,
            Ok(McpServerTestResult::Err {
                ok: false,
                duration_ms: 1,
                stage: "late".to_string(),
                error: "stale".to_string(),
                timed_out: false,
                stderr_tail: None,
                note: None,
            }),
        ));

        let submit_id = state.begin_submit();
        assert!(!state.on_submit_error(submit_id + 1, "stale".to_string()));
        assert!(state.installing);
        assert!(state.on_submit_error(submit_id, "server 403".to_string()));
        assert!(!state.installing);
        assert!(!state.confirmed_by_owner);
        assert_eq!(state.error_message.as_deref(), Some("server 403"));

        let install = McpMarketplaceInstallView {
            install_id: "remote-mcp".to_string(),
            catalog_id: "custom".to_string(),
            name: "Remote".to_string(),
            title_ko: "원격 MCP".to_string(),
            publisher: "custom".to_string(),
            trust_tier: McpMarketplaceTrustTier::CommunityPinned,
            category: McpMarketplaceCategory::DevCode,
            transport: McpMarketplaceTransport::StreamableHttp,
            risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
            pinned_version: "custom".to_string(),
            enabled: true,
            spec_without_secrets: McpServerSpec::Http {
                url: "https://mcp.example.com/mcp".to_string(),
                headers: None,
                enabled: None,
            },
            vault_refs: BTreeMap::new(),
            target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
            target_bot_ids: Vec::new(),
            tool_manifest_sha256: None,
            last_test_ok: None,
            last_test_error: None,
            last_tool_count: None,
            discovered_tools: Vec::new(),
            installed_at: 1,
            updated_at: 2,
            owner_confirmed: true,
            oauth: Some(desk_protocol::McpOAuthMetadata {
                auth_status: desk_protocol::McpOAuthAuthStatus::Connected,
                has_refresh_token: true,
                expires_at: None,
                token_type: Some("Bearer".to_string()),
                scope: None,
                client_id: Some("cid-prefill".to_string()),
                token_endpoint: Some("https://auth.example.com/oauth/token".to_string()),
                last_refreshed_at: None,
                last_refresh_error_code: None,
            }),
        };
        state.open_oauth(&install);
        assert!(state.oauth_token_endpoint.text().is_empty());
        assert_eq!(state.oauth_client_id.text(), "cid-prefill");
    }

    #[test]
    fn r3_cleared_catalog_and_oauth_secrets_and_preview_id_guard() {
        let mut state = McpInstallModalState::default();
        state.open(sample_entry_with_secret(), None, Vec::new());
        let p_id = state.begin_preview();
        assert!(!state.apply_preview_result(p_id + 1, Ok(sample_preview(true))));
        assert!(state.submitting_preview);
        assert!(state.apply_preview_result(p_id, Ok(sample_preview(true))));
        assert!(!state.submitting_preview);
        assert_eq!(state.step, McpInstallStep::Confirm);

        if let Some(buf) = state.secret_composers.get_mut("GITHUB_TOKEN") {
            buf.replace_text_in_range(None, "ghp_retry_secret");
        }
        state.confirmed_by_owner = true;
        state.clear_catalog_secrets_for_submit();
        assert_eq!(state.cleared_catalog_secret_keys, vec!["GITHUB_TOKEN"]);
        let s_id = state.begin_submit();
        assert!(state.on_submit_error(s_id, "403 forbidden".to_string()));
        assert_eq!(state.step, McpInstallStep::Configure);
        assert!(!state.confirmed_by_owner);
        assert!(state.missing_required_inputs().is_some());
        assert!(!state.can_confirm_install());
        state.dismiss_cleared_catalog_secret("GITHUB_TOKEN");
        assert!(state.cleared_catalog_secret_keys.is_empty());

        let install = McpMarketplaceInstallView {
            install_id: "remote-mcp".to_string(),
            catalog_id: "custom".to_string(),
            name: "Remote".to_string(),
            title_ko: "원격 MCP".to_string(),
            publisher: "custom".to_string(),
            trust_tier: McpMarketplaceTrustTier::CommunityPinned,
            category: McpMarketplaceCategory::DevCode,
            transport: McpMarketplaceTransport::StreamableHttp,
            risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
            pinned_version: "custom".to_string(),
            enabled: true,
            spec_without_secrets: McpServerSpec::Http {
                url: "https://mcp.example.com/mcp".to_string(),
                headers: None,
                enabled: None,
            },
            vault_refs: BTreeMap::new(),
            target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
            target_bot_ids: Vec::new(),
            tool_manifest_sha256: None,
            last_test_ok: None,
            last_test_error: None,
            last_tool_count: None,
            discovered_tools: Vec::new(),
            installed_at: 1,
            updated_at: 2,
            owner_confirmed: true,
            oauth: None,
        };
        state.open_oauth(&install);
        state
            .oauth_access_token
            .replace_text_in_range(None, "acc-1");
        state
            .oauth_refresh_token
            .replace_text_in_range(None, "ref-1");
        state
            .oauth_client_secret
            .replace_text_in_range(None, "cs-1");
        state.confirmed_by_owner = true;
        state.clear_oauth_secrets_for_submit();
        assert_eq!(
            state.cleared_oauth_fields,
            vec!["refresh_token", "client_secret"]
        );
        let o_id = state.begin_submit();
        assert!(state.on_submit_error(o_id, "400 invalid".to_string()));
        assert!(!state.can_save_oauth_token());
        state
            .oauth_access_token
            .replace_text_in_range(None, "acc-2");
        state.confirmed_by_owner = true;
        assert!(state.build_oauth_save_request().is_err());

        state.active_field = Some(ModalInputKey::OAuthRefreshToken);
        assert!(state.edit_active_input(|c| {
            c.replace_text_in_range(None, "ref-2");
            true
        }));
        assert_eq!(state.cleared_oauth_fields, vec!["client_secret"]);
        state.dismiss_cleared_oauth_field("client_secret");
        state.confirmed_by_owner = true;
        assert!(state.can_save_oauth_token());
        assert!(state.build_oauth_save_request().is_ok());
    }

    #[test]
    fn target_bot_scope_toggle_and_clear_update_catalog_and_custom_requests() {
        let bots = vec![
            ("bot-a".to_string(), "Bot A".to_string()),
            ("bot-b".to_string(), "Bot B".to_string()),
        ];

        let mut catalog = McpInstallModalState::default();
        catalog.open(sample_entry_with_secret(), None, bots.clone());
        catalog.target_providers = vec![McpMarketplaceProviderTarget::new("claude")];
        catalog
            .secret_composers
            .get_mut("GITHUB_TOKEN")
            .expect("github token composer")
            .replace_text_in_range(None, "ghp_test");
        assert!(catalog.target_bot_ids.is_empty());

        catalog.toggle_target_bot("bot-a");
        catalog.toggle_target_bot("bot-b");
        assert_eq!(catalog.target_bot_ids, vec!["bot-a", "bot-b"]);
        catalog.toggle_target_bot("bot-a");
        assert_eq!(catalog.target_bot_ids, vec!["bot-b"]);

        let preview_req = catalog.build_preview_request().expect("preview request");
        assert_eq!(preview_req.target_bot_ids, vec!["bot-b"]);
        catalog.preview = Some(sample_preview(true));
        catalog.confirmed_by_owner = true;
        let install_req = catalog.build_install_request().expect("install request");
        assert_eq!(install_req.target_bot_ids, Some(vec!["bot-b".to_string()]));

        catalog.clear_target_bots();
        assert!(catalog.target_bot_ids.is_empty());
        assert!(!catalog.confirmed_by_owner);
        catalog.confirmed_by_owner = true;
        let cleared_install = catalog.build_install_request().expect("cleared install");
        assert_eq!(cleared_install.target_bot_ids, Some(Vec::new()));

        let mut custom = McpInstallModalState::default();
        custom.open_custom(Vec::new(), bots);
        custom.target_providers = vec![McpMarketplaceProviderTarget::new("claude")];
        custom.custom_name.replace_text_in_range(None, "Custom MCP");
        custom
            .custom_install_id
            .replace_text_in_range(None, "custom-mcp");
        custom.custom_command.replace_text_in_range(None, "npx");
        custom.toggle_target_bot("bot-a");
        custom.confirmed_by_owner = true;
        let custom_req = custom
            .build_custom_install_request()
            .expect("custom install request");
        assert_eq!(custom_req.target_bot_ids, vec!["bot-a"]);

        custom.clear_target_bots();
        assert!(custom.target_bot_ids.is_empty());
        custom.confirmed_by_owner = true;
        let custom_cleared = custom
            .build_custom_install_request()
            .expect("custom install cleared");
        assert!(custom_cleared.target_bot_ids.is_empty());
    }
}
