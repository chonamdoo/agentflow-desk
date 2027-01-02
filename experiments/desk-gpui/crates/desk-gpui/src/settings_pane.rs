use crate::theme::{component_size, dim};
use crate::ui_components::{
    render_fill_column_wide, render_fixed_column_md, render_section_stack, render_wrap_row,
    render_wrap_row_between, render_wrap_row_between_clamped,
    render_wrap_row_between_tight_clamped, render_wrap_row_tight_clamped,
};
use desk_ui_kit::lang_format;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    AfReviewApiError, AfReviewMutationResponse, AfReviewStatusResponse, AfState, Capabilities,
    CapabilityId, CapabilityState, ComputerStatusDto, CustomModelEntry, DeskClient,
    GitHubConnectionResponse, IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT,
    IDLE_COMPACTION_MIN_USED_PERCENT_CEILING, IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR,
    ImageEnginesResponse, ImageTestResponse, LimitResumeMode, MAX_RESPONSE_STYLE_CUSTOM_CHARS,
    NetworkPutRequest, NetworkSettingsResponse, NotificationCategories, PermissionProbeState,
    Project, ProjectPatchResult, ProjectSettingsPatch, ProviderAccountWithStatus, ProviderInfo,
    RESPONSE_STYLE_PRESETS, RateLimitWindow, RemoteDevice, ResponseStyleSettings,
    SecretsListResponse, SettingsDocument, SetupStatusResponse, TokenSaverLevel,
    UpdateAfReviewFloorRequest, UpdateAfReviewPolicyRequest, UpdateMode, UpdateNotesResponse,
    UpdateStatusResponse, VoiceInventoryResponse, is_limit_resume_split_available,
    is_valid_http_endpoint_host, validate_network_password, validate_secret_key,
};
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, UTF16Selection, Window, actions, div, prelude::*, px, rgb,
    rgba, size,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::banners::capability_reason;
use crate::composer::{
    ComposerBuffer, CursorBlink, SingleLineInputContent, SingleLineInputStyle,
    paint_single_line_input, request_single_line_input_layout, shape_single_line_input,
};
use crate::icons::{IconName, icon_svg};
use crate::model_picker::{PickerProvider, parse_picker_providers};
use crate::settings_code_review::{
    CodeReviewCallbacks, CodeReviewRenderInputs, CodeReviewSettingsState,
    render_code_review_settings,
};
use crate::theme::{
    ACTIVE_OS_SHORTCUT_LABEL, IS_MACOS, MONO_FONT_FAMILY, ShortcutMods, StatusTone, ThemeMode,
    ThemePalette, border, danger_pill_colors, format_shortcut_for_os, kbd_chip, opacity,
    primary_action_style, radius, space, status_pill, type_scale, well_surface,
};
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::nara::{
    NaraDisplayLang, NaraFormRow, PartState, RowState, UiCopyKey, apply_nara_row_style,
    nara_form_with_slot,
};
use crate::ui_components::{
    device_scope_summary, format_remote_device_name, render_device_scope_pill,
};

#[path = "settings_about.rs"]
pub(crate) mod settings_about;
#[path = "settings_auto_context.rs"]
pub(crate) mod settings_auto_context;
#[path = "settings_permission_scope.rs"]
pub(crate) mod settings_permission_scope;
#[path = "settings_privacy.rs"]
mod settings_privacy;
#[path = "settings_reply_style.rs"]
mod settings_reply_style;

pub use settings_permission_scope::{
    PermissionScopeEvalState, PermissionScopeSessionContext, PermissionScopeTarget,
};

actions!(desk_settings_pane, [SettingsPanePaste]);

pub(crate) type SettingsLayoutProbe = Rc<RefCell<Vec<(String, Bounds<Pixels>)>>>;

/// Available native sections inside `SettingsPane`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    General,
    Models,
    CodeReview,
    Environment,
    Media,
    UpdatesNetwork,
    Shortcuts,
    About,
}

impl SettingsTab {
    /// Ordered tabs rendered in the Settings navigation bar.
    pub const ALL: [SettingsTab; 8] = [
        SettingsTab::General,
        SettingsTab::Models,
        SettingsTab::CodeReview,
        SettingsTab::Environment,
        SettingsTab::Media,
        SettingsTab::UpdatesNetwork,
        SettingsTab::Shortcuts,
        SettingsTab::About,
    ];

    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::General => UiCopyKey::SettingsTabGeneral.text(lang),
            Self::Models => UiCopyKey::SettingsTabModels.text(lang),
            Self::CodeReview => UiCopyKey::SettingsTabCodeReview.text(lang),
            Self::Environment => UiCopyKey::SettingsTabEnvironment.text(lang),
            Self::Media => UiCopyKey::SettingsTabMedia.text(lang),
            Self::UpdatesNetwork => UiCopyKey::SettingsTabUpdatesNetwork.text(lang),
            Self::Shortcuts => UiCopyKey::SettingsTabShortcuts.text(lang),
            Self::About => UiCopyKey::SettingsTabAbout.text(lang),
        }
    }
}

/// Active text input fields inside `SettingsPane`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTextField {
    PersonalExample,
    PersonalDraftRequest,
    PersonalDraftBody,
    ResponseStyleCustom,
    GlobalCompactionThreshold,
    IdleCompactionMinUsed,
    CustomModelId,
    CustomModelLabel,
    HttpEndpointHost,
    SecretKey,
    SecretValue,
    NetworkPassword,
    ProjectCodeScopeGlobs,
    NoticesSearch,
}

#[derive(Clone, Copy)]
struct SettingsInputSpec {
    id: &'static str,
    field: SettingsTextField,
    placeholder: &'static str,
    masked: bool,
}

pub type PatchSettingsWithLangSeqCallback = Arc<dyn Fn(Value, Option<u64>) -> bool + Send + Sync>;

/// Callbacks bridging `SettingsPane` user actions to `BackendController`.
#[derive(Clone)]
pub struct SettingsPaneCallbacks {
    pub on_toggle_theme: Arc<dyn Fn() + Send + Sync>,
    pub on_patch_settings: Arc<dyn Fn(Value) -> bool + Send + Sync>,
    pub on_patch_settings_with_lang_seq: Option<PatchSettingsWithLangSeqCallback>,
    pub on_patch_project: Arc<dyn Fn(String, ProjectSettingsPatch) + Send + Sync>,
    pub on_refresh_provider_models: Arc<dyn Fn(String) + Send + Sync>,
    pub on_refresh_secrets: Arc<dyn Fn() + Send + Sync>,
    pub on_put_secret: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_delete_secret: Arc<dyn Fn(String) + Send + Sync>,
    pub on_refresh_af_state: Arc<dyn Fn() + Send + Sync>,
    pub on_refresh_computer_status: Arc<dyn Fn() + Send + Sync>,
    pub on_open_computer_permissions: Arc<dyn Fn(String) + Send + Sync>,
    pub on_reset_computer_permissions: Arc<dyn Fn() + Send + Sync>,
    pub on_refresh_updates: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_fetch_update_notes: Arc<dyn Fn(Option<String>) + Send + Sync>,
    pub on_install_update: Arc<dyn Fn() + Send + Sync>,
    pub on_restart_update: Arc<dyn Fn() + Send + Sync>,
    pub on_rollback_update: Arc<dyn Fn() + Send + Sync>,
    pub on_refresh_image_engines: Arc<dyn Fn(Option<String>) + Send + Sync>,
    pub on_test_image_generation: Arc<dyn Fn(Option<String>) + Send + Sync>,
    pub on_refresh_voice: Arc<dyn Fn() + Send + Sync>,
    pub on_refresh_github: Arc<dyn Fn() + Send + Sync>,
    pub on_set_network_password: Arc<dyn Fn(String) + Send + Sync>,
    pub on_update_network: Arc<dyn Fn(NetworkPutRequest) + Send + Sync>,
    pub on_refresh_network_devices: Arc<dyn Fn() + Send + Sync>,
    pub on_revoke_network_device: Arc<dyn Fn(String) + Send + Sync>,
    pub on_revoke_all_network_devices: Arc<dyn Fn() + Send + Sync>,
    pub on_open_af_workflow: Arc<dyn Fn(String) + Send + Sync>,
    pub on_load_code_review_status:
        Arc<dyn Fn(Option<Capabilities>, String, bool, u64) + Send + Sync>,
    pub on_save_code_review_policy:
        Arc<dyn Fn(Option<Capabilities>, UpdateAfReviewPolicyRequest, u64) + Send + Sync>,
    pub on_set_code_review_floor:
        Arc<dyn Fn(Option<Capabilities>, UpdateAfReviewFloorRequest, u64) + Send + Sync>,
    pub on_open_provider_accounts: Arc<dyn Fn() + Send + Sync>,
    pub on_open_cli_updates: Arc<dyn Fn() + Send + Sync>,
    pub on_open_updates: Arc<dyn Fn() + Send + Sync>,
    pub on_evaluate_policy: Arc<
        dyn Fn(u64, u64, PermissionScopeTarget, desk_protocol::PolicyEvaluateRequest) + Send + Sync,
    >,
    pub on_load_permission_scope_session:
        Arc<dyn Fn(u64, u64, PermissionScopeTarget, String) + Send + Sync>,
    pub on_open_install_origin_recovery: Arc<dyn Fn() + Send + Sync>,
}

impl Default for SettingsPaneCallbacks {
    fn default() -> Self {
        Self {
            on_toggle_theme: Arc::new(|| {}),
            on_patch_settings: Arc::new(|_| true),
            on_patch_settings_with_lang_seq: None,
            on_patch_project: Arc::new(|_, _| {}),
            on_refresh_provider_models: Arc::new(|_| {}),
            on_refresh_secrets: Arc::new(|| {}),
            on_put_secret: Arc::new(|_, _| {}),
            on_delete_secret: Arc::new(|_| {}),
            on_refresh_af_state: Arc::new(|| {}),
            on_refresh_computer_status: Arc::new(|| {}),
            on_open_computer_permissions: Arc::new(|_| {}),
            on_reset_computer_permissions: Arc::new(|| {}),
            on_refresh_updates: Arc::new(|_| {}),
            on_fetch_update_notes: Arc::new(|_| {}),
            on_install_update: Arc::new(|| {}),
            on_restart_update: Arc::new(|| {}),
            on_rollback_update: Arc::new(|| {}),
            on_refresh_image_engines: Arc::new(|_| {}),
            on_test_image_generation: Arc::new(|_| {}),
            on_refresh_voice: Arc::new(|| {}),
            on_refresh_github: Arc::new(|| {}),
            on_set_network_password: Arc::new(|_| {}),
            on_update_network: Arc::new(|_| {}),
            on_refresh_network_devices: Arc::new(|| {}),
            on_revoke_network_device: Arc::new(|_| {}),
            on_revoke_all_network_devices: Arc::new(|| {}),
            on_open_af_workflow: Arc::new(|_| {}),
            on_load_code_review_status: Arc::new(|_, _, _, _| {}),
            on_save_code_review_policy: Arc::new(|_, _, _| {}),
            on_set_code_review_floor: Arc::new(|_, _, _| {}),
            on_open_provider_accounts: Arc::new(|| {}),
            on_open_cli_updates: Arc::new(|| {}),
            on_open_updates: Arc::new(|| {}),
            on_evaluate_policy: Arc::new(|_, _, _, _| {}),
            on_load_permission_scope_session: Arc::new(|_, _, _, _| {}),
            on_open_install_origin_recovery: Arc::new(|| {}),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShortcutGroup {
    General,
    Navigation,
    Panels,
    Composer,
}

impl ShortcutGroup {
    const ALL: [ShortcutGroup; 4] = [
        ShortcutGroup::General,
        ShortcutGroup::Navigation,
        ShortcutGroup::Panels,
        ShortcutGroup::Composer,
    ];

    fn title_ko(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::General => lang.text("일반", "General"),
            Self::Navigation => lang.text("탐색", "Navigation"),
            Self::Panels => lang.text("패널", "Panels"),
            Self::Composer => lang.text("작성기", "Composer"),
        }
    }
}

pub(crate) struct ShortcutCheatsheetEntry {
    pub(crate) group: ShortcutGroup,
    pub(crate) label_ko: &'static str,
    pub(crate) label_en: &'static str,
    pub(crate) mods: ShortcutMods,
    pub(crate) key: &'static str,
    pub(crate) binding_keystroke: Option<&'static str>,
}

pub(crate) const SHORTCUT_ENTRIES: &[ShortcutCheatsheetEntry] = &[
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::General,
        label_ko: "전체 검색 · 명령 팔레트",
        label_en: "Search everything · Command palette",
        mods: ShortcutMods::PRIMARY,
        key: "K",
        binding_keystroke: Some("secondary-k"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "프로젝트 전환",
        label_en: "Switch project",
        mods: ShortcutMods::PRIMARY,
        key: "P",
        binding_keystroke: Some("secondary-p"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "프로젝트 없이 받는 곳 선택",
        label_en: "Choose recipient on Chat",
        mods: ShortcutMods::PRIMARY_SHIFT,
        key: "P",
        binding_keystroke: Some("secondary-shift-p"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::General,
        label_ko: "새 작업 시작",
        label_en: "Start new work",
        mods: ShortcutMods::PRIMARY,
        key: "N",
        binding_keystroke: Some("secondary-n"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::General,
        label_ko: "설정 열기",
        label_en: "Open Settings",
        mods: ShortcutMods::PRIMARY,
        key: ",",
        binding_keystroke: Some("secondary-,"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::General,
        label_ko: "라이트 · 다크 테마 전환",
        label_en: "Switch light · dark theme",
        mods: ShortcutMods::PRIMARY_SHIFT,
        key: "T",
        binding_keystroke: Some("secondary-shift-t"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::General,
        label_ko: "창 닫기",
        label_en: "Close window",
        mods: ShortcutMods::PRIMARY,
        key: "W",
        binding_keystroke: Some("secondary-w"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::General,
        label_ko: "앱 종료",
        label_en: "Quit app",
        mods: ShortcutMods::PRIMARY,
        key: "Q",
        binding_keystroke: Some("secondary-q"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "사이드바 작업 목록",
        label_en: "Work list in sidebar",
        mods: ShortcutMods::PRIMARY,
        key: "1",
        binding_keystroke: Some("secondary-1"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "대화 스레드",
        label_en: "Chat thread",
        mods: ShortcutMods::PRIMARY,
        key: "2",
        binding_keystroke: Some("secondary-2"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "총괄",
        label_en: "Chat · Orchestrator",
        mods: ShortcutMods::PRIMARY,
        key: "3",
        binding_keystroke: Some("secondary-3"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "우측 변경사항",
        label_en: "Changes on the right",
        mods: ShortcutMods::PRIMARY,
        key: "4",
        binding_keystroke: Some("secondary-4"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "수신함 · 확인 필요",
        label_en: "Inbox · Needs you",
        mods: ShortcutMods::PRIMARY,
        key: "5",
        binding_keystroke: Some("secondary-5"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "봇 목록",
        label_en: "Bot list",
        mods: ShortcutMods::PRIMARY,
        key: "6",
        binding_keystroke: Some("secondary-6"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "이전 프로젝트",
        label_en: "Previous project",
        mods: ShortcutMods::PRIMARY_SHIFT,
        key: "↑",
        binding_keystroke: Some("secondary-shift-up"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Navigation,
        label_ko: "다음 프로젝트",
        label_en: "Next project",
        mods: ShortcutMods::PRIMARY_SHIFT,
        key: "↓",
        binding_keystroke: Some("secondary-shift-down"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Panels,
        label_ko: "사이드바 토글",
        label_en: "Toggle sidebar",
        mods: ShortcutMods::PRIMARY,
        key: "\\",
        binding_keystroke: Some("secondary-\\"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Panels,
        label_ko: "웹 콘솔 열기",
        label_en: "Open web console",
        mods: ShortcutMods::PRIMARY_SHIFT,
        key: "W",
        binding_keystroke: Some("secondary-shift-w"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Panels,
        label_ko: "대화 내 찾기",
        label_en: "Find in chat",
        mods: ShortcutMods::PRIMARY,
        key: "F",
        binding_keystroke: Some("secondary-f"),
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Composer,
        label_ko: "메시지 전송 (실행 중 대기열)",
        label_en: "Send message (queues while running)",
        mods: ShortcutMods {
            primary: false,
            ctrl: false,
            alt: false,
            shift: false,
        },
        key: "Enter",
        binding_keystroke: None,
    },
    ShortcutCheatsheetEntry {
        group: ShortcutGroup::Composer,
        label_ko: "줄바꿈",
        label_en: "New line",
        mods: ShortcutMods {
            primary: false,
            ctrl: false,
            alt: false,
            shift: true,
        },
        key: "Shift+Enter",
        binding_keystroke: None,
    },
];

const BUILTIN_SECRET_KEYS: &[(&str, &str, &str)] = &[
    (
        "openai.apiKey",
        "OpenAI API 키 (이미지 생성 · 음성 받아쓰기)",
        "OpenAI API key (images · dictation)",
    ),
    (
        "gemini.apiKey",
        "Gemini API 키 (이미지 생성)",
        "Gemini API key (images)",
    ),
    (
        "elevenlabs.apiKey",
        "ElevenLabs API 키 (음성 합성 · 받아쓰기)",
        "ElevenLabs API key (speech · dictation)",
    ),
];

const AUTONOMY_LEVEL_CARDS: &[(&str, [&str; 2], [&str; 2])] = &[
    (
        "read_only",
        ["읽기 전용", "Read only"],
        [
            "파일을 읽고 점검만 하며 수정·커밋·푸시는 하지 않습니다.",
            "Only reads and checks files. It doesn't edit, commit, or push.",
        ],
    ),
    (
        "supervised",
        ["승인 필요", "Ask first"],
        [
            "모든 파일 수정과 명령 실행 전에 사람 승인을 요청합니다.",
            "Asks a person before every file edit and command.",
        ],
    ),
    (
        "auto",
        [
            "자동 · 워크스페이스 편집 (기본 권장)",
            "Auto · workspace edits (recommended)",
        ],
        [
            "작업트리 안의 파일 편집과 일반 명령을 자동으로 허용합니다. 무인 스케줄·외부 봇은 별도로 보호됩니다.",
            "Allows file edits and ordinary commands inside the worktree. Unattended schedules and external bots are protected separately.",
        ],
    ),
    (
        "full",
        [
            "전체 허용 (위험 · 모든 확인 건너뛰기)",
            "Full access (risky · skips all confirmations)",
        ],
        [
            "확인 창과 샌드박스 제한을 건너뛰고 모든 도구를 바로 실행합니다. 신뢰할 수 있는 작업에만 사용하세요.",
            "Runs every tool right away, without confirmations or sandbox limits. Use it only for work you trust.",
        ],
    ),
];

fn autonomy_badge_spec(
    level: &str,
    lang: NaraDisplayLang,
) -> (&'static str, &'static str, StatusTone) {
    match level {
        "read_only" => ("○", lang.text("읽기만", "Read only"), StatusTone::Idle),
        "supervised" => (
            "●",
            lang.text("매번 확인", "Ask every time"),
            StatusTone::Needs,
        ),
        "auto" => ("✓", lang.text("기본 권장", "Recommended"), StatusTone::Done),
        "full" => ("!", lang.text("위험", "Risky"), StatusTone::Failed),
        _ => ("•", lang.text("기타", "Other"), StatusTone::Idle),
    }
}

fn normalize_autonomy_level(raw: Option<&str>) -> Option<&'static str> {
    let trimmed = raw?.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "read_only" | "readonly" | "read-only" => Some("read_only"),
        "supervised" => Some("supervised"),
        "auto" => Some("auto"),
        "full" => Some("full"),
        _ => None,
    }
}

fn resolve_project_autonomy(proj: &Project, global_default: &str) -> String {
    normalize_autonomy_level(proj.autonomy.as_deref())
        .or_else(|| normalize_autonomy_level(Some(global_default)))
        .unwrap_or("auto")
        .to_string()
}

fn autonomy_label(level: &str, lang: NaraDisplayLang) -> &str {
    AUTONOMY_LEVEL_CARDS
        .iter()
        .find(|(id, _, _)| *id == level)
        .map(|(_, title, _)| lang.text(title[0], title[1]))
        .unwrap_or(level)
}

#[derive(Debug, Clone, Default)]
struct SettingsSyncState {
    confirmed: SettingsDocument,
    pending_patches: usize,
}

impl SettingsSyncState {
    fn apply_patch_dispatch(&mut self, current: &mut SettingsDocument, dispatched: bool) -> bool {
        if dispatched {
            self.pending_patches = self.pending_patches.saturating_add(1);
            true
        } else {
            if self.pending_patches == 0 {
                *current = self.confirmed.clone();
            }
            false
        }
    }

    fn apply_snapshot(&mut self, current: &mut SettingsDocument, incoming: SettingsDocument) {
        if self.pending_patches > 0 {
            return;
        }
        self.confirmed = incoming.clone();
        *current = incoming;
    }

    fn apply_settings_document(
        &mut self,
        current: &mut SettingsDocument,
        incoming: SettingsDocument,
        from_patch: bool,
    ) {
        self.confirmed = incoming.clone();
        if from_patch {
            self.pending_patches = self.pending_patches.saturating_sub(1);
        }
        if self.pending_patches == 0 {
            *current = incoming;
        }
    }

    fn apply_settings_error(&mut self, current: &mut SettingsDocument, from_patch: bool) -> bool {
        if !from_patch || self.pending_patches == 0 {
            return false;
        }
        self.pending_patches = self.pending_patches.saturating_sub(1);
        if self.pending_patches == 0 {
            *current = self.confirmed.clone();
        }
        true
    }
}

#[derive(Debug, Clone, Default)]
struct ResponseStyleUiState {
    confirmed: ResponseStyleSettings,
    pending_patch: bool,
    custom_editor_open: bool,
}

impl ResponseStyleUiState {
    fn is_custom_editor_visible(&self, current: &ResponseStyleSettings) -> bool {
        self.custom_editor_open || current.normalized_preset() == "custom"
    }

    fn apply_snapshot(
        &mut self,
        current: &mut ResponseStyleSettings,
        incoming: ResponseStyleSettings,
        active_field: Option<SettingsTextField>,
        input: &mut ComposerBuffer,
    ) {
        if self.pending_patch {
            return;
        }
        self.confirmed = incoming.clone();
        *current = incoming;
        if current.normalized_preset() == "custom" {
            self.custom_editor_open = true;
        }
        if !self.custom_editor_open
            || (active_field != Some(SettingsTextField::ResponseStyleCustom)
                && input.text().is_empty()
                && !current.custom_text.is_empty())
        {
            sync_response_style_custom_buffer(active_field, &current.custom_text, input);
        }
    }

    fn apply_settings_document(
        &mut self,
        current: &mut ResponseStyleSettings,
        incoming: ResponseStyleSettings,
        active_field: Option<SettingsTextField>,
        input: &mut ComposerBuffer,
    ) -> bool {
        self.confirmed = incoming.clone();
        *current = incoming;
        let was_pending = self.pending_patch;
        self.pending_patch = false;
        if current.normalized_preset() == "custom" {
            self.custom_editor_open = true;
        } else if was_pending {
            self.custom_editor_open = false;
        }
        if !self.custom_editor_open
            || was_pending
            || (active_field != Some(SettingsTextField::ResponseStyleCustom)
                && input.text().is_empty()
                && !current.custom_text.is_empty())
        {
            sync_response_style_custom_buffer(active_field, &current.custom_text, input);
        }
        was_pending
    }

    fn apply_settings_error(&mut self, current: &mut ResponseStyleSettings) -> bool {
        if !self.pending_patch {
            return false;
        }
        self.pending_patch = false;
        *current = self.confirmed.clone();
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotificationCategoryKey {
    NeedsYou,
    Failure,
    TurnCompleted,
    Factory,
    Automation,
}

impl NotificationCategoryKey {
    const LEGACY_ALL: [Self; 4] = [
        Self::NeedsYou,
        Self::Failure,
        Self::Factory,
        Self::Automation,
    ];
    const ALL_WITH_TURN_COMPLETED: [Self; 5] = [
        Self::NeedsYou,
        Self::Failure,
        Self::TurnCompleted,
        Self::Factory,
        Self::Automation,
    ];

    fn visible(supports_turn_completed: bool) -> &'static [Self] {
        if supports_turn_completed {
            &Self::ALL_WITH_TURN_COMPLETED
        } else {
            &Self::LEGACY_ALL
        }
    }

    fn bit(self) -> u8 {
        match self {
            Self::NeedsYou => 1 << 0,
            Self::Failure => 1 << 1,
            Self::TurnCompleted => 1 << 2,
            Self::Factory => 1 << 3,
            Self::Automation => 1 << 4,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs_you",
            Self::Failure => "failure",
            Self::TurnCompleted => "turn_completed",
            Self::Factory => "factory",
            Self::Automation => "automation",
        }
    }

    fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::NeedsYou => lang.text("확인 필요", "Needs you"),
            Self::Failure => lang.text("실패", "Failures"),
            Self::TurnCompleted => lang.text("일반 대화 완료", "Regular chat completions"),
            Self::Factory => lang.text("팩토리 활동", "Factory activity"),
            Self::Automation => lang.text("자동화", "Automations"),
        }
    }

    fn description(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::NeedsYou => lang.text(
                "병합해야 하는 PR, 확인이 필요한 결정, 충돌, 예산 보류 항목이에요.",
                "PRs to merge, decisions that need review, conflicts, and items held at budget.",
            ),
            Self::Failure => lang.text(
                "내 대화의 실행 실패, 회귀, 정리하지 못한 작업 폴더예요.",
                "Failed runs in your conversations, regressions, and worktrees that could not be cleaned up.",
            ),
            Self::TurnCompleted => lang.text(
                "일반 대화가 끝났을 때 알려요. 신규 설치는 기본 꺼짐이며 기존·불명 설치는 확인 필요 값을 보존해요.",
                "Notifies when a regular chat finishes. Off by default on new installs; existing or unknown installs keep their Needs you value.",
            ),
            Self::Factory => lang.text(
                "자체 결정, 리뷰·병합한 PR, 팩토리 실행 실패, 일일 요약이에요.",
                "Autonomous decisions, PRs reviewed or merged, factory run failures, and daily digests.",
            ),
            Self::Automation => lang.text(
                "자동화 실행 결과와 분류 결정이에요. 자동화 실행 세션 완료는 일반 대화 완료가 아니라 여기로 분류돼요.",
                "Automation run results and triage decisions. Automation run completions are classified here instead of regular chat completions.",
            ),
        }
    }

    fn get(self, categories: &NotificationCategories) -> bool {
        match self {
            Self::NeedsYou => categories.needs_you,
            Self::Failure => categories.failure,
            Self::TurnCompleted => categories.turn_completed.unwrap_or(categories.needs_you),
            Self::Factory => categories.factory,
            Self::Automation => categories.automation,
        }
    }

    fn set(self, categories: &mut NotificationCategories, value: bool) {
        match self {
            Self::NeedsYou => categories.needs_you = value,
            Self::Failure => categories.failure = value,
            Self::TurnCompleted => categories.turn_completed = Some(value),
            Self::Factory => categories.factory = value,
            Self::Automation => categories.automation = value,
        }
    }

    fn restore_from(
        self,
        categories: &mut NotificationCategories,
        confirmed: &NotificationCategories,
    ) {
        match self {
            Self::TurnCompleted => categories.turn_completed = confirmed.turn_completed,
            other => other.set(categories, other.get(confirmed)),
        }
    }

    fn patch_value(self, value: bool) -> Value {
        json!({"notifications": {"categories": {(self.as_str()): value}}})
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotificationSummaryPreset {
    All,
    NeedsYou,
    Custom,
}

impl NotificationSummaryPreset {
    const OPTIONS: [Self; 3] = [Self::All, Self::NeedsYou, Self::Custom];

    fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::NeedsYou => "needs_you",
            Self::Custom => "custom",
        }
    }

    fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::All => lang.text("전체", "All"),
            Self::NeedsYou => lang.text("확인 필요", "Needs you"),
            Self::Custom => lang.text("직접 선택", "Custom"),
        }
    }

    fn target(self, category: NotificationCategoryKey) -> Option<bool> {
        match self {
            Self::All => Some(true),
            Self::NeedsYou => Some(matches!(
                category,
                NotificationCategoryKey::NeedsYou | NotificationCategoryKey::Failure
            )),
            Self::Custom => None,
        }
    }

    fn derive(categories: &NotificationCategories, supports_turn_completed: bool) -> Self {
        let visible = NotificationCategoryKey::visible(supports_turn_completed);
        if visible.iter().all(|c| c.get(categories)) {
            return Self::All;
        }
        let needs_only = categories.needs_you
            && categories.failure
            && visible.iter().all(|c| {
                matches!(
                    c,
                    NotificationCategoryKey::NeedsYou | NotificationCategoryKey::Failure
                ) || !c.get(categories)
            });
        if needs_only {
            Self::NeedsYou
        } else {
            Self::Custom
        }
    }
}

pub(crate) fn build_notification_preset_patch(
    categories: &NotificationCategories,
    supports_turn_completed: bool,
    preset: NotificationSummaryPreset,
) -> Option<(Value, Vec<(NotificationCategoryKey, bool)>, u8)> {
    let mut map = serde_json::Map::new();
    let mut updates = Vec::new();
    let mut mask = 0u8;
    let mut needs_you_next = None;
    for &category in NotificationCategoryKey::visible(supports_turn_completed) {
        let next = preset.target(category)?;
        if category.get(categories) != next {
            map.insert(category.as_str().to_string(), Value::Bool(next));
            updates.push((category, next));
            mask |= category.bit();
            if category == NotificationCategoryKey::NeedsYou {
                needs_you_next = Some(next);
            }
        }
    }
    if supports_turn_completed
        && let Some(next_needs) = needs_you_next
        && let Some(next_turn) = preset.target(NotificationCategoryKey::TurnCompleted)
        && next_needs != next_turn
        && !map.contains_key(NotificationCategoryKey::TurnCompleted.as_str())
    {
        map.insert(
            NotificationCategoryKey::TurnCompleted.as_str().to_string(),
            Value::Bool(next_turn),
        );
        updates.push((NotificationCategoryKey::TurnCompleted, next_turn));
        mask |= NotificationCategoryKey::TurnCompleted.bit();
    }
    if map.is_empty() {
        return None;
    }
    Some((json!({"notifications": {"categories": map}}), updates, mask))
}

#[derive(Debug, Clone)]
struct FailedNotificationPatch {
    patch: Value,
    updates: Vec<(NotificationCategoryKey, bool)>,
    kind: PendingSettingsPatchKind,
}

fn merge_failed_notification_patch(
    existing: Option<FailedNotificationPatch>,
    incoming: FailedNotificationPatch,
) -> FailedNotificationPatch {
    let Some(prev) = existing else {
        return incoming;
    };
    let mut updates = prev.updates;
    for (cat, next) in incoming.updates {
        if let Some((_, value)) = updates
            .iter_mut()
            .find(|(existing_cat, _)| *existing_cat == cat)
        {
            *value = next;
        } else {
            updates.push((cat, next));
        }
    }
    let mut map = serde_json::Map::new();
    let mut mask = 0u8;
    for &(cat, next) in &updates {
        map.insert(cat.as_str().to_string(), Value::Bool(next));
        mask |= cat.bit();
    }
    let supports_turn_completed = matches!(
        prev.kind,
        PendingSettingsPatchKind::NotificationCategoryBatch {
            supports_turn_completed: true,
            ..
        }
    ) || matches!(
        incoming.kind,
        PendingSettingsPatchKind::NotificationCategoryBatch {
            supports_turn_completed: true,
            ..
        }
    ) || updates
        .iter()
        .any(|(cat, _)| *cat == NotificationCategoryKey::TurnCompleted);
    let kind = if updates.len() == 1 {
        PendingSettingsPatchKind::NotificationCategory(updates[0].0)
    } else {
        PendingSettingsPatchKind::NotificationCategoryBatch {
            mask,
            preset: NotificationSummaryPreset::Custom,
            supports_turn_completed,
        }
    };
    FailedNotificationPatch {
        patch: json!({"notifications": {"categories": map}}),
        updates,
        kind,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingSettingsPatchKind {
    Other,
    IdleCompaction,
    MobileAccountManagement,
    MobileSecretRequests {
        requested: bool,
    },
    NotificationCategory(NotificationCategoryKey),
    NotificationCategoryBatch {
        mask: u8,
        preset: NotificationSummaryPreset,
        supports_turn_completed: bool,
    },
    ResponseStyle,
    UpdateMode,
    LimitResumeMode {
        requested: LimitResumeMode,
    },
    TransientAutoRetry {
        requested: bool,
    },
}

pub(crate) fn limit_resume_split_ui_enabled(
    capabilities: Option<&Capabilities>,
    settings: &SettingsDocument,
) -> bool {
    is_limit_resume_split_available(capabilities) && settings.sessions.limit_resume_mode.is_some()
}

pub(crate) fn build_sessions_auto_retry_patch(
    split_supported: bool,
    next_auto_retry: bool,
    current_limit_mode: Option<LimitResumeMode>,
) -> Value {
    if split_supported
        && !next_auto_retry
        && let Some(mode) = current_limit_mode
    {
        json!({
            "sessions": {
                "autoRetry": false,
                "limitResumeMode": mode.as_str(),
            }
        })
    } else {
        json!({
            "sessions": {
                "autoRetry": next_auto_retry,
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SecretRequestSettingAccess {
    #[default]
    Disconnected,
    Remote,
    ReadOnly,
    LocalOwner,
}

impl SecretRequestSettingAccess {
    pub(crate) fn resolve(connected: bool, remote: bool, read_only: bool) -> Self {
        if !connected {
            Self::Disconnected
        } else if read_only {
            Self::ReadOnly
        } else if remote {
            Self::Remote
        } else {
            Self::LocalOwner
        }
    }

    fn lock_label(self, lang: NaraDisplayLang) -> Option<&'static str> {
        match self {
            Self::Disconnected => Some(lang.text("연결 끊김", "Disconnected")),
            Self::Remote => Some(lang.text("이 Mac에서만 변경", "Local Mac only")),
            Self::ReadOnly => Some(lang.text("보기 전용", "Read-only")),
            Self::LocalOwner => None,
        }
    }
}

pub(crate) fn can_edit_project_mode(
    projects_modes_available: bool,
    project: &Project,
    access: SecretRequestSettingAccess,
) -> bool {
    projects_modes_available
        && project.known_project_mode().is_some()
        && access == SecretRequestSettingAccess::LocalOwner
}

fn split_code_scope_globs(raw: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut brace_depth = 0usize;
    for (idx, ch) in raw.char_indices() {
        match ch {
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '\n' | '\r' => {
                parts.push(&raw[start..idx]);
                start = idx + ch.len_utf8();
                brace_depth = 0;
            }
            ',' if brace_depth == 0 => {
                parts.push(&raw[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&raw[start..]);
    parts
}

pub(crate) fn parse_and_validate_code_scope_globs(
    raw: &str,
) -> Result<Vec<String>, (&'static str, &'static str)> {
    let mut globs = Vec::new();
    for part in split_code_scope_globs(raw) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('/') || trimmed.starts_with('\\') {
            return Err((
                "코드 범위(codeScopeGlobs)는 / 로 시작하지 않는 상대 경로여야 합니다.",
                "codeScopeGlobs entries must be relative and must not start with /.",
            ));
        }
        if trimmed.split(['/', '\\']).any(|seg| seg == "..") {
            return Err((
                "코드 범위(codeScopeGlobs)에는 .. 경로를 사용할 수 없습니다.",
                "codeScopeGlobs entries must not contain .. segments.",
            ));
        }
        globs.push(trimmed.to_string());
    }
    if globs.is_empty() {
        return Err((
            "혼합 용도는 코드 범위(codeScopeGlobs)를 하나 이상 입력해야 합니다.",
            "Mixed mode requires at least one codeScopeGlobs entry.",
        ));
    }
    Ok(globs)
}

pub(crate) fn is_selected_project_general(
    selected_project_id: Option<&str>,
    projects: &[Project],
) -> bool {
    selected_project_id
        .and_then(|pid| projects.iter().find(|p| p.id == pid))
        .is_some_and(Project::is_general_mode)
}

pub(crate) fn apply_project_patch_fields(proj: &mut Project, res: &ProjectPatchResult) {
    proj.default_provider = res.default_provider.clone();
    proj.default_model = res.default_model.clone();
    proj.default_effort = res.default_effort.clone();
    proj.autonomy = res.autonomy.clone();
    proj.autonomy_mode = res.autonomy_mode.clone();
    proj.project_mode = res
        .project_mode
        .as_deref()
        .filter(|m| matches!(*m, "coding" | "general" | "mixed"))
        .map(str::to_string);
    proj.code_scope_globs = res.code_scope_globs.clone();
}

fn sync_project_code_scope_globs_state(
    selected_project_id: Option<&str>,
    projects: &[Project],
    loaded_for: &mut Option<String>,
    input: &mut ComposerBuffer,
    force: bool,
) {
    let Some(pid) = selected_project_id else {
        *loaded_for = None;
        *input = ComposerBuffer::new();
        return;
    };
    let switched = loaded_for.as_deref() != Some(pid);
    if !force && !switched {
        return;
    }
    let joined = projects
        .iter()
        .find(|p| p.id == pid)
        .map(|p| p.code_scope_globs.join(", "))
        .unwrap_or_default();
    let mut buf = ComposerBuffer::new();
    buf.replace_text_in_range(None, &joined);
    *input = buf;
    *loaded_for = Some(pid.to_string());
}

#[derive(Debug, Clone, Default)]
struct PendingPatchQueue {
    items: VecDeque<PendingSettingsPatchKind>,
}

impl PendingPatchQueue {
    fn push(&mut self, kind: PendingSettingsPatchKind) {
        self.items.push_back(kind);
    }

    fn pop(&mut self) -> Option<PendingSettingsPatchKind> {
        self.items.pop_front()
    }

    fn has(&self, kind: PendingSettingsPatchKind) -> bool {
        self.items.iter().any(|&item| item == kind)
    }

    fn has_mobile_secret_requests(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, PendingSettingsPatchKind::MobileSecretRequests { .. }))
    }

    fn has_limit_resume_mode(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, PendingSettingsPatchKind::LimitResumeMode { .. }))
    }

    fn has_transient_auto_retry(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, PendingSettingsPatchKind::TransientAutoRetry { .. }))
    }

    fn has_notification_category(&self, category: NotificationCategoryKey) -> bool {
        let bit = category.bit();
        self.items.iter().any(|item| match *item {
            PendingSettingsPatchKind::NotificationCategory(c) => c == category,
            PendingSettingsPatchKind::NotificationCategoryBatch { mask, .. } => (mask & bit) != 0,
            _ => false,
        })
    }

    fn has_any_notification_category(&self) -> bool {
        self.items.iter().any(|item| {
            matches!(
                item,
                PendingSettingsPatchKind::NotificationCategory(_)
                    | PendingSettingsPatchKind::NotificationCategoryBatch { .. }
            )
        })
    }

    fn restore_notification_mask(
        &self,
        mask: u8,
        settings: &mut SettingsDocument,
        confirmed: &SettingsDocument,
    ) {
        for category in NotificationCategoryKey::ALL_WITH_TURN_COMPLETED {
            if (mask & category.bit()) != 0 && !self.has_notification_category(category) {
                category.restore_from(
                    &mut settings.notifications.categories,
                    &confirmed.notifications.categories,
                );
            }
        }
    }

    fn resolve_dispatch_failure(
        &self,
        kind: PendingSettingsPatchKind,
        settings: &mut SettingsDocument,
        confirmed: &SettingsDocument,
        response_style_ui: &mut ResponseStyleUiState,
    ) {
        match kind {
            PendingSettingsPatchKind::MobileAccountManagement => {
                if !self.has(PendingSettingsPatchKind::MobileAccountManagement) {
                    settings.mobile.allow_account_management =
                        confirmed.mobile.allow_account_management;
                }
            }
            PendingSettingsPatchKind::ResponseStyle => {
                if !self.has(PendingSettingsPatchKind::ResponseStyle) {
                    response_style_ui.apply_settings_error(&mut settings.response_style);
                }
            }
            PendingSettingsPatchKind::MobileSecretRequests { .. } => {
                settings.mobile.allow_secret_requests = confirmed.mobile.allow_secret_requests;
            }
            PendingSettingsPatchKind::NotificationCategory(category) => {
                if !self.has_notification_category(category) {
                    category.restore_from(
                        &mut settings.notifications.categories,
                        &confirmed.notifications.categories,
                    );
                }
            }
            PendingSettingsPatchKind::NotificationCategoryBatch { mask, .. } => {
                self.restore_notification_mask(mask, settings, confirmed);
            }
            PendingSettingsPatchKind::UpdateMode => {
                if !self.has(PendingSettingsPatchKind::UpdateMode) {
                    settings.updates = confirmed.updates.clone();
                }
            }
            PendingSettingsPatchKind::LimitResumeMode { .. } => {
                if !self.has_limit_resume_mode() {
                    settings.sessions.limit_resume_mode = confirmed.sessions.limit_resume_mode;
                }
            }
            PendingSettingsPatchKind::TransientAutoRetry { .. } => {
                if !self.has_transient_auto_retry() {
                    settings.sessions.auto_retry = confirmed.sessions.auto_retry;
                }
            }
            PendingSettingsPatchKind::IdleCompaction | PendingSettingsPatchKind::Other => {}
        }
    }

    fn resolve_patch_success(
        &mut self,
        settings: &mut SettingsDocument,
        confirmed: &SettingsDocument,
        response_style_ui: &mut ResponseStyleUiState,
        incoming_style: ResponseStyleSettings,
        active_field: Option<SettingsTextField>,
        response_style_input: &mut ComposerBuffer,
    ) -> (Option<PendingSettingsPatchKind>, bool) {
        let popped = self.pop();
        let saved_style = match popped {
            Some(PendingSettingsPatchKind::ResponseStyle) => {
                if !self.has(PendingSettingsPatchKind::ResponseStyle) {
                    response_style_ui.apply_settings_document(
                        &mut settings.response_style,
                        incoming_style,
                        active_field,
                        response_style_input,
                    )
                } else {
                    response_style_ui.confirmed = incoming_style;
                    false
                }
            }
            Some(PendingSettingsPatchKind::MobileAccountManagement) => {
                if !self.has(PendingSettingsPatchKind::MobileAccountManagement) {
                    settings.mobile.allow_account_management =
                        confirmed.mobile.allow_account_management;
                }
                false
            }
            Some(PendingSettingsPatchKind::MobileSecretRequests { .. }) => {
                settings.mobile.allow_secret_requests = confirmed.mobile.allow_secret_requests;
                false
            }
            Some(PendingSettingsPatchKind::NotificationCategory(category)) => {
                if !self.has_notification_category(category) {
                    category.restore_from(
                        &mut settings.notifications.categories,
                        &confirmed.notifications.categories,
                    );
                }
                false
            }
            Some(PendingSettingsPatchKind::NotificationCategoryBatch { mask, .. }) => {
                self.restore_notification_mask(mask, settings, confirmed);
                false
            }
            Some(PendingSettingsPatchKind::UpdateMode) => {
                if !self.has(PendingSettingsPatchKind::UpdateMode) {
                    settings.updates = confirmed.updates.clone();
                }
                false
            }
            Some(PendingSettingsPatchKind::LimitResumeMode { .. }) => {
                if !self.has_limit_resume_mode() {
                    settings.sessions.limit_resume_mode = confirmed.sessions.limit_resume_mode;
                }
                false
            }
            Some(PendingSettingsPatchKind::TransientAutoRetry { .. }) => {
                if !self.has_transient_auto_retry() {
                    settings.sessions.auto_retry = confirmed.sessions.auto_retry;
                }
                false
            }
            _ => false,
        };
        (popped, saved_style)
    }

    fn resolve_patch_error(
        &mut self,
        settings: &mut SettingsDocument,
        confirmed: &SettingsDocument,
        response_style_ui: &mut ResponseStyleUiState,
    ) -> Option<PendingSettingsPatchKind> {
        let popped = self.pop();
        if let Some(kind) = popped {
            self.resolve_dispatch_failure(kind, settings, confirmed, response_style_ui);
        }
        popped
    }
}

fn validate_response_style_custom_text(raw: &str, lang: NaraDisplayLang) -> Result<String, String> {
    let trimmed = raw.trim().to_string();
    let count = trimmed.chars().count();
    if count == 0 {
        return Err(lang
            .text(
                "직접 입력할 응답 말투를 입력해 주세요.",
                "Enter your custom response style.",
            )
            .to_string());
    }
    if count > MAX_RESPONSE_STYLE_CUSTOM_CHARS {
        return Err(lang_format!(
            lang,
            "응답 말투는 최대 {MAX_RESPONSE_STYLE_CUSTOM_CHARS}자까지 입력할 수 있습니다 (현재 {count}자).",
            "A response style can be up to {MAX_RESPONSE_STYLE_CUSTOM_CHARS} characters (now {count})."
        ));
    }
    Ok(trimmed)
}

fn sync_response_style_custom_buffer(
    active_field: Option<SettingsTextField>,
    custom_text: &str,
    buf: &mut ComposerBuffer,
) {
    if active_field != Some(SettingsTextField::ResponseStyleCustom) && buf.text() != custom_text {
        let mut next = ComposerBuffer::new();
        if !custom_text.is_empty() {
            next.replace_text_in_range(None, custom_text);
        }
        *buf = next;
    }
}

fn sync_global_compaction_threshold_buffer(
    active_field: Option<SettingsTextField>,
    threshold_percent: Option<u8>,
    buf: &mut ComposerBuffer,
) {
    let target = threshold_percent
        .map(|pct| pct.to_string())
        .unwrap_or_else(|| "50".to_string());
    if active_field != Some(SettingsTextField::GlobalCompactionThreshold) && buf.text() != target {
        let mut next = ComposerBuffer::new();
        next.replace_text_in_range(None, &target);
        *buf = next;
    }
}

pub fn parse_compaction_threshold_percent(raw: &str) -> Option<u8> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val = trimmed.parse::<u16>().ok()?;
    if (1..=100).contains(&val) {
        Some(val as u8)
    } else {
        None
    }
}

pub fn parse_idle_compaction_min_used_percent(raw: &str) -> Option<u8> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val = trimmed.parse::<u16>().ok()?;
    if (u16::from(IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR)
        ..=u16::from(IDLE_COMPACTION_MIN_USED_PERCENT_CEILING))
        .contains(&val)
    {
        Some(val as u8)
    } else {
        None
    }
}

fn sync_idle_compaction_min_used_buffer(
    active_field: Option<SettingsTextField>,
    min_used_percent: Option<u8>,
    force: bool,
    buf: &mut ComposerBuffer,
) {
    let target = min_used_percent
        .unwrap_or(IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT)
        .to_string();
    if (force || active_field != Some(SettingsTextField::IdleCompactionMinUsed))
        && buf.text() != target
    {
        let mut next = ComposerBuffer::new();
        next.replace_text_in_range(None, &target);
        *buf = next;
    }
}

pub(crate) const IDLE_COMPACTION_CLARIFICATION_KO: &str = "1시간 넘게 쉰 긴 대화에 다시 말하면 전체 대신 요약과 최근 대화만 보내요. AI가 읽어 둔 파일은 다시 읽어야 할 수 있어요. 지금은 1시간 캐시를 쓴 Claude 대화에만 적용돼요.";

pub(crate) const COMPUTER_ADHOC_SIGNING_NOTICE: &str = "개발 빌드(임시 서명)라서 다시 빌드할 때마다 권한이 풀립니다. 권한이 풀렸다면 시스템 설정에서 Nara를 지운 뒤 다시 허용해 주시기 바랍니다. 임시 서명 빌드에서는 권한을 다시 허용해도 봇의 컴퓨터 제어 연결이 거부될 수 있으므로, 정식 서명으로 다시 빌드해 주시기 바랍니다.";
pub(crate) const COMPUTER_ADHOC_SIGNING_NOTICE_EN: &str = "This is a development build with ad-hoc signing, so permissions reset every time it is rebuilt. If they were reset, remove Nara in System Settings and allow it again. With ad-hoc signing, a bot's computer control connection can be refused even after you allow permissions again, so rebuild with a proper signature.";

pub(crate) fn computer_permission_badge(
    state: PermissionProbeState,
    lang: NaraDisplayLang,
) -> (&'static str, &'static str, StatusTone) {
    match state {
        PermissionProbeState::Granted => ("✓", lang.text("허용됨", "Allowed"), StatusTone::Done),
        PermissionProbeState::Denied => (
            "◉",
            lang.text("권한 필요", "Permission needed"),
            StatusTone::Needs,
        ),
        PermissionProbeState::Unverifiable => (
            "?",
            lang.text("확인할 수 없음", "Unverifiable"),
            StatusTone::Idle,
        ),
    }
}

pub(crate) fn computer_helper_badge(
    available: bool,
    lang: NaraDisplayLang,
) -> (&'static str, &'static str, StatusTone) {
    if available {
        ("✓", lang.text("준비됨", "Ready"), StatusTone::Done)
    } else {
        (
            "⊘",
            lang.text("설치 필요", "Install needed"),
            StatusTone::Failed,
        )
    }
}

pub(crate) fn resolve_pane_capability_state(
    caps: Option<&Capabilities>,
    id: CapabilityId,
) -> Option<CapabilityState> {
    desk_protocol::resolve_capability_state(caps, id)
}

fn pane_capability_unavailable_text(
    caps: Option<&Capabilities>,
    id: CapabilityId,
    lang: NaraDisplayLang,
) -> &'static str {
    match resolve_pane_capability_state(caps, id) {
        Some(CapabilityState::Available) => lang.text("사용 가능", "Available"),
        Some(CapabilityState::Unavailable { reason }) => capability_reason(reason, lang),
        None => lang.text("서버 기능 확인 중", "Checking server features"),
    }
}

fn should_refresh_voice_inventory(caps: Option<&Capabilities>) -> bool {
    matches!(
        resolve_pane_capability_state(caps, CapabilityId::VoiceSpeech),
        Some(CapabilityState::Available)
    ) || matches!(
        resolve_pane_capability_state(caps, CapabilityId::VoiceLocalStt),
        Some(CapabilityState::Available)
    )
}

fn local_voice_needs_setup(local: &VoiceInventoryResponse) -> bool {
    if local.supported == Some(false) {
        return true;
    }
    let Some(runtime) = local.runtime.as_ref() else {
        return false;
    };
    let state = runtime.get("state").and_then(Value::as_str);
    let total_bytes = runtime
        .get("totalBytes")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    state == Some("failed") || (state == Some("missing") && total_bytes == 0)
}

fn sanitize_computer_feedback(
    result: Result<String, String>,
    lang: NaraDisplayLang,
) -> (String, bool) {
    match result {
        Ok(msg) => {
            let trimmed = msg.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('{')
                || trimmed.contains("HTTP ")
                || trimmed.contains("status:")
            {
                (
                    lang.text("요청을 처리했습니다.", "Request completed.")
                        .to_string(),
                    false,
                )
            } else {
                (trimmed.to_string(), false)
            }
        }
        Err(msg) => {
            let trimmed = msg.trim();
            let has_hangul = trimmed
                .chars()
                .any(|ch| ('\u{AC00}'..='\u{D7A3}').contains(&ch));
            if !trimmed.is_empty()
                && has_hangul
                && !trimmed.starts_with('{')
                && !trimmed.contains("HTTP ")
                && !trimmed.contains("status:")
            {
                (trimmed.to_string(), true)
            } else {
                (
                    lang.text(
                        "컴퓨터 제어 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요.",
                        "Couldn't complete the computer control request. Try again in a moment.",
                    )
                    .to_string(),
                    true,
                )
            }
        }
    }
}

const DICTATION_LANGUAGES: &[(&str, &str)] = &[
    ("auto", "자동 감지"),
    ("ko-KR", "한국어 (ko-KR)"),
    ("en-US", "English (en-US)"),
    ("en-GB", "English (en-GB)"),
    ("ja-JP", "日本語 (ja-JP)"),
    ("de-DE", "Deutsch (de-DE)"),
    ("fr-FR", "Français (fr-FR)"),
    ("es-ES", "Español (es-ES)"),
];

const WHISPER_MODELS: &[&str] = &["tiny", "tiny.en", "base", "base.en", "small", "small.en"];

fn apply_lang_to_document(doc: &mut SettingsDocument, lang: NaraDisplayLang) {
    let code = match lang {
        NaraDisplayLang::Ko => "ko",
        NaraDisplayLang::En => "en",
    };
    doc.appearance.language = code.to_string();
    doc.locale = Some(code.to_string());
}

fn response_style_preset_label(
    preset_id: &str,
    ko_fallback: &'static str,
    lang: NaraDisplayLang,
) -> &'static str {
    match (preset_id, lang) {
        ("default", NaraDisplayLang::En) => "Simple & concise",
        ("concise", NaraDisplayLang::En) => "Practical & brief",
        ("friendly", NaraDisplayLang::En) => "Friendly & collaborative",
        ("custom", NaraDisplayLang::En) => "Custom",
        ("none", NaraDisplayLang::En) => "Off",
        _ => ko_fallback,
    }
}

fn response_style_preset_desc(
    preset_id: &str,
    ko_fallback: &'static str,
    lang: NaraDisplayLang,
) -> &'static str {
    match (preset_id, lang) {
        ("default", NaraDisplayLang::En) => {
            "Default: plain language (ELI5) and short sentences (ASD-STE100)."
        }
        ("concise", NaraDisplayLang::En) => {
            "Answers with conclusions, evidence, and next actions only."
        }
        ("friendly", NaraDisplayLang::En) => {
            "Guides context and options in a warm, collaborative tone."
        }
        ("custom", NaraDisplayLang::En) => "Applies the tone rules below to all agents.",
        ("none", NaraDisplayLang::En) => {
            "Uses each model's default tone with shared instructions only."
        }
        _ => ko_fallback,
    }
}

#[derive(Debug, Clone, Default)]
struct LanguagePatchTracker {
    committed_lang: NaraDisplayLang,
    language_patch_seq: u64,
    highest_confirmed_lang_seq: u64,
    pending_language_patches: VecDeque<(u64, NaraDisplayLang)>,
    pending_patch_is_language: VecDeque<bool>,
}

impl LanguagePatchTracker {
    fn preserve(
        &mut self,
        confirmed: &mut SettingsDocument,
        current: &mut SettingsDocument,
        lang: NaraDisplayLang,
    ) {
        self.committed_lang = lang;
        apply_lang_to_document(confirmed, lang);
        apply_lang_to_document(current, lang);
    }

    fn next_seq(&self) -> u64 {
        self.language_patch_seq.saturating_add(1)
    }

    #[cfg(test)]
    fn record_dispatch(&mut self, requested_lang: Option<NaraDisplayLang>) -> Option<u64> {
        let seq = requested_lang.map(|_| self.next_seq());
        self.commit_dispatch(requested_lang, seq)
    }

    fn commit_dispatch(
        &mut self,
        requested_lang: Option<NaraDisplayLang>,
        allocated_seq: Option<u64>,
    ) -> Option<u64> {
        if let Some(lang) = requested_lang {
            let seq = allocated_seq.unwrap_or_else(|| self.next_seq());
            self.language_patch_seq = self.language_patch_seq.max(seq);
            self.pending_language_patches.push_back((seq, lang));
            self.pending_patch_is_language.push_back(true);
            Some(seq)
        } else {
            self.pending_patch_is_language.push_back(false);
            None
        }
    }

    fn pop_lang_seq(&mut self, explicit_seq: Option<u64>) -> Option<u64> {
        if let Some(seq) = explicit_seq {
            if let Some(pos) = self
                .pending_language_patches
                .iter()
                .position(|(pending_seq, _)| *pending_seq == seq)
            {
                self.pending_language_patches.remove(pos);
            }
            if let Some(pos) = self.pending_patch_is_language.iter().position(|&v| v) {
                self.pending_patch_is_language.remove(pos);
            }
            Some(seq)
        } else if self.pending_patch_is_language.pop_front().unwrap_or(false) {
            self.pending_language_patches
                .pop_front()
                .map(|(seq, _)| seq)
        } else {
            None
        }
    }

    fn apply_document(
        &mut self,
        confirmed: &mut SettingsDocument,
        current: &mut SettingsDocument,
        display_lang: &mut NaraDisplayLang,
        incoming_lang: NaraDisplayLang,
        meta: (bool, bool, Option<u64>),
    ) {
        let (from_patch, settled, explicit_seq) = meta;
        let optimistic_lang = *display_lang;
        let had_pending_lang_before = !self.pending_language_patches.is_empty();
        let popped_lang_seq = if from_patch {
            self.pop_lang_seq(explicit_seq)
        } else {
            None
        };
        if let Some(seq) = popped_lang_seq {
            if seq >= self.highest_confirmed_lang_seq {
                self.highest_confirmed_lang_seq = seq;
                self.committed_lang = incoming_lang;
            }
            apply_lang_to_document(confirmed, self.committed_lang);
            if self.pending_language_patches.is_empty() {
                *display_lang = self.committed_lang;
                apply_lang_to_document(current, self.committed_lang);
            } else if seq == self.language_patch_seq {
                *display_lang = incoming_lang;
                apply_lang_to_document(current, incoming_lang);
            } else {
                *display_lang = optimistic_lang;
                apply_lang_to_document(current, optimistic_lang);
            }
        } else if from_patch && had_pending_lang_before {
            apply_lang_to_document(confirmed, self.committed_lang);
            *display_lang = optimistic_lang;
            apply_lang_to_document(current, optimistic_lang);
        } else if self.pending_language_patches.is_empty() {
            self.committed_lang = incoming_lang;
            if settled || from_patch {
                *display_lang = incoming_lang;
                apply_lang_to_document(current, incoming_lang);
            }
        }
    }

    fn clear_pending(&mut self) {
        self.pending_language_patches.clear();
        self.pending_patch_is_language.clear();
    }

    fn apply_error(
        &mut self,
        current: &mut SettingsDocument,
        display_lang: &mut NaraDisplayLang,
        explicit_seq: Option<u64>,
    ) {
        let optimistic_lang = *display_lang;
        let popped_lang_seq = self.pop_lang_seq(explicit_seq);
        if self.pending_language_patches.is_empty() {
            *display_lang = self.committed_lang;
            apply_lang_to_document(current, self.committed_lang);
        } else if let Some(seq) = popped_lang_seq {
            if seq == self.language_patch_seq {
                *display_lang = self.committed_lang;
                apply_lang_to_document(current, self.committed_lang);
            } else {
                *display_lang = optimistic_lang;
                apply_lang_to_document(current, optimistic_lang);
            }
        } else {
            *display_lang = optimistic_lang;
            apply_lang_to_document(current, optimistic_lang);
        }
    }
}

/// Native GPUI tabbed Settings workspace achieving full Web `components/settings/*` parity.
pub struct SettingsPane {
    pub focus_handle: FocusHandle,
    factory_stop: Entity<FactoryStopControl>,
    pub theme_mode: ThemeMode,
    pub display_lang: NaraDisplayLang,
    language_sync: LanguagePatchTracker,
    pub active_tab: SettingsTab,
    pub(crate) grouped_navigation: bool,
    pub settings: SettingsDocument,
    settings_loaded: bool,
    settings_sync: SettingsSyncState,
    personal: settings_reply_style::Editor,
    response_style_ui: ResponseStyleUiState,
    pub server_version: String,
    pub server_connected: bool,
    pub server_switched_unverified: bool,
    pub server_version_checked_at: Option<String>,
    pub setup_status: Option<SetupStatusResponse>,
    pub setup_status_error: Option<String>,
    pub raw_providers: Vec<PickerProvider>,
    one_shot_provider_ids: Vec<String>,
    followup_provider_ids: Vec<String>,
    pub role_providers: Vec<PickerProvider>,
    pub projects: Vec<Project>,
    pub project_ci_env: HashMap<String, bool>,
    pub selected_project_id: Option<String>,
    pub selected_custom_provider_id: Option<String>,
    pub af_state: Option<AfState>,
    pub code_review: CodeReviewSettingsState,
    pub permission_scope: settings_permission_scope::PermissionScopeState,
    pub capabilities: Option<Capabilities>,
    pub computer_status: Option<ComputerStatusDto>,
    pub computer_feedback: Option<(String, bool)>,
    pub(crate) privacy_state: settings_privacy::PrivacySettingsState,
    pub(crate) about_state: settings_about::AboutSettingsState,
    about_callbacks: settings_about::AboutNavigationCallbacks,
    pub secrets: SecretsListResponse,
    pub updates: Option<UpdateStatusResponse>,
    pub update_notes: Option<UpdateNotesResponse>,
    pub app_update: crate::app_updates::MacAppUpdateState,
    pub pending_updates_recheck: bool,
    pub deferred_cli_versions: std::collections::BTreeMap<String, String>,
    pub app_update_layout_probe: Option<crate::app_updates::AppUpdateLayoutProbe>,
    pub render_inline_guide_modal: bool,
    on_app_update_notice_changed: Option<Arc<dyn Fn(Option<String>) + Send + Sync>>,
    on_request_app_update_check: Option<Arc<dyn Fn(bool, u64) + Send + Sync>>,
    pub image_engines: Option<ImageEnginesResponse>,
    pub image_test_result: Option<ImageTestResponse>,
    pub image_test_busy: bool,
    pub local_voice: Option<VoiceInventoryResponse>,
    pub voices: Option<VoiceInventoryResponse>,
    pub github_connection: Option<GitHubConnectionResponse>,
    pub network_status: Option<NetworkSettingsResponse>,
    pub connected_devices: Vec<RemoteDevice>,
    pub shortcuts_preview_mac: bool,
    pub busy: bool,
    pub notice: Option<(String, bool)>,
    notif_summary_notice: Option<(String, bool)>,
    notif_failed_patch: Option<FailedNotificationPatch>,
    pending_notif_patches: VecDeque<FailedNotificationPatch>,
    pub active_field: Option<SettingsTextField>,
    pub response_style_custom_input: ComposerBuffer,
    pub global_compaction_threshold_input: ComposerBuffer,
    pub idle_compaction_min_used_input: ComposerBuffer,
    pub idle_compaction_error: Option<String>,
    pub limit_retry_advanced_open: bool,
    pending_patch_kinds: PendingPatchQueue,
    secret_request_access: SecretRequestSettingAccess,
    pub custom_model_id: ComposerBuffer,
    pub custom_model_label: ComposerBuffer,
    pub http_host_input: ComposerBuffer,
    pub secret_key_input: ComposerBuffer,
    pub secret_value_input: ComposerBuffer,
    pub network_password_input: ComposerBuffer,
    pub project_code_scope_globs_input: ComposerBuffer,
    project_code_scope_globs_loaded_for: Option<String>,
    pub field_bounds: HashMap<SettingsTextField, Bounds<Pixels>>,
    pub field_caret_x: HashMap<SettingsTextField, Pixels>,
    cursor_blink: CursorBlink,
    pub(crate) layout_probe: Option<SettingsLayoutProbe>,
    client_slot: Option<Arc<Mutex<Option<DeskClient>>>>,
    realtime_slot: Option<Arc<Mutex<Option<desk_protocol::RealtimeHandle>>>>,
    runtime: Option<Arc<Runtime>>,
    callbacks: SettingsPaneCallbacks,
}

impl Focusable for SettingsPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComputerPermissionActionGate {
    Allowed,
    CapabilityUnavailable,
    RemoteReadOnly,
    ConnectionUnverified,
    PlatformUnverified,
    PlatformUnsupported,
}

fn computer_permission_gate_pill(
    gate: ComputerPermissionActionGate,
    lang: NaraDisplayLang,
) -> &'static str {
    match gate {
        ComputerPermissionActionGate::RemoteReadOnly => lang.text(
            "원격 연결에서는 읽기 전용",
            "Read-only over remote connection",
        ),
        ComputerPermissionActionGate::ConnectionUnverified => {
            lang.text("로컬 연결 확인 필요", "Local connection unverified")
        }
        ComputerPermissionActionGate::PlatformUnverified => {
            lang.text("기기 플랫폼 확인 필요", "Device platform unverified")
        }
        ComputerPermissionActionGate::PlatformUnsupported => {
            lang.text("이 기기에서는 미지원", "Not supported on this device")
        }
        ComputerPermissionActionGate::Allowed
        | ComputerPermissionActionGate::CapabilityUnavailable => "",
    }
}

fn computer_permission_gate_message(
    gate: ComputerPermissionActionGate,
    lang: NaraDisplayLang,
) -> &'static str {
    match gate {
        ComputerPermissionActionGate::RemoteReadOnly => lang.text(
            "원격 연결에서는 이 기기의 시스템 권한을 변경하지 않습니다.",
            "System permissions cannot be changed over a remote connection.",
        ),
        ComputerPermissionActionGate::ConnectionUnverified => lang.text(
            "로컬 Nara 서버 연결을 확인하지 못해 권한을 변경하지 않았습니다.",
            "Couldn't verify the local Nara server connection, so permissions were not changed.",
        ),
        ComputerPermissionActionGate::PlatformUnverified => lang.text(
            "대상 기기 플랫폼을 확인하지 못해 권한을 변경하지 않았습니다.",
            "Couldn't verify the target device platform, so permissions were not changed.",
        ),
        ComputerPermissionActionGate::PlatformUnsupported => lang.text(
            "macOS 기기에서만 시스템 권한 설정과 초기화를 지원합니다.",
            "System permission settings and resets are only supported on macOS.",
        ),
        ComputerPermissionActionGate::Allowed
        | ComputerPermissionActionGate::CapabilityUnavailable => "",
    }
}

enum ClientSlotSnapshot {
    Unconfigured,
    Disconnected,
    Remote,
    Local(Option<DeskClient>),
}

enum ComputerPermissionActionTarget {
    Backend(DeskClient, Arc<Runtime>),
    Callback,
}

impl SettingsPane {
    fn snapshot_client_slot(&self, capture_client: bool) -> ClientSlotSnapshot {
        let Some(slot) = self.client_slot.as_ref() else {
            return ClientSlotSnapshot::Unconfigured;
        };
        match slot.lock() {
            Ok(guard) => match guard.as_ref() {
                Some(client) if client.config().is_remote_attach() => ClientSlotSnapshot::Remote,
                Some(client) => ClientSlotSnapshot::Local(capture_client.then(|| client.clone())),
                None => ClientSlotSnapshot::Disconnected,
            },
            Err(_) => ClientSlotSnapshot::Disconnected,
        }
    }

    fn evaluate_computer_permission_gate(
        &self,
        slot_snapshot: &ClientSlotSnapshot,
    ) -> ComputerPermissionActionGate {
        if !self.is_capability_available(CapabilityId::BotsComputerControl) {
            return ComputerPermissionActionGate::CapabilityUnavailable;
        }
        match slot_snapshot {
            ClientSlotSnapshot::Remote => return ComputerPermissionActionGate::RemoteReadOnly,
            ClientSlotSnapshot::Disconnected => {
                return ComputerPermissionActionGate::ConnectionUnverified;
            }
            ClientSlotSnapshot::Local(_) if !self.server_connected => {
                return ComputerPermissionActionGate::ConnectionUnverified;
            }
            ClientSlotSnapshot::Local(_) | ClientSlotSnapshot::Unconfigured => {}
        }
        if self.server_switched_unverified {
            return ComputerPermissionActionGate::ConnectionUnverified;
        }
        match self.computer_status.as_ref() {
            None => ComputerPermissionActionGate::PlatformUnverified,
            Some(status) if status.platform.trim().is_empty() => {
                ComputerPermissionActionGate::PlatformUnverified
            }
            Some(status) if !status.platform.eq_ignore_ascii_case("macos") => {
                ComputerPermissionActionGate::PlatformUnsupported
            }
            Some(_) => ComputerPermissionActionGate::Allowed,
        }
    }

    fn computer_permission_action_gate(&self) -> ComputerPermissionActionGate {
        let slot_snapshot = self.snapshot_client_slot(false);
        self.evaluate_computer_permission_gate(&slot_snapshot)
    }

    fn computer_permission_gate_and_remote(&self) -> (ComputerPermissionActionGate, bool) {
        let slot_snapshot = self.snapshot_client_slot(false);
        let is_remote = matches!(slot_snapshot, ClientSlotSnapshot::Remote);
        let gate = self.evaluate_computer_permission_gate(&slot_snapshot);
        (gate, is_remote)
    }

    fn computer_permission_gate_pill_label(&self, gate: ComputerPermissionActionGate) -> String {
        let lang = self.display_lang;
        match gate {
            ComputerPermissionActionGate::CapabilityUnavailable => {
                let reason = self.capability_unavailable_text(CapabilityId::BotsComputerControl);
                lang_format!(lang, "권한 설정 {reason}", "Permission settings: {reason}")
            }
            _ => computer_permission_gate_pill(gate, lang).to_string(),
        }
    }

    fn guard_computer_permission_action(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<ComputerPermissionActionTarget> {
        let slot_snapshot = self.snapshot_client_slot(true);
        let gate = self.evaluate_computer_permission_gate(&slot_snapshot);
        if gate != ComputerPermissionActionGate::Allowed {
            if gate != ComputerPermissionActionGate::CapabilityUnavailable {
                self.computer_feedback = Some((
                    computer_permission_gate_message(gate, self.display_lang).to_string(),
                    true,
                ));
            }
            cx.notify();
            return None;
        }
        match slot_snapshot {
            ClientSlotSnapshot::Local(Some(client)) => match self.runtime.clone() {
                Some(runtime) => Some(ComputerPermissionActionTarget::Backend(client, runtime)),
                None => {
                    self.computer_feedback = Some((
                        computer_permission_gate_message(
                            ComputerPermissionActionGate::ConnectionUnverified,
                            self.display_lang,
                        )
                        .to_string(),
                        true,
                    ));
                    cx.notify();
                    None
                }
            },
            ClientSlotSnapshot::Unconfigured => Some(ComputerPermissionActionTarget::Callback),
            ClientSlotSnapshot::Local(None)
            | ClientSlotSnapshot::Remote
            | ClientSlotSnapshot::Disconnected => {
                self.computer_feedback = Some((
                    computer_permission_gate_message(
                        ComputerPermissionActionGate::ConnectionUnverified,
                        self.display_lang,
                    )
                    .to_string(),
                    true,
                ));
                cx.notify();
                None
            }
        }
    }

    pub(crate) fn new(
        cx: &mut Context<Self>,
        factory_stop: Entity<FactoryStopControl>,
        callbacks: SettingsPaneCallbacks,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            factory_stop,
            theme_mode: ThemeMode::Dark,
            display_lang: NaraDisplayLang::Ko,
            language_sync: LanguagePatchTracker::default(),
            active_tab: SettingsTab::General,
            grouped_navigation: false,
            settings: SettingsDocument::default(),
            settings_loaded: false,
            settings_sync: SettingsSyncState::default(),
            personal: Default::default(),
            response_style_ui: ResponseStyleUiState::default(),
            server_version: String::new(),
            server_connected: false,
            server_switched_unverified: false,
            server_version_checked_at: None,
            setup_status: None,
            setup_status_error: None,
            raw_providers: Vec::new(),
            one_shot_provider_ids: Vec::new(),
            followup_provider_ids: Vec::new(),
            role_providers: Vec::new(),
            projects: Vec::new(),
            project_ci_env: HashMap::new(),
            selected_project_id: None,
            selected_custom_provider_id: None,
            af_state: None,
            code_review: CodeReviewSettingsState::default(),
            permission_scope: settings_permission_scope::PermissionScopeState::default(),
            capabilities: None,
            computer_status: None,
            computer_feedback: None,
            privacy_state: settings_privacy::PrivacySettingsState::default(),
            about_state: settings_about::AboutSettingsState::default(),
            about_callbacks: settings_about::AboutNavigationCallbacks::default(),
            secrets: SecretsListResponse::default(),
            updates: None,
            update_notes: None,
            app_update: crate::app_updates::MacAppUpdateState::detect_on_launch(),
            pending_updates_recheck: false,
            deferred_cli_versions: std::collections::BTreeMap::new(),
            app_update_layout_probe: None,
            render_inline_guide_modal: true,
            on_app_update_notice_changed: None,
            on_request_app_update_check: None,
            image_engines: None,
            image_test_result: None,
            image_test_busy: false,
            local_voice: None,
            voices: None,
            github_connection: None,
            network_status: None,
            connected_devices: Vec::new(),
            shortcuts_preview_mac: IS_MACOS,
            busy: false,
            notice: None,
            notif_summary_notice: None,
            notif_failed_patch: None,
            pending_notif_patches: VecDeque::new(),
            active_field: None,
            response_style_custom_input: ComposerBuffer::default(),
            global_compaction_threshold_input: {
                let mut buf = ComposerBuffer::new();
                buf.replace_text_in_range(None, "50");
                buf
            },
            idle_compaction_min_used_input: {
                let mut buf = ComposerBuffer::new();
                buf.replace_text_in_range(
                    None,
                    &IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT.to_string(),
                );
                buf
            },
            idle_compaction_error: None,
            limit_retry_advanced_open: true,
            pending_patch_kinds: PendingPatchQueue::default(),
            secret_request_access: SecretRequestSettingAccess::default(),
            custom_model_id: ComposerBuffer::default(),
            custom_model_label: ComposerBuffer::default(),
            http_host_input: ComposerBuffer::default(),
            secret_key_input: ComposerBuffer::default(),
            secret_value_input: ComposerBuffer::default(),
            network_password_input: ComposerBuffer::default(),
            project_code_scope_globs_input: ComposerBuffer::default(),
            project_code_scope_globs_loaded_for: None,
            field_bounds: HashMap::new(),
            field_caret_x: HashMap::new(),
            cursor_blink: CursorBlink::default(),
            layout_probe: None,
            client_slot: None,
            realtime_slot: None,
            runtime: None,
            callbacks,
        }
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<Runtime>,
    ) {
        self.client_slot = Some(client_slot);
        self.runtime = Some(runtime);
    }

    pub fn set_realtime_slot(
        &mut self,
        realtime_slot: Arc<Mutex<Option<desk_protocol::RealtimeHandle>>>,
    ) {
        self.realtime_slot = Some(realtime_slot);
    }

    fn backend_client_and_runtime(&self) -> Option<(DeskClient, Arc<Runtime>)> {
        let slot = self.client_slot.as_ref()?;
        let runtime = self.runtime.clone()?;
        let client = slot.lock().ok().and_then(|g| g.clone())?;
        Some((client, runtime))
    }

    fn spawn_computer_action<F>(&self, runtime: Arc<Runtime>, cx: &mut Context<Self>, work: F)
    where
        F: std::future::Future<Output = (Option<ComputerStatusDto>, Result<String, String>)>
            + Send
            + 'static,
    {
        let connection_generation = self.app_update.connection_generation;
        let (tx, rx) = async_channel::bounded(1);
        runtime.spawn(async move {
            let outcome = work.await;
            let _ = tx.send(outcome).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((status_opt, res)) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    if view.app_update.connection_generation != connection_generation {
                        return;
                    }
                    if let Some(status) = status_opt {
                        view.apply_computer_status(Ok(status), cx);
                    }
                    view.computer_feedback = Some(match res {
                        Ok(msg) => (msg, false),
                        Err(msg) => (msg, true),
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn spawn_update_action<F>(&self, cx: &mut Context<Self>, work: F)
    where
        F: std::future::Future<Output = (Option<UpdateStatusResponse>, Result<String, String>)>
            + Send
            + 'static,
    {
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        let (tx, rx) = async_channel::bounded(1);
        runtime.spawn(async move {
            let outcome = work.await;
            let _ = tx.send(outcome).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((status_opt, res)) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    if let Some(status) = status_opt {
                        view.updates = Some(status);
                    }
                    match res {
                        Ok(msg) => view.notice = Some((msg, false)),
                        Err(err) => view.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn probe_children(&self, tag: &'static str, el: gpui::Div) -> gpui::Div {
        if let Some(probe) = &self.layout_probe {
            let cap = Rc::clone(probe);
            el.on_children_prepainted(move |children, _, _| {
                let mut sink = cap.borrow_mut();
                for (ix, child) in children.iter().enumerate() {
                    sink.push((format!("{tag}[{ix}]"), *child));
                }
            })
        } else {
            el
        }
    }

    pub(crate) fn confirmed_compaction_threshold(&self) -> Option<u8> {
        self.settings_sync
            .confirmed
            .effective_auto_compact_threshold_percent()
    }

    pub fn has_idle_compaction_support(&self) -> bool {
        self.settings.supports_idle_compaction()
    }

    fn sync_compaction_input(&mut self) {
        sync_global_compaction_threshold_buffer(
            self.active_field,
            self.settings.effective_auto_compact_threshold_percent(),
            &mut self.global_compaction_threshold_input,
        );
    }

    fn sync_idle_compaction_input(&mut self, force: bool) {
        sync_idle_compaction_min_used_buffer(
            self.active_field,
            self.settings.effective_idle_compaction_min_used_percent(),
            force,
            &mut self.idle_compaction_min_used_input,
        );
    }

    fn apply_display_lang(&mut self, lang: NaraDisplayLang) {
        self.display_lang = lang;
        self.code_review.display_lang = lang;
    }

    pub fn preserve_display_lang(&mut self, lang: NaraDisplayLang) {
        self.apply_display_lang(lang);
        self.language_sync
            .preserve(&mut self.settings_sync.confirmed, &mut self.settings, lang);
    }

    pub fn set_language(&mut self, code: &str, cx: &mut Context<Self>) {
        let _ = self.set_language_with_seq(code, cx);
    }

    pub fn set_language_with_seq(&mut self, code: &str, cx: &mut Context<Self>) -> Option<u64> {
        let normalized = if code.trim().eq_ignore_ascii_case("en") {
            "en"
        } else {
            "ko"
        };
        let requested = NaraDisplayLang::from_code(Some(normalized));
        let patch = json!({
            "appearance": { "language": normalized },
            "locale": normalized
        });
        let accepted = self.dispatch_settings_patch_kind_with_lang(patch, false, Some(requested));
        let seq = if accepted {
            apply_lang_to_document(&mut self.settings, requested);
            self.apply_display_lang(requested);
            Some(self.language_sync.language_patch_seq)
        } else {
            None
        };
        cx.notify();
        seq
    }

    pub(crate) fn is_mobile_account_mgmt_saving(&self) -> bool {
        self.pending_patch_kinds
            .has(PendingSettingsPatchKind::MobileAccountManagement)
    }

    pub(crate) fn toggle_mobile_account_management(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.settings_loaded || self.is_mobile_account_mgmt_saving() {
            return false;
        }
        let next = !self.settings.mobile.allow_account_management;
        self.settings.mobile.allow_account_management = next;
        let accepted = self.dispatch_settings_patch_with_kind(
            json!({
                "mobile": {
                    "allowAccountManagement": next
                }
            }),
            PendingSettingsPatchKind::MobileAccountManagement,
            None,
        );
        cx.notify();
        accepted
    }

    pub(crate) fn set_secret_request_access(
        &mut self,
        access: SecretRequestSettingAccess,
        cx: &mut Context<Self>,
    ) {
        if self.secret_request_access != access {
            self.secret_request_access = access;
            cx.notify();
        }
    }

    pub(crate) fn toggle_mobile_secret_requests(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.settings_loaded
            || self.secret_request_access != SecretRequestSettingAccess::LocalOwner
            || self.pending_patch_kinds.has_mobile_secret_requests()
        {
            return false;
        }
        let requested = !self.settings.mobile.allow_secret_requests;
        let accepted = self.dispatch_settings_patch_with_kind(
            json!({ "mobile": { "allowSecretRequests": requested } }),
            PendingSettingsPatchKind::MobileSecretRequests { requested },
            None,
        );
        cx.notify();
        accepted
    }

    fn supports_turn_completed_category(&self) -> bool {
        self.is_capability_available(CapabilityId::NotificationsTurnCompletedCategory)
    }

    fn notification_category_disabled(&self, _category: NotificationCategoryKey) -> bool {
        !self.settings_loaded
            || self.server_switched_unverified
            || self.pending_patch_kinds.has_any_notification_category()
    }

    fn notification_summary_disabled(&self) -> bool {
        !self.settings_loaded
            || self.server_switched_unverified
            || self.pending_patch_kinds.has_any_notification_category()
    }

    pub(crate) fn toggle_notification_category(
        &mut self,
        category: NotificationCategoryKey,
        cx: &mut Context<Self>,
    ) -> bool {
        if category == NotificationCategoryKey::TurnCompleted
            && !self.supports_turn_completed_category()
        {
            return false;
        }
        let kind = PendingSettingsPatchKind::NotificationCategory(category);
        if self.notification_category_disabled(category) {
            return false;
        }
        let next = !category.get(&self.settings.notifications.categories);
        let patch = category.patch_value(next);
        let record = FailedNotificationPatch {
            patch: patch.clone(),
            updates: vec![(category, next)],
            kind,
        };
        let accepted = self.dispatch_settings_patch_with_kind(patch, kind, None);
        if accepted {
            self.notif_summary_notice = None;
            self.notif_failed_patch = None;
            self.pending_notif_patches.push_back(record);
            category.set(&mut self.settings.notifications.categories, next);
        } else {
            self.notif_summary_notice = Some((
                self.display_lang
                    .text(
                        "저장에 실패해 방금 바꾼 항목만 되돌렸어요.",
                        "Couldn't save, so only the items you just changed were reverted.",
                    )
                    .to_string(),
                true,
            ));
            self.notif_failed_patch = Some(record);
        }
        cx.notify();
        accepted
    }

    pub(crate) fn apply_notification_preset(
        &mut self,
        preset: NotificationSummaryPreset,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.notification_summary_disabled() {
            return false;
        }
        let lang = self.display_lang;
        if preset == NotificationSummaryPreset::Custom {
            self.notif_summary_notice = Some((
                lang.text(
                    "아래 세부 분류를 바꾸면 직접 선택으로 전환돼요.",
                    "Change any category below to switch to Custom.",
                )
                .to_string(),
                false,
            ));
            cx.notify();
            return false;
        }
        let supports_turn_completed = self.supports_turn_completed_category();
        let Some((patch, updates, mask)) = build_notification_preset_patch(
            &self.settings.notifications.categories,
            supports_turn_completed,
            preset,
        ) else {
            self.notif_summary_notice = Some((
                lang.text(
                    "이미 같은 분류 구성이에요.",
                    "Already using this category setup.",
                )
                .to_string(),
                false,
            ));
            cx.notify();
            return false;
        };
        let kind = PendingSettingsPatchKind::NotificationCategoryBatch {
            mask,
            preset,
            supports_turn_completed,
        };
        let record = FailedNotificationPatch {
            patch: patch.clone(),
            updates: updates.clone(),
            kind,
        };
        let accepted = self.dispatch_settings_patch_with_kind(patch, kind, None);
        if accepted {
            self.notif_summary_notice = None;
            self.notif_failed_patch = None;
            self.pending_notif_patches.push_back(record);
            for (category, next) in updates {
                category.set(&mut self.settings.notifications.categories, next);
            }
        } else {
            self.notif_summary_notice = Some((
                lang.text(
                    "저장에 실패해 방금 바꾼 항목만 되돌렸어요.",
                    "Couldn't save, so only the items you just changed were reverted.",
                )
                .to_string(),
                true,
            ));
            self.notif_failed_patch = Some(record);
        }
        cx.notify();
        accepted
    }

    fn retry_failed_notification_patch(&mut self, cx: &mut Context<Self>) -> bool {
        if self.notification_summary_disabled() {
            return false;
        }
        let Some(failed) = self.notif_failed_patch.clone() else {
            return false;
        };
        let uses_turn_completed = failed
            .updates
            .iter()
            .any(|(cat, _)| *cat == NotificationCategoryKey::TurnCompleted);
        if uses_turn_completed && !self.supports_turn_completed_category() {
            self.notif_failed_patch = None;
            self.notif_summary_notice = None;
            cx.notify();
            return false;
        }
        let accepted =
            self.dispatch_settings_patch_with_kind(failed.patch.clone(), failed.kind, None);
        if accepted {
            self.notif_summary_notice = None;
            self.notif_failed_patch = None;
            self.pending_notif_patches.push_back(failed.clone());
            for (category, next) in failed.updates {
                category.set(&mut self.settings.notifications.categories, next);
            }
        } else {
            self.notif_summary_notice = Some((
                self.display_lang
                    .text(
                        "저장에 실패해 방금 바꾼 항목만 되돌렸어요.",
                        "Couldn't save, so only the items you just changed were reverted.",
                    )
                    .to_string(),
                true,
            ));
        }
        cx.notify();
        accepted
    }

    fn render_mobile_secret_requests_row(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let on = self.settings.mobile.allow_secret_requests;
        let locked = self.secret_request_access.lock_label(lang);
        let saving = self.pending_patch_kinds.has_mobile_secret_requests();
        let state = if let Some(label) = locked {
            label
        } else if !self.settings_loaded {
            lang.text("불러오는 중…", "Loading…")
        } else if saving {
            lang.text("저장 중…", "Saving…")
        } else if on {
            lang.text("켜짐", "On")
        } else {
            lang.text("꺼짐", "Off")
        };
        Self::render_setting_row(
            palette,
            lang.text(
                "모바일 비밀 값 입력 허용",
                "Allow secret entry on mobile",
            ),
            Some(
                lang.text(
                    "AI가 요청한 비밀 값을 페어링된 모바일(mobile:standard)에서도 넣을 수 있게 합니다. 허용된 프로젝트의 대화만 해당하고, 읽기 전용 기기(mobile:readonly)는 켜져 있어도 항상 차단됩니다. 이 설정은 이 Mac의 소유자만 바꿀 수 있습니다.",
                    "Lets paired mobile devices (mobile:standard) enter secret values an agent asks for, only in allowed projects. Read-only devices (mobile:readonly) stay blocked. Only the owner on this Mac can change this.",
                )
                .to_string(),
            ),
            Self::render_toggle_button_with_disabled(
                "settings-mobile-secret-requests",
                on,
                (state, state),
                locked.is_some() || saving || !self.settings_loaded,
                palette,
                |this, _, cx| {
                    this.toggle_mobile_secret_requests(cx);
                },
                cx,
            ),
        )
    }

    fn dispatch_settings_patch(&mut self, patch: Value) -> bool {
        self.dispatch_settings_patch_kind(patch, false)
    }

    fn dispatch_settings_patch_kind(&mut self, patch: Value, is_idle_compaction: bool) -> bool {
        self.dispatch_settings_patch_kind_with_lang(patch, is_idle_compaction, None)
    }

    fn dispatch_settings_patch_kind_with_lang(
        &mut self,
        patch: Value,
        is_idle_compaction: bool,
        language_request: Option<NaraDisplayLang>,
    ) -> bool {
        let kind = if is_idle_compaction {
            PendingSettingsPatchKind::IdleCompaction
        } else {
            PendingSettingsPatchKind::Other
        };
        self.dispatch_settings_patch_with_kind(patch, kind, language_request)
    }

    fn dispatch_settings_patch_with_kind(
        &mut self,
        patch: Value,
        kind: PendingSettingsPatchKind,
        language_request: Option<NaraDisplayLang>,
    ) -> bool {
        let allocated_seq = language_request.map(|_| self.language_sync.next_seq());
        let dispatched = if let Some(cb) = &self.callbacks.on_patch_settings_with_lang_seq {
            cb(patch, allocated_seq)
        } else {
            (self.callbacks.on_patch_settings)(patch)
        };
        let accepted = self
            .settings_sync
            .apply_patch_dispatch(&mut self.settings, dispatched);
        if accepted {
            self.pending_patch_kinds.push(kind);
            self.language_sync
                .commit_dispatch(language_request, allocated_seq);
        } else {
            self.pending_patch_kinds.resolve_dispatch_failure(
                kind,
                &mut self.settings,
                &self.settings_sync.confirmed,
                &mut self.response_style_ui,
            );
            if self.language_sync.pending_language_patches.is_empty() {
                apply_lang_to_document(&mut self.settings, self.language_sync.committed_lang);
                self.apply_display_lang(self.language_sync.committed_lang);
            }
            self.sync_compaction_input();
            self.sync_idle_compaction_input(self.settings_sync.pending_patches == 0);
            if kind == PendingSettingsPatchKind::UpdateMode {
                self.notify_sidebar_update_notice();
            }
            self.busy = false;
            self.notice = Some((
                UiCopyKey::SettingsLoadingRetry
                    .text(self.display_lang)
                    .to_string(),
                true,
            ));
        }
        accepted
    }

    /// Synchronizes snapshot settings, providers, projects, and `af` state into the pane.
    pub fn sync_from_snapshot(
        &mut self,
        settings_val: &Value,
        raw_providers: &[ProviderInfo],
        projects: &[Project],
        af: Option<&AfState>,
        server_version: &str,
        cx: &mut Context<Self>,
    ) {
        let incoming_doc = SettingsDocument::from_snapshot_value(settings_val);
        let incoming_style = incoming_doc.response_style.clone();
        let was_connected = self.server_connected;
        self.server_connected = true;
        self.server_switched_unverified = false;
        let preserved_style = self.settings.response_style.clone();
        self.settings_loaded = true;
        self.settings_sync
            .apply_snapshot(&mut self.settings, incoming_doc);
        if self.response_style_ui.pending_patch {
            self.settings.response_style = preserved_style;
        } else if self.settings_sync.pending_patches == 0 {
            self.response_style_ui.apply_snapshot(
                &mut self.settings.response_style,
                incoming_style,
                self.active_field,
                &mut self.response_style_custom_input,
            );
        }
        if self.settings_sync.pending_patches == 0 {
            if self.language_sync.pending_language_patches.is_empty() {
                let confirmed =
                    NaraDisplayLang::from_code(Some(self.settings.effective_language()));
                self.language_sync.committed_lang = confirmed;
                self.apply_display_lang(confirmed);
            }
            self.sync_compaction_input();
            self.sync_idle_compaction_input(false);
            self.notify_sidebar_update_notice();
        } else if !was_connected {
            self.notify_sidebar_update_notice();
        }
        self.raw_providers = parse_picker_providers(raw_providers);
        self.one_shot_provider_ids = Self::one_shot_provider_ids(raw_providers);
        self.followup_provider_ids = Self::followup_provider_ids(raw_providers);
        self.role_providers = crate::model_picker::parse_picker_providers_with_settings(
            raw_providers,
            &self.settings.models,
        );
        self.projects = projects
            .iter()
            .filter(|p| p.archived_at.is_none())
            .cloned()
            .collect();
        self.project_ci_env
            .retain(|pid, _| self.projects.iter().any(|p| &p.id == pid));
        for p in &self.projects {
            self.project_ci_env.entry(p.id.clone()).or_insert(true);
        }
        if self
            .selected_project_id
            .as_ref()
            .is_none_or(|pid| !self.projects.iter().any(|p| &p.id == pid))
        {
            self.selected_project_id = self.projects.first().map(|p| p.id.clone());
        }
        self.sync_selected_project_code_scope_globs(false);
        if self
            .selected_custom_provider_id
            .as_ref()
            .is_none_or(|pid| !self.enabled_raw_providers().iter().any(|p| &p.id == pid))
        {
            self.selected_custom_provider_id =
                self.enabled_raw_providers().first().map(|p| p.id.clone());
        }
        if let Some(af_state) = af {
            self.af_state = Some(af_state.clone());
        }
        let review_options = CodeReviewSettingsState::resolve_project_options(
            &self.projects,
            self.af_state.as_ref(),
        );
        self.code_review
            .reconcile_selected_project(&review_options, self.selected_project_id.as_deref());
        if self.active_tab == SettingsTab::CodeReview {
            self.load_code_review_status_if_needed();
        }
        let raw_policy_key = settings_permission_scope::policy_settings_fingerprint(settings_val);
        self.permission_scope
            .set_raw_policy_settings_key(raw_policy_key);
        let trimmed_server_version = server_version.trim();
        if !trimmed_server_version.is_empty() {
            self.server_version = trimmed_server_version.to_string();
            self.server_version_checked_at =
                Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        } else {
            self.server_version.clear();
            self.server_version_checked_at = None;
        }
        self.sync_permission_scope_for_current_inputs(false, cx);
        cx.notify();
    }

    pub fn set_about_callbacks(&mut self, callbacks: settings_about::AboutNavigationCallbacks) {
        self.about_callbacks = callbacks;
    }

    pub fn apply_setup_status(
        &mut self,
        status: Option<SetupStatusResponse>,
        cx: &mut Context<Self>,
    ) {
        self.setup_status = status;
        if self.setup_status.is_some() {
            self.setup_status_error = None;
        }
        cx.notify();
    }

    pub fn apply_setup_status_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.setup_status = None;
        self.setup_status_error = Some(error);
        cx.notify();
    }

    pub fn mark_server_connection_lost(&mut self) {
        self.server_connected = false;
        self.notify_sidebar_update_notice();
    }

    pub fn step_back_about_subview(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active_tab == SettingsTab::About
            && self.about_state.subview == settings_about::AboutSubview::Notices
        {
            self.about_state.subview = settings_about::AboutSubview::Main;
            self.end_field_editing(cx);
            cx.notify();
            return true;
        }
        false
    }

    pub fn sync_code_review_accounts(
        &mut self,
        accounts: Vec<ProviderAccountWithStatus>,
        cx: &mut Context<Self>,
    ) {
        self.code_review.accounts = accounts;
        cx.notify();
    }

    pub fn sync_code_review_rate_limits(
        &mut self,
        windows: Vec<RateLimitWindow>,
        cx: &mut Context<Self>,
    ) {
        self.code_review.rate_windows = windows;
        cx.notify();
    }

    pub fn apply_code_review_status_result(
        &mut self,
        project_id: &str,
        request_seq: Option<u64>,
        result: Result<AfReviewStatusResponse, AfReviewApiError>,
        cx: &mut Context<Self>,
    ) {
        self.code_review
            .apply_status_result(project_id, request_seq, result);
        cx.notify();
    }

    pub fn apply_code_review_policy_saved(
        &mut self,
        project_id: &str,
        request_seq: Option<u64>,
        result: Result<AfReviewMutationResponse, AfReviewApiError>,
        cx: &mut Context<Self>,
    ) {
        self.code_review
            .apply_policy_saved(project_id, request_seq, result);
        cx.notify();
    }

    pub fn apply_code_review_floor_saved(
        &mut self,
        project_id: &str,
        request_seq: Option<u64>,
        result: Result<AfReviewMutationResponse, AfReviewApiError>,
        cx: &mut Context<Self>,
    ) {
        self.code_review
            .apply_floor_saved(project_id, request_seq, result);
        cx.notify();
    }

    pub fn load_code_review_status_if_needed(&mut self) -> bool {
        if !self.is_capability_available(CapabilityId::AfParallelReview) {
            return false;
        }
        let options = CodeReviewSettingsState::resolve_project_options(
            &self.projects,
            self.af_state.as_ref(),
        );
        self.code_review
            .reconcile_selected_project(&options, self.selected_project_id.as_deref());
        let Some((project_id, refresh, seq)) = self.code_review.begin_initial_load_if_needed()
        else {
            return false;
        };
        (self.callbacks.on_load_code_review_status)(
            self.capabilities.clone(),
            project_id,
            refresh,
            seq,
        );
        true
    }

    /// Updates cached `SettingsDocument` after a `GET`/`PATCH /api/settings` response.
    pub fn apply_settings_document(
        &mut self,
        doc: SettingsDocument,
        from_patch: bool,
        cx: &mut Context<Self>,
    ) {
        self.apply_settings_document_for_language_seq(doc, from_patch, None, cx);
    }

    pub fn apply_settings_document_for_language_seq(
        &mut self,
        doc: SettingsDocument,
        from_patch: bool,
        lang_seq: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let incoming_style = doc.response_style.clone();
        let incoming_lang = NaraDisplayLang::from_code(Some(doc.effective_language()));
        self.settings_loaded = true;
        self.settings_sync
            .apply_settings_document(&mut self.settings, doc, from_patch);
        let settled = self.settings_sync.pending_patches == 0;
        self.language_sync.apply_document(
            &mut self.settings_sync.confirmed,
            &mut self.settings,
            &mut self.display_lang,
            incoming_lang,
            (from_patch, settled, lang_seq),
        );
        self.apply_display_lang(self.display_lang);
        let (popped_kind, saved_style) = if from_patch {
            self.pending_patch_kinds.resolve_patch_success(
                &mut self.settings,
                &self.settings_sync.confirmed,
                &mut self.response_style_ui,
                incoming_style,
                self.active_field,
                &mut self.response_style_custom_input,
            )
        } else {
            if settled
                && !self
                    .pending_patch_kinds
                    .has(PendingSettingsPatchKind::ResponseStyle)
            {
                let _ = self.response_style_ui.apply_settings_document(
                    &mut self.settings.response_style,
                    incoming_style,
                    self.active_field,
                    &mut self.response_style_custom_input,
                );
            }
            (None, false)
        };
        let popped_idle = popped_kind == Some(PendingSettingsPatchKind::IdleCompaction);
        let popped_mobile_mgmt =
            popped_kind == Some(PendingSettingsPatchKind::MobileAccountManagement);
        let popped_update_mode = popped_kind == Some(PendingSettingsPatchKind::UpdateMode);
        let any_idle_remaining = self
            .pending_patch_kinds
            .has(PendingSettingsPatchKind::IdleCompaction);
        let any_mobile_mgmt_remaining = self.is_mobile_account_mgmt_saving();
        let any_update_mode_remaining = self
            .pending_patch_kinds
            .has(PendingSettingsPatchKind::UpdateMode);
        if popped_idle && !any_idle_remaining {
            self.idle_compaction_error = None;
        }
        if from_patch || settled {
            self.sync_compaction_input();
            self.sync_idle_compaction_input(popped_idle && settled);
            self.busy = false;
        }
        if popped_update_mode || (!from_patch && settled) {
            self.notify_sidebar_update_notice();
        }
        if popped_update_mode && !any_update_mode_remaining {
            self.request_settled_updates_recheck(cx);
        }
        if from_patch && saved_style {
            self.notice = Some((
                self.display_lang
                    .text("응답 말투를 저장했습니다.", "Saved response style.")
                    .to_string(),
                false,
            ));
        } else if popped_idle && !any_idle_remaining {
            self.notice = Some((
                UiCopyKey::SettingsIdleCompactionSaved
                    .text(self.display_lang)
                    .to_string(),
                false,
            ));
        } else if popped_mobile_mgmt && !any_mobile_mgmt_remaining {
            self.notice = Some((
                self.display_lang
                    .text(
                        "모바일 계정 관리 허용 설정을 저장했습니다.",
                        "Saved mobile account management setting.",
                    )
                    .to_string(),
                false,
            ));
        } else if let Some(PendingSettingsPatchKind::MobileSecretRequests { requested }) =
            popped_kind
        {
            let saved = self.settings.mobile.allow_secret_requests == requested;
            self.notice = Some((
                if saved {
                    self.display_lang.text(
                        "모바일 비밀 값 입력 허용 설정을 저장했습니다.",
                        "Saved mobile secret entry setting.",
                    )
                } else {
                    self.display_lang.text(
                        "서버가 모바일 비밀 값 입력 허용 설정을 바꾸지 않았습니다.",
                        "The server did not change the mobile secret entry setting.",
                    )
                }
                .to_string(),
                !saved,
            ));
        } else if let Some(PendingSettingsPatchKind::LimitResumeMode { requested }) = popped_kind
            && !self.pending_patch_kinds.has_limit_resume_mode()
        {
            let saved = self.settings.sessions.limit_resume_mode == Some(requested);
            self.notice = Some((
                if saved {
                    self.display_lang.text(
                        "사용 한도 도달 후 동작을 저장했습니다.",
                        "Saved usage limit behavior.",
                    )
                } else {
                    self.display_lang.text(
                        "서버가 사용 한도 도달 후 동작을 바꾸지 않았습니다.",
                        "The server did not change the usage limit behavior.",
                    )
                }
                .to_string(),
                !saved,
            ));
        } else if let Some(PendingSettingsPatchKind::TransientAutoRetry { requested }) = popped_kind
            && !self.pending_patch_kinds.has_transient_auto_retry()
        {
            let saved = self.settings.sessions.auto_retry == requested;
            self.notice = Some((
                if saved {
                    self.display_lang.text(
                        "일시 오류 재시도 설정을 저장했습니다.",
                        "Saved transient error retry setting.",
                    )
                } else {
                    self.display_lang.text(
                        "서버가 일시 오류 재시도 설정을 바꾸지 않았습니다.",
                        "The server did not change the transient error retry setting.",
                    )
                }
                .to_string(),
                !saved,
            ));
        } else if let Some(PendingSettingsPatchKind::NotificationCategoryBatch {
            preset,
            supports_turn_completed,
            ..
        }) = popped_kind
        {
            let settled_patch = self.pending_notif_patches.pop_front();
            let confirmed_cats = &self.settings_sync.confirmed.notifications.categories;
            let updates_applied = settled_patch.as_ref().is_none_or(|p| {
                p.updates.iter().all(|(cat, next)| {
                    if *cat == NotificationCategoryKey::TurnCompleted
                        && confirmed_cats.turn_completed.is_none()
                    {
                        return false;
                    }
                    cat.get(confirmed_cats) == *next
                })
            });
            let lang = self.display_lang;
            if !updates_applied {
                if self.notif_failed_patch.is_none() {
                    self.notif_summary_notice = Some((
                        lang.text(
                            "서버가 요청한 분류 변경을 반영하지 않아 현재 확정값을 보여 드려요.",
                            "The server did not apply the requested category change; showing the current confirmed values.",
                        )
                        .to_string(),
                        true,
                    ));
                }
            } else if !self.pending_patch_kinds.has_any_notification_category()
                && self.notif_failed_patch.is_none()
                && !matches!(self.notif_summary_notice, Some((_, true)))
            {
                let actual =
                    NotificationSummaryPreset::derive(confirmed_cats, supports_turn_completed);
                if preset == NotificationSummaryPreset::Custom {
                    self.notif_summary_notice = None;
                } else {
                    let msg = if actual == preset {
                        match preset {
                            NotificationSummaryPreset::All => lang
                                .text(
                                    "지원하는 모든 분류를 켰어요.",
                                    "Turned on all supported categories.",
                                )
                                .to_string(),
                            NotificationSummaryPreset::NeedsYou if supports_turn_completed => lang
                                .text(
                                    "조치가 필요한 항목만 켰어요. 일반 성공 알림은 0건이에요.",
                                    "Turned on only items needing action. Regular completion alerts are 0.",
                                )
                                .to_string(),
                            NotificationSummaryPreset::NeedsYou => lang
                                .text(
                                    "조치가 필요한 항목만 켰어요. 구형 서버에서는 일반 대화 완료도 확인 필요에 포함돼요.",
                                    "Turned on only items needing action. On older servers, regular completions are included in Needs you.",
                                )
                                .to_string(),
                            NotificationSummaryPreset::Custom => String::new(),
                        }
                    } else {
                        let actual_label = actual.label(lang);
                        lang_format!(
                            lang,
                            "저장했지만 다른 화면의 변경이 있어 현재 요약은 '{actual_label}' 상태예요.",
                            "Saved, though another screen's change leaves the summary at '{actual_label}'."
                        )
                    };
                    self.notif_summary_notice = Some((msg, false));
                }
            }
        } else if let Some(PendingSettingsPatchKind::NotificationCategory(_)) = popped_kind {
            let settled_patch = self.pending_notif_patches.pop_front();
            let confirmed_cats = &self.settings_sync.confirmed.notifications.categories;
            let updates_applied = settled_patch.as_ref().is_none_or(|p| {
                p.updates.iter().all(|(cat, next)| {
                    if *cat == NotificationCategoryKey::TurnCompleted
                        && confirmed_cats.turn_completed.is_none()
                    {
                        return false;
                    }
                    cat.get(confirmed_cats) == *next
                })
            });
            if !updates_applied {
                if self.notif_failed_patch.is_none() {
                    self.notif_summary_notice = Some((
                        self.display_lang
                            .text(
                                "서버가 요청한 분류 변경을 반영하지 않아 현재 확정값을 보여 드려요.",
                                "The server did not apply the requested category change; showing the current confirmed values.",
                            )
                            .to_string(),
                        true,
                    ));
                }
            } else if !self.pending_patch_kinds.has_any_notification_category()
                && self.notif_failed_patch.is_none()
                && !matches!(self.notif_summary_notice, Some((_, true)))
            {
                self.notif_summary_notice = None;
            }
        }
        self.sync_permission_scope_for_current_inputs(false, cx);
        cx.notify();
    }

    pub fn apply_settings_error(&mut self, err: String, from_patch: bool, cx: &mut Context<Self>) {
        self.apply_settings_error_for_language_seq(err, from_patch, None, cx);
    }

    pub fn apply_settings_error_for_language_seq(
        &mut self,
        err: String,
        from_patch: bool,
        lang_seq: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if from_patch {
            self.busy = false;
            let _ = self
                .settings_sync
                .apply_settings_error(&mut self.settings, true);
            let popped_kind = self.pending_patch_kinds.resolve_patch_error(
                &mut self.settings,
                &self.settings_sync.confirmed,
                &mut self.response_style_ui,
            );
            self.language_sync
                .apply_error(&mut self.settings, &mut self.display_lang, lang_seq);
            self.apply_display_lang(self.display_lang);
            let rolled_back_idle = popped_kind == Some(PendingSettingsPatchKind::IdleCompaction);
            self.sync_compaction_input();
            self.sync_idle_compaction_input(
                rolled_back_idle && self.settings_sync.pending_patches == 0,
            );
            if rolled_back_idle {
                self.idle_compaction_error = Some(err.clone());
            }
            if popped_kind == Some(PendingSettingsPatchKind::UpdateMode)
                && self.can_select_update_mode()
            {
                self.request_settled_updates_recheck(cx);
            }
            if matches!(
                popped_kind,
                Some(
                    PendingSettingsPatchKind::NotificationCategory(_)
                        | PendingSettingsPatchKind::NotificationCategoryBatch { .. }
                )
            ) {
                if let Some(failed) = self.pending_notif_patches.pop_front() {
                    self.notif_failed_patch = Some(merge_failed_notification_patch(
                        self.notif_failed_patch.take(),
                        failed,
                    ));
                }
                self.notif_summary_notice = Some((
                    self.display_lang
                        .text(
                            "저장에 실패해 방금 바꾼 항목만 되돌렸어요.",
                            "Couldn't save, so only the items you just changed were reverted.",
                        )
                        .to_string(),
                    true,
                ));
            }
            self.notify_sidebar_update_notice();
        }
        self.notice = Some((err, true));
        cx.notify();
    }

    fn sync_response_style_input_from_settings(&mut self) {
        sync_response_style_custom_buffer(
            self.active_field,
            &self.settings.response_style.custom_text,
            &mut self.response_style_custom_input,
        );
    }

    fn selected_project_is_general(&self) -> bool {
        is_selected_project_general(self.selected_project_id.as_deref(), &self.projects)
    }

    pub fn select_project(&mut self, project_id: Option<String>, cx: &mut Context<Self>) {
        self.selected_project_id = project_id;
        self.sync_selected_project_code_scope_globs(true);
        self.sync_permission_scope_for_current_inputs(false, cx);
        cx.notify();
    }

    fn sync_selected_project_code_scope_globs(&mut self, force: bool) {
        sync_project_code_scope_globs_state(
            self.selected_project_id.as_deref(),
            &self.projects,
            &mut self.project_code_scope_globs_loaded_for,
            &mut self.project_code_scope_globs_input,
            force,
        );
    }

    fn submit_project_code_scope_globs(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let projects_modes_available =
            desk_protocol::is_projects_modes_available(self.capabilities.as_ref());
        let Some(proj) = self
            .selected_project_id
            .as_ref()
            .and_then(|pid| self.projects.iter().find(|p| &p.id == pid))
            .cloned()
        else {
            return;
        };
        if !can_edit_project_mode(projects_modes_available, &proj, self.secret_request_access) {
            return;
        }
        if self.project_code_scope_globs_loaded_for.as_deref() != Some(proj.id.as_str()) {
            self.sync_selected_project_code_scope_globs(true);
            cx.notify();
            return;
        }
        match parse_and_validate_code_scope_globs(&self.project_code_scope_globs_input.text()) {
            Ok(globs) => {
                self.notice = None;
                (self.callbacks.on_patch_project)(
                    proj.id,
                    ProjectSettingsPatch {
                        project_mode: Some("mixed".to_string()),
                        code_scope_globs: Some(Some(globs)),
                        ..Default::default()
                    },
                );
            }
            Err(err_msg) => {
                self.notice = Some((lang.text(err_msg.0, err_msg.1).to_string(), true));
            }
        }
        cx.notify();
    }

    fn effective_project_autonomy(&self, proj: &Project) -> String {
        resolve_project_autonomy(proj, &self.settings.autonomy.default)
    }

    /// Applies an updated project patch result (`agentCiEnv` and defaults).
    pub fn apply_project_patch_result(&mut self, res: ProjectPatchResult, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if let Some(ci) = res.agent_ci_env {
            self.project_ci_env.insert(res.id.clone(), ci);
        }
        if let Some(proj) = self.projects.iter_mut().find(|p| p.id == res.id) {
            apply_project_patch_fields(proj, &res);
        }
        if self.selected_project_id.as_deref() == Some(res.id.as_str()) {
            self.sync_selected_project_code_scope_globs(true);
        }
        if res.autonomy.is_some()
            && self
                .permission_scope
                .restored_inheritance_project_id
                .as_deref()
                == Some(res.id.as_str())
        {
            self.permission_scope.restored_inheritance_project_id = None;
        }
        let relevant = self.is_project_relevant_to_permission_scope(&res.id);
        self.sync_permission_scope_for_current_inputs(relevant, cx);
        self.notice = Some((
            lang.text(
                "프로젝트 환경 설정이 저장되었습니다.",
                "Saved project environment settings.",
            )
            .to_string(),
            false,
        ));
        cx.notify();
    }

    pub fn apply_computer_status(
        &mut self,
        result: Result<ComputerStatusDto, String>,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        match result {
            Ok(status) => {
                self.computer_status = Some(status);
                if self
                    .computer_feedback
                    .as_ref()
                    .is_some_and(|(msg, err)| *err || msg.ends_with("...") || msg.ends_with('…'))
                {
                    self.computer_feedback = None;
                }
            }
            Err(_) => {
                self.computer_feedback = Some((
                    lang.text(
                        "컴퓨터 제어 상태를 불러오지 못했습니다. 잠시 후 다시 시도해 주세요.",
                        "Couldn't load the computer control status. Try again in a moment.",
                    )
                    .to_string(),
                    true,
                ));
            }
        }
        cx.notify();
    }

    pub fn apply_computer_action_result(
        &mut self,
        result: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        self.computer_feedback = Some(sanitize_computer_feedback(result, lang));
        cx.notify();
    }

    pub fn set_on_app_update_notice_changed(
        &mut self,
        handler: Arc<dyn Fn(Option<String>) + Send + Sync>,
    ) {
        self.on_app_update_notice_changed = Some(handler);
    }

    pub fn set_on_request_app_update_check(
        &mut self,
        handler: Arc<dyn Fn(bool, u64) + Send + Sync>,
    ) {
        self.on_request_app_update_check = Some(handler);
    }

    pub fn current_sidebar_update_notice(&self) -> Option<String> {
        let notice_enabled = self.settings.updates.effective_mode() != UpdateMode::Off;
        if let Some(app_ver) = self.app_update.sidebar_notice_version(notice_enabled) {
            return Some(app_ver);
        }
        if !notice_enabled || !self.server_connected {
            return None;
        }
        self.updates.as_ref().and_then(|u| {
            crate::app_updates::confirmed_cli_update_version(
                &u.cli_update_summary,
                &self.deferred_cli_versions,
            )
            .map(|ver| format!("cli:{ver}"))
        })
    }

    pub fn notify_sidebar_update_notice(&self) {
        if let Some(cb) = self.on_app_update_notice_changed.as_ref() {
            cb(self.current_sidebar_update_notice());
        }
    }

    fn update_mode_label(mode: UpdateMode, lang: NaraDisplayLang) -> &'static str {
        match mode {
            UpdateMode::Off => lang.text("끄기", "Off"),
            UpdateMode::Notify => lang.text("알림 받기", "Notify me"),
            UpdateMode::Auto => lang.text("버전 확인", "Check for updates"),
        }
    }

    fn update_mode_help(mode: UpdateMode, lang: NaraDisplayLang) -> &'static str {
        match mode {
            UpdateMode::Off => lang.text(
                "새 버전을 자동으로 확인하지 않아요. 다시 확인하려면 알림 받기나 버전 확인을 선택하세요.",
                "Does not check for new versions automatically. Choose Notify me or Check for updates to check again.",
            ),
            UpdateMode::Notify => lang.text(
                "새 버전이 확인되면 설정 옆에 점 하나로 알려요. 자동으로 설치하지 않아요.",
                "Shows a single dot next to Settings when a new version is confirmed. Does not install automatically.",
            ),
            UpdateMode::Auto => lang.text(
                "주기적으로 새 버전을 확인해요. 설치는 직접 시작해요.",
                "Checks for new versions periodically. You still start installation yourself.",
            ),
        }
    }

    fn displayed_update_mode(&self) -> UpdateMode {
        if self.settings_loaded {
            self.settings.updates.effective_mode()
        } else {
            self.updates
                .as_ref()
                .and_then(|u| u.mode)
                .unwrap_or_else(|| self.settings.updates.effective_mode())
        }
    }

    fn can_select_update_mode(&self) -> bool {
        self.settings_loaded
            && !self
                .pending_patch_kinds
                .has(PendingSettingsPatchKind::UpdateMode)
    }

    pub fn select_update_mode(&mut self, mode: UpdateMode, cx: &mut Context<Self>) -> bool {
        if !self.can_select_update_mode() || self.settings.updates.effective_mode() == mode {
            return false;
        }
        self.settings.updates.mode = mode;
        self.settings.updates.check = None;
        let accepted = self.dispatch_settings_patch_with_kind(
            json!({ "updates": { "mode": mode.as_str() } }),
            PendingSettingsPatchKind::UpdateMode,
            None,
        );
        self.notify_sidebar_update_notice();
        cx.notify();
        accepted
    }

    pub fn open_updates_tab(&mut self, cx: &mut Context<Self>) {
        self.active_tab = SettingsTab::UpdatesNetwork;
        if !self.grouped_navigation {
            self.refresh_active_tab_data(cx);
        }
        (self.callbacks.on_open_updates)();
        cx.notify();
    }

    pub fn trigger_app_update_check(&mut self, refresh: bool, cx: &mut Context<Self>) -> bool {
        let Some(seq) = self
            .app_update
            .begin_check(self.app_update.connection_generation)
        else {
            return false;
        };
        if let Some(cb) = self.on_request_app_update_check.as_ref() {
            cb(refresh, seq);
        } else {
            (self.callbacks.on_refresh_updates)(refresh);
        }
        cx.notify();
        true
    }

    pub fn request_settled_updates_recheck(&mut self, cx: &mut Context<Self>) {
        if self.app_update.checking {
            self.pending_updates_recheck = true;
            return;
        }
        let _ = self.trigger_app_update_check(false, cx);
    }

    pub fn apply_app_update_status(
        &mut self,
        generation: u64,
        seq: Option<u64>,
        result: Result<UpdateStatusResponse, String>,
        cx: &mut Context<Self>,
    ) {
        let applied = self
            .app_update
            .apply_status_response(generation, seq, result.clone());
        if !applied {
            return;
        }
        match result {
            Ok(status) => {
                self.updates = Some(status);
            }
            Err(err) => {
                self.updates = None;
                self.notice = Some((err, true));
            }
        }
        self.notify_sidebar_update_notice();
        if std::mem::take(&mut self.pending_updates_recheck) {
            let _ = self.trigger_app_update_check(false, cx);
        }
        cx.notify();
    }

    pub fn close_app_update_guide(&mut self, cx: &mut Context<Self>) {
        if self.app_update.guide_open {
            self.app_update.close_install_guide();
            cx.notify();
        }
    }

    fn limit_server_confirmed(&self) -> bool {
        self.server_connected && !self.server_switched_unverified
    }

    pub fn supports_limit_resume_split(&self) -> bool {
        limit_resume_split_ui_enabled(self.capabilities.as_ref(), &self.settings)
    }

    pub fn select_limit_resume_mode(
        &mut self,
        mode: LimitResumeMode,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.limit_server_confirmed()
            || !self.supports_limit_resume_split()
            || self.pending_patch_kinds.has_limit_resume_mode()
            || self.pending_patch_kinds.has_transient_auto_retry()
            || self.settings.sessions.limit_resume_mode == Some(mode)
        {
            return false;
        }
        self.settings.sessions.limit_resume_mode = Some(mode);
        let accepted = self.dispatch_settings_patch_with_kind(
            json!({ "sessions": { "limitResumeMode": mode.as_str() } }),
            PendingSettingsPatchKind::LimitResumeMode { requested: mode },
            None,
        );
        cx.notify();
        accepted
    }

    pub fn toggle_sessions_auto_retry(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.limit_server_confirmed()
            || self.pending_patch_kinds.has_limit_resume_mode()
            || self.pending_patch_kinds.has_transient_auto_retry()
        {
            return false;
        }
        let next = !self.settings.sessions.auto_retry;
        let split_supported = self.supports_limit_resume_split();
        let patch = build_sessions_auto_retry_patch(
            split_supported,
            next,
            self.settings.sessions.limit_resume_mode,
        );
        self.settings.sessions.auto_retry = next;
        let accepted = self.dispatch_settings_patch_with_kind(
            patch,
            PendingSettingsPatchKind::TransientAutoRetry { requested: next },
            None,
        );
        cx.notify();
        accepted
    }

    pub fn reset_capabilities_for_connection(&mut self, cx: &mut Context<Self>) {
        let had_any = self.capabilities.is_some()
            || !self.server_version.is_empty()
            || self.setup_status.is_some()
            || self.setup_status_error.is_some()
            || self.local_voice.is_some()
            || self.voices.is_some()
            || !self.connected_devices.is_empty()
            || self.server_connected;
        let had_block = self.personal.is_capability_blocked();
        let had_limit_mode = self.settings.sessions.limit_resume_mode.is_some();
        let had_pending = self.settings_sync.pending_patches > 0
            || !self.pending_patch_kinds.items.is_empty()
            || !self.language_sync.pending_language_patches.is_empty()
            || !self.language_sync.pending_patch_is_language.is_empty()
            || self.response_style_ui.pending_patch;
        self.capabilities = None;
        self.settings.sessions.limit_resume_mode = None;
        self.settings_sync.confirmed.sessions.limit_resume_mode = None;
        self.settings.notifications.categories = self
            .settings_sync
            .confirmed
            .notifications
            .categories
            .clone();
        self.settings.notifications.categories.turn_completed = None;
        self.settings_sync
            .confirmed
            .notifications
            .categories
            .turn_completed = None;
        self.notif_summary_notice = None;
        self.notif_failed_patch = None;
        self.pending_notif_patches.clear();
        self.settings_sync.pending_patches = 0;
        self.pending_patch_kinds.items.clear();
        self.language_sync.clear_pending();
        self.response_style_ui.pending_patch = false;
        self.server_version.clear();
        self.server_version_checked_at = None;
        self.server_connected = false;
        self.server_switched_unverified = true;
        self.setup_status = None;
        self.setup_status_error = None;
        self.af_state = None;
        self.computer_status = None;
        self.computer_feedback = None;
        self.connected_devices.clear();
        self.network_status = None;
        self.privacy_state.diagnostics_copy_confirm = false;
        self.updates = None;
        self.update_notes = None;
        self.pending_updates_recheck = false;
        self.deferred_cli_versions.clear();
        let next_gen = self.app_update.connection_generation.wrapping_add(1);
        self.app_update.reset_for_connection(next_gen);
        self.permission_scope
            .reset_for_connection(next_gen, self.permission_scope.connected);
        self.personal.clear_capability_block();
        self.reset_personal_style();
        self.local_voice = None;
        self.voices = None;
        self.image_test_busy = false;
        self.notify_sidebar_update_notice();
        if had_any || had_block || had_limit_mode || had_pending {
            cx.notify();
        }
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if capabilities.is_none() {
            let had_any =
                self.capabilities.is_some() || self.local_voice.is_some() || self.voices.is_some();
            self.capabilities = None;
            self.local_voice = None;
            self.voices = None;
            self.reset_personal_style();
            self.image_test_busy = false;
            if had_any {
                cx.notify();
            }
            return;
        }
        let next = capabilities.map(|caps| self.personal.mask_blocked_capability(caps));
        if self.capabilities != next {
            let had_personal = self.is_capability_available(CapabilityId::PersonalAssistReplyStyle);
            let had_voice_avail = should_refresh_voice_inventory(self.capabilities.as_ref());
            self.capabilities = next;
            if had_personal != self.is_capability_available(CapabilityId::PersonalAssistReplyStyle)
                || !self.is_capability_available(CapabilityId::PersonalAssistReplyStyle)
            {
                self.reset_personal_style();
            }
            if !self.is_capability_available(CapabilityId::ImagesConnectionTest) {
                self.image_test_busy = false;
            }
            if !self.is_capability_available(CapabilityId::VoiceLocalStt) {
                self.local_voice = None;
            }
            if !self.is_capability_available(CapabilityId::VoiceSpeech) {
                self.voices = None;
            }
            if self.active_tab == SettingsTab::CodeReview {
                self.load_code_review_status_if_needed();
            }
            if self.active_tab == SettingsTab::Media
                && should_refresh_voice_inventory(self.capabilities.as_ref())
                && !had_voice_avail
            {
                (self.callbacks.on_refresh_voice)();
            }
            cx.notify();
        }
    }

    fn capability_state(&self, id: CapabilityId) -> Option<CapabilityState> {
        resolve_pane_capability_state(self.capabilities.as_ref(), id)
    }

    fn is_capability_available(&self, id: CapabilityId) -> bool {
        matches!(self.capability_state(id), Some(CapabilityState::Available))
    }

    fn capability_unavailable_text(&self, id: CapabilityId) -> &'static str {
        let lang = self.display_lang;
        pane_capability_unavailable_text(self.capabilities.as_ref(), id, lang)
    }

    fn ensure_notes_fetched_for_available(&self) {
        let Some(target) = self.app_update.available_version() else {
            return;
        };
        let already_loaded = self
            .update_notes
            .as_ref()
            .and_then(|n| n.version.as_deref())
            .is_some_and(|v| {
                v.trim().trim_start_matches(['v', 'V'])
                    == target.trim().trim_start_matches(['v', 'V'])
            });
        if !already_loaded {
            (self.callbacks.on_fetch_update_notes)(Some(target));
        }
    }

    pub fn maybe_trigger_initial_app_update_check(&mut self, cx: &mut Context<Self>) -> bool {
        if self.settings.updates.effective_mode() == UpdateMode::Off
            || self.app_update.last_success.is_some()
            || self.app_update.checking
        {
            return false;
        }
        self.trigger_app_update_check(false, cx)
    }

    /// Triggers initial data fetches relevant to the active tab.
    pub fn refresh_active_tab_data(&mut self, cx: &mut Context<Self>) {
        self.personal.entered = self.active_tab == SettingsTab::General;
        self.reset_personal_style();
        cx.notify();
        match self.active_tab {
            SettingsTab::General => {
                (self.callbacks.on_refresh_af_state)();
                (self.callbacks.on_refresh_computer_status)();
            }
            SettingsTab::Models => {}
            SettingsTab::CodeReview => {
                self.load_code_review_status_if_needed();
            }
            SettingsTab::Environment => {
                (self.callbacks.on_refresh_secrets)();
                if !self.selected_project_is_general() {
                    (self.callbacks.on_refresh_github)();
                }
                self.refresh_permission_scope_if_needed(true, cx);
            }
            SettingsTab::Media => {
                (self.callbacks.on_refresh_image_engines)(self.selected_project_id.clone());
                if should_refresh_voice_inventory(self.capabilities.as_ref()) {
                    (self.callbacks.on_refresh_voice)();
                }
                (self.callbacks.on_refresh_secrets)();
            }
            SettingsTab::UpdatesNetwork => {
                let _ = self.trigger_app_update_check(false, cx);
            }
            SettingsTab::Shortcuts => {}
            SettingsTab::About => {
                self.about_state
                    .ensure_notices_loaded(&self.app_update.installed);
            }
        }
    }

    fn enabled_raw_providers(&self) -> Vec<&PickerProvider> {
        self.raw_providers
            .iter()
            .filter(|p| !self.settings.providers.disabled.iter().any(|d| d == &p.id))
            .collect()
    }

    fn active_composer(&self) -> Option<&ComposerBuffer> {
        match self.active_field? {
            SettingsTextField::PersonalExample => Some(&self.personal.input),
            field @ (SettingsTextField::PersonalDraftRequest
            | SettingsTextField::PersonalDraftBody) => Some(self.personal.draft_buffer(field)),
            SettingsTextField::ResponseStyleCustom => Some(&self.response_style_custom_input),
            SettingsTextField::GlobalCompactionThreshold => {
                Some(&self.global_compaction_threshold_input)
            }
            SettingsTextField::IdleCompactionMinUsed => Some(&self.idle_compaction_min_used_input),
            SettingsTextField::CustomModelId => Some(&self.custom_model_id),
            SettingsTextField::CustomModelLabel => Some(&self.custom_model_label),
            SettingsTextField::HttpEndpointHost => Some(&self.http_host_input),
            SettingsTextField::SecretKey => Some(&self.secret_key_input),
            SettingsTextField::SecretValue => Some(&self.secret_value_input),
            SettingsTextField::NetworkPassword => Some(&self.network_password_input),
            SettingsTextField::ProjectCodeScopeGlobs => Some(&self.project_code_scope_globs_input),
            SettingsTextField::NoticesSearch => Some(&self.about_state.notices_search_input),
        }
    }

    fn active_composer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        match self.active_field? {
            SettingsTextField::PersonalExample => {
                self.personal.editable().then_some(&mut self.personal.input)
            }
            field @ (SettingsTextField::PersonalDraftRequest
            | SettingsTextField::PersonalDraftBody) => self.personal.draft_buffer_mut(field),
            SettingsTextField::ResponseStyleCustom => Some(&mut self.response_style_custom_input),
            SettingsTextField::GlobalCompactionThreshold => {
                Some(&mut self.global_compaction_threshold_input)
            }
            SettingsTextField::IdleCompactionMinUsed => {
                Some(&mut self.idle_compaction_min_used_input)
            }
            SettingsTextField::CustomModelId => Some(&mut self.custom_model_id),
            SettingsTextField::CustomModelLabel => Some(&mut self.custom_model_label),
            SettingsTextField::HttpEndpointHost => Some(&mut self.http_host_input),
            SettingsTextField::SecretKey => Some(&mut self.secret_key_input),
            SettingsTextField::SecretValue => Some(&mut self.secret_value_input),
            SettingsTextField::NetworkPassword => Some(&mut self.network_password_input),
            SettingsTextField::ProjectCodeScopeGlobs => {
                Some(&mut self.project_code_scope_globs_input)
            }
            SettingsTextField::NoticesSearch => Some(&mut self.about_state.notices_search_input),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn response_style_pending_patch(&self) -> bool {
        self.response_style_ui.pending_patch
    }

    pub(crate) fn is_editing_focused(&self, window: &Window) -> bool {
        self.active_field.is_some() && self.focus_handle.is_focused(window)
    }

    pub(crate) fn end_field_editing(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active_field.is_none() {
            return false;
        }
        self.clear_active_ime();
        self.active_field = None;
        cx.notify();
        true
    }

    fn clear_active_ime(&mut self) {
        if let Some(buf) = self.active_composer_mut() {
            buf.unmark_text();
        }
    }

    fn focus_field(
        &mut self,
        field: SettingsTextField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_field != Some(field) {
            self.clear_active_ime();
            self.active_field = Some(field);
        }
        window.focus(&self.focus_handle);
        cx.notify();
    }

    fn on_paste(&mut self, _: &SettingsPanePaste, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        let single_line = if self.active_field == Some(SettingsTextField::ProjectCodeScopeGlobs) {
            text.replace("\r\n", ", ").replace(['\r', '\n'], ", ")
        } else {
            text.replace(['\r', '\n'], "")
        };
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_text_in_range(None, &single_line);
            self.personal.draft_edited();
            self.notice = None;
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.app_update.guide_open {
            self.app_update.close_install_guide();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if !self.focus_handle.is_focused(window) {
            self.end_field_editing(cx);
            return;
        }
        if event.keystroke.key == "tab" {
            self.end_field_editing(cx);
            return;
        }
        let Some(field) = self.active_field else {
            return;
        };
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };

        if primary && key.eq_ignore_ascii_case("v") {
            self.on_paste(&SettingsPanePaste, window, cx);
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("a") {
            if let Some(buf) = self.active_composer_mut() {
                buf.select_all();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("c") {
            if let Some(buf) = self.active_composer() {
                let text = buf.text().to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            cx.stop_propagation();
            return;
        }

        if let Some(buf) = self.active_composer()
            && buf.is_composing()
        {
            return;
        }

        match key {
            "backspace" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.backspace();
                    self.notice = None;
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "delete" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.delete();
                    self.notice = None;
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "left" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_left();
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "right" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_right();
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "home" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_home();
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "end" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_end();
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "enter" => {
                match field {
                    SettingsTextField::PersonalExample
                    | SettingsTextField::PersonalDraftRequest => {}
                    SettingsTextField::PersonalDraftBody => {
                        if let Some(buf) = self.active_composer_mut() {
                            buf.insert_newline();
                            self.personal.draft_edited();
                            cx.notify();
                        }
                    }
                    SettingsTextField::ResponseStyleCustom => {
                        self.submit_response_style_custom(cx);
                    }
                    SettingsTextField::GlobalCompactionThreshold => {
                        self.submit_global_compaction_threshold(cx);
                    }
                    SettingsTextField::IdleCompactionMinUsed => {
                        self.submit_idle_compaction_min_used(cx);
                    }
                    SettingsTextField::CustomModelId | SettingsTextField::CustomModelLabel => {
                        self.submit_custom_model(cx);
                    }
                    SettingsTextField::HttpEndpointHost => {
                        self.submit_http_endpoint_host(cx);
                    }
                    SettingsTextField::SecretKey | SettingsTextField::SecretValue => {
                        self.submit_secret_form(cx);
                    }
                    SettingsTextField::NetworkPassword => {
                        self.submit_network_password(cx);
                    }
                    SettingsTextField::ProjectCodeScopeGlobs => {
                        self.submit_project_code_scope_globs(cx);
                    }
                    SettingsTextField::NoticesSearch => {}
                }
                cx.stop_propagation();
            }
            "escape" => {
                self.end_field_editing(cx);
                cx.stop_propagation();
            }
            _ => {
                if let Some(ch) = &event.keystroke.key_char
                    && !mods.control
                    && !mods.platform
                    && !mods.alt
                    && !ch.chars().all(|c| c.is_control())
                {
                    let clean = ch.replace(['\r', '\n'], "");
                    if let Some(buf) = self.active_composer_mut() {
                        buf.replace_text_in_range(None, &clean);
                        self.notice = None;
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
            }
        }
        self.personal.draft_edited();
    }

    fn submit_response_style_custom(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let trimmed = match validate_response_style_custom_text(
            self.response_style_custom_input.text(),
            lang,
        ) {
            Ok(text) => text,
            Err(err) => {
                self.notice = Some((err, true));
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.response_style_ui.pending_patch = true;
        self.response_style_ui.custom_editor_open = true;
        self.settings.response_style.preset = "custom".to_string();
        self.settings.response_style.custom_text = trimmed.clone();
        self.active_field = None;
        self.sync_response_style_input_from_settings();
        self.notice = None;
        self.dispatch_settings_patch_with_kind(
            json!({
                "responseStyle": {
                    "preset": "custom",
                    "customText": trimmed
                }
            }),
            PendingSettingsPatchKind::ResponseStyle,
            None,
        );
        cx.notify();
    }

    fn submit_custom_model(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let Some(provider_id) = self.selected_custom_provider_id.clone() else {
            self.notice = Some((
                lang.text(
                    "먼저 활성 프로바이더를 선택해 주세요.",
                    "Select an active provider first.",
                )
                .to_string(),
                true,
            ));
            cx.notify();
            return;
        };
        let model_id = self.custom_model_id.text().trim().to_string();
        if model_id.is_empty() || model_id.len() > 200 {
            self.notice = Some((
                lang.text(
                    "사용자 지정 모델 ID는 1~200자여야 합니다.",
                    "A custom model ID must be 1–200 characters.",
                )
                .to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        let label_raw = self.custom_model_label.text().trim().to_string();
        let label = (!label_raw.is_empty()).then(|| label_raw.chars().take(100).collect());

        let listed_collision = self
            .raw_providers
            .iter()
            .find(|p| p.id == provider_id)
            .is_some_and(|p| p.models.iter().any(|m| m.id == model_id));
        if listed_collision {
            self.notice = Some((
                lang.text(
                    "이미 기본 목록에 포함된 모델 ID입니다.",
                    "This model ID is already in the default list.",
                )
                .to_string(),
                true,
            ));
            cx.notify();
            return;
        }

        let mut list = self
            .settings
            .models
            .custom
            .get(&provider_id)
            .cloned()
            .unwrap_or_default();
        if list.iter().any(|m| m.id == model_id) {
            self.notice = Some((
                lang.text(
                    "이미 추가된 사용자 지정 모델 ID입니다.",
                    "This custom model ID was already added.",
                )
                .to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        list.push(CustomModelEntry {
            id: model_id,
            label,
        });
        self.settings
            .models
            .custom
            .insert(provider_id.clone(), list.clone());
        self.custom_model_id.clear();
        self.custom_model_label.clear();
        self.notice = Some((
            lang.text(
                "사용자 지정 모델을 추가했습니다.",
                "Added the custom model.",
            )
            .to_string(),
            false,
        ));
        self.dispatch_settings_patch(json!({
            "models": {
                "custom": {
                    provider_id: list
                }
            }
        }));
        cx.notify();
    }

    fn remove_custom_model(&mut self, provider_id: &str, model_id: &str, cx: &mut Context<Self>) {
        let mut list = self
            .settings
            .models
            .custom
            .get(provider_id)
            .cloned()
            .unwrap_or_default();
        list.retain(|m| m.id != model_id);
        self.settings
            .models
            .custom
            .insert(provider_id.to_string(), list.clone());
        self.dispatch_settings_patch(json!({
            "models": {
                "custom": {
                    provider_id: list
                }
            }
        }));
        cx.notify();
    }

    fn toggle_hidden_model(&mut self, provider_id: &str, model_id: &str, cx: &mut Context<Self>) {
        let mut list = self
            .settings
            .models
            .hidden
            .get(provider_id)
            .cloned()
            .unwrap_or_default();
        if let Some(pos) = list.iter().position(|id| id == model_id) {
            list.remove(pos);
        } else {
            list.push(model_id.to_string());
        }
        self.settings
            .models
            .hidden
            .insert(provider_id.to_string(), list.clone());
        self.dispatch_settings_patch(json!({
            "models": {
                "hidden": {
                    provider_id: list
                }
            }
        }));
        cx.notify();
    }

    fn submit_http_endpoint_host(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let host = self.http_host_input.text().trim().to_string();
        if !is_valid_http_endpoint_host(&host) {
            self.notice = Some((
                lang.text("스킴·포트·로컬(.local/.ts.net 등)을 제외한 소문자 공개 DNS 호스트명을 입력해 주세요.", "Enter a lowercase public DNS host name without a scheme, port, or local suffix (.local, .ts.net, and so on).")
                    .to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        if self.settings.providers.http_endpoint_hosts.contains(&host) {
            self.notice = Some((
                lang_format!(
                    lang,
                    "이미 등록된 호스트입니다: {host}",
                    "This host is already registered: {host}"
                ),
                true,
            ));
            cx.notify();
            return;
        }
        self.settings.providers.http_endpoint_hosts.push(host);
        let hosts = self.settings.providers.http_endpoint_hosts.clone();
        self.http_host_input.clear();
        self.notice = Some((
            lang.text(
                "HTTP 엔드포인트 호스트를 추가했습니다.",
                "Added the HTTP endpoint host.",
            )
            .to_string(),
            false,
        ));
        self.dispatch_settings_patch(json!({
            "providers": {
                "httpEndpointHosts": hosts
            }
        }));
        cx.notify();
    }

    fn remove_http_endpoint_host(&mut self, host: &str, cx: &mut Context<Self>) {
        self.settings
            .providers
            .http_endpoint_hosts
            .retain(|entry| entry != host);
        let hosts = self.settings.providers.http_endpoint_hosts.clone();
        self.dispatch_settings_patch(json!({
            "providers": {
                "httpEndpointHosts": hosts
            }
        }));
        cx.notify();
    }

    fn submit_secret_form(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let raw_key = self.secret_key_input.text().trim().to_string();
        let value = self.secret_value_input.text().trim().to_string();
        if validate_secret_key(&raw_key).is_err() {
            self.notice = Some((
                lang.text(
                    "시크릿 키는 영문자, 숫자, '.', '_', '-'만 사용할 수 있습니다.",
                    "A secret key can only use letters, numbers, '.', '_', and '-'.",
                )
                .to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        if value.is_empty() {
            self.notice = Some((
                lang.text(
                    "저장할 시크릿 값을 입력해 주세요.",
                    "Enter a secret value to save.",
                )
                .to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        self.secret_value_input.clear();
        self.notice = Some((
            lang_format!(
                lang,
                "시크릿 '{raw_key}' 저장 요청 중...",
                "Requesting to save secret '{raw_key}'…"
            ),
            false,
        ));
        (self.callbacks.on_put_secret)(raw_key, value);
        cx.notify();
    }

    fn submit_network_password(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let pw = self.network_password_input.text().to_string();
        if let Err(err) = validate_network_password(&pw) {
            self.notice = Some((
                lang.text(err, "The network password must be at least 8 characters.")
                    .to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        self.network_password_input.clear();
        self.notice = Some((
            lang.text(
                "네트워크 비밀번호를 저장하고 있습니다...",
                "Saving the network password…",
            )
            .to_string(),
            false,
        ));
        (self.callbacks.on_set_network_password)(pw);
        cx.notify();
    }

    fn enabled_role_providers(&self) -> Vec<&PickerProvider> {
        self.role_providers
            .iter()
            .filter(|p| !self.settings.providers.disabled.contains(&p.id))
            .collect()
    }

    fn role_choice(
        providers: &[&PickerProvider],
        provider_id: &str,
        model_id: Option<&str>,
    ) -> Option<desk_protocol::RoleDefaults> {
        if provider_id == "auto" {
            return model_id
                .is_none()
                .then(desk_protocol::RoleDefaults::default);
        }
        let provider = providers.iter().find(|p| p.id == provider_id)?;
        let model = if let Some(requested) = model_id {
            Some(provider.models.iter().find(|model| model.id == requested)?)
        } else {
            provider
                .models
                .iter()
                .find(|m| m.is_default)
                .or(provider.models.first())
        };
        let effort = model.filter(|_| provider.supports_effort).and_then(|m| {
            m.default_effort
                .clone()
                .or_else(|| m.efforts.first().cloned())
        });
        Some(desk_protocol::RoleDefaults {
            provider: provider.id.clone(),
            model: model.map(|m| m.id.clone()),
            effort,
        })
    }

    fn role_entry(
        &self,
        role: &'static str,
        label: String,
        provider_id: String,
        model_id: Option<String>,
        cx: &mut Context<Self>,
    ) -> crate::ui_components::choice_menu::Entry {
        let listener = cx.listener(move |this, _: &(), _, cx| {
            let current = this.settings.providers.role_defaults(role);
            if model_id.is_some() && provider_id != current.provider
                || model_id.is_none() && current.provider == provider_id
            {
                return;
            }
            let Some(defaults) = Self::role_choice(
                &this.enabled_role_providers(),
                &provider_id,
                model_id.as_deref(),
            ) else {
                return;
            };
            if current.model == defaults.model && current.provider == defaults.provider {
                return;
            }
            match role {
                "orchestrator" => this.settings.providers.orchestrator = defaults.clone(),
                "pm" => this.settings.providers.pm = defaults.clone(),
                "agent" => this.settings.providers.agent = defaults.clone(),
                _ => return,
            }
            this.dispatch_settings_patch(json!({"providers":{(role):defaults}}));
            cx.notify();
        });
        crate::ui_components::choice_menu::Entry {
            label,
            action: Rc::new(move |w, c| listener(&(), w, c)),
        }
    }

    fn role_menus(
        &self,
        role: &'static str,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        use crate::ui_components::{
            build_room_hint_tooltip, choice_menu::ChoiceMenu, render_secondary_button_frame,
        };
        let providers = self.enabled_role_providers();
        let current = self.settings.providers.role_defaults(role);
        let selected = providers.iter().find(|p| p.id == current.provider);
        let menu = |kind: &str,
                    items: Vec<crate::ui_components::choice_menu::Entry>,
                    index: Option<usize>,
                    fallback: String| {
            let id = match (role, kind) {
                ("orchestrator", "prov") => "orchestrator-provider-menu",
                ("pm", "prov") => "pm-provider-menu",
                ("agent", "prov") => "agent-provider-menu",
                ("orchestrator", _) => "orchestrator-model-menu",
                ("pm", _) => "pm-model-menu",
                _ => "agent-model-menu",
            };
            let label = index
                .and_then(|i| items.get(i))
                .map(|item| item.label.clone())
                .unwrap_or(fallback);
            let trigger = render_secondary_button_frame(
                gpui::SharedString::from(format!("settings-role-{kind}-{role}")),
                palette,
            )
            .w(px(crate::theme::settings_layout::ROLE_BUTTON_WIDTH))
            .max_w_full()
            .min_h(px(crate::theme::component_size::CONTROL_MD + space::S1_5U))
            .text_size(px(type_scale::UI))
            .text_color(rgb(palette.text_primary))
            .bg(rgb(palette.surface_card))
            .tooltip(build_room_hint_tooltip(label.clone(), palette))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(icon_svg(
                IconName::ChevronDown,
                crate::theme::component_size::ICON_MD,
                Hsla::from(rgb(palette.fg2)),
            ));
            ChoiceMenu {
                id,
                items,
                current: index,
                palette,
                trigger,
            }
        };
        let mut provider_items = vec![self.role_entry(
            role,
            lang.text("기본 모델", "Default model").into(),
            "auto".into(),
            None,
            cx,
        )];
        provider_items.extend(
            providers
                .iter()
                .map(|p| self.role_entry(role, p.display_name.clone(), p.id.clone(), None, cx)),
        );
        let provider_index = if current.provider == "auto" {
            Some(0)
        } else {
            providers
                .iter()
                .position(|p| p.id == current.provider)
                .map(|i| i + 1)
        };
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(menu(
                "prov",
                provider_items,
                provider_index,
                current.provider.clone(),
            ));
        if let Some(p) = selected.filter(|p| !p.models.is_empty()) {
            let model_items = p
                .models
                .iter()
                .map(|m| {
                    self.role_entry(role, m.label.clone(), p.id.clone(), Some(m.id.clone()), cx)
                })
                .collect();
            let model_index = p
                .models
                .iter()
                .position(|m| current.model.as_ref() == Some(&m.id));
            controls = controls.child(menu(
                "model",
                model_items,
                model_index,
                current
                    .model
                    .unwrap_or_else(|| lang.text("기본 모델", "Default model").into()),
            ));
        }
        controls
    }

    fn one_shot_provider_ids(providers: &[ProviderInfo]) -> Vec<String> {
        providers
            .iter()
            .filter(|p| p.capabilities.get("oneShot").and_then(Value::as_bool) == Some(true))
            .map(|p| p.id.clone())
            .collect()
    }

    fn followup_provider_ids(providers: &[ProviderInfo]) -> Vec<String> {
        let allowed = |p: &&ProviderInfo| {
            p.capabilities.get("followups").and_then(Value::as_bool) != Some(false)
        };
        Self::one_shot_provider_ids(
            &providers
                .iter()
                .filter(allowed)
                .cloned()
                .collect::<Vec<_>>(),
        )
    }

    fn normalize_utility_provider_key(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            "auto".to_string()
        } else {
            trimmed.to_ascii_lowercase()
        }
    }

    fn followup_status_help(
        lang: NaraDisplayLang,
        show_followups: bool,
        job_enabled: bool,
        utility_provider: &str,
        raw_providers: &[PickerProvider],
        enabled_providers: &[&PickerProvider],
        followup_provider_ids: &[String],
    ) -> &'static str {
        if !show_followups && !job_enabled {
            return lang.text(
                "꺼짐: 후속 제안 표시와 보조 작업 허용이 모두 꺼져 있어요. 새 제안용 보조 호출은 0건이고 제안을 만들려고 답변을 보내지 않아요.",
                "Off: both showing follow-up suggestions and the utility job are off. New suggestion calls: 0. No reply is sent for suggestions.",
            );
        }
        if !show_followups {
            return lang.text(
                "꺼짐: 후속 제안 표시가 꺼져 있어 보조 작업 허용이 켜져 있어도 새 제안용 보조 호출은 0건이고 제안을 만들려고 답변을 보내지 않아요.",
                "Off: showing follow-up suggestions is off, so even with the utility job on, new suggestion calls: 0. No reply is sent for suggestions.",
            );
        }
        if !job_enabled {
            return lang.text(
                "꺼짐: 보조 모델의 후속 제안 생성이 꺼져 있어 새 제안용 보조 호출은 0건이고 제안을 만들려고 답변을 보내지 않아요.",
                "Off: the follow-up utility job is off, so new suggestion calls: 0. No reply is sent for suggestions.",
            );
        }
        let normalized = Self::normalize_utility_provider_key(utility_provider);
        if matches!(normalized.as_str(), "none" | "off" | "disabled") {
            return lang.text(
                "꺼짐: 보조 모델이 꺼져 있어 새 제안용 보조 호출은 0건이고 답변을 보내지 않아요.",
                "Off: the utility model is off, so new suggestion calls: 0. No reply is sent.",
            );
        }
        if normalized == "auto" {
            return lang.text(
                "준비 필요: 보조 모델을 직접 고른 때만 만들어요. 고르면 답이 끝날 때마다 그 모델을 한 번 더 불러요. 자동은 외부 보조 호출이 0건이고 답변을 보내지 않으며 본문 모델로 바꾸지 않아요.",
                "Setup needed: only created when you pick a utility model. Choosing one calls that model once more after each reply. Auto makes 0 extra helper calls, sends no reply, and does not switch to the main model.",
            );
        }
        let Some(selected) = raw_providers
            .iter()
            .find(|p| p.id.trim().to_ascii_lowercase() == normalized)
        else {
            return lang.text(
                "준비 필요: 이 목록에서 선택한 제공자를 확인할 수 없어 지원 여부를 단정할 수 없어요. 서버가 허용한 단발 글 호출 제공자·모델이면 추가 요청으로 답변을 보낼 수 있고, 아니면 호출하지 않으며 본문 모델로 바꾸지 않아요.",
                "Setup needed: the selected provider could not be confirmed from this list. If the server allows it as a one-shot text provider and model, an extra request with the reply may run; otherwise no call is made and it does not switch to the main model.",
            );
        };
        if !enabled_providers.iter().any(|p| p.id == selected.id) {
            return lang.text(
                "꺼짐: 선택한 제공자가 비활성화되어 있어 새 제안용 보조 호출은 0건이고 제안을 만들려고 답변을 보내지 않으며 본문 모델로 바꾸지 않아요.",
                "Off: the selected provider is disabled, so new suggestion calls are 0, no reply is sent for suggestions, and it does not switch to the main model.",
            );
        }
        if followup_provider_ids.contains(&selected.id) {
            lang.text(
                "사용 가능: 답이 끝날 때마다 본문 모델과 분리된 보조 모델에 답변을 보내 추가 요청으로 제안을 최대 4개까지 만들 수 있어요. 서버가 허용한 모델일 때만 호출하며, 제안 수로 요청 수나 요금은 알 수 없어요.",
                "Ready: after each reply, a separate utility model may receive the reply in an extra request to suggest up to 4 prompts. It runs only for server-allowed models, and suggestion count does not show request count or cost.",
            )
        } else {
            lang.text(
                "준비 필요: 선택한 제공자로는 후속 제안을 만들 수 없어 새 제안용 보조 호출은 0건이며 본문 모델로 바꾸지 않아요.",
                "Setup needed: the selected provider can't create follow-up suggestions, so new suggestion calls are 0 and it does not switch to the main model.",
            )
        }
    }

    fn resolve_next_utility_model_choice(
        capabilities: Option<&Capabilities>,
        current_provider: &str,
        enabled_providers: &[&PickerProvider],
        one_shot_provider_ids: &[String],
    ) -> Option<(String, Option<String>)> {
        if !desk_protocol::is_capability_available(capabilities, CapabilityId::SettingsUtilityModel)
        {
            return None;
        }
        let mut choices = vec!["auto".to_string()];
        choices.extend(
            enabled_providers
                .iter()
                .filter(|p| one_shot_provider_ids.contains(&p.id))
                .map(|p| p.id.clone()),
        );
        let next_idx = choices
            .iter()
            .position(|c| c == current_provider)
            .map(|ix| (ix + 1) % choices.len())
            .unwrap_or(0);
        let next_provider = choices[next_idx].clone();
        let next_model = if next_provider == "auto" {
            None
        } else {
            enabled_providers
                .iter()
                .find(|p| p.id == next_provider)
                .and_then(|p| p.models.last())
                .map(|m| m.id.clone())
        };
        Some((next_provider, next_model))
    }

    fn cycle_utility_provider(&mut self, cx: &mut Context<Self>) {
        let enabled = self.enabled_raw_providers();
        let Some((next_provider, next_model)) = Self::resolve_next_utility_model_choice(
            self.capabilities.as_ref(),
            &self.settings.utility_model.provider,
            &enabled,
            &self.one_shot_provider_ids,
        ) else {
            return;
        };
        self.settings.utility_model.provider = next_provider.clone();
        self.settings.utility_model.model = next_model.clone();
        self.dispatch_settings_patch(json!({
            "utilityModel": {
                "provider": next_provider,
                "model": next_model
            }
        }));
        cx.notify();
    }

    fn render_section_card(
        palette: &'static ThemePalette,
        title: &'static str,
        description: Option<&str>,
    ) -> gpui::Div {
        div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .py(px(space::S2U))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .px(px(space::S2U))
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child(title),
                    )
                    .when_some(description.map(ToOwned::to_owned), |d, desc| {
                        d.child(
                            div()
                                .px(px(space::S2U))
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg4))
                                .child(desc),
                        )
                    }),
            )
    }

    fn render_setting_row(
        palette: &'static ThemePalette,
        label: impl Into<SharedString>,
        help: Option<String>,
        control: impl IntoElement,
    ) -> gpui::Div {
        apply_nara_row_style(
            div()
                .w_full()
                .max_w_full()
                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    render_fill_column_wide()
                        .max_w_full()
                        .child(
                            div()
                                .w_full()
                                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::LH_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .child(label.into()),
                        )
                        .when_some(help, |d, h| {
                            d.child(
                                div()
                                    .w_full()
                                    .min_w(px(crate::theme::nara_layout::ZERO_PX))
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(h),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(control),
                ),
            RowState::Normal,
            palette,
        )
    }

    fn render_setting_row_with_error(
        palette: &'static ThemePalette,
        label: impl Into<String>,
        help: Option<String>,
        error: Option<String>,
        focused: bool,
        control: impl IntoElement,
    ) -> gpui::Div {
        nara_form_with_slot(
            NaraFormRow {
                label: label.into(),
                value: String::new(),
                error,
                summary_sentence: help,
                state: PartState::Idle,
            },
            focused,
            Some(control.into_any_element()),
            palette,
        )
    }

    fn render_toggle_button(
        id: impl Into<SharedString>,
        checked: bool,
        on_label: &'static str,
        off_label: &'static str,
        palette: &'static ThemePalette,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        Self::render_toggle_button_with_disabled(
            id,
            checked,
            (on_label, off_label),
            false,
            palette,
            on_click,
            cx,
        )
    }

    fn render_toggle_button_with_disabled(
        id: impl Into<SharedString>,
        checked: bool,
        labels: (&'static str, &'static str),
        disabled: bool,
        palette: &'static ThemePalette,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (on_label, off_label) = labels;
        let id_shared: SharedString = id.into();
        let btn = div()
            .id(id_shared)
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S2_5U))
            .py(px(space::S1U))
            .rounded(px(radius::MD))
            .bg(if checked {
                palette.tint_bg(palette.done)
            } else {
                rgb(palette.s2)
            })
            .border(px(border::FOCUS))
            .border_color(if checked {
                palette.tint_border(palette.done)
            } else {
                rgba(palette.line)
            })
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if checked {
                rgb(palette.fg)
            } else {
                rgb(palette.fg3)
            })
            .child(if checked { on_label } else { off_label });
        if disabled {
            btn.opacity(opacity::MUTED)
        } else {
            btn.hover(|s| s.bg(rgb(palette.s3)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, win, cx| on_click(this, win, cx)))
        }
    }

    fn render_pill_button(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        active: bool,
        palette: &'static ThemePalette,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        Self::render_pill_button_with_disabled(id, label, active, false, palette, on_click, cx)
    }

    fn render_pill_button_with_disabled(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        active: bool,
        disabled: bool,
        palette: &'static ThemePalette,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let id_shared: SharedString = id.into();
        let btn = div()
            .id(id_shared)
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S2_5U))
            .py(px(space::S1U))
            .rounded(px(radius::MD))
            .bg(if active {
                rgba(palette.sel)
            } else {
                rgb(palette.s2)
            })
            .border(px(border::FOCUS))
            .border_color(if active {
                rgb(palette.ring)
            } else {
                rgba(palette.line)
            })
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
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
            .child(label.into());
        if disabled {
            btn.opacity(opacity::MUTED)
        } else {
            btn.hover(|s| s.bg(rgb(palette.s3)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, win, cx| on_click(this, win, cx)))
        }
    }

    fn render_action_button(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        primary: bool,
        palette: &'static ThemePalette,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        Self::render_action_button_with_disabled(id, label, primary, false, palette, on_click, cx)
    }

    fn render_action_button_with_disabled(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        primary: bool,
        disabled: bool,
        palette: &'static ThemePalette,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let id_shared: SharedString = id.into();
        let (p_bg, p_fg) = primary_action_style(palette, true);
        let btn = div()
            .id(id_shared)
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S2_5U))
            .py(px(space::S1U))
            .rounded(px(radius::MD))
            .bg(if primary { p_bg } else { rgb(palette.s2) })
            .border(px(border::HAIRLINE))
            .border_color(if primary {
                rgba(palette.line2)
            } else {
                rgba(palette.line)
            })
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if primary { p_fg } else { rgb(palette.fg) })
            .child(label.into());
        if disabled {
            btn.opacity(opacity::MUTED)
        } else {
            btn.hover(|s| if primary { s } else { s.bg(rgb(palette.s3)) })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, win, cx| on_click(this, win, cx)))
        }
    }

    pub fn apply_global_compaction_threshold(&mut self, pct: u8, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if !(1..=100).contains(&pct) {
            self.notice = Some((
                lang.text(
                    "자동 압축 임계값은 1~100 사이 정수여야 합니다.",
                    "The auto-compaction threshold must be a whole number from 1 to 100.",
                )
                .to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        self.settings.compaction.auto_compact_threshold_percent = Some(pct);
        self.settings.auto_compact_threshold_percent = Some(pct);
        let mut next = ComposerBuffer::new();
        next.replace_text_in_range(None, &pct.to_string());
        self.global_compaction_threshold_input = next;
        self.active_field = None;
        self.notice = None;
        self.dispatch_settings_patch(json!({
            "compaction": { "autoCompactThresholdPercent": pct }
        }));
        cx.notify();
    }

    pub fn submit_global_compaction_threshold(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let Some(pct) =
            parse_compaction_threshold_percent(self.global_compaction_threshold_input.text())
        else {
            self.notice = Some((
                lang.text(
                    "자동 압축 임계값은 1~100 사이 정수여야 합니다.",
                    "The auto-compaction threshold must be a whole number from 1 to 100.",
                )
                .to_string(),
                true,
            ));
            cx.notify();
            return;
        };
        self.apply_global_compaction_threshold(pct, cx);
    }

    pub fn clear_global_compaction_threshold(&mut self, cx: &mut Context<Self>) {
        self.settings.compaction.auto_compact_threshold_percent = None;
        self.settings.auto_compact_threshold_percent = None;
        let mut next = ComposerBuffer::new();
        next.replace_text_in_range(None, "50");
        self.global_compaction_threshold_input = next;
        self.active_field = None;
        self.notice = None;
        self.dispatch_settings_patch(json!({
            "compaction": { "autoCompactThresholdPercent": Value::Null }
        }));
        cx.notify();
    }

    pub fn apply_idle_compaction_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if !self.has_idle_compaction_support() {
            return;
        }
        self.settings.compaction.idle_compact_enabled = Some(enabled);
        self.idle_compaction_error = None;
        self.notice = None;
        if !self.dispatch_settings_patch_kind(
            json!({
                "compaction": { "idleCompactEnabled": enabled }
            }),
            true,
        ) {
            self.idle_compaction_error = Some(
                lang.text(
                    "설정을 불러오는 중입니다. 잠시 후 다시 시도해 주세요.",
                    "Loading settings. Try again in a moment.",
                )
                .to_string(),
            );
        }
        cx.notify();
    }

    pub fn apply_idle_compaction_min_used(&mut self, pct: u8, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if !self.has_idle_compaction_support() {
            return;
        }
        if !(IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR..=IDLE_COMPACTION_MIN_USED_PERCENT_CEILING)
            .contains(&pct)
        {
            self.idle_compaction_error = Some(
                UiCopyKey::SettingsIdleCompactionRangeError
                    .text(self.display_lang)
                    .to_string(),
            );
            self.notice = Some((
                UiCopyKey::SettingsIdleCompactionRangeError
                    .text(self.display_lang)
                    .to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        self.settings.compaction.idle_compact_min_used_percent = Some(pct);
        let mut next = ComposerBuffer::new();
        next.replace_text_in_range(None, &pct.to_string());
        self.idle_compaction_min_used_input = next;
        self.active_field = None;
        self.idle_compaction_error = None;
        self.notice = None;
        if !self.dispatch_settings_patch_kind(
            json!({
                "compaction": { "idleCompactMinUsedPercent": pct }
            }),
            true,
        ) {
            self.idle_compaction_error = Some(
                lang.text(
                    "설정을 불러오는 중입니다. 잠시 후 다시 시도해 주세요.",
                    "Loading settings. Try again in a moment.",
                )
                .to_string(),
            );
        }
        cx.notify();
    }

    pub fn submit_idle_compaction_min_used(&mut self, cx: &mut Context<Self>) {
        let Some(pct) =
            parse_idle_compaction_min_used_percent(self.idle_compaction_min_used_input.text())
        else {
            self.idle_compaction_error = Some(
                UiCopyKey::SettingsIdleCompactionRangeError
                    .text(self.display_lang)
                    .to_string(),
            );
            self.notice = Some((
                UiCopyKey::SettingsIdleCompactionRangeError
                    .text(self.display_lang)
                    .to_string(),
                true,
            ));
            cx.notify();
            return;
        };
        self.apply_idle_compaction_min_used(pct, cx);
    }

    fn composer_for_field(&self, field: SettingsTextField) -> &ComposerBuffer {
        match field {
            SettingsTextField::PersonalExample => &self.personal.input,
            SettingsTextField::PersonalDraftRequest | SettingsTextField::PersonalDraftBody => {
                self.personal.draft_buffer(field)
            }
            SettingsTextField::ResponseStyleCustom => &self.response_style_custom_input,
            SettingsTextField::GlobalCompactionThreshold => &self.global_compaction_threshold_input,
            SettingsTextField::IdleCompactionMinUsed => &self.idle_compaction_min_used_input,
            SettingsTextField::CustomModelId => &self.custom_model_id,
            SettingsTextField::CustomModelLabel => &self.custom_model_label,
            SettingsTextField::HttpEndpointHost => &self.http_host_input,
            SettingsTextField::SecretKey => &self.secret_key_input,
            SettingsTextField::SecretValue => &self.secret_value_input,
            SettingsTextField::NetworkPassword => &self.network_password_input,
            SettingsTextField::ProjectCodeScopeGlobs => &self.project_code_scope_globs_input,
            SettingsTextField::NoticesSearch => &self.about_state.notices_search_input,
        }
    }

    fn render_input_box(
        &self,
        spec: SettingsInputSpec,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.render_input_box_with_min_w(
            spec,
            dim::legacy::D140,
            palette,
            is_focused,
            caret_visible,
            cx,
        )
    }

    fn render_input_box_with_min_w(
        &self,
        spec: SettingsInputSpec,
        min_w: f32,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let field = spec.field;
        let buf = self.composer_for_field(field);
        let is_active = self.active_field == Some(field);
        let entity = cx.entity();
        div()
            .id(spec.id)
            .w_full()
            .min_w(px(min_w))
            .h(px(component_size::CONTROL_MD))
            .overflow_hidden()
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border(px(border::FOCUS))
            .border_color(if is_active && is_focused {
                rgb(palette.ring)
            } else {
                rgba(palette.line)
            })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    this.focus_field(field, window, cx);
                }),
            )
            .child(SettingsTextInputHook {
                pane: entity,
                field,
                palette,
                placeholder: spec.placeholder,
                text: buf.text().to_string(),
                masked: spec.masked,
                selected: buf.selected_range(),
                marked: buf.marked_range(),
                is_active,
                pane_focused: is_focused && caret_visible,
            })
    }

    pub(crate) fn factory_stop_row(
        palette: &'static ThemePalette,
        control: impl IntoElement,
        lang: NaraDisplayLang,
    ) -> gpui::Div {
        Self::render_setting_row(
            palette,
            lang.text("자동 작업 전체 정지", "Stop all automatic work"),
            Some(
                lang.text(
                    "실행 중인 작업은 각 작업의 진행 화면에서 확인하세요.",
                    "Check running work on each task's progress screen.",
                )
                .to_owned(),
            ),
            control,
        )
    }

    fn render_computer_control_card(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let lang_mode = self.display_lang;
        let mut card = Self::render_section_card(
            palette,
            UiCopyKey::SettingsComputerControlTitle.text(lang_mode),
            Some(UiCopyKey::SettingsComputerControlDesc.text(lang_mode)),
        );

        let (ax_badge, sr_badge, helper_badge, helper_help, session_locked) =
            if let Some(status) = &self.computer_status {
                let (ax_g, ax_l, ax_t) =
                    computer_permission_badge(status.effective_accessibility_state(), lang);
                let (sr_g, sr_l, sr_t) =
                    computer_permission_badge(status.effective_screen_recording_state(), lang);
                let (hlp_g, hlp_l, hlp_t) = computer_helper_badge(status.helper_available, lang);
                let help = if status.helper_available {
                    lang.text(
                        "로컬 컴퓨터 제어 헬퍼가 준비되었습니다.",
                        "The local computer control helper is ready.",
                    )
                } else {
                    lang.text(
                        "앱 번들에 컴퓨터 제어 헬퍼가 설치되어 있지 않습니다.",
                        "The computer control helper isn't installed in the app bundle.",
                    )
                };
                (
                    status_pill(palette, ax_g, ax_l, ax_t),
                    status_pill(palette, sr_g, sr_l, sr_t),
                    status_pill(palette, hlp_g, hlp_l, hlp_t),
                    help,
                    status.session_locked,
                )
            } else {
                (
                    status_pill(
                        palette,
                        "•",
                        lang.text("확인 중", "Checking"),
                        StatusTone::Idle,
                    ),
                    status_pill(
                        palette,
                        "•",
                        lang.text("확인 중", "Checking"),
                        StatusTone::Idle,
                    ),
                    status_pill(
                        palette,
                        "•",
                        lang.text("확인 중", "Checking"),
                        StatusTone::Idle,
                    ),
                    lang.text(
                        "헬퍼 연결 상태를 확인하고 있습니다.",
                        "Checking the helper connection.",
                    ),
                    false,
                )
            };

        let helper_pills = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(helper_badge)
            .when(session_locked, |d| {
                d.child(status_pill(
                    palette,
                    "⊘",
                    lang.text("화면 잠김", "Screen locked"),
                    StatusTone::Needs,
                ))
            });

        let rows = render_fixed_column_md()
            .child(Self::render_setting_row(
                palette,
                lang.text("손쉬운 사용", "Accessibility"),
                Some(
                    lang.text(
                        "마우스 클릭과 키보드 입력 제어에 필요합니다.",
                        "Needed to control mouse clicks and keyboard input.",
                    )
                    .to_string(),
                ),
                ax_badge,
            ))
            .child(Self::render_setting_row(
                palette,
                lang.text("화면 기록", "Screen Recording"),
                Some(
                    lang.text(
                        "열려 있는 앱과 화면 내용을 확인하는 데 필요합니다.",
                        "Needed to see open apps and what is on the screen.",
                    )
                    .to_string(),
                ),
                sr_badge,
            ))
            .child(Self::render_setting_row(
                palette,
                lang.text("헬퍼 상태", "Helper status"),
                Some(helper_help.to_string()),
                helper_pills,
            ));

        card = card.child(self.probe_children("computer-control-rows", rows));

        if self
            .computer_status
            .as_ref()
            .is_some_and(ComputerStatusDto::shows_adhoc_signing_notice)
        {
            let notice = div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(palette.tint_bg(palette.needs))
                .border_1()
                .border_color(palette.tint_border(palette.needs))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(lang.text(
                    COMPUTER_ADHOC_SIGNING_NOTICE,
                    COMPUTER_ADHOC_SIGNING_NOTICE_EN,
                ));
            card = card.child(self.probe_children(
                "computer-control-signing-notice",
                div().w_full().flex_shrink_0().child(notice),
            ));
        }

        if let Some((feedback, is_err)) = &self.computer_feedback {
            let (fb_fg, fb_bg, fb_border) = if *is_err {
                danger_pill_colors(palette)
            } else {
                (
                    rgb(palette.done),
                    palette.tint_bg(palette.done),
                    palette.tint_border(palette.done),
                )
            };
            let banner = div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(fb_bg)
                .border_1()
                .border_color(fb_border)
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fb_fg)
                .child(feedback.clone());
            card = card.child(self.probe_children(
                "computer-control-feedback",
                div().w_full().flex_shrink_0().child(banner),
            ));
        }

        let permission_gate = self.computer_permission_action_gate();
        let can_modify_permissions = permission_gate == ComputerPermissionActionGate::Allowed;
        let (reset_fg, reset_bg, reset_border) = danger_pill_colors(palette);

        let actions = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U))
            .child(Self::render_action_button(
                "settings-computer-refresh",
                lang.text("상태 새로고침", "Refresh status"),
                false,
                palette,
                |this, _, cx| {
                    this.computer_feedback = Some((
                        this.display_lang.text("컴퓨터 제어 상태를 다시 확인하고 있습니다...", "Checking the computer control status again…").to_string(),
                        false,
                    ));
                    (this.callbacks.on_refresh_computer_status)();
                    cx.notify();
                },
                cx,
            ))
            .when(can_modify_permissions, |row| {
                let reset_btn = div()
                    .id("settings-computer-reset")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::legacy::PX11))
                    .py(px(space::legacy::PX5_5))
                    .rounded(px(radius::MD))
                    .bg(reset_bg)
                    .border_1()
                    .border_color(reset_border)
                    .hover(|s| s.shadow(palette.lift_2()))
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(reset_fg)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        let Some(target) = this.guard_computer_permission_action(cx) else {
                            return;
                        };
                        this.computer_feedback = Some((
                            this.display_lang.text("컴퓨터 제어 권한을 초기화하고 있습니다...", "Resetting computer control permissions…").to_string(),
                            false,
                        ));
                        match target {
                            ComputerPermissionActionTarget::Backend(client, runtime) => {
                                let lang = this.display_lang;
                                this.spawn_computer_action(runtime, cx, async move {
                                    match client.reset_computer_permissions("all").await {
                                        Ok(_) => (
                                            client.get_computer_status().await.ok(),
                                            Ok(lang.text("컴퓨터 제어 권한을 초기화했습니다. 권한을 다시 허용해 주세요.", "Reset the computer control permissions. Allow them again.").to_string()),
                                        ),
                                        Err(_) => (
                                            None,
                                            Err(lang.text("권한 초기화에 실패했습니다. 잠시 후 다시 시도해 주세요.", "Couldn't reset the permissions. Try again in a moment.").to_string()),
                                        ),
                                    }
                                });
                            }
                            ComputerPermissionActionTarget::Callback => {
                                (this.callbacks.on_reset_computer_permissions)();
                            }
                        }
                        cx.notify();
                    }))
                    .child(lang.text("권한 초기화", "Reset permissions"));
                row.child(Self::render_action_button(
                    "settings-computer-open-accessibility",
                    lang.text("손쉬운 사용 열기", "Open Accessibility"),
                    false,
                    palette,
                    |this, _, cx| {
                        let Some(target) = this.guard_computer_permission_action(cx) else {
                            return;
                        };
                        match target {
                            ComputerPermissionActionTarget::Backend(client, runtime) => {
                                let lang = this.display_lang;
                                this.spawn_computer_action(runtime, cx, async move {
                                    match client.open_computer_permissions("accessibility").await {
                                        Ok(_) => (
                                            client.get_computer_status().await.ok(),
                                            Ok(lang.text("손쉬운 사용 설정 화면을 열었습니다.", "Opened the Accessibility settings.").to_string()),
                                        ),
                                        Err(_) => (
                                            None,
                                            Err(lang.text("시스템 설정 화면을 열지 못했습니다. macOS 시스템 설정에서 직접 확인해 주세요.", "Couldn't open System Settings. Check macOS System Settings directly.").to_string()),
                                        ),
                                    }
                                });
                            }
                            ComputerPermissionActionTarget::Callback => {
                                (this.callbacks.on_open_computer_permissions)(
                                    "accessibility".to_string(),
                                );
                            }
                        }
                    },
                    cx,
                ))
                .child(Self::render_action_button(
                    "settings-computer-open-screen-recording",
                    lang.text("화면 기록 열기", "Open Screen Recording"),
                    false,
                    palette,
                    |this, _, cx| {
                        let Some(target) = this.guard_computer_permission_action(cx) else {
                            return;
                        };
                        match target {
                            ComputerPermissionActionTarget::Backend(client, runtime) => {
                                let lang = this.display_lang;
                                this.spawn_computer_action(runtime, cx, async move {
                                    match client.open_computer_permissions("screen_recording").await {
                                        Ok(_) => (
                                            client.get_computer_status().await.ok(),
                                            Ok(lang.text("화면 기록 설정 화면을 열었습니다.", "Opened the Screen Recording settings.").to_string()),
                                        ),
                                        Err(_) => (
                                            None,
                                            Err(lang.text("시스템 설정 화면을 열지 못했습니다. macOS 시스템 설정에서 직접 확인해 주세요.", "Couldn't open System Settings. Check macOS System Settings directly.").to_string()),
                                        ),
                                    }
                                });
                            }
                            ComputerPermissionActionTarget::Callback => {
                                (this.callbacks.on_open_computer_permissions)(
                                    "screen_recording".to_string(),
                                );
                            }
                        }
                    },
                    cx,
                ))
                .child(reset_btn)
            })
            .when(!can_modify_permissions, |row| {
                row.child(status_pill(
                    palette,
                    "○",
                    self.computer_permission_gate_pill_label(permission_gate),
                    StatusTone::Idle,
                ))
            });

        card = card.child(self.probe_children("computer-control-actions", actions));

        let probed_card = self.probe_children("computer-control-card-children", card);
        self.probe_children(
            "computer-control-card",
            div().w_full().flex_shrink_0().child(probed_card),
        )
    }

    fn render_response_style_card(
        &self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let show_custom_editor = self
            .response_style_ui
            .is_custom_editor_visible(&self.settings.response_style);
        let active_preset = if show_custom_editor {
            "custom"
        } else {
            self.settings.response_style.normalized_preset()
        };
        let lang_mode = self.display_lang;
        let selected_desc = RESPONSE_STYLE_PRESETS
            .iter()
            .find(|(preset_id, _, _)| *preset_id == active_preset)
            .map(|(preset_id, _, desc)| response_style_preset_desc(preset_id, desc, lang_mode))
            .unwrap_or_else(|| {
                response_style_preset_desc(
                    active_preset,
                    self.settings.response_style.description_ko(),
                    lang_mode,
                )
            });
        let mut card = Self::render_section_card(
            palette,
            UiCopyKey::SettingsResponseStyleTitle.text(lang_mode),
            Some(UiCopyKey::SettingsResponseStyleDesc.text(lang_mode)),
        );

        let mut preset_pills = div().max_w_full().flex().flex_wrap().gap(px(space::S1_5U));
        for &(preset_id, label, _) in RESPONSE_STYLE_PRESETS {
            let active = active_preset == preset_id;
            let display_label = response_style_preset_label(preset_id, label, lang_mode);
            preset_pills = preset_pills.child(Self::render_pill_button(
                format!("settings-response-style-{preset_id}"),
                display_label,
                active,
                palette,
                move |this, _, cx| {
                    this.notice = None;
                    if preset_id == "custom" {
                        this.response_style_ui.custom_editor_open = true;
                        this.sync_response_style_input_from_settings();
                        let existing = this.settings.response_style.custom_text.trim().to_string();
                        if !existing.is_empty()
                            && existing.chars().count() <= MAX_RESPONSE_STYLE_CUSTOM_CHARS
                        {
                            this.settings.response_style.preset = "custom".to_string();
                            this.busy = true;
                            this.response_style_ui.pending_patch = true;
                            this.dispatch_settings_patch_with_kind(
                                json!({
                                    "responseStyle": {
                                        "preset": "custom",
                                        "customText": existing
                                    }
                                }),
                                PendingSettingsPatchKind::ResponseStyle,
                                None,
                            );
                        }
                    } else {
                        this.response_style_ui.custom_editor_open = false;
                        this.settings.response_style.preset = preset_id.to_string();
                        if this.active_field == Some(SettingsTextField::ResponseStyleCustom) {
                            this.active_field = None;
                        }
                        this.busy = true;
                        this.response_style_ui.pending_patch = true;
                        this.dispatch_settings_patch_with_kind(
                            json!({
                                "responseStyle": { "preset": preset_id }
                            }),
                            PendingSettingsPatchKind::ResponseStyle,
                            None,
                        );
                    }
                    cx.notify();
                },
                cx,
            ));
        }

        card = card
            .child(Self::render_setting_row(
                palette,
                lang_mode.text("말투 프리셋", "Tone preset"),
                None,
                self.probe_children("response-style-pills", preset_pills),
            ))
            .child(
                self.probe_children(
                    "response-style-desc",
                    div()
                        .w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::legacy::T11_5))
                        .line_height(px(type_scale::legacy::LH_17))
                        .text_color(rgb(palette.fg2))
                        .child(match lang_mode {
                            NaraDisplayLang::Ko => format!(
                                "{selected_desc} Claude · Codex · Antigravity에 공통 지침 (INSTRUCTIONS.md)과 함께 적용됩니다."
                            ),
                            NaraDisplayLang::En => format!(
                                "{selected_desc} Applied with shared instructions (INSTRUCTIONS.md) across Claude · Codex · Antigravity."
                            ),
                        }),
                ),
            );

        if show_custom_editor {
            let draft_trimmed = self.response_style_custom_input.text().trim();
            let char_count = draft_trimmed.chars().count();
            let over_limit = char_count > MAX_RESPONSE_STYLE_CUSTOM_CHARS;
            let custom_row =
                render_wrap_row()
                    .child(div().flex_1().min_w(px(dim::legacy::D220)).child(
                        self.render_input_box(
                            SettingsInputSpec {
                                id: "settings-response-style-custom-input",
                                field: SettingsTextField::ResponseStyleCustom,
                                placeholder: lang_mode.text(
                                    "예: 초보자도 이해하기 쉽게 핵심부터 짧게 답변해 주세요.",
                                    "e.g., Lead with the answer in plain, concise language.",
                                ),
                                masked: false,
                            },
                            palette,
                            is_focused,
                            caret_visible,
                            cx,
                        ),
                    ))
                    .child(Self::render_action_button(
                        "settings-response-style-custom-apply",
                        lang_mode.text("말투 적용", "Apply tone"),
                        true,
                        palette,
                        |this, _, cx| this.submit_response_style_custom(cx),
                        cx,
                    ));
            let meta_hint = if over_limit {
                lang_format!(
                    lang_mode,
                    "최대 {MAX_RESPONSE_STYLE_CUSTOM_CHARS}자까지 입력할 수 있습니다.",
                    "Up to {MAX_RESPONSE_STYLE_CUSTOM_CHARS} characters."
                )
            } else if draft_trimmed.is_empty() {
                lang_mode
                    .text(
                        "말투 규칙을 입력한 뒤 '말투 적용'을 누르면 저장됩니다.",
                        "Enter tone rules, then select 'Apply tone' to save.",
                    )
                    .to_string()
            } else if self.response_style_ui.confirmed.normalized_preset() != "custom"
                || self.response_style_ui.confirmed.custom_text.trim() != draft_trimmed
            {
                lang_mode
                    .text(
                        "'말투 적용'을 눌러 변경 사항을 저장하세요.",
                        "Select 'Apply tone' to save your changes.",
                    )
                    .to_string()
            } else {
                lang_mode
                    .text(
                        "저장된 직접 입력 말투가 적용 중입니다.",
                        "Your saved custom tone is active.",
                    )
                    .to_string()
            };
            let custom_meta = render_wrap_row_between()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D180))
                        .text_size(px(type_scale::XS2))
                        .text_color(if over_limit {
                            rgb(palette.failed)
                        } else {
                            rgb(palette.fg3)
                        })
                        .child(meta_hint),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(if over_limit {
                            rgb(palette.failed)
                        } else {
                            rgb(palette.fg3)
                        })
                        .child(format!("{char_count}/{MAX_RESPONSE_STYLE_CUSTOM_CHARS}")),
                );
            card = card
                .child(self.probe_children("response-style-custom-row", custom_row))
                .child(self.probe_children("response-style-custom-meta", custom_meta));
        }

        self.probe_children(
            "response-style-card",
            div().w_full().flex_shrink_0().child(card),
        )
    }

    fn render_general_tab(
        &mut self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut col = render_section_stack();

        let ui_lang = self.display_lang;
        let theme_label = match self.theme_mode {
            ThemeMode::Dark => UiCopyKey::SettingsThemeDark.text(ui_lang),
            ThemeMode::Light => UiCopyKey::SettingsThemeLight.text(ui_lang),
        };
        let lang = self.settings.effective_language().to_string();
        let mut appearance = Self::render_section_card(
            palette,
            UiCopyKey::SettingsAppearanceTitle.text(ui_lang),
            Some(UiCopyKey::SettingsAppearanceDesc.text(ui_lang)),
        );
        appearance = appearance
            .child(Self::render_setting_row(
                palette,
                UiCopyKey::SettingsThemeRow.text(ui_lang),
                Some(match ui_lang {
                    NaraDisplayLang::Ko => format!("현재 테마: {theme_label}"),
                    NaraDisplayLang::En => format!("Current theme: {theme_label}"),
                }),
                Self::render_action_button(
                    "settings-general-theme-toggle",
                    UiCopyKey::SettingsThemeToggle.text(ui_lang),
                    false,
                    palette,
                    |this, _, _| (this.callbacks.on_toggle_theme)(),
                    cx,
                ),
            ))
            .child(Self::render_setting_row(
                palette,
                UiCopyKey::SettingsLanguageRow.text(ui_lang),
                Some(UiCopyKey::SettingsLanguageDesc.text(ui_lang).to_string()),
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(Self::render_pill_button(
                        "settings-lang-ko",
                        UiCopyKey::SettingsLanguageKo.text(ui_lang),
                        lang == "ko",
                        palette,
                        |this, _, cx| {
                            this.set_language("ko", cx);
                        },
                        cx,
                    ))
                    .child(Self::render_pill_button(
                        "settings-lang-en",
                        UiCopyKey::SettingsLanguageEn.text(ui_lang),
                        lang == "en",
                        palette,
                        |this, _, cx| {
                            this.set_language("en", cx);
                        },
                        cx,
                    )),
            ));
        col = col.child(appearance);
        col = col.child(self.render_response_style_card(palette, is_focused, caret_visible, cx));
        if self.is_capability_available(CapabilityId::PersonalAssistReplyStyle) {
            self.reconcile_personal_connection(cx);
            if let Some(personal) =
                self.render_personal_style(palette, is_focused, caret_visible, cx)
            {
                col = col.child(personal);
            }
            if let Some(draft) = self.render_personal_draft(palette, is_focused, caret_visible, cx)
            {
                col = col.child(draft);
            }
        }
        col = col.child(self.render_computer_control_card(palette, cx));
        col = col.child(self.render_privacy_settings_card(palette, cx));

        let followups_enabled = self.settings.followups.enabled;
        let followups_send = self.settings.followups.send_on_click;
        let utility_model_available =
            self.is_capability_available(CapabilityId::SettingsUtilityModel);
        let followup_help = if utility_model_available {
            let enabled_providers = self.enabled_raw_providers();
            Self::followup_status_help(
                ui_lang,
                followups_enabled,
                self.settings.utility_model.jobs.followups,
                &self.settings.utility_model.provider,
                &self.raw_providers,
                &enabled_providers,
                &self.followup_provider_ids,
            )
            .to_string()
        } else if !followups_enabled {
            ui_lang
                .text(
                    "꺼짐: 후속 제안 표시가 꺼져 있어 새 제안용 보조 호출은 0건이고 제안을 만들려고 답변을 보내지 않아요.",
                    "Off: showing follow-up suggestions is off, so new suggestion calls are 0 and no reply is sent for suggestions.",
                )
                .to_string()
        } else if self.capabilities.is_none() {
            ui_lang
                .text(
                    "보조 모델 기능 지원 여부를 확인하는 중입니다. 확인 전에는 추가 요청 여부를 단정할 수 없습니다.",
                    "Checking utility model support. Whether extra requests run cannot be confirmed yet.",
                )
                .to_string()
        } else {
            ui_lang
                .text(
                    "이 서버에서는 보조 모델 설정이 꺼져 있습니다. 응답 완료 후 이미 만들어진 제안이 있으면 표시하고, 새 제안 생성 조건은 서버 설정을 따릅니다.",
                    "Utility model settings are unavailable on this server. Existing suggestions are shown after replies, and new generation follows server settings.",
                )
                .to_string()
        };
        let followups_send_help = if followups_send {
            ui_lang.text(
                "켜짐: 제안을 누르면 확인 없이 바로 다음 메시지로 전송합니다.",
                "On: clicking sends the suggestion immediately as the next message.",
            )
        } else {
            ui_lang.text(
                "꺼짐(기본): 제안을 누르면 입력창에 초안으로만 채웁니다. 직접 보내기 전까지 전송하지 않습니다.",
                "Off (default): clicking fills the composer as a draft. Nothing is sent until you send it.",
            )
        };
        let pr_feedback_available = self.is_capability_available(CapabilityId::SessionsPrFeedback);
        let pr_feedback = self.settings.sessions.pr_feedback;
        let continue_after_restart = self.settings.sessions.continue_after_restart;
        let auto_retry = self.settings.sessions.auto_retry;
        let split_limit_policy = self.supports_limit_resume_split();
        let server_confirmed = self.limit_server_confirmed();
        let limit_resume_mode = self.settings.sessions.limit_resume_mode;
        let limit_retry_disabled = !server_confirmed
            || self.pending_patch_kinds.has_limit_resume_mode()
            || self.pending_patch_kinds.has_transient_auto_retry();
        let advanced_retry_open = self.limit_retry_advanced_open;
        let mut behavior = Self::render_section_card(
            palette,
            ui_lang.text("후속 제안 · 세션 동작", "Follow-ups & Sessions"),
            Some(if split_limit_policy {
                ui_lang.text(
                    "대화 후속 제안 칩, 사용 한도 도달 후 동작, 고급 일시 오류 재시도를 따로 제어합니다.",
                    "Control follow-up chips, post-limit behavior, and transient error retries separately.",
                )
            } else if pr_feedback_available {
                ui_lang.text(
                    "대화 후속 제안 칩과 PR 피드백·자동 재시도 동작을 제어합니다.",
                    "Control follow-up chips, PR feedback, and auto-retry behavior.",
                )
            } else {
                ui_lang.text(
                    "대화 후속 제안 칩과 자동 재시도 동작을 제어합니다.",
                    "Control follow-up chips and auto-retry behavior.",
                )
            }),
        );
        let on_lbl = UiCopyKey::SettingsToggleOn.text(ui_lang);
        let off_lbl = UiCopyKey::SettingsToggleOff.text(ui_lang);
        behavior = behavior
            .child(Self::render_setting_row(
                palette,
                UiCopyKey::SettingsFollowupsEnabled.text(ui_lang),
                Some(followup_help),
                div()
                    .max_w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .when(utility_model_available, |d| {
                        d.child(Self::render_action_button(
                            "settings-followups-utility-link",
                            ui_lang.text("모델 설정 열기", "Open model settings"),
                            false,
                            palette,
                            |this, _, cx| {
                                this.active_tab = SettingsTab::Models;
                                if !this.grouped_navigation {
                                    this.refresh_active_tab_data(cx);
                                }
                                (this.callbacks.on_open_provider_accounts)();
                                cx.notify();
                            },
                            cx,
                        ))
                    })
                    .child(Self::render_toggle_button(
                        "settings-followups-enabled",
                        followups_enabled,
                        on_lbl,
                        off_lbl,
                        palette,
                        |this, _, cx| {
                            let next = !this.settings.followups.enabled;
                            this.settings.followups.enabled = next;
                            this.dispatch_settings_patch(json!({ "followups": { "enabled": next } }));
                            cx.notify();
                        },
                        cx,
                    )),
            ))
            .child(Self::render_setting_row(
                palette,
                UiCopyKey::SettingsFollowupsSendOnClick.text(ui_lang),
                Some(followups_send_help.to_string()),
                Self::render_toggle_button(
                    "settings-followups-send",
                    followups_send,
                    on_lbl,
                    off_lbl,
                    palette,
                    |this, _, cx| {
                        let next = !this.settings.followups.send_on_click;
                        this.settings.followups.send_on_click = next;
                        this.dispatch_settings_patch(
                            json!({ "followups": { "sendOnClick": next } }),
                        );
                        cx.notify();
                    },
                    cx,
                ),
            ))
            .when(pr_feedback_available, |d| {
                d.child(
                    div()
                        .id("settings-pr-feedback-row")
                        .w_full()
                        .max_w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(Self::render_setting_row(
                        palette,
                        ui_lang.text("PR 검사 실패 · 리뷰 자동 전달", "Auto-forward PR checks & reviews"),
                        Some(
                            ui_lang
                                .text(
                                    "직접 시작한 세션의 PR에서 검사 실패·신뢰된 수정 요청·충돌이 생기면 확인 항목과 PR 피드백 자동화 이벤트를 만듭니다. 커밋당 1회, PR당 최대 3회이며 세션에는 직접 보내지 않습니다.",
                                    "Creates inbox items and PR feedback events when checks fail, changes are requested, or conflicts appear. Up to once per commit and 3 times per PR.",
                                )
                                .to_string(),
                        ),
                        Self::render_toggle_button(
                            "settings-sessions-pr-feedback",
                            pr_feedback,
                            on_lbl,
                            off_lbl,
                            palette,
                            |this, _, cx| {
                                let next = !this.settings.sessions.pr_feedback;
                                this.settings.sessions.pr_feedback = next;
                                this.dispatch_settings_patch(
                                    json!({ "sessions": { "prFeedback": next } }),
                                );
                                cx.notify();
                            },
                            cx,
                        ),
                    ),
                ))
            })
            .when_some(continue_after_restart, |d, continues| {
                d.child(
                    div()
                        .id("settings-continue-after-restart-row")
                        .w_full()
                        .max_w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(Self::render_setting_row(
                            palette,
                            ui_lang.text(
                                "서버가 다시 켜지면 하던 일 이어 하기",
                                "Continue work after the server restarts",
                            ),
                            Some(
                                ui_lang
                                    .text(
                                        "켬: 서버가 꺼져서 끊긴 대화와 PM이 맡긴 작업을 스스로 이어 해요. 모델을 다시 부를 수 있어요. 직접 멈춘 일은 이어 하지 않아요. 끔: 이어 하기 버튼을 눌러야 계속해요.",
                                        "On: chats and work assigned by a PM that were cut off by a server stop continue by themselves, which can make additional model requests. Work you stopped does not continue. Off: work continues only when you press Continue.",
                                    )
                                    .to_string(),
                            ),
                            Self::render_toggle_button(
                                "settings-sessions-continue-after-restart",
                                continues,
                                on_lbl,
                                off_lbl,
                                palette,
                                move |this, _, cx| {
                                    this.settings.sessions.continue_after_restart = Some(!continues);
                                    this.dispatch_settings_patch(
                                        json!({ "sessions": { "continueAfterRestart": !continues } }),
                                    );
                                    cx.notify();
                                },
                                cx,
                            ),
                        )),
                )
            })
            .child(if split_limit_policy {
                let current_mode = limit_resume_mode.unwrap_or(LimitResumeMode::Manual);
                let choices: [(LimitResumeMode, &str, &str, &str); 3] = [
                    (
                        LimitResumeMode::Manual,
                        "settings-sessions-limit-mode-manual",
                        ui_lang.text("직접 계속", "Continue manually"),
                        ui_lang.text(
                            "예약을 만들지 않고 알림도 보내지 않습니다. 한도가 풀린 뒤 직접 이어서 보냅니다.",
                            "Creates no reservation and sends no notification. Continue manually after the limit resets.",
                        ),
                    ),
                    (
                        LimitResumeMode::Notify,
                        "settings-sessions-limit-mode-notify",
                        ui_lang.text("알림만", "Notify only"),
                        ui_lang.text(
                            "한도가 풀리면 알려 줍니다. 직접 이어 갈 때까지 작업은 멈춰 있습니다.",
                            "Notifies you when the limit resets. Work stays paused until you continue.",
                        ),
                    ),
                    (
                        LimitResumeMode::AutoResume,
                        "settings-sessions-limit-mode-auto-resume",
                        ui_lang.text("자동으로 계속", "Auto-continue"),
                        ui_lang.text(
                            "Nara를 켜 두면 해제 시각 뒤 자동으로 이어서 실행합니다. 추가 요청·비용이 발생할 수 있습니다.",
                            "Automatically resumes after reset while Nara stays open. May incur additional requests and cost.",
                        ),
                    ),
                ];
                let mut choice_grid = div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2U));
                for (mode, id, title, desc) in choices {
                    let selected = current_mode == mode;
                    let card = div()
                        .id(id)
                        .flex_1()
                        .min_w(px(dim::legacy::D180))
                        .px(px(space::S3U))
                        .py(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(if selected {
                            rgba(palette.sel)
                        } else {
                            rgb(palette.s2)
                        })
                        .border(px(border::FOCUS))
                        .border_color(if selected {
                            rgb(palette.ring)
                        } else {
                            rgba(palette.line)
                        })
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(title),
                                )
                                .when(selected, |row| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(space::S1_5U))
                                            .py(px(space::S0_5U))
                                            .rounded(px(radius::SM))
                                            .bg(palette.tint_bg(palette.done))
                                            .border(px(border::HAIRLINE))
                                            .border_color(palette.tint_border(palette.done))
                                            .text_size(px(type_scale::XS2))
                                            .line_height(px(type_scale::LH_XS2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(ui_lang.text("선택됨", "Selected")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child(desc),
                        );
                    let interactive_card = if limit_retry_disabled {
                        card.opacity(opacity::MUTED)
                    } else {
                        card.hover(|s| s.bg(rgb(palette.s3)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.select_limit_resume_mode(mode, cx);
                            }))
                    };
                    choice_grid = choice_grid.child(interactive_card);
                }
                let policy_note = if current_mode == LimitResumeMode::AutoResume {
                    div()
                        .id("settings-sessions-limit-cost-warning")
                        .w_full()
                        .px(px(space::S3U))
                        .py(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(palette.tint_bg(palette.needs))
                        .border(px(border::HAIRLINE))
                        .border_color(palette.tint_border(palette.needs))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg))
                        .child(ui_lang.text(
                            "자동 실행 비용 주의: '자동으로 계속'은 한도가 풀린 뒤 모델을 다시 호출하므로 추가 요청과 사용량·비용이 발생할 수 있습니다. 특정 대화만 막으려면 대화 속 한도 카드에서 '이번 예약만 취소'를 누르세요.",
                            "Auto-continue cost notice: Auto-continue calls the model again after reset, which can incur extra requests and usage. To block a single conversation, use Cancel this reservation on its limit card.",
                        ))
                } else {
                    div()
                        .id("settings-sessions-limit-inbox-note")
                        .w_full()
                        .px(px(space::S3U))
                        .py(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border(px(border::HAIRLINE))
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child(ui_lang.text(
                            "기기 알림 권한을 거부해도 대화 속 한도 카드와 확인함에서 해제 시각과 예약 상태를 계속 볼 수 있습니다.",
                            "Even if device notifications are denied, you can still check reset times and reservation status in the conversation card and Inbox.",
                        ))
                };
                let advanced_section = div()
                    .id("settings-sessions-transient-retry-advanced")
                    .w_full()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border(px(border::HAIRLINE))
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("settings-sessions-transient-retry-advanced-toggle")
                            .w_full()
                            .px(px(space::S3U))
                            .py(px(space::S2U))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.limit_retry_advanced_open = !this.limit_retry_advanced_open;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .child(icon_svg(
                                        if advanced_retry_open {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        },
                                        13.0,
                                        Hsla::from(rgb(palette.fg2)),
                                    ))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(px(type_scale::XS2))
                                            .line_height(px(type_scale::LH_XS2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(ui_lang.text(
                                                "고급 · 일시 오류 재시도",
                                                "Advanced · Transient error retry",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.bg))
                                    .border(px(border::HAIRLINE))
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(ui_lang.text(
                                        "한도 후 동작과 분리",
                                        "Separate from limit behavior",
                                    )),
                            ),
                    )
                    .when(advanced_retry_open, |box_el| {
                        box_el.child(
                            div()
                                .w_full()
                                .px(px(space::S3U))
                                .pb(px(space::S2_5U))
                                .border_t(px(border::HAIRLINE))
                                .border_color(rgba(palette.line))
                                .child(Self::render_setting_row(
                                    palette,
                                    ui_lang.text(
                                        "일시적 오류 시 자동 재시도",
                                        "Auto-retry on transient errors",
                                    ),
                                    Some(
                                        ui_lang
                                            .text(
                                                "서버 과부하·일시 연결 끊김에만 20초, 90초, 5분 뒤에 다시 시도합니다. 사용 한도 도달 후 알림·재개 예약에는 영향을 주지 않습니다.",
                                                "Retries only after server overload or brief disconnects at 20s, 90s, and 5m. Does not affect usage-limit notifications or auto-resume.",
                                            )
                                            .to_string(),
                                    ),
                                    Self::render_toggle_button_with_disabled(
                                        "settings-sessions-auto-retry",
                                        auto_retry,
                                        (on_lbl, off_lbl),
                                        limit_retry_disabled,
                                        palette,
                                        |this, _, cx| {
                                            let _ = this.toggle_sessions_auto_retry(cx);
                                        },
                                        cx,
                                    ),
                                )),
                        )
                    });
                div()
                    .id("settings-sessions-limit-mode-section")
                    .w_full()
                    .py(px(space::S2U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(space::S2U))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(px(type_scale::XS2))
                                            .line_height(px(type_scale::LH_XS2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(ui_lang.text(
                                                "사용 한도 도달 후 동작",
                                                "After reaching a usage limit",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(space::S2U))
                                            .py(px(space::S0_5U))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s2))
                                            .border(px(border::HAIRLINE))
                                            .border_color(rgba(palette.line))
                                            .text_size(px(type_scale::XS2))
                                            .line_height(px(type_scale::LH_XS2))
                                            .text_color(rgb(palette.fg3))
                                            .child(ui_lang.text(
                                                "연결 서버 공통",
                                                "Shared across connected server",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(ui_lang.text(
                                        "기본 설정에서는 사용 한도에 닿았을 때의 동작만 고릅니다. 일시 오류 재시도는 아래 '고급'에서 따로 설정합니다.",
                                        "Choose only what happens after a usage limit resets. Transient error retries are configured separately under Advanced below.",
                                    )),
                            ),
                    )
                    .child(choice_grid)
                    .child(policy_note)
                    .child(advanced_section)
            } else {
                div()
                    .id("settings-sessions-limit-legacy-section")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("settings-sessions-limit-legacy-notice")
                            .w_full()
                            .px(px(space::S3U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(palette.tint_bg(palette.needs))
                            .border(px(border::HAIRLINE))
                            .border_color(palette.tint_border(palette.needs))
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg))
                            .child(if server_confirmed {
                                ui_lang.text(
                                    "구형 서버 안내: 이 스위치는 짧은 일시 오류 재시도와 사용 한도 초기화 후 자동 재개를 함께 제어합니다. 분리 선택('직접 계속 · 알림만 · 자동으로 계속')은 연결 서버가 지원할 때만 열립니다.",
                                    "Legacy server notice: This switch controls both short transient retries and automatic resume after a usage limit resets. Split choices (Continue manually, Notify only, Auto-continue) open only when the connected server supports them.",
                                )
                            } else {
                                ui_lang.text(
                                    "서버에서 지원하는 기능을 확인할 때까지 재시도와 한도 해제 후 동작을 바꿀 수 없습니다.",
                                    "Retry and post-limit settings stay locked until the server confirms which options it supports.",
                                )
                            }),
                    )
                    .child(Self::render_setting_row(
                        palette,
                        ui_lang.text(
                            "일시적 실패 후 자동 재시도",
                            "Auto-retry after temporary failures",
                        ),
                        Some(
                            ui_lang
                                .text(
                                    "켬: API 과부하·연결 끊김은 20초, 90초, 5분 뒤에 다시 시도하고, 사용 한도가 차면 Nara를 켜 둔 동안 한도가 풀린 뒤 정해진 계정으로 자동 재개합니다(추가 모델 요청과 사용량·비용 발생 가능). 끔: 짧은 일시 오류 재시도와 한도 후 자동 실행이 모두 꺼집니다.",
                                    "On: retries transient API overload or disconnects at 20s, 90s, and 5m, and automatically resumes with the selected account after a usage limit resets while Nara stays open (additional model requests and usage/cost may apply). Off: turns off both short transient retries and post-limit auto-resume.",
                                )
                                .to_string(),
                        ),
                        Self::render_toggle_button_with_disabled(
                            "settings-sessions-auto-retry",
                            auto_retry,
                            (on_lbl, off_lbl),
                            limit_retry_disabled,
                            palette,
                            |this, _, cx| {
                                let _ = this.toggle_sessions_auto_retry(cx);
                            },
                            cx,
                        ),
                    ))
            })
            .child({
                let current_compact_pct = self.settings.effective_auto_compact_threshold_percent();
                let compact_help = match (current_compact_pct, ui_lang) {
                    (Some(pct), NaraDisplayLang::Ko) => format!(
                        "컨텍스트가 {pct}%에 도달하면 자동 압축을 실행합니다. 세션별로 개별 덮어쓰기·프로바이더 위임·해제할 수 있습니다."
                    ),
                    (Some(pct), NaraDisplayLang::En) => format!(
                        "Auto-compacts when context reaches {pct}%. Sessions can override, delegate, or disable individually."
                    ),
                    (None, NaraDisplayLang::Ko) => {
                        "현재 프로바이더 기본 압축 정책에 위임 중입니다. 전역 %를 설정하면 상속 세션에 적용됩니다."
                            .to_string()
                    }
                    (None, NaraDisplayLang::En) => {
                        "Delegated to each provider's default compaction policy. Set a global % to apply to inheriting sessions."
                            .to_string()
                    }
                };
                let mut preset_row = div().flex().flex_wrap().items_center().gap(px(space::S1U));
                for pct in [40u8, 50, 75, 85] {
                    preset_row = preset_row.child(Self::render_pill_button(
                        format!("settings-compaction-preset-{pct}"),
                        format!("{pct}%"),
                        current_compact_pct == Some(pct),
                        palette,
                        move |this, _, cx| {
                            this.apply_global_compaction_threshold(pct, cx);
                        },
                        cx,
                    ));
                }
                let mut controls = div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(space::S1_5U))
                    .child(preset_row)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(div().w(px(space::S9U + space::S9U)).child(
                                self.render_input_box_with_min_w(
                                    SettingsInputSpec {
                                        id: "settings-global-compaction-input",
                                        field: SettingsTextField::GlobalCompactionThreshold,
                                        placeholder: "1~100",
                                        masked: false,
                                    },
                                    space::S9U + space::S9U,
                                    palette,
                                    is_focused,
                                    caret_visible,
                                    cx,
                                ),
                            ))
                            .child(Self::render_action_button(
                                "settings-global-compaction-apply",
                                UiCopyKey::SettingsApply.text(ui_lang),
                                true,
                                palette,
                                |this, _, cx| {
                                    this.submit_global_compaction_threshold(cx);
                                },
                                cx,
                            ))
                            .when(current_compact_pct.is_some(), |row| {
                                row.child(Self::render_action_button(
                                    "settings-global-compaction-clear",
                                    ui_lang.text("해제", "Clear"),
                                    false,
                                    palette,
                                    |this, _, cx| {
                                        this.clear_global_compaction_threshold(cx);
                                    },
                                    cx,
                                ))
                            }),
                    );
                if current_compact_pct.is_none() {
                    controls = controls.child(crate::ui_components::render_mono_tag_chip(
                        ui_lang.text("프로바이더 기본 위임", "Provider default"),
                        palette,
                    ));
                }
                Self::render_setting_row(
                    palette,
                    UiCopyKey::SettingsCompactionTitle.text(ui_lang),
                    Some(compact_help),
                    controls,
                )
            })
            .when(self.has_idle_compaction_support(), |d| {
                let idle_enabled = self
                    .settings
                    .effective_idle_compaction_enabled()
                    .unwrap_or(false);
                let idle_min_pct = self
                    .settings
                    .effective_idle_compaction_min_used_percent()
                    .unwrap_or(IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT);
                let idle_error = self.idle_compaction_error.clone();
                let idle_input_focused =
                    self.active_field == Some(SettingsTextField::IdleCompactionMinUsed)
                        && is_focused;
                let idle_controls = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(Self::render_toggle_button(
                        "settings-idle-compaction-toggle",
                        idle_enabled,
                        on_lbl,
                        off_lbl,
                        palette,
                        |this, _, cx| {
                            let next = !this
                                .settings
                                .effective_idle_compaction_enabled()
                                .unwrap_or(false);
                            this.apply_idle_compaction_enabled(next, cx);
                        },
                        cx,
                    ))
                    .child(
                        div()
                            .w(px(space::S9U + space::S9U))
                            .child(self.render_input_box_with_min_w(
                                SettingsInputSpec {
                                    id: "settings-idle-compaction-min-input",
                                    field: SettingsTextField::IdleCompactionMinUsed,
                                    placeholder: "40~90",
                                    masked: false,
                                },
                                space::S9U + space::S9U,
                                palette,
                                is_focused,
                                caret_visible,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(match ui_lang {
                                NaraDisplayLang::Ko => format!("최소 {idle_min_pct}%"),
                                NaraDisplayLang::En => format!("Min {idle_min_pct}%"),
                            }),
                    )
                    .child(Self::render_action_button(
                        "settings-idle-compaction-min-apply",
                        UiCopyKey::SettingsApply.text(ui_lang),
                        true,
                        palette,
                        |this, _, cx| {
                            this.submit_idle_compaction_min_used(cx);
                        },
                        cx,
                    ));
                d.child(
                    div().id("settings-idle-compaction-section").w_full().child(
                        self.probe_children(
                            "idle-compaction-section",
                            div().w_full().child(Self::render_setting_row_with_error(
                                palette,
                                UiCopyKey::SettingsIdleCompactionTitle.text(ui_lang),
                                Some(
                                    ui_lang
                                        .text(
                                            IDLE_COMPACTION_CLARIFICATION_KO,
                                            UiCopyKey::SettingsIdleCompactionClarification.en(),
                                        )
                                        .to_string(),
                                ),
                                idle_error,
                                idle_input_focused,
                                idle_controls,
                            )),
                        ),
                    ),
                )
            });
        col = col.child(behavior);
        col = col.child(self.render_auto_context_card(palette, cx));

        let ts_levels = [
            (TokenSaverLevel::Off, ui_lang.text("끄기", "Off")),
            (TokenSaverLevel::Lite, ui_lang.text("가볍게", "Lite")),
            (TokenSaverLevel::Full, ui_lang.text("전체", "Full")),
            (TokenSaverLevel::Ultra, ui_lang.text("울트라", "Ultra")),
        ];
        let mut token_card = Self::render_section_card(
            palette,
            ui_lang.text("토큰 절약 모드", "Token saver"),
            Some(ui_lang.text(
                "새로 시작하거나 재개하는 세션의 시스템 프롬프트에 응답 압축 지침을 반영합니다.",
                "Applies concise response instructions to new and resumed sessions.",
            )),
        );
        let mut default_pills = div().flex().flex_wrap().gap(px(space::S1U));
        for (lvl, label) in ts_levels {
            let active = self.settings.token_saver.default == lvl;
            default_pills = default_pills.child(Self::render_pill_button(
                format!("settings-ts-default-{}", lvl.as_str()),
                label,
                active,
                palette,
                move |this, _, cx| {
                    this.settings.token_saver.default = lvl;
                    this.dispatch_settings_patch(json!({
                        "tokenSaver": { "default": lvl.as_str() }
                    }));
                    cx.notify();
                },
                cx,
            ));
        }
        token_card = token_card.child(Self::render_setting_row(
            palette,
            ui_lang.text("전체 기본 수준", "Default level"),
            None,
            default_pills,
        ));

        for (role_key, role_label, current_lvl) in [
            (
                "orchestrator",
                ui_lang.text("총괄(Orchestrator)", "Orchestrator"),
                self.settings.token_saver.roles.orchestrator,
            ),
            (
                "pm",
                ui_lang.text("프로젝트 매니저(PM)", "Project Manager (PM)"),
                self.settings.token_saver.roles.pm,
            ),
            (
                "agent",
                ui_lang.text("코딩 에이전트", "Coding agent"),
                self.settings.token_saver.roles.agent,
            ),
        ] {
            let mut row_pills = div().flex().flex_wrap().gap(px(space::S1U));
            row_pills = row_pills.child(Self::render_pill_button(
                format!("settings-ts-{role_key}-inherit"),
                ui_lang.text("기본값 따름", "Inherit"),
                current_lvl.is_none(),
                palette,
                move |this, _, cx| {
                    match role_key {
                        "orchestrator" => this.settings.token_saver.roles.orchestrator = None,
                        "pm" => this.settings.token_saver.roles.pm = None,
                        _ => this.settings.token_saver.roles.agent = None,
                    }
                    this.dispatch_settings_patch(json!({
                        "tokenSaver": { "roles": { role_key: Value::Null } }
                    }));
                    cx.notify();
                },
                cx,
            ));
            for (lvl, label) in ts_levels {
                let active = current_lvl == Some(lvl);
                row_pills = row_pills.child(Self::render_pill_button(
                    format!("settings-ts-{role_key}-{}", lvl.as_str()),
                    label,
                    active,
                    palette,
                    move |this, _, cx| {
                        match role_key {
                            "orchestrator" => {
                                this.settings.token_saver.roles.orchestrator = Some(lvl)
                            }
                            "pm" => this.settings.token_saver.roles.pm = Some(lvl),
                            _ => this.settings.token_saver.roles.agent = Some(lvl),
                        }
                        this.dispatch_settings_patch(json!({
                            "tokenSaver": { "roles": { role_key: lvl.as_str() } }
                        }));
                        cx.notify();
                    },
                    cx,
                ));
            }
            token_card = token_card.child(Self::render_setting_row(
                palette, role_label, None, row_pills,
            ));
        }
        col = col.child(token_card);

        let cleanup = self.settings.worktrees.cleanup;
        let after_days = self.settings.worktrees.after_days;
        let automations_on = self.settings.automations.enabled;
        let update_mode = self.displayed_update_mode();
        let mut ops_card = Self::render_section_card(
            palette,
            ui_lang.text(
                "백그라운드 · 작업 폴더 · 업데이트",
                "Background · Work folders · Updates",
            ),
            Some(ui_lang.text(
                "자동 실행 켜기/끄기, 전체 정지, 작업 폴더 정리, 앱 업데이트 방식을 설정합니다.",
                "Manage automations, global stop, worktree cleanup, and app update checks.",
            )),
        );
        ops_card = ops_card
            .child(Self::render_setting_row(
                palette,
                ui_lang.text("자동화 전체 허용", "Allow automations"),
                None,
                Self::render_toggle_button(
                    "settings-automations-enabled",
                    automations_on,
                    on_lbl,
                    off_lbl,
                    palette,
                    |this, _, cx| {
                        let next = !this.settings.automations.enabled;
                        this.settings.automations.enabled = next;
                        this.dispatch_settings_patch(json!({ "automations": { "enabled": next } }));
                        cx.notify();
                    },
                    cx,
                ),
            ))
            .child(Self::factory_stop_row(
                palette,
                self.factory_stop.clone(),
                ui_lang,
            ))
            .child(Self::render_setting_row(
                palette,
                ui_lang.text(
                    "대화를 보관하거나 영구 삭제할 때",
                    "When archiving or permanently deleting a chat",
                ),
                Some(
                    ui_lang
                        .text(
                            "대화를 보관하면 앱이 만든 폴더에 변경 사항이 없을 때 설정한 기간보다 일찍 정리될 수 있어요. 대화를 영구 삭제할 때는 남아 있는 폴더를 보존해요.",
                            "Archiving may remove a clean folder created by the app before the cleanup period ends. Permanently deleting the chat keeps any remaining folder.",
                        )
                        .to_string(),
                ),
                div(),
            ))
            .child(Self::render_setting_row(
                palette,
                ui_lang.text("보관한 작업 폴더 다시 정리", "Re-clean archived work folders"),
                Some(
                    ui_lang
                        .text(
                            "끄면 기간에 따른 정리만 멈춰요. 사용 중이거나 변경 사항이 있는 폴더는 보존해요. 대화를 복구해도 이미 삭제한 폴더는 돌아오지 않아요.",
                            "Turning this off only stops period-based cleanup. Folders that are in use or have changes are kept. Restoring a chat does not bring back a folder that was already removed.",
                        )
                        .to_string(),
                ),
                Self::render_toggle_button(
                    "settings-worktree-cleanup",
                    cleanup,
                    on_lbl,
                    off_lbl,
                    palette,
                    |this, _, cx| {
                        let next = !this.settings.worktrees.cleanup;
                        this.settings.worktrees.cleanup = next;
                        this.dispatch_settings_patch(json!({ "worktrees": { "cleanup": next } }));
                        cx.notify();
                    },
                    cx,
                ),
            ))
            .child(Self::render_setting_row(
                palette,
                ui_lang.text("기간 정리 기준", "Period cleanup threshold"),
                Some(
                    ui_lang
                        .text(
                            "보관한 대화를 마지막으로 갱신한 날부터 계산해요. 1~365일 중에서 선택할 수 있어요. 기본은 7일이에요.",
                            "Calculated from the archived chat's last updated date. Choose 1-365 days. Default is 7 days.",
                        )
                        .to_string(),
                ),
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(Self::render_action_button_with_disabled(
                        "settings-worktree-days-dec",
                        "-",
                        false,
                        !cleanup || after_days <= 1,
                        palette,
                        |this, _, cx| {
                            if !this.settings.worktrees.cleanup
                                || this.settings.worktrees.after_days <= 1
                            {
                                return;
                            }
                            let next = this.settings.worktrees.after_days.saturating_sub(1).max(1);
                            this.settings.worktrees.after_days = next;
                            this.dispatch_settings_patch(
                                json!({ "worktrees": { "afterDays": next } }),
                            );
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(
                        div()
                            .px(px(space::S2U))
                            .text_size(px(type_scale::legacy::T12))
                            .font_family(MONO_FONT_FAMILY)
                            .text_color(rgb(if cleanup { palette.fg } else { palette.fg3 }))
                            .child(match ui_lang {
                                NaraDisplayLang::Ko => format!("{after_days}일"),
                                NaraDisplayLang::En => format!("{after_days}d"),
                            }),
                    )
                    .child(Self::render_action_button_with_disabled(
                        "settings-worktree-days-inc",
                        "+",
                        false,
                        !cleanup || after_days >= 365,
                        palette,
                        |this, _, cx| {
                            if !this.settings.worktrees.cleanup
                                || this.settings.worktrees.after_days >= 365
                            {
                                return;
                            }
                            let next = (this.settings.worktrees.after_days + 1).min(365);
                            this.settings.worktrees.after_days = next;
                            this.dispatch_settings_patch(
                                json!({ "worktrees": { "afterDays": next } }),
                            );
                            cx.notify();
                        },
                        cx,
                    )),
            ))
            .child(Self::render_setting_row(
                palette,
                ui_lang.text("업데이트 확인 방식", "Update check mode"),
                Some(
                    ui_lang
                        .text(
                            "업데이트 화면 한 곳에서만 바꿀 수 있어요.",
                            "You can only change this on the Updates screen.",
                        )
                        .to_string(),
                ),
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("settings-general-upd-mode-value")
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
                            .child(Self::update_mode_label(update_mode, ui_lang)),
                    )
                    .child(Self::render_action_button(
                        "settings-general-open-updates",
                        ui_lang.text("업데이트 화면에서 변경", "Change in Updates"),
                        false,
                        palette,
                        |this, _, cx| {
                            this.open_updates_tab(cx);
                        },
                        cx,
                    )),
            ));
        col = col.child(ops_card);

        let root_path = self
            .af_state
            .as_ref()
            .and_then(|s| s.state_root.as_deref().or(s.host_state_root.as_deref()))
            .unwrap_or(ui_lang.text("설정되지 않음", "Not configured"))
            .to_string();
        let mismatch = self
            .af_state
            .as_ref()
            .and_then(|s| s.state_root_mismatch)
            .unwrap_or(false);
        let mismatch_msg = self
            .af_state
            .as_ref()
            .and_then(|s| s.state_root_warning.clone())
            .unwrap_or_else(|| {
                ui_lang
                    .text(
                        "앱과 CLI가 서로 다른 데이터 폴더를 보고 있습니다.",
                        "App and CLI point to different data folders.",
                    )
                    .to_string()
            });
        let mut af_card = Self::render_section_card(
            palette,
            ui_lang.text("Nara 데이터 폴더", "Nara data folder"),
            Some(ui_lang.text(
                "작업 기록과 앱 상태가 저장되는 기본 폴더입니다. (읽기 전용)",
                "Default folder for task history and app state. (Read only)",
            )),
        );
        if mismatch {
            let (warn_fg, warn_bg, warn_border) = danger_pill_colors(palette);
            af_card = af_card.child(
                div()
                    .w_full()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(warn_bg)
                    .border_1()
                    .border_color(warn_border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(warn_fg)
                    .child(mismatch_msg),
            );
        }
        af_card = af_card.child(Self::render_setting_row(
            palette,
            ui_lang.text("저장 폴더 경로", "Data folder path"),
            Some(root_path),
            Self::render_action_button(
                "settings-af-state-refresh",
                ui_lang.text("새로고침", "Refresh"),
                false,
                palette,
                |this, _, _| (this.callbacks.on_refresh_af_state)(),
                cx,
            ),
        ));
        col = col.child(af_card);

        col
    }

    pub(crate) fn render_primary_roles(
        &self,
        palette: &'static ThemePalette,
        spacious: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let roles = [
            (
                "orchestrator",
                lang.text("총괄", "Orchestrator"),
                lang.text(
                    "여러 프로젝트의 요청을 조율합니다.",
                    "Coordinates requests across projects from Chat.",
                ),
            ),
            (
                "pm",
                lang.text("프로젝트 매니저", "Project Manager"),
                lang.text(
                    "프로젝트별 계획과 작업을 맡습니다.",
                    "Handles plans and work for each project.",
                ),
            ),
        ];
        self.render_role_rows(
            palette,
            lang.text("역할별 기본 모델", "Default model by role"),
            roles,
            spacious,
            cx,
        )
    }

    fn render_role_rows(
        &self,
        palette: &'static ThemePalette,
        title: &'static str,
        roles: impl IntoIterator<Item = (&'static str, &'static str, &'static str)>,
        spacious: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut roles_card = crate::ui_components::render_section_stack()
            .when(spacious, |stack| stack.gap(px(0.0)))
            .child(crate::ui_components::render_settings_section(
                title, palette,
            ));
        for (role, label, help) in roles {
            let controls = self.role_menus(role, palette, cx);
            let row = if spacious {
                crate::ui_components::render_settings_detail_row(label, help, palette)
                    .child(controls.max_w_full())
            } else {
                Self::render_setting_row(palette, label, Some(help.to_string()), controls)
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .pb(px(space::S3U))
            };
            roles_card = roles_card.child(row);
        }
        roles_card
    }

    fn render_models_tab(
        &mut self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let mut col = render_section_stack();

        let mut roles_card = self.render_role_rows(
            palette,
            lang.text("코딩 세션", "Coding session"),
            [(
                "agent",
                lang.text("코딩 에이전트", "Coding agent"),
                lang.text("새 코딩 세션의 기본값", "Default for new coding sessions"),
            )],
            false,
            cx,
        );
        let mobile_switch_on = self.settings.mobile.allow_conversation_account_switch;
        roles_card = roles_card.child(Self::render_setting_row(
            palette,
            lang.text("모바일 계정 전환 허용", "Allow account switching on mobile"),
            Some(
                lang.text("페어링된 모바일(mobile:standard)이 허용된 프로젝트에서 새 대화 계정을 수동으로 고를 수 있게 합니다. 읽기 전용 기기(mobile:readonly)는 켜져 있어도 항상 차단됩니다.", "Lets a paired mobile device (mobile:standard) pick the account for a new chat in allowed projects. Read-only devices (mobile:readonly) are always blocked, even when this is on.")
                    .to_string(),
            ),
            Self::render_toggle_button(
                "settings-mobile-account-switch",
                mobile_switch_on,
                lang.text("켜짐", "On"),
                lang.text("꺼짐", "Off"),
                palette,
                move |this, _, cx| {
                    let next = !this.settings.mobile.allow_conversation_account_switch;
                    this.settings.mobile.allow_conversation_account_switch = next;
                    this.dispatch_settings_patch(json!({
                        "mobile": {
                            "allowConversationAccountSwitch": next
                        }
                    }));
                    cx.notify();
                },
                cx,
            ),
        ));
        let mobile_mgmt_on = self.settings.mobile.allow_account_management;
        let mobile_mgmt_loading = !self.settings_loaded;
        let mobile_mgmt_saving = self.is_mobile_account_mgmt_saving();
        let mobile_mgmt_disabled = mobile_mgmt_loading || mobile_mgmt_saving;
        let mobile_mgmt_label = self
            .display_lang
            .text("모바일 계정 관리 허용", "Allow mobile account management");
        let mobile_mgmt_help = self.display_lang.text(
            "페어링된 모바일(mobile:standard)에서 호스트 구독 계정 로그인·수정·삭제·점검·로그아웃과 콜백 URL/코드 중계를 허용합니다. 읽기 전용 기기(mobile:readonly)와 API 키·비밀 계정·모바일 설정 변경은 항상 차단됩니다.",
            "Lets paired mobile devices (mobile:standard) sign in, edit, or delete host subscription accounts, run probes, log out, and relay loopback callback URLs/codes. Read-only devices (mobile:readonly), API keys, secrets, and mobile policy changes remain blocked.",
        );
        let mobile_mgmt_state_label = if mobile_mgmt_loading {
            self.display_lang.text("불러오는 중…", "Loading…")
        } else if mobile_mgmt_saving {
            self.display_lang.text("저장 중…", "Saving…")
        } else if mobile_mgmt_on {
            self.display_lang.text("켜짐", "On")
        } else {
            self.display_lang.text("꺼짐", "Off")
        };
        roles_card = roles_card.child(Self::render_setting_row(
            palette,
            mobile_mgmt_label,
            Some(mobile_mgmt_help.to_string()),
            Self::render_toggle_button_with_disabled(
                "settings-mobile-account-management",
                mobile_mgmt_on,
                (mobile_mgmt_state_label, mobile_mgmt_state_label),
                mobile_mgmt_disabled,
                palette,
                |this, _, cx| {
                    this.toggle_mobile_account_management(cx);
                },
                cx,
            ),
        ));
        roles_card = roles_card.child(self.render_mobile_secret_requests_row(palette, cx));
        col = col.child(roles_card);

        if self.is_capability_available(CapabilityId::SettingsUtilityModel) {
            let util_prov = self.settings.utility_model.provider.clone();
            let normalized_util_prov = Self::normalize_utility_provider_key(&util_prov);
            let display_util_prov = if util_prov.trim().is_empty() {
                "auto"
            } else {
                util_prov.trim()
            };
            let util_model = self
                .settings
                .utility_model
                .model
                .clone()
                .unwrap_or_else(|| {
                    if normalized_util_prov == "auto" {
                        lang.text("모델 없이 로컬 규칙만 사용", "Local rules only, no model")
                            .to_string()
                    } else {
                        lang.text("기본 모델", "Default model").to_string()
                    }
                });
            let mut util_card = Self::render_section_card(
                palette,
                lang.text("보조(Utility) 모델", "Utility model"),
                Some(lang.text(
                    "제목·후속 제안·요약에 쓰는 모델로 본문 모델과 분리되어 있습니다. auto에서는 외부 보조 모델을 부르지 않습니다.",
                    "Separate from the main model, used for titles, follow-up suggestions, and summaries. With auto, no external utility model is called.",
                )),
            );
            let (followup_status, util_detail) = {
                let enabled_providers = self.enabled_raw_providers();
                let status = Self::followup_status_help(
                    lang,
                    self.settings.followups.enabled,
                    self.settings.utility_model.jobs.followups,
                    &util_prov,
                    &self.raw_providers,
                    &enabled_providers,
                    &self.followup_provider_ids,
                );
                let detail = if matches!(normalized_util_prov.as_str(), "none" | "off" | "disabled")
                {
                    lang_format!(
                        lang,
                        "현재: {display_util_prov} · 보조 모델이 꺼져 있어 외부 보조 호출은 0건입니다.",
                        "Current: {display_util_prov} · The utility model is off, so external utility calls are 0."
                    )
                } else if normalized_util_prov == "auto" {
                    lang_format!(
                        lang,
                        "현재: {display_util_prov} · {util_model}",
                        "Current: {display_util_prov} · {util_model}"
                    )
                } else if let Some(p) = self
                    .raw_providers
                    .iter()
                    .find(|p| p.id.trim().to_ascii_lowercase() == normalized_util_prov)
                {
                    if !enabled_providers.iter().any(|ep| ep.id == p.id) {
                        lang_format!(
                            lang,
                            "현재: {} · 비활성화된 제공자라 보조 모델을 부르지 않습니다. 본문 모델로 바꾸지 않습니다.",
                            "Current: {} · This provider is disabled, so no utility model is called. It does not switch to the main model.",
                            p.display_name
                        )
                    } else if !self.one_shot_provider_ids.contains(&p.id) {
                        lang_format!(
                            lang,
                            "현재: {} · 지금 단발 글 호출을 쓸 수 없어 보조 모델을 부르지 않습니다. 읽기 전용 샌드박스가 필요한 제공자라면 켜야 합니다. 본문 모델로 바꾸지 않습니다.",
                            "Current: {} · One-shot text calls are not available now, so no utility model is called. If it needs the read-only sandbox, turn that on. It does not switch to the main model.",
                            p.display_name
                        )
                    } else {
                        lang_format!(
                            lang,
                            "현재: {display_util_prov} · {util_model} · 서버가 허용한 모델일 때만 호출",
                            "Current: {display_util_prov} · {util_model} · Called only for server-allowed models"
                        )
                    }
                } else {
                    lang_format!(
                        lang,
                        "현재: {display_util_prov} · 목록에서 확인할 수 없어 지원 여부를 단정할 수 없습니다. 서버가 허용한 단발 글 호출 제공자·모델이면 호출될 수 있고, 아니면 부르지 않으며 본문 모델로 바꾸지 않습니다.",
                        "Current: {display_util_prov} · Could not be confirmed from this list. It may be called if the server allows it as a one-shot text provider and model; otherwise no call is made and it does not switch to the main model."
                    )
                };
                (status, detail)
            };
            util_card = util_card.child(Self::render_setting_row(
                palette,
                lang.text("보조 모델 선택", "Choose utility model"),
                Some(util_detail),
                Self::render_action_button(
                    "settings-utility-provider-cycle",
                    lang_format!(
                        lang,
                        "전환: {display_util_prov}",
                        "Switch: {display_util_prov}"
                    ),
                    false,
                    palette,
                    |this, _, cx| this.cycle_utility_provider(cx),
                    cx,
                ),
            ));
            for (u_idx, unsupported) in self
                .enabled_raw_providers()
                .into_iter()
                .filter(|p| !self.one_shot_provider_ids.contains(&p.id))
                .enumerate()
            {
                util_card =
                    util_card.child(crate::ui_components::nara::nara_unavailable_feature_row(
                        ("settings-utility-unsupported", u_idx),
                        lang_format!(
                            lang,
                            "{} · 지금 쓸 수 없음",
                            "{} · Unavailable now",
                            unsupported.display_name
                        ),
                        lang.text(
                            "지금 단발 글 호출을 쓸 수 없어 보조 모델로 고를 수 없어요. 읽기 전용 샌드박스가 필요한 제공자라면 설정에서 켜 주세요.",
                            "One-shot text calls are not available right now, so it can't be chosen as a utility model. If this provider requires the read-only sandbox, turn it on in settings.",
                        ),
                        palette,
                    ));
            }
            let jobs = self.settings.utility_model.jobs.clone();
            for (job_key, job_label, job_help, checked) in [
                (
                    "followups",
                    lang.text("후속 제안 생성", "Create follow-up suggestions"),
                    Some(followup_status.to_string()),
                    jobs.followups,
                ),
                (
                    "sessionTitles",
                    lang.text("세션 제목 자동 생성", "Create session titles"),
                    Some(
                        lang.text(
                            "첫 답변 뒤 제목이 비어 있거나 첫 질문에서 자동으로 만든 제목이면 짧게 바꿔요. 직접 고친 제목은 덮어쓰지 않으며 본문에 지침을 섞지 않아요. auto에서는 외부 보조 호출이 없어요.",
                            "After the first reply, creates a short title if empty or auto-created from the first message. Does not overwrite edited titles or mix instructions into the main reply. On auto, no external utility call is made.",
                        )
                        .to_string(),
                    ),
                    jobs.session_titles,
                ),
                (
                    "noticeSummaries",
                    lang.text("확인 알림 요약", "Summarize notices"),
                    None,
                    jobs.notice_summaries,
                ),
                (
                    "handoffSummaries",
                    lang.text("핸드오프 요약", "Summarize handoffs"),
                    None,
                    jobs.handoff_summaries,
                ),
            ] {
                util_card = util_card.child(Self::render_setting_row(
                    palette,
                    job_label,
                    job_help,
                    Self::render_toggle_button(
                        format!("settings-util-job-{job_key}"),
                        checked,
                        lang.text("켜짐", "On"),
                        lang.text("꺼짐", "Off"),
                        palette,
                        move |this, _, cx| {
                            let next = !checked;
                            match job_key {
                                "followups" => this.settings.utility_model.jobs.followups = next,
                                "sessionTitles" => {
                                    this.settings.utility_model.jobs.session_titles = next
                                }
                                "noticeSummaries" => {
                                    this.settings.utility_model.jobs.notice_summaries = next
                                }
                                _ => this.settings.utility_model.jobs.handoff_summaries = next,
                            }
                            this.dispatch_settings_patch(json!({
                                "utilityModel": { "jobs": { job_key: next } }
                            }));
                            cx.notify();
                        },
                        cx,
                    ),
                ));
            }
            col = col.child(
                div()
                    .id("settings-utility-model-section")
                    .w_full()
                    .min_w_0()
                    .child(util_card),
            );
        }

        let mut visibility_card = Self::render_section_card(
            palette,
            lang.text("모델 표시 · 숨김 및 새로고침", "Show, hide, and refresh models"),
            Some(lang.text("피커에서 숨길 모델을 토글하거나 프로바이더별 최신 모델 목록을 다시 불러옵니다.", "Choose which models to hide in the picker, or reload each provider's latest model list.")),
        );
        let enabled_providers: Vec<PickerProvider> =
            self.enabled_raw_providers().into_iter().cloned().collect();
        if enabled_providers.is_empty() {
            visibility_card = visibility_card.child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.text_tertiary))
                    .child(lang.text(
                        "활성화된 프로바이더가 연결되면 모델 목록이 표시됩니다.",
                        "The model list appears once an active provider is connected.",
                    )),
            );
        } else {
            for p in &enabled_providers {
                let hidden_list = self
                    .settings
                    .models
                    .hidden
                    .get(&p.id)
                    .cloned()
                    .unwrap_or_default();
                let hidden_count = p
                    .models
                    .iter()
                    .filter(|m| hidden_list.iter().any(|h| h == &m.id))
                    .count();
                let pid = p.id.clone();
                let mut chips = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
                for (mx, m) in p.models.iter().enumerate() {
                    let is_shown = !hidden_list.iter().any(|h| h == &m.id);
                    let pid_click = p.id.clone();
                    let mid_click = m.id.clone();
                    chips = chips.child(Self::render_pill_button(
                        format!("settings-vis-{}-{mx}", p.id),
                        if is_shown {
                            m.label.clone()
                        } else {
                            lang_format!(lang, "숨김 · {}", "Hidden · {}", m.label)
                        },
                        is_shown,
                        palette,
                        move |this, _, cx| {
                            this.toggle_hidden_model(&pid_click, &mid_click, cx);
                        },
                        cx,
                    ));
                }
                visibility_card = visibility_card
                    .child(Self::render_setting_row(
                        palette,
                        p.display_name.clone(),
                        Some(lang_format!(
                            lang,
                            "{} / {}개 표시됨",
                            "{} / {} shown",
                            p.models.len().saturating_sub(hidden_count),
                            p.models.len()
                        )),
                        Self::render_action_button(
                            format!("settings-refresh-models-{}", p.id),
                            lang.text("모델 새로고침", "Refresh models"),
                            false,
                            palette,
                            move |this, _, _| {
                                (this.callbacks.on_refresh_provider_models)(pid.clone());
                            },
                            cx,
                        ),
                    ))
                    .child(chips);
            }
        }
        col = col.child(visibility_card);

        let mut custom_card = Self::render_section_card(
            palette,
            lang.text("사용자 지정 모델", "Custom models"),
            Some(lang.text(
                "프로바이더 목록에 없는 신규 또는 사설 모델 ID를 추가합니다.",
                "Add a new or private model ID that isn't in the provider's list.",
            )),
        );
        if !enabled_providers.is_empty() {
            let mut prov_pills = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
            for p in &enabled_providers {
                let active = self.selected_custom_provider_id.as_deref() == Some(p.id.as_str());
                let pid = p.id.clone();
                prov_pills = prov_pills.child(Self::render_pill_button(
                    format!("settings-custom-prov-{}", p.id),
                    p.display_name.clone(),
                    active,
                    palette,
                    move |this, _, cx| {
                        this.selected_custom_provider_id = Some(pid.clone());
                        cx.notify();
                    },
                    cx,
                ));
            }
            custom_card = custom_card.child(prov_pills);
        }
        if let Some(pid) = self.selected_custom_provider_id.clone() {
            let list = self
                .settings
                .models
                .custom
                .get(&pid)
                .cloned()
                .unwrap_or_default();
            if !list.is_empty() {
                let mut existing = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
                for (ix, cm) in list.iter().enumerate() {
                    let pid_rm = pid.clone();
                    let mid_rm = cm.id.clone();
                    let txt = cm
                        .label
                        .as_deref()
                        .map(|l| format!("{l} ({}) ✕", cm.id))
                        .unwrap_or_else(|| format!("{} ✕", cm.id));
                    existing = existing.child(Self::render_action_button(
                        format!("settings-custom-rm-{pid}-{ix}"),
                        txt,
                        false,
                        palette,
                        move |this, _, cx| {
                            this.remove_custom_model(&pid_rm, &mid_rm, cx);
                        },
                        cx,
                    ));
                }
                custom_card = custom_card.child(existing);
            }
        }
        custom_card =
            custom_card.child(
                render_wrap_row()
                    .child(div().flex_1().min_w(px(dim::legacy::D180)).child(
                        self.render_input_box(
                            SettingsInputSpec {
                                id: "settings-custom-model-id",
                                field: SettingsTextField::CustomModelId,
                                placeholder: lang.text(
                                    "모델 ID (예: claude-custom-1)",
                                    "Model ID (e.g. claude-custom-1)",
                                ),
                                masked: false,
                            },
                            palette,
                            is_focused,
                            caret_visible,
                            cx,
                        ),
                    ))
                    .child(div().flex_1().min_w(px(dim::legacy::D140)).child(
                        self.render_input_box(
                            SettingsInputSpec {
                                id: "settings-custom-model-label",
                                field: SettingsTextField::CustomModelLabel,
                                placeholder:
                                    lang.text("표시 이름 (선택)", "Display name (optional)"),
                                masked: false,
                            },
                            palette,
                            is_focused,
                            caret_visible,
                            cx,
                        ),
                    ))
                    .child(Self::render_action_button(
                        "settings-custom-model-add",
                        lang.text("추가", "Add"),
                        true,
                        palette,
                        |this, _, cx| this.submit_custom_model(cx),
                        cx,
                    )),
            );
        col = col.child(custom_card);

        let mut hosts_card = Self::render_section_card(
            palette,
            lang.text(
                "허용된 외부 모델 주소(HTTPS)",
                "Allowed external model addresses (HTTPS)",
            ),
            Some(lang.text(
                "외부 AI 모델 연결에 허용할 공개 도메인(호스트명)을 관리합니다.",
                "Manage the public domains (host names) allowed for external AI model connections.",
            )),
        );
        if !self.settings.providers.http_endpoint_hosts.is_empty() {
            let mut host_chips = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
            for (ix, host) in self
                .settings
                .providers
                .http_endpoint_hosts
                .clone()
                .into_iter()
                .enumerate()
            {
                let host_rm = host.clone();
                host_chips = host_chips.child(Self::render_action_button(
                    format!("settings-http-host-rm-{ix}"),
                    format!("{host} ✕"),
                    false,
                    palette,
                    move |this, _, cx| this.remove_http_endpoint_host(&host_rm, cx),
                    cx,
                ));
            }
            hosts_card = hosts_card.child(host_chips);
        }
        hosts_card =
            hosts_card.child(
                render_wrap_row()
                    .child(div().flex_1().min_w(px(dim::legacy::D220)).child(
                        self.render_input_box(
                            SettingsInputSpec {
                                id: "settings-http-host-input",
                                field: SettingsTextField::HttpEndpointHost,
                                placeholder:
                                    lang.text("예: api.example.com", "e.g. api.example.com"),
                                masked: false,
                            },
                            palette,
                            is_focused,
                            caret_visible,
                            cx,
                        ),
                    ))
                    .child(Self::render_action_button(
                        "settings-http-host-add",
                        lang.text("호스트 추가", "Add host"),
                        true,
                        palette,
                        |this, _, cx| this.submit_http_endpoint_host(cx),
                        cx,
                    )),
            );
        col = col.child(hosts_card);

        col
    }

    fn render_environment_tab(
        &mut self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let mut col = render_section_stack();

        col = col.child(self.render_permission_scope_sections(palette, cx));

        let mut autonomy_card = Self::render_section_card(
            palette,
            lang.text("기본 실행 권한", "Default run permission"),
            Some(
                lang.text("사람이 연 코딩 세션은 기본으로 작업트리 안 편집을 자동 허용합니다. 무인 스케줄·외부 봇은 별도로 보호됩니다.", "Coding sessions a person opens can edit inside the worktree by default. Unattended schedules and external bots are protected separately."),
            ),
        );
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let mut level_grid = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S2U));
        for (lvl, title, desc) in AUTONOMY_LEVEL_CARDS {
            let title = lang.text(title[0], title[1]);
            let desc = lang.text(desc[0], desc[1]);
            let active = normalize_autonomy_level(Some(&self.settings.autonomy.default))
                .unwrap_or("auto")
                == *lvl;
            let is_full = *lvl == "full";
            let (glyph, badge_label, badge_tone) = autonomy_badge_spec(lvl, lang);
            let lvl_owned = (*lvl).to_string();
            let card_bg = if active && is_full {
                danger_bg
            } else if active {
                palette.tint_bg(palette.ember)
            } else {
                rgb(palette.s2)
            };
            let card_border = if active && is_full {
                danger_border
            } else if active {
                palette.tint_border(palette.ember)
            } else {
                rgba(palette.line)
            };
            let title_color = if active && is_full {
                danger_fg
            } else if active {
                rgb(palette.ember)
            } else {
                rgb(palette.fg)
            };
            level_grid = level_grid.child(
                div()
                    .id(SharedString::from(format!("settings-autonomy-{lvl}")))
                    .flex_1()
                    .min_w(px(dim::legacy::D220))
                    .max_w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(card_bg)
                    .border(px(border::HAIRLINE))
                    .border_color(card_border)
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.autonomy.default = lvl_owned.clone();
                        this.dispatch_settings_patch(json!({
                            "autonomy": { "default": lvl_owned }
                        }));
                        cx.notify();
                    }))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        self.probe_children(
                            "autonomy-card-hdr",
                            render_wrap_row_between_tight_clamped()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(dim::legacy::D140))
                                        .max_w_full()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(title_color)
                                        .child(title),
                                )
                                .child(status_pill(palette, glyph, badge_label, badge_tone)),
                        ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(desc),
                    ),
            );
        }
        autonomy_card = autonomy_card.child(self.probe_children("autonomy-grid", level_grid));
        let any_full_active = normalize_autonomy_level(Some(&self.settings.autonomy.default))
            == Some("full")
            || self
                .selected_project_id
                .as_ref()
                .and_then(|pid| self.projects.iter().find(|p| &p.id == pid))
                .is_some_and(|p| self.effective_project_autonomy(p) == "full");
        let guard_notice = if any_full_active {
            div()
                .w_full()
                .min_w_0()
                .px(px(space::S3U))
                .py(px(space::legacy::PX9))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(danger_fg)
                .child(lang.text("경고: 전체 허용(위험) 모드가 켜져 있습니다. 사람이 연 코딩 세션은 확인과 샌드박스 제한을 건너뛰며 실행됩니다. 무인 스케줄·외부 봇은 별도 보호 규칙으로 계속 제한됩니다.", "Warning: Full access (risky) is on. Coding sessions a person opens run without confirmation or sandbox limits. Unattended schedules and external bots are still limited by separate protection rules."))
        } else {
            well_surface(palette)
                .w_full()
                .min_w_0()
                .px(px(space::S3U))
                .py(px(space::legacy::PX9))
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg2))
                .child(lang.text("기본 권장 모드는 작업트리 안 편집만 자동 허용합니다. 필요할 때 위에서 '전체 허용 (위험 · 모든 확인 건너뛰기)'을 원클릭으로 켤 수 있으며, 무인 스케줄·외부 봇은 별도로 보호됩니다.", "The recommended mode only auto-allows edits inside the worktree. When you need it, you can turn on 'Full access (risky · skips all confirmations)' above in one click. Unattended schedules and external bots are protected separately."))
        };
        autonomy_card = autonomy_card.child(self.probe_children(
            "autonomy-guard-notice",
            div().w_full().min_w_0().child(guard_notice),
        ));
        col = col.child(autonomy_card);

        let mut unattended_card = Self::render_section_card(
            palette,
            lang.text("무인 실행 권한 상한", "Unattended permission cap"),
            Some(lang.text(
                "스케줄·자동화·외부 봇 등 사람이 직접 시작하지 않은 실행에 적용할 최대 권한입니다.",
                "Maximum permission level allowed for runs nobody started directly, such as schedules, automations, and external bots.",
            )),
        );
        let current_unattended = self
            .settings
            .autonomy
            .effective_unattended_cap()
            .to_string();
        let mut unattended_grid = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S2U));
        for (lvl, title, desc) in AUTONOMY_LEVEL_CARDS {
            let title = lang.text(title[0], title[1]);
            let desc = lang.text(desc[0], desc[1]);
            let active = current_unattended == *lvl;
            let is_full = *lvl == "full";
            let (glyph, badge_label, badge_tone) = autonomy_badge_spec(lvl, lang);
            let lvl_owned = (*lvl).to_string();
            let card_bg = if active && is_full {
                danger_bg
            } else if active {
                palette.tint_bg(palette.ember)
            } else {
                rgb(palette.s2)
            };
            let card_border = if active && is_full {
                danger_border
            } else if active {
                palette.tint_border(palette.ember)
            } else {
                rgba(palette.line)
            };
            let title_color = if active && is_full {
                danger_fg
            } else if active {
                rgb(palette.ember)
            } else {
                rgb(palette.fg)
            };
            unattended_grid = unattended_grid.child(
                div()
                    .id(SharedString::from(format!("settings-unattended-cap-{lvl}")))
                    .flex_1()
                    .min_w(px(dim::legacy::D220))
                    .max_w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(card_bg)
                    .border(px(border::HAIRLINE))
                    .border_color(card_border)
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.autonomy.unattended_cap = Some(lvl_owned.clone());
                        this.dispatch_settings_patch(json!({
                            "autonomy": { "unattendedCap": lvl_owned }
                        }));
                        cx.notify();
                    }))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        render_wrap_row_between_tight_clamped()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(dim::legacy::D140))
                                    .max_w_full()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(title_color)
                                    .child(title),
                            )
                            .child(status_pill(palette, glyph, badge_label, badge_tone)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(desc),
                    ),
            );
        }
        unattended_card = unattended_card.child(unattended_grid);
        let unattended_notice = if current_unattended == "full" {
            div()
                .w_full()
                .min_w_0()
                .px(px(space::S3U))
                .py(px(space::legacy::PX9))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(danger_fg)
                .child(lang.text(
                    "경고: 무인 실행 상한이 전체 허용(위험)으로 열려 있습니다. 소유자 상한을 낮추거나 위 상한을 제한하는 것을 권장합니다.",
                    "Warning: The unattended cap is set to Full access (risky). Consider lowering it or lowering the owner cap.",
                ))
        } else {
            well_surface(palette)
                .w_full()
                .min_w_0()
                .px(px(space::S3U))
                .py(px(space::legacy::PX9))
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg2))
                .child(lang.text(
                    "무인 실행은 위 상한과 소유자 상한 중 더 낮은 권한으로 자동 제한됩니다.",
                    "Unattended runs are automatically clamped to the lower of this cap and the owner cap.",
                ))
        };
        unattended_card = unattended_card.child(unattended_notice);
        col = col.child(unattended_card);

        let mut proj_card = Self::render_section_card(
            palette,
            lang.text("프로젝트별 에이전트 환경 · 기본 모델", "Agent environment and default model by project"),
            Some(lang.text("프로젝트마다 `CI=true` 환경 변수, 기본 모델 및 권한 모드를 설정합니다.", "Set the `CI=true` environment variable, default model, and permission mode for each project.")),
        );
        if self.projects.is_empty() {
            proj_card = proj_card.child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.text_tertiary))
                    .child(lang.text("등록된 프로젝트가 없습니다.", "No projects registered.")),
            );
        } else {
            if !self.grouped_navigation {
                let mut proj_pills = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
                for p in &self.projects {
                    let active = self.selected_project_id.as_deref() == Some(p.id.as_str());
                    let pid = p.id.clone();
                    proj_pills = proj_pills.child(Self::render_pill_button(
                        format!("settings-env-proj-{}", p.id),
                        p.name.clone(),
                        active,
                        palette,
                        move |this, _, cx| {
                            let switched =
                                this.selected_project_id.as_deref() != Some(pid.as_str());
                            this.select_project(Some(pid.clone()), cx);
                            if switched && !this.selected_project_is_general() {
                                (this.callbacks.on_refresh_github)();
                            }
                        },
                        cx,
                    ));
                }
                proj_card = proj_card.child(proj_pills);
            }

            if let Some(proj) = self
                .selected_project_id
                .as_ref()
                .and_then(|pid| self.projects.iter().find(|p| &p.id == pid))
                .cloned()
            {
                if self.grouped_navigation {
                    proj_card = proj_card.child(
                        div()
                            .w_full()
                            .text_size(px(type_scale::BODY))
                            .text_color(rgb(palette.fg))
                            .child(format!("{} · {}", proj.name, proj.path)),
                    );
                }
                let ci_on = self.project_ci_env.get(&proj.id).copied().unwrap_or(true);
                let pid_ci = proj.id.clone();
                let pid_wf = proj.id.clone();
                let current_autonomy = self.effective_project_autonomy(&proj);
                let current_prov = proj
                    .default_provider
                    .clone()
                    .unwrap_or_else(|| "auto".to_string());
                let current_model = proj
                    .default_model
                    .clone()
                    .unwrap_or_else(|| lang.text("기본값", "Default").to_string());

                let projects_modes_available =
                    desk_protocol::is_projects_modes_available(self.capabilities.as_ref());
                let editable_project_mode = can_edit_project_mode(
                    projects_modes_available,
                    &proj,
                    self.secret_request_access,
                );
                let project_mode_label = match proj.known_project_mode() {
                    Some("coding") => lang.text("코딩", "Coding"),
                    Some("general") => lang.text("일반", "General"),
                    Some("mixed") => lang.text("혼합", "Mixed"),
                    _ => lang.text("미지정", "Unspecified"),
                };
                let project_mode_desc = if proj.known_project_mode() == Some("mixed")
                    && !proj.code_scope_globs.is_empty()
                {
                    format!(
                        "{project_mode_label} · {}",
                        proj.code_scope_globs.join(", ")
                    )
                } else {
                    project_mode_label.to_string()
                };
                proj_card = proj_card.child(Self::render_setting_row(
                    palette,
                    lang.text("프로젝트 용도", "Project mode"),
                    Some(project_mode_desc),
                    if editable_project_mode {
                        let mut mpills = div()
                            .w_full()
                            .min_w_0()
                            .max_w_full()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::S1U));
                        for (mode_id, mode_ko, mode_en) in [
                            ("coding", "코딩", "Coding"),
                            ("general", "일반", "General"),
                            ("mixed", "혼합", "Mixed"),
                        ] {
                            let pid_mode = proj.id.clone();
                            let existing_globs = proj.code_scope_globs.clone();
                            let active = proj.known_project_mode() == Some(mode_id);
                            mpills = mpills.child(Self::render_pill_button(
                                format!("settings-proj-mode-{mode_id}"),
                                lang.text(mode_ko, mode_en),
                                active,
                                palette,
                                move |this, window, cx| {
                                    if active {
                                        return;
                                    }
                                    if mode_id == "mixed" {
                                        if this.project_code_scope_globs_loaded_for.as_deref()
                                            != Some(pid_mode.as_str())
                                        {
                                            this.sync_selected_project_code_scope_globs(true);
                                        }
                                        let draft = this.project_code_scope_globs_input.text();
                                        let raw = if draft.trim().is_empty()
                                            && !existing_globs.is_empty()
                                        {
                                            existing_globs.join(", ")
                                        } else {
                                            draft.to_string()
                                        };
                                        match parse_and_validate_code_scope_globs(&raw) {
                                            Ok(globs) => {
                                                this.notice = None;
                                                (this.callbacks.on_patch_project)(
                                                    pid_mode.clone(),
                                                    ProjectSettingsPatch {
                                                        project_mode: Some("mixed".to_string()),
                                                        code_scope_globs: Some(Some(globs)),
                                                        ..Default::default()
                                                    },
                                                );
                                            }
                                            Err(err_msg) => {
                                                this.notice = Some((
                                                    lang.text(err_msg.0, err_msg.1).to_string(),
                                                    true,
                                                ));
                                                this.focus_field(
                                                    SettingsTextField::ProjectCodeScopeGlobs,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }
                                        cx.notify();
                                    } else {
                                        (this.callbacks.on_patch_project)(
                                            pid_mode.clone(),
                                            ProjectSettingsPatch {
                                                project_mode: Some(mode_id.to_string()),
                                                code_scope_globs: Some(None),
                                                ..Default::default()
                                            },
                                        );
                                    }
                                },
                                cx,
                            ));
                        }
                        mpills.into_any_element()
                    } else {
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(project_mode_label)
                            .into_any_element()
                    },
                ));
                if editable_project_mode {
                    proj_card = proj_card.child(Self::render_setting_row(
                        palette,
                        lang.text("코드 범위 (codeScopeGlobs)", "Code scope (codeScopeGlobs)"),
                        Some(
                            lang.text(
                                "혼합 용도에서 쉼표(,) 또는 줄바꿈으로 구분한 상대 glob 경로를 입력합니다. / 시작 및 .. 경로는 허용하지 않습니다.",
                                "Comma- or newline-separated relative globs for mixed mode. Leading / and .. are rejected.",
                            )
                            .to_string(),
                        ),
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div().flex_1().min_w(px(dim::legacy::D140)).child(
                                    self.render_input_box(
                                        SettingsInputSpec {
                                            id: "settings-proj-code-scope-globs-input",
                                            field: SettingsTextField::ProjectCodeScopeGlobs,
                                            placeholder: "src/**, packages/app/**",
                                            masked: false,
                                        },
                                        palette,
                                        is_focused,
                                        caret_visible,
                                        cx,
                                    ),
                                ),
                            )
                            .child(Self::render_pill_button(
                                "settings-proj-code-scope-globs-apply",
                                lang.text("혼합 적용", "Apply mixed"),
                                false,
                                palette,
                                move |this, _, cx| {
                                    this.submit_project_code_scope_globs(cx);
                                },
                                cx,
                            ))
                            .into_any_element(),
                    ));
                }
                proj_card = proj_card
                    .child(Self::render_setting_row(
                        palette,
                        lang.text("CI=true 환경으로 실행 (agentCiEnv)", "Run with CI=true (agentCiEnv)"),
                        Some(
                            lang.text("설치/테스트 도구가 대화형 프롬프트에서 멈추지 않도록 합니다.", "Keeps install and test tools from stopping at interactive prompts.")
                                .to_string(),
                        ),
                        Self::render_toggle_button(
                            "settings-proj-ci-env",
                            ci_on,
                            lang.text("CI=true 켜짐", "CI=true on"),
                            lang.text("CI 끔", "CI off"),
                            palette,
                            move |this, _, cx| {
                                let next = !ci_on;
                                this.project_ci_env.insert(pid_ci.clone(), next);
                                (this.callbacks.on_patch_project)(
                                    pid_ci.clone(),
                                    ProjectSettingsPatch {
                                        agent_ci_env: Some(next),
                                        ..Default::default()
                                    },
                                );
                                cx.notify();
                            },
                            cx,
                        ),
                    ))
                    .child(Self::render_setting_row(
                        palette,
                        lang.text("프로젝트 기본 권한 모드", "Project default permission mode"),
                        Some(if proj.autonomy.is_none() {
                            lang_format!(
                                lang,
                                "기본 상속 ({})",
                                "Inherited default ({})",
                                autonomy_label(&current_autonomy, lang)
                            )
                        } else {
                            lang_format!(
                                lang,
                                "현재: {}",
                                "Current: {}",
                                autonomy_label(&current_autonomy, lang)
                            )
                        }),
                        {
                            let explicit_proj_autonomy =
                                normalize_autonomy_level(proj.autonomy.as_deref());
                            let mut apills = div()
                                .w_full()
                                .min_w_0()
                                .max_w_full()
                                .flex()
                                .flex_wrap()
                                .gap(px(space::S1U));
                            apills = apills.child(Self::render_pill_button(
                                "settings-proj-autonomy-inherit",
                                lang.text("기본 상속", "Inherit default"),
                                explicit_proj_autonomy.is_none(),
                                palette,
                                move |this, _, cx| {
                                    this.clear_selected_project_autonomy_override(cx);
                                },
                                cx,
                            ));
                            for (lvl, title, _) in AUTONOMY_LEVEL_CARDS {
                                let title = lang.text(title[0], title[1]);
                                let pid_au = proj.id.clone();
                                let lvl_s = (*lvl).to_string();
                                apills = apills.child(Self::render_pill_button(
                                    format!("settings-proj-autonomy-{lvl}"),
                                    title,
                                    explicit_proj_autonomy == Some(*lvl),
                                    palette,
                                    move |this, _, _| {
                                        if this
                                            .permission_scope
                                            .restored_inheritance_project_id
                                            .as_deref()
                                            == Some(pid_au.as_str())
                                        {
                                            this.permission_scope.restored_inheritance_project_id =
                                                None;
                                        }
                                        (this.callbacks.on_patch_project)(
                                            pid_au.clone(),
                                            ProjectSettingsPatch {
                                                autonomy: Some(Some(lvl_s.clone())),
                                                ..Default::default()
                                            },
                                        );
                                    },
                                    cx,
                                ));
                            }
                            self.probe_children("proj-autonomy-pills", apills)
                        },
                    ))
                    .child(Self::render_setting_row(
                        palette,
                        lang.text("프로젝트 기본 프로바이더 · 모델", "Project default provider and model"),
                        Some(format!("{current_prov} · {current_model}")),
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::S1_5U))
                            .child(Self::render_action_button(
                                "settings-proj-cycle-provider",
                                lang.text("기본 프로바이더 전환", "Switch default provider"),
                                false,
                                palette,
                                move |this, _, cx| {
                                    let pid_p = proj.id.clone();
                                    let enabled: Vec<String> = this
                                        .enabled_raw_providers()
                                        .into_iter()
                                        .map(|p| p.id.clone())
                                        .collect();
                                    let mut choices = vec![None];
                                    for id in enabled {
                                        choices.push(Some(id));
                                    }
                                    let next_idx = choices
                                        .iter()
                                        .position(|c| *c == proj.default_provider)
                                        .map(|ix| (ix + 1) % choices.len())
                                        .unwrap_or(0);
                                    let next_prov = choices[next_idx].clone();
                                    let next_model = next_prov.as_deref().and_then(|pid| {
                                        this.raw_providers
                                            .iter()
                                            .find(|p| p.id == pid)
                                            .and_then(|p| {
                                                p.models
                                                    .iter()
                                                    .find(|m| m.is_default)
                                                    .or(p.models.first())
                                            })
                                            .map(|m| m.id.clone())
                                    });
                                    if let Some(p) =
                                        this.projects.iter_mut().find(|x| x.id == pid_p)
                                    {
                                        p.default_provider = next_prov.clone();
                                        p.default_model = next_model.clone();
                                    }
                                    (this.callbacks.on_patch_project)(
                                        pid_p,
                                        ProjectSettingsPatch {
                                            default_provider: Some(next_prov),
                                            default_model: Some(next_model),
                                            ..Default::default()
                                        },
                                    );
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(Self::render_action_button(
                                "settings-proj-open-wf",
                                lang.text("작업 흐름 편집", "Edit workflow"),
                                false,
                                palette,
                                move |this, _, _| {
                                    (this.callbacks.on_open_af_workflow)(pid_wf.clone());
                                },
                                cx,
                            )),
                    ));
            }
        }
        col = col.child(proj_card);

        let mut secrets_card = Self::render_section_card(
            palette,
            lang.text("API 시크릿 금고 (Keychain / Secrets)", "API secret vault (Keychain / Secrets)"),
            Some(lang.text("민감한 API 키는 서버에만 저장되며 값은 화면에 다시 표시되지 않습니다.", "Sensitive API keys are stored only on the server, and their values are never shown again.")),
        );
        let entries = self.secrets.all_entries();
        secrets_card = secrets_card.child(Self::render_setting_row(
            palette,
            lang.text("등록된 시크릿 키", "Registered secret keys"),
            Some(lang_format!(
                lang,
                "총 {}개 등록됨",
                "{} registered",
                entries.len()
            )),
            Self::render_action_button(
                "settings-secrets-refresh",
                lang.text("목록 새로고침", "Refresh list"),
                false,
                palette,
                |this, _, _| (this.callbacks.on_refresh_secrets)(),
                cx,
            ),
        ));

        for (key, desc_ko, desc_en) in BUILTIN_SECRET_KEYS {
            let desc = lang.text(desc_ko, desc_en);
            let configured = entries.iter().any(|e| e.key == *key && e.is_configured());
            let key_fill = (*key).to_string();
            let key_del = (*key).to_string();
            secrets_card = secrets_card.child(Self::render_setting_row(
                palette,
                *key,
                Some((*desc).to_string()),
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(if configured {
                        status_pill(
                            palette,
                            "●",
                            lang.text("등록됨", "Registered"),
                            StatusTone::Done,
                        )
                    } else {
                        status_pill(
                            palette,
                            "○",
                            lang.text("미등록", "Not registered"),
                            StatusTone::Idle,
                        )
                    })
                    .child(Self::render_action_button(
                        format!("settings-secret-pick-{key}"),
                        lang.text("키 입력", "Enter key"),
                        false,
                        palette,
                        move |this, win, cx| {
                            this.secret_key_input.clear();
                            this.secret_key_input.replace_text_in_range(None, &key_fill);
                            this.focus_field(SettingsTextField::SecretValue, win, cx);
                        },
                        cx,
                    ))
                    .when(configured, |d| {
                        d.child(Self::render_action_button(
                            format!("settings-secret-del-{key}"),
                            lang.text("삭제", "Delete"),
                            false,
                            palette,
                            move |this, _, _| {
                                (this.callbacks.on_delete_secret)(key_del.clone());
                            },
                            cx,
                        ))
                    }),
            ));
        }

        let custom_secrets: Vec<_> = entries
            .iter()
            .filter(|e| !BUILTIN_SECRET_KEYS.iter().any(|(bk, _, _)| *bk == e.key))
            .cloned()
            .collect();
        if !custom_secrets.is_empty() {
            let mut list_box = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
            for (ix, entry) in custom_secrets.iter().enumerate() {
                let k_del = entry.key.clone();
                list_box = list_box.child(Self::render_action_button(
                    format!("settings-secret-custom-del-{ix}"),
                    format!("{} ✕", entry.key),
                    false,
                    palette,
                    move |this, _, _| (this.callbacks.on_delete_secret)(k_del.clone()),
                    cx,
                ));
            }
            secrets_card = secrets_card.child(list_box);
        }

        secrets_card =
            secrets_card.child(
                render_wrap_row()
                    .child(div().flex_1().min_w(px(dim::legacy::D180)).child(
                        self.render_input_box(
                            SettingsInputSpec {
                                id: "settings-secret-key-input",
                                field: SettingsTextField::SecretKey,
                                placeholder: lang.text(
                                    "시크릿 키 (예: provider.my.apiKey)",
                                    "Secret key (e.g. provider.my.apiKey)",
                                ),
                                masked: false,
                            },
                            palette,
                            is_focused,
                            caret_visible,
                            cx,
                        ),
                    ))
                    .child(div().flex_1().min_w(px(dim::legacy::D180)).child(
                        self.render_input_box(
                            SettingsInputSpec {
                                id: "settings-secret-value-input",
                                field: SettingsTextField::SecretValue,
                                placeholder: lang.text("API 키 값 입력", "Enter API key value"),
                                masked: true,
                            },
                            palette,
                            is_focused,
                            caret_visible,
                            cx,
                        ),
                    ))
                    .child(Self::render_action_button(
                        "settings-secret-save",
                        lang.text("시크릿 저장", "Save secret"),
                        true,
                        palette,
                        |this, _, cx| this.submit_secret_form(cx),
                        cx,
                    )),
            );
        col = col.child(secrets_card);

        if !self.selected_project_is_general() {
            let gh_connected = self.github_connection.as_ref().is_some_and(|g| g.connected);
            let gh_help = match &self.github_connection {
                Some(gh) if gh.connected => lang_format!(
                    lang,
                    "계정: {} ({})",
                    "Account: {} ({})",
                    gh.effective_login()
                        .unwrap_or(lang.text("로그인됨", "Signed in")),
                    gh.source.as_deref().unwrap_or("gh cli")
                ),
                Some(gh) => gh.message.clone().unwrap_or_else(|| {
                    lang.text(
                        "GitHub CLI(gh) 연결이 감지되지 않았습니다.",
                        "No GitHub CLI (gh) connection found.",
                    )
                    .to_string()
                }),
                None => lang
                    .text(
                        "GitHub 연결 상태를 확인하려면 새로고침하세요.",
                        "Refresh to check the GitHub connection.",
                    )
                    .to_string(),
            };
            let mut gh_card = Self::render_section_card(
                palette,
                lang.text("GitHub 연동 상태", "GitHub connection"),
                Some(lang.text(
                    "이슈·PR 동기화 및 작업 흐름에 사용하는 런타임 `gh` 로그인 상태입니다.",
                    "Runtime `gh` sign-in used for issue and PR sync and workflows.",
                )),
            );
            gh_card = gh_card.child(Self::render_setting_row(
                palette,
                lang.text("GitHub CLI 연결", "GitHub CLI connection"),
                Some(gh_help),
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(if gh_connected {
                        status_pill(
                            palette,
                            "●",
                            lang.text("연결됨", "Connected"),
                            StatusTone::Done,
                        )
                    } else {
                        status_pill(
                            palette,
                            "○",
                            lang.text("미연결", "Not connected"),
                            StatusTone::Idle,
                        )
                    })
                    .child(Self::render_action_button(
                        "settings-github-refresh",
                        lang.text("다시 확인", "Check again"),
                        false,
                        palette,
                        |this, _, _| (this.callbacks.on_refresh_github)(),
                        cx,
                    )),
            ));
            col = col.child(gh_card);
        }

        col
    }

    fn render_media_tab(
        &mut self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let mut col = render_section_stack();

        let notif = self.settings.notifications.clone();
        let on_label = UiCopyKey::SettingsToggleOn.text(lang);
        let off_label = UiCopyKey::SettingsToggleOff.text(lang);
        let web_notif_card = Self::render_section_card(
            palette,
            lang.text("웹 알림", "Web notifications"),
            Some(lang.text(
                "이 서버에 연결한 웹에서만 적용돼요. 웹 설정은 Mac 시스템 알림을 제어하지 않아요.",
                "Applies only to web sessions connected to this server. Web settings do not control Mac system notifications.",
            )),
        )
        .child(Self::render_setting_row(
            palette,
            lang.text("앱 안 알림", "In-app notifications"),
            Some(
                lang.text(
                    "웹 화면 안에서 알림을 보여 줘요.",
                    "Shows notifications inside the web view.",
                )
                .to_string(),
            ),
            Self::render_toggle_button(
                "settings-notif-toasts",
                notif.toasts,
                on_label,
                off_label,
                palette,
                |this, _, cx| {
                    let next = !this.settings.notifications.toasts;
                    this.settings.notifications.toasts = next;
                    this.dispatch_settings_patch(json!({ "notifications": { "toasts": next } }));
                    cx.notify();
                },
                cx,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("시스템 알림", "System notifications"),
            Some(
                lang.text(
                    "다른 창을 보고 있을 때 브라우저 시스템 알림을 보내요.",
                    "Sends browser system notifications when the web window is unfocused.",
                )
                .to_string(),
            ),
            Self::render_toggle_button(
                "settings-notif-browser",
                notif.browser,
                on_label,
                off_label,
                palette,
                |this, _, cx| {
                    let next = !this.settings.notifications.browser;
                    this.settings.notifications.browser = next;
                    this.dispatch_settings_patch(json!({ "notifications": { "browser": next } }));
                    cx.notify();
                },
                cx,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("알림음", "Notification sound"),
            Some(
                lang.text(
                    "승인 요청이나 질문이 오면 짧은 알림음을 울려요.",
                    "Plays a short chime when an approval or question arrives.",
                )
                .to_string(),
            ),
            Self::render_toggle_button(
                "settings-notif-sound",
                notif.sound,
                on_label,
                off_label,
                palette,
                |this, _, cx| {
                    let next = !this.settings.notifications.sound;
                    this.settings.notifications.sound = next;
                    this.dispatch_settings_patch(json!({ "notifications": { "sound": next } }));
                    cx.notify();
                },
                cx,
            ),
        ));
        let supports_turn_completed = self.supports_turn_completed_category();
        let visible_categories = NotificationCategoryKey::visible(supports_turn_completed);
        let summary_preset =
            NotificationSummaryPreset::derive(&notif.categories, supports_turn_completed);
        let summary_disabled = self.notification_summary_disabled();
        let all_channels_off = !notif.toasts && !notif.browser && !notif.sound;
        let all_categories_off = visible_categories.iter().all(|c| !c.get(&notif.categories));
        let mut cat_card = Self::render_section_card(
            palette,
            lang.text("알림 받을 항목", "Notify me about"),
            Some(lang.text(
                "웹과 모바일에 함께 쓰이는 분류예요. 승인·질문은 분류를 꺼도 확인 대기로 남아요. 실제 알림 전달은 전달 권한과 기기 채널에 따라 달라져요.",
                "Shared by web and mobile. Approvals and questions stay pending even if you turn off a category. Delivery depends on notification permissions and device channels.",
            )),
        );
        if let Some((msg, true)) = &self.notif_summary_notice {
            let retry_supported = self.notif_failed_patch.as_ref().is_some_and(|failed| {
                supports_turn_completed
                    || !failed
                        .updates
                        .iter()
                        .any(|(cat, _)| *cat == NotificationCategoryKey::TurnCompleted)
            });
            let can_retry = retry_supported && !summary_disabled;
            let mut err_row = div()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(palette.tint_bg(palette.failed))
                .border(px(border::HAIRLINE))
                .border_color(palette.tint_border(palette.failed))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.failed))
                        .child(msg.clone()),
                );
            if retry_supported {
                err_row = err_row.child(Self::render_action_button_with_disabled(
                    "settings-notif-retry",
                    lang.text("다시 시도", "Retry"),
                    false,
                    !can_retry,
                    palette,
                    |this, _, cx| {
                        this.retry_failed_notification_patch(cx);
                    },
                    cx,
                ));
            }
            cat_card = cat_card.child(err_row);
        }
        if all_channels_off || all_categories_off {
            cat_card = cat_card.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(palette.tint_bg(palette.needs))
                    .border(px(border::HAIRLINE))
                    .border_color(palette.tint_border(palette.needs))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg))
                    .child(lang.text(
                        "모든 채널이나 분류를 꺼도 승인·질문 대기는 확인함에 남아요(각 대기 1건 · 승인 전 실행 0건).",
                        "Even with all channels or categories off, approvals and questions stay in the inbox (1 pending each, 0 executions before approval).",
                    )),
            );
        }
        let mut preset_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for preset in NotificationSummaryPreset::OPTIONS {
            preset_row = preset_row.child(Self::render_pill_button_with_disabled(
                format!("settings-notif-summary-{}", preset.as_str()),
                preset.label(lang),
                summary_preset == preset,
                summary_disabled,
                palette,
                move |this, _, cx| {
                    this.apply_notification_preset(preset, cx);
                },
                cx,
            ));
        }
        cat_card = cat_card.child(Self::render_setting_row(
            palette,
            lang.text("요약 선택", "Summary"),
            Some(
                lang.text(
                    "아래 세부 분류 값에서 자동으로 계산해요. 별도 요약 키는 저장하지 않아요.",
                    "Calculated automatically from the category toggles below. No separate summary key is saved.",
                )
                .to_string(),
            ),
            preset_row,
        ));
        for &category in visible_categories {
            let cat_id = category.as_str();
            let on = category.get(&notif.categories);
            cat_card = cat_card.child(Self::render_setting_row(
                palette,
                category.label(lang),
                Some(category.description(lang).to_string()),
                Self::render_toggle_button_with_disabled(
                    format!("settings-notif-cat-{cat_id}"),
                    on,
                    (on_label, off_label),
                    self.notification_category_disabled(category),
                    palette,
                    move |this, _, cx| {
                        this.toggle_notification_category(category, cx);
                    },
                    cx,
                ),
            ));
        }
        if let Some((msg, false)) = &self.notif_summary_notice {
            cat_card = cat_card.child(
                div()
                    .px(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(msg.clone()),
            );
        }
        let summary_ref_card = Self::render_section_card(
            palette,
            lang.text("분류 요약 구성표", "Category summary table"),
            None,
        )
        .child(Self::render_setting_row(
            palette,
            lang.text("전체", "All"),
            Some(
                if supports_turn_completed {
                    lang.text(
                        "확인 필요 켬 · 실패 켬 · 일반 대화 완료 켬 · 팩토리 활동 켬 · 자동화 켬",
                        "Needs you on · Failures on · Regular chat completions on · Factory activity on · Automations on",
                    )
                } else {
                    lang.text(
                        "확인 필요 켬 · 실패 켬 · 팩토리 활동 켬 · 자동화 켬",
                        "Needs you on · Failures on · Factory activity on · Automations on",
                    )
                }
                .to_string(),
            ),
            div(),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("확인 필요", "Needs you"),
            Some(
                if supports_turn_completed {
                    lang.text(
                        "확인 필요 켬 · 실패 켬 · 일반 대화 완료 끔 · 팩토리 활동 끔 · 자동화 끔 (일반 성공 알림 0건 · 승인·질문 대기 각 1건 · 실패 1건)",
                        "Needs you on · Failures on · Regular chat completions off · Factory activity off · Automations off (0 regular completion alerts · 1 pending each for approval/question · 1 failure alert)",
                    )
                } else {
                    lang.text(
                        "확인 필요 켬 · 실패 켬 · 팩토리 활동 끔 · 자동화 끔 (구형 서버는 일반 대화 완료도 확인 필요에 포함돼요)",
                        "Needs you on · Failures on · Factory activity off · Automations off (older servers include regular completions in Needs you)",
                    )
                }
                .to_string(),
            ),
            div(),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("직접 선택", "Custom"),
            Some(
                lang.text(
                    "위 두 조합과 하나라도 다르면 즉시 바뀌고 다시 열어도 같아요. 현행 신규 설치 기본값(일반 완료 끔 · 자동화 켬)도 직접 선택으로 표시돼요.",
                    "Switches to Custom immediately whenever any toggle differs from the two presets above, and stays the same after reopening. Current new-install defaults (regular completions off · automations on) also appear as Custom.",
                )
                .to_string(),
            ),
            div(),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("자동화 분류와 예외", "Automation classification and exceptions"),
            Some(
                lang.text(
                    "자동화 실행 세션 완료는 일반 완료가 아니라 자동화로 분류해요. 중지·보관·작업 연결 세션·담당자·총괄 시작 세션·추가 작업 진행 중은 완료 알림을 보내지 않아요.",
                    "Automation run completions are classified under Automations, not regular chat completions. Stopped, archived, work-linked, PM/orchestrator-started sessions, and runs with follow-up work still active do not send completion alerts.",
                )
                .to_string(),
            ),
            div(),
        ));
        col = col
            .child(web_notif_card)
            .child(cat_card)
            .child(summary_ref_card);

        let ig = self.settings.image_generation.clone();
        let mut img_card = Self::render_section_card(
            palette,
            lang.text("이미지 생성 엔진", "Image generation engine"),
            Some(lang.text(
                "에이전트가 사용할 이미지 생성 엔진, 기본 해상도, 품질 및 일일 상한을 설정합니다.",
                "Set the image engine, default size, quality, and daily limit that agents use.",
            )),
        );
        if let Some(resp) = &self.image_engines
            && !resp.engines.is_empty()
        {
            let mut engines_grid = div().w_full().flex().flex_wrap().gap(px(space::S2U));
            for eng in &resp.engines {
                let is_active =
                    resp.active.as_ref().and_then(|a| a.engine.as_deref()) == Some(eng.id.as_str());
                engines_grid = engines_grid.child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D180))
                        .p(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX3))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(eng.label.clone()),
                                )
                                .child(if is_active {
                                    status_pill(
                                        palette,
                                        "●",
                                        lang.text("활성", "Active"),
                                        StatusTone::Done,
                                    )
                                } else if eng.available {
                                    status_pill(
                                        palette,
                                        "●",
                                        lang.text("사용 가능", "Available"),
                                        StatusTone::Running,
                                    )
                                } else {
                                    status_pill(
                                        palette,
                                        "○",
                                        lang.text("비활성", "Inactive"),
                                        StatusTone::Idle,
                                    )
                                }),
                        )
                        .when_some(
                            eng.reason
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToOwned::to_owned),
                            |d, r| {
                                d.child(
                                    div()
                                        .text_size(px(type_scale::legacy::T10_5))
                                        .text_color(rgb(palette.fg2))
                                        .child(r),
                                )
                            },
                        )
                        .when_some(eng.default_model.clone(), |d, m| {
                            d.child(
                                div()
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_color(rgb(palette.fg3))
                                    .child(m),
                            )
                        }),
                );
            }
            img_card = img_card.child(engines_grid);
        }
        let img_engine_help = self
            .image_engines
            .as_ref()
            .and_then(|r| r.active.as_ref())
            .and_then(|a| {
                if let Some(id) = a.engine.as_deref() {
                    let label = self
                        .image_engines
                        .as_ref()
                        .and_then(|r| r.engines.iter().find(|e| e.id == id))
                        .map(|e| e.label.as_str())
                        .unwrap_or(id);
                    Some(lang_format!(
                        lang,
                        "현재 활성 엔진: {label}",
                        "Active engine: {label}"
                    ))
                } else {
                    a.reason.clone()
                }
            });
        img_card = img_card
            .child(Self::render_setting_row(
                palette,
                lang.text("기본 이미지 엔진", "Default image engine"),
                img_engine_help,
                {
                    let mut epills = div().flex().flex_wrap().gap(px(space::S1U));
                    for (eid, elabel) in
                        resolve_image_engine_choices(self.image_engines.as_ref(), &ig.engine, lang)
                    {
                        let eid_s = eid.clone();
                        epills = epills.child(Self::render_pill_button(
                            format!("settings-img-engine-{eid}"),
                            elabel,
                            ig.engine == eid,
                            palette,
                            move |this, _, cx| {
                                this.settings.image_generation.engine = eid_s.clone();
                                this.dispatch_settings_patch(json!({
                                    "imageGeneration": { "engine": eid_s }
                                }));
                                cx.notify();
                            },
                            cx,
                        ));
                    }
                    epills
                },
            ))
            .child(Self::render_setting_row(
                palette,
                lang.text("기본 크기 · 품질", "Default size and quality"),
                None,
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S1U))
                    .child(Self::render_pill_button(
                        "settings-img-size-sq",
                        "1024×1024",
                        ig.default_size == "1024x1024",
                        palette,
                        |this, _, cx| {
                            this.settings.image_generation.default_size = "1024x1024".to_string();
                            this.dispatch_settings_patch(json!({
                                "imageGeneration": { "defaultSize": "1024x1024" }
                            }));
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_pill_button(
                        "settings-img-size-land",
                        "1536×1024",
                        ig.default_size == "1536x1024",
                        palette,
                        |this, _, cx| {
                            this.settings.image_generation.default_size = "1536x1024".to_string();
                            this.dispatch_settings_patch(json!({
                                "imageGeneration": { "defaultSize": "1536x1024" }
                            }));
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_pill_button(
                        "settings-img-size-port",
                        "1024×1536",
                        ig.default_size == "1024x1536",
                        palette,
                        |this, _, cx| {
                            this.settings.image_generation.default_size = "1024x1536".to_string();
                            this.dispatch_settings_patch(json!({
                                "imageGeneration": { "defaultSize": "1024x1536" }
                            }));
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_action_button(
                        "settings-img-quality-cycle",
                        lang_format!(lang, "품질: {}", "Quality: {}", ig.quality),
                        false,
                        palette,
                        |this, _, cx| {
                            let next = match this.settings.image_generation.quality.as_str() {
                                "auto" => "low",
                                "low" => "medium",
                                "medium" => "high",
                                _ => "auto",
                            };
                            this.settings.image_generation.quality = next.to_string();
                            this.dispatch_settings_patch(json!({
                                "imageGeneration": { "quality": next }
                            }));
                            cx.notify();
                        },
                        cx,
                    )),
            ))
            .child({
                let img_test_avail =
                    self.is_capability_available(CapabilityId::ImagesConnectionTest);
                let img_test_reason =
                    self.capability_unavailable_text(CapabilityId::ImagesConnectionTest);
                Self::render_setting_row(
                    palette,
                    lang.text(
                        "일일 생성 한도 · 엔진 테스트",
                        "Daily limit and engine test",
                    ),
                    Some(if img_test_avail {
                        lang_format!(
                            lang,
                            "일일 상한: {}장{}",
                            "Daily limit: {} images{}",
                            ig.daily_cap,
                            self.image_engines
                                .as_ref()
                                .and_then(|r| r.usage.as_ref())
                                .map(|u| lang_format!(
                                    lang,
                                    " (오늘 {}장 사용)",
                                    " ({} used today)",
                                    u.total
                                ))
                                .unwrap_or_default()
                        )
                    } else {
                        lang_format!(
                            lang,
                            "일일 상한: {}장{} · 연결 테스트: {img_test_reason}",
                            "Daily limit: {} images{} · Connection test: {img_test_reason}",
                            ig.daily_cap,
                            self.image_engines
                                .as_ref()
                                .and_then(|r| r.usage.as_ref())
                                .map(|u| lang_format!(
                                    lang,
                                    " (오늘 {}장 사용)",
                                    " ({} used today)",
                                    u.total
                                ))
                                .unwrap_or_default()
                        )
                    }),
                    {
                        let mut controls = div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(Self::render_action_button(
                                "settings-img-cap-dec",
                                "-5",
                                false,
                                palette,
                                |this, _, cx| {
                                    let next =
                                        this.settings.image_generation.daily_cap.saturating_sub(5);
                                    this.settings.image_generation.daily_cap = next;
                                    this.dispatch_settings_patch(json!({
                                        "imageGeneration": { "dailyCap": next }
                                    }));
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(Self::render_action_button(
                                "settings-img-cap-inc",
                                "+5",
                                false,
                                palette,
                                |this, _, cx| {
                                    let next =
                                        this.settings.image_generation.daily_cap.saturating_add(5);
                                    this.settings.image_generation.daily_cap = next;
                                    this.dispatch_settings_patch(json!({
                                        "imageGeneration": { "dailyCap": next }
                                    }));
                                    cx.notify();
                                },
                                cx,
                            ));
                        if img_test_avail {
                            controls = controls.child(Self::render_action_button(
                                "settings-img-test-run",
                                if self.image_test_busy {
                                    lang.text("테스트 중...", "Testing…")
                                } else {
                                    lang.text("이미지 테스트", "Test images")
                                },
                                true,
                                palette,
                                |this, _, cx| {
                                    if !this
                                        .is_capability_available(CapabilityId::ImagesConnectionTest)
                                    {
                                        return;
                                    }
                                    this.image_test_busy = true;
                                    (this.callbacks.on_test_image_generation)(
                                        this.selected_project_id.clone(),
                                    );
                                    cx.notify();
                                },
                                cx,
                            ));
                        } else {
                            controls = controls.child(status_pill(
                                palette,
                                "○",
                                lang_format!(
                                    lang,
                                    "테스트 {img_test_reason}",
                                    "Test: {img_test_reason}"
                                ),
                                StatusTone::Idle,
                            ));
                        }
                        controls
                    },
                )
            });
        if let Some(res) = &self.image_test_result {
            let msg = if res.ok {
                lang_format!(
                    lang,
                    "테스트 성공{}",
                    "Test succeeded{}",
                    res.engine
                        .as_deref()
                        .map(|e| format!(" ({e})"))
                        .unwrap_or_default()
                )
            } else {
                res.error
                    .as_ref()
                    .map(|e| lang_format!(lang, "실패: {}", "Failed: {}", e.message))
                    .unwrap_or_else(|| {
                        lang.text("이미지 테스트 실패", "Image test failed")
                            .to_string()
                    })
            };
            img_card = img_card.child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(if res.ok {
                        rgb(palette.done)
                    } else {
                        rgb(palette.failed)
                    })
                    .child(msg),
            );
        }
        col = col.child(img_card);

        let voice = self.settings.voice.clone();
        let voice_speech_avail = self.is_capability_available(CapabilityId::VoiceSpeech);
        let voice_local_avail = self.is_capability_available(CapabilityId::VoiceLocalStt);
        let voice_any_avail = voice_speech_avail || voice_local_avail;
        let voice_speech_reason = self.capability_unavailable_text(CapabilityId::VoiceSpeech);
        let voice_local_reason = self.capability_unavailable_text(CapabilityId::VoiceLocalStt);
        let mut voice_card = Self::render_section_card(
            palette,
            lang.text("음성 받아쓰기 · 읽어주기", "Dictation and read aloud"),
            Some(if voice_any_avail {
                lang.text(
                    "이 Mac 받아쓰기는 기기 내 도우미(Dictation.swift · 시스템 언어)로만 처리합니다. 아래 선택은 연결한 서버에 저장되는 웹 콘솔용 설정입니다.",
                    "Mac dictation runs only via the on-device helper (Dictation.swift, system language). The options below are saved on the connected server for the web console.",
                )
            } else {
                lang.text(
                    "이 Mac 받아쓰기는 기기 내 도우미로만 처리합니다. 서버 음성 엔진은 비활성 상태이며 아래 설정만 저장되고 서버 음성 조회는 제한됩니다.",
                    "Mac dictation runs only via the on-device helper. The server voice engine is off; the settings below are only saved and server voice lookups are limited.",
                )
            }),
        );
        let local_models_count = self
            .local_voice
            .as_ref()
            .map(|v| {
                v.models
                    .iter()
                    .filter(|m| m.state.as_deref() == Some("installed"))
                    .count()
            })
            .unwrap_or(0);
        let cloud_voices_count = self.voices.as_ref().map(|v| v.voices.len()).unwrap_or(0);
        let local_status_loaded = self.local_voice.is_some();
        let local_needs_setup = self
            .local_voice
            .as_ref()
            .is_some_and(local_voice_needs_setup);
        let selected_local_state = self.local_voice.as_ref().and_then(|v| {
            v.models
                .iter()
                .find(|m| m.id == voice.dictation.local.model)
                .and_then(|m| m.state.as_deref())
        });
        let selected_local_label =
            match (local_status_loaded, local_needs_setup, selected_local_state) {
                (false, _, _) => lang.text("상태 미확인", "status unconfirmed"),
                (true, true, _) => lang.text(
                    "실행 프로그램 준비 필요 · 사용 불가",
                    "runtime setup required · unavailable",
                ),
                (true, false, Some("installed")) => lang.text("설치됨", "installed"),
                (true, false, Some("downloading")) => lang.text("다운로드 중", "downloading"),
                (true, false, Some("failed")) => lang.text(
                    "다운로드 실패 · 기존 설치 보존",
                    "download failed · existing installs kept",
                ),
                (true, false, _) => lang.text(
                    "모델 미설치 · 사용 불가",
                    "model not installed · unavailable",
                ),
            };
        let is_ko_en_only = voice.dictation.engine == "local"
            && voice
                .dictation
                .language
                .as_deref()
                .is_some_and(|l| l.trim().to_ascii_lowercase().starts_with("ko"))
            && voice.dictation.local.model.ends_with(".en");
        let installed_multilingual: Vec<&str> = if local_needs_setup {
            Vec::new()
        } else {
            self.local_voice
                .as_ref()
                .map(|v| {
                    v.models
                        .iter()
                        .filter(|m| {
                            !m.id.ends_with(".en") && m.state.as_deref() == Some("installed")
                        })
                        .map(|m| m.id.as_str())
                        .collect()
                })
                .unwrap_or_default()
        };
        let engine_target_hint = match voice.dictation.engine.as_str() {
            "browser" => lang
                .text(
                    "브라우저 음성 기능 · 기기 내 전용 미보장",
                    "Browser speech · on-device-only not guaranteed",
                )
                .to_string(),
            "local" if !local_status_loaded => lang
                .text(
                    "연결한 서버 (로컬 Whisper) · 상태 미확인",
                    "Connected server (local Whisper) · status unconfirmed",
                )
                .to_string(),
            "local" if local_needs_setup => lang
                .text(
                    "연결한 서버 (로컬 Whisper) · 실행 프로그램 준비 필요 · 사용 불가",
                    "Connected server (local Whisper) · runtime setup required · unavailable",
                )
                .to_string(),
            "local" => lang_format!(
                lang,
                "연결한 서버 (로컬 Whisper) · 설치됨 {local_models_count}개",
                "Connected server (local Whisper) · {local_models_count} installed"
            ),
            "openai" => lang
                .text(
                    "외부 제공자 (OpenAI) · 서버 경유 외부 전송",
                    "External provider (OpenAI) · sent externally via server",
                )
                .to_string(),
            "elevenlabs" => lang
                .text(
                    "외부 제공자 (ElevenLabs) · 서버 경유 외부 전송",
                    "External provider (ElevenLabs) · sent externally via server",
                )
                .to_string(),
            _ => String::new(),
        };
        let ko_en_warning = if is_ko_en_only {
            if !local_status_loaded {
                Some(
                    lang.text(
                        "경고: 한국어와 영어 전용 모델 조합입니다. 한국어 힌트가 반영되지 않으며 설치 상태는 미확인입니다(자동 교체·다운로드 없음).",
                        "Warning: Korean is paired with an English-only model. Korean hints are ignored and install status is unconfirmed (no auto-switch or download).",
                    )
                    .to_string(),
                )
            } else if local_needs_setup {
                Some(
                    lang.text(
                        "경고: 한국어와 영어 전용 모델 조합입니다. 한국어 힌트가 반영되지 않으며 로컬 음성 실행 프로그램 준비가 필요해 현재 사용할 수 없습니다(자동 교체·다운로드·외부 전환 없음).",
                        "Warning: Korean is paired with an English-only model. Korean hints are ignored and the local speech runtime needs setup, so it's unavailable (no auto-switch, download, or external fallback).",
                    )
                    .to_string(),
                )
            } else if !installed_multilingual.is_empty() {
                Some(lang_format!(
                    lang,
                    "경고: 한국어와 영어 전용 모델 조합입니다. 한국어 힌트가 반영되지 않습니다. 설치된 다국어 모델({})을 직접 선택하세요.",
                    "Warning: Korean is paired with an English-only model. Korean hints are ignored. Manually select an installed multilingual model ({}).",
                    installed_multilingual.join(", ")
                ))
            } else {
                Some(
                    lang.text(
                        "경고: 한국어와 영어 전용 모델 조합입니다. 한국어 힌트가 반영되지 않으며 설치된 다국어 모델이 없습니다(자동 교체·다운로드·외부 전환 없음).",
                        "Warning: Korean is paired with an English-only model. Korean hints are ignored and no multilingual model is installed (no auto-switch, download, or external fallback).",
                    )
                    .to_string(),
                )
            }
        } else {
            None
        };
        let lang_model_desc = if let Some(warning) = &ko_en_warning {
            lang_format!(
                lang,
                "웹 콘솔·서버 설정 전용 · 언어: {} · 모델: {} ({selected_local_label}) · {warning}",
                "Web console/server only · Language: {} · Model: {} ({selected_local_label}) · {warning}",
                voice.dictation.language.as_deref().unwrap_or("auto"),
                voice.dictation.local.model
            )
        } else {
            lang_format!(
                lang,
                "Mac 받아쓰기는 기기 내 도우미(시스템 언어)를 씁니다. 아래 값은 웹 콘솔·서버 설정 전용입니다. 언어: {} · 모델: {} ({selected_local_label})",
                "Mac dictation uses the on-device helper (system language). The values below apply only to the web console and server. Language: {} · Model: {} ({selected_local_label})",
                voice.dictation.language.as_deref().unwrap_or("auto"),
                voice.dictation.local.model
            )
        };
        voice_card = voice_card
            .child(Self::render_setting_row(
                palette,
                lang.text("받아쓰기 엔진", "Dictation engine"),
                Some(if voice_any_avail {
                    lang_format!(
                        lang,
                        "{engine_target_hint} · 음성 {cloud_voices_count}개 감지",
                        "{engine_target_hint} · Found {cloud_voices_count} voices"
                    )
                } else {
                    lang_format!(
                        lang,
                        "{engine_target_hint} · 로컬 인식: {voice_local_reason} · 음성 합성: {voice_speech_reason}",
                        "{engine_target_hint} · Local recognition: {voice_local_reason} · Speech: {voice_speech_reason}"
                    )
                }),
                {
                    let mut vpills = div().flex().flex_wrap().gap(px(space::S1U));
                    for (vid, vlabel) in [
                        ("browser", lang.text("브라우저", "Browser")),
                        ("local", lang.text("로컬 Whisper", "Local Whisper")),
                        ("elevenlabs", "ElevenLabs"),
                        ("openai", "OpenAI"),
                    ] {
                        let vid_s = vid.to_string();
                        vpills = vpills.child(Self::render_pill_button(
                            format!("settings-voice-dict-eng-{vid}"),
                            vlabel,
                            voice.dictation.engine == vid,
                            palette,
                            move |this, _, cx| {
                                this.settings.voice.dictation.engine = vid_s.clone();
                                this.dispatch_settings_patch(json!({
                                    "voice": { "dictation": { "engine": vid_s } }
                                }));
                                cx.notify();
                            },
                            cx,
                        ));
                    }
                    if voice_any_avail {
                        vpills.child(Self::render_action_button(
                            "settings-voice-refresh",
                            lang.text("음성 목록 새로고침", "Refresh voices"),
                            false,
                            palette,
                            |this, _, _| {
                                if this.is_capability_available(CapabilityId::VoiceSpeech)
                                    || this.is_capability_available(CapabilityId::VoiceLocalStt)
                                {
                                    (this.callbacks.on_refresh_voice)();
                                }
                            },
                            cx,
                        ))
                    } else {
                        vpills.child(status_pill(
                            palette,
                            "○",
                            lang.text("서버 음성 기능 제한", "Server voice features limited"),
                            StatusTone::Needs,
                        ))
                    }
                },
            ))
            .child(Self::render_setting_row(
                palette,
                lang.text("받아쓰기 언어 · 로컬 모델 (웹 전용)", "Dictation language and local model (web only)"),
                Some(lang_model_desc),
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S1_5U))
                    .when(is_ko_en_only, |d| {
                        d.child(status_pill(
                            palette,
                            "!",
                            lang.text("한국어 힌트 미반영", "Korean hint ignored"),
                            StatusTone::Needs,
                        ))
                    })
                    .child(Self::render_action_button(
                        "settings-voice-lang-cycle",
                        lang_format!(lang,
                            "언어: {}", "Language: {}",
                            voice.dictation.language.as_deref().unwrap_or("auto")
                        ),
                        false,
                        palette,
                        |this, _, cx| {
                            let cur = this
                                .settings
                                .voice
                                .dictation
                                .language
                                .as_deref()
                                .unwrap_or("auto");
                            let next_idx = DICTATION_LANGUAGES
                                .iter()
                                .position(|(code, _)| *code == cur)
                                .map(|ix| (ix + 1) % DICTATION_LANGUAGES.len())
                                .unwrap_or(0);
                            let next_code = DICTATION_LANGUAGES[next_idx].0;
                            let next_val = if next_code == "auto" {
                                None
                            } else {
                                Some(next_code.to_string())
                            };
                            this.settings.voice.dictation.language = next_val.clone();
                            this.dispatch_settings_patch(json!({
                                "voice": { "dictation": { "language": next_val } }
                            }));
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_action_button(
                        "settings-voice-local-model-cycle",
                        lang_format!(lang, "로컬 모델: {}", "Local model: {}", voice.dictation.local.model),
                        false,
                        palette,
                        |this, _, cx| {
                            let cur = this.settings.voice.dictation.local.model.as_str();
                            let next_idx = WHISPER_MODELS
                                .iter()
                                .position(|m| *m == cur)
                                .map(|ix| (ix + 1) % WHISPER_MODELS.len())
                                .unwrap_or(0);
                            let next_model = WHISPER_MODELS[next_idx].to_string();
                            this.settings.voice.dictation.local.model = next_model.clone();
                            this.dispatch_settings_patch(json!({
                                "voice": { "dictation": { "local": { "model": next_model } } }
                            }));
                            cx.notify();
                        },
                        cx,
                    )),
            ))
            .child(Self::render_setting_row(
                palette,
                lang.text("응답 읽어주기 (Read Aloud · 웹 전용)", "Read responses aloud (web only)"),
                Some(lang.text("Mac 앱은 음성 읽어주기를 지원하지 않습니다. 아래 설정은 웹 콘솔·서버에만 저장됩니다.", "The Mac app doesn't support reading aloud. The settings below are only saved for the web console and server.").to_string()),
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S1_5U))
                    .child(Self::render_toggle_button(
                        "settings-voice-ra-enabled",
                        voice.read_aloud.enabled,
                        lang.text("읽어주기 켜짐", "Read aloud on"),
                        lang.text("읽어주기 꺼짐", "Read aloud off"),
                        palette,
                        |this, _, cx| {
                            let next = !this.settings.voice.read_aloud.enabled;
                            this.settings.voice.read_aloud.enabled = next;
                            this.dispatch_settings_patch(json!({
                                "voice": { "readAloud": { "enabled": next } }
                            }));
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_pill_button(
                        "settings-voice-ra-summary",
                        lang.text("요약 읽기", "Read summary"),
                        voice.read_aloud.content == "summary",
                        palette,
                        |this, _, cx| {
                            this.settings.voice.read_aloud.content = "summary".to_string();
                            this.dispatch_settings_patch(json!({
                                "voice": { "readAloud": { "content": "summary" } }
                            }));
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_pill_button(
                        "settings-voice-ra-full",
                        lang.text("전체 읽기", "Read everything"),
                        voice.read_aloud.content == "full",
                        palette,
                        |this, _, cx| {
                            this.settings.voice.read_aloud.content = "full".to_string();
                            this.dispatch_settings_patch(json!({
                                "voice": { "readAloud": { "content": "full" } }
                            }));
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_toggle_button(
                        "settings-voice-ra-speaker",
                        voice.read_aloud.announce_speaker,
                        lang.text("화자 안내 켜짐", "Speaker cue on"),
                        lang.text("화자 안내 꺼짐", "Speaker cue off"),
                        palette,
                        |this, _, cx| {
                            let next = !this.settings.voice.read_aloud.announce_speaker;
                            this.settings.voice.read_aloud.announce_speaker = next;
                            this.dispatch_settings_patch(json!({
                                "voice": { "readAloud": { "announceSpeaker": next } }
                            }));
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_toggle_button(
                        "settings-voice-ra-unfocused",
                        voice.read_aloud.only_when_unfocused,
                        lang.text("비활성 시만", "Only when inactive"),
                        lang.text("항상 읽기", "Always read"),
                        palette,
                        |this, _, cx| {
                            let next = !this.settings.voice.read_aloud.only_when_unfocused;
                            this.settings.voice.read_aloud.only_when_unfocused = next;
                            this.dispatch_settings_patch(json!({
                                "voice": { "readAloud": { "onlyWhenUnfocused": next } }
                            }));
                            cx.notify();
                        },
                        cx,
                    )),
            ));
        col = col.child(voice_card);

        col
    }

    fn render_updates_network_tab(
        &mut self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let mut col = render_section_stack();

        let pane_for_check = cx.entity().clone();
        let pane_for_notes = cx.entity().clone();
        let pane_for_guide = cx.entity().clone();
        let pane_for_defer = cx.entity().clone();
        let app_update_card = crate::app_updates::render_mac_app_update_card(
            &self.app_update,
            self.update_notes.as_ref(),
            palette,
            self.display_lang,
            self.app_update_layout_probe.clone(),
            crate::app_updates::MacUpdateCardCallbacks {
                on_check: Arc::new(move |app| {
                    pane_for_check.update(app, |this, cx| {
                        let _ = this.trigger_app_update_check(true, cx);
                    });
                }),
                on_toggle_notes: Arc::new(move |app| {
                    pane_for_notes.update(app, |this, cx| {
                        if this.app_update.toggle_notes_expanded() {
                            this.ensure_notes_fetched_for_available();
                        }
                        cx.notify();
                    });
                }),
                on_open_guide: Arc::new(move |app| {
                    pane_for_guide.update(app, |this, cx| {
                        if this.app_update.open_install_guide() {
                            this.ensure_notes_fetched_for_available();
                            cx.notify();
                        }
                    });
                }),
                on_toggle_defer: Arc::new(move |app| {
                    pane_for_defer.update(app, |this, cx| {
                        let _ = this.app_update.toggle_defer_notice();
                        this.notify_sidebar_update_notice();
                        cx.notify();
                    });
                }),
            },
        );
        let update_mode = self.displayed_update_mode();
        let app_update_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .line_height(px(type_scale::LH_BODY))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.brand_amber))
                    .child(lang.text("앱 업데이트", "App updates")),
            )
            .child(app_update_card)
            .child(Self::render_setting_row(
                palette,
                lang.text("업데이트 확인 방식", "Update check mode"),
                Some(Self::update_mode_help(update_mode, lang).to_string()),
                div()
                    .when(!self.can_select_update_mode(), |row| {
                        row.opacity(opacity::MUTED)
                    })
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S1U))
                    .child(Self::render_pill_button(
                        "settings-upd-mode-off",
                        Self::update_mode_label(UpdateMode::Off, lang),
                        update_mode == UpdateMode::Off,
                        palette,
                        |this, _, cx| {
                            let _ = this.select_update_mode(UpdateMode::Off, cx);
                        },
                        cx,
                    ))
                    .child(Self::render_pill_button(
                        "settings-upd-mode-notify",
                        Self::update_mode_label(UpdateMode::Notify, lang),
                        update_mode == UpdateMode::Notify,
                        palette,
                        |this, _, cx| {
                            let _ = this.select_update_mode(UpdateMode::Notify, cx);
                        },
                        cx,
                    ))
                    .child(Self::render_pill_button(
                        "settings-upd-mode-auto",
                        Self::update_mode_label(UpdateMode::Auto, lang),
                        update_mode == UpdateMode::Auto,
                        palette,
                        |this, _, cx| {
                            let _ = this.select_update_mode(UpdateMode::Auto, cx);
                        },
                        cx,
                    )),
            ));
        col = col.child(app_update_section);

        let mut cli_updates_entry = Self::render_section_card(
            palette,
            lang.text("개발 도구 CLI 업데이트", "Developer tool CLI updates"),
            Some(lang.text("나라 앱 업데이트와 별도로 표시합니다. 설치와 재시작 영향은 도구별 화면에서 확인한 뒤 실행합니다.", "Shown separately from Nara app updates. Review install and restart impact on the tool screen before running.")),
        );
        if !self.server_connected {
            cli_updates_entry = cli_updates_entry.child(
                div()
                    .id("settings-updates-cli-offline")
                    .w_full()
                    .min_w_0()
                    .py(px(space::S1U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.needs))
                    .child(lang.text(
                        "서버 연결이 끊겨 CLI 새 버전을 확인할 수 없어요. 연결된 뒤 다시 확인해 주세요.",
                        "Disconnected from the server, so CLI updates can't be checked right now. Check again after reconnecting.",
                    )),
            );
        } else if let Some(summary) = self
            .updates
            .as_ref()
            .map(|u| u.cli_update_summary.as_slice())
            .filter(|items| !items.is_empty())
        {
            let pane_for_defer = cx.entity().clone();
            let toggle_cb = Arc::new(
                move |provider_key: String, version: String, app: &mut gpui::App| {
                    pane_for_defer.update(app, |this, cx| {
                        if this
                            .deferred_cli_versions
                            .get(&provider_key)
                            .map(String::as_str)
                            == Some(version.as_str())
                        {
                            this.deferred_cli_versions.remove(&provider_key);
                        } else {
                            this.deferred_cli_versions.insert(provider_key, version);
                        }
                        this.notify_sidebar_update_notice();
                        cx.notify();
                    });
                },
            );
            for row in crate::app_updates::render_cli_summary_rows(
                summary,
                &self.deferred_cli_versions,
                toggle_cb,
                palette,
                lang,
            ) {
                cli_updates_entry = cli_updates_entry.child(row);
            }
        } else {
            cli_updates_entry = cli_updates_entry.child(
                div()
                    .py(px(space::S1U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "캐시된 CLI 버전 정보가 아직 없습니다. 도구별 화면에서 확인하세요.",
                        "No cached CLI version info yet. Check on the tools screen.",
                    )),
            );
        }
        let cli_updates_entry = cli_updates_entry.child(Self::render_setting_row(
            palette,
            lang.text("도구별 CLI 업데이트", "CLI updates by tool"),
            Some(
                lang.text(
                    "설정 → 프로바이더와 계정 → CLI 업데이트 화면으로 바로 이동합니다.",
                    "Go straight to Settings → Providers & Accounts → CLI updates.",
                )
                .to_string(),
            ),
            Self::render_action_button(
                "settings-updates-open-cli-updates",
                lang.text("도구별 버전 보기", "View tool versions"),
                false,
                palette,
                |this, _, cx| {
                    this.active_tab = SettingsTab::Models;
                    (this.callbacks.on_open_cli_updates)();
                    cx.notify();
                },
                cx,
            ),
        ));
        col = col.child(cli_updates_entry);

        let current_ver = if self.server_connected && !self.server_switched_unverified {
            self.updates
                .as_ref()
                .and_then(|u| u.effective_current_version())
                .map(ToOwned::to_owned)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    let trimmed = self.server_version.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_string())
                })
        } else {
            None
        };
        let current_ver_label = match current_ver.as_deref() {
            Some(ver) => lang_format!(
                lang,
                "현재 서버 버전 v{ver}",
                "Current server version v{ver}"
            ),
            None => lang
                .text(
                    "현재 서버 버전 확인 불가",
                    "Current server version unavailable",
                )
                .to_string(),
        };
        let avail = self
            .updates
            .as_ref()
            .is_some_and(UpdateStatusResponse::is_update_available);
        let can_rollback = self
            .updates
            .as_ref()
            .and_then(|u| u.can_rollback)
            .unwrap_or(false);
        let can_restart = self
            .updates
            .as_ref()
            .and_then(|u| u.can_restart)
            .unwrap_or(false);

        let self_update_avail = self.is_capability_available(CapabilityId::AppSelfUpdate);
        let self_update_reason = self.capability_unavailable_text(CapabilityId::AppSelfUpdate);
        let upd_mode_label = Self::update_mode_label(update_mode, lang);
        let upd_source_label = match self.updates.as_ref().and_then(|u| u.source.as_deref()) {
            Some("desktop") => lang.text("데스크톱 앱", "Desktop app"),
            Some("packaged") => lang.text("패키지", "Package"),
            _ => lang.text("소스 빌드", "Source build"),
        };
        let upd_desc = if let Some(status) = self.updates.as_ref()
            && crate::app_updates::is_unconfigured_update_feed(status)
        {
            lang_format!(
                lang,
                "모드: {upd_mode_label} · 출처: {upd_source_label} · {}",
                "Mode: {upd_mode_label} · Source: {upd_source_label} · {}",
                crate::app_updates::unconfigured_update_feed_notice(self.display_lang)
            )
        } else if let Some(err) = self
            .updates
            .as_ref()
            .and_then(|u| u.error.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            lang_format!(
                lang,
                "모드: {upd_mode_label} · 출처: {upd_source_label} · 확인 안내: {err}",
                "Mode: {upd_mode_label} · Source: {upd_source_label} · Check note: {err}"
            )
        } else if avail {
            lang_format!(
                lang,
                "새 버전({})이 있습니다. (모드: {upd_mode_label} · 출처: {upd_source_label})",
                "A new version ({}) is available. (Mode: {upd_mode_label} · Source: {upd_source_label})",
                self.updates
                    .as_ref()
                    .and_then(|u| u.latest.as_deref())
                    .unwrap_or(lang.text("최신", "latest"))
            )
        } else if let Some(checked_at) = self
            .updates
            .as_ref()
            .and_then(|u| u.checked_at.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            lang_format!(
                lang,
                "모드: {upd_mode_label} · 출처: {upd_source_label} · 마지막 확인: {checked_at}",
                "Mode: {upd_mode_label} · Source: {upd_source_label} · Last checked: {checked_at}"
            )
        } else {
            lang_format!(
                lang,
                "모드: {upd_mode_label} · 출처: {upd_source_label} · 확인 기록 없음",
                "Mode: {upd_mode_label} · Source: {upd_source_label} · Never checked"
            )
        };

        let mut upd_card = Self::render_section_card(
            palette,
            lang.text("Nara 업데이트 · 정보", "Nara updates and info"),
            Some(lang.text(
                "실행 중인 서버 버전과 릴리스 노트를 확인합니다.",
                "Check the running server version and release notes.",
            )),
        );
        upd_card = upd_card.child(Self::render_setting_row(
            palette,
            current_ver_label,
            Some(upd_desc),
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U))
                .child(Self::render_action_button(
                    "settings-upd-check",
                    lang.text("업데이트 확인", "Check for updates"),
                    false,
                    palette,
                    |this, _, cx| {
                        let _ = this.trigger_app_update_check(true, cx);
                    },
                    cx,
                ))
                .child(Self::render_action_button(
                    "settings-upd-notes",
                    lang.text("릴리스 노트", "Release notes"),
                    false,
                    palette,
                    |this, _, _| (this.callbacks.on_fetch_update_notes)(None),
                    cx,
                ))
                .when(self_update_avail, |d| {
                    d.when(avail, |d| {
                        d.child(Self::render_action_button(
                            "settings-upd-install",
                            lang.text("지금 업데이트", "Update now"),
                            true,
                            palette,
                            |this, _, cx| {
                                if let Some((client, _)) = this.backend_client_and_runtime() {
                                    let lang = this.display_lang;
this.spawn_update_action(cx, async move {
                                        match client.install_update(None, None).await {
                                            Ok(_) => (
                                                client.get_updates(false).await.ok(),
                                                Ok(lang.text("업데이트 설치를 요청했습니다.", "Requested the update install.").to_string()),
                                            ),
                                            Err(err) => (None, Err(err.to_string())),
                                        }
                                    });
                                } else if this.client_slot.is_none() {
                                    (this.callbacks.on_install_update)();
                                }
                            },
                            cx,
                        ))
                    })
                    .when(can_restart, |d| {
                        d.child(Self::render_action_button(
                            "settings-upd-restart",
                            lang.text("재시작", "Restart"),
                            false,
                            palette,
                            |this, _, cx| {
                                if let Some((client, _)) = this.backend_client_and_runtime() {
                                    let lang = this.display_lang;
this.spawn_update_action(cx, async move {
                                        let res = client
                                            .restart_for_update()
                                            .await
                                            .map(|_| lang.text("업데이트 재시작을 요청했습니다.", "Requested a restart for the update.").to_string())
                                            .map_err(|e| e.to_string());
                                        (None, res)
                                    });
                                } else if this.client_slot.is_none() {
                                    (this.callbacks.on_restart_update)();
                                }
                            },
                            cx,
                        ))
                    })
                    .when(can_rollback, |d| {
                        d.child(Self::render_action_button(
                            "settings-upd-rollback",
                            lang.text("이전 버전 롤백", "Roll back to previous version"),
                            false,
                            palette,
                            |this, _, cx| {
                                if let Some((client, _)) = this.backend_client_and_runtime() {
                                    let lang = this.display_lang;
this.spawn_update_action(cx, async move {
                                        match client.rollback_update().await {
                                            Ok(_) => (
                                                client.get_updates(false).await.ok(),
                                                Ok(lang.text("이전 버전으로 롤백을 요청했습니다.", "Requested a rollback to the previous version.")
                                                    .to_string()),
                                            ),
                                            Err(err) => (None, Err(err.to_string())),
                                        }
                                    });
                                } else if this.client_slot.is_none() {
                                    (this.callbacks.on_rollback_update)();
                                }
                            },
                            cx,
                        ))
                    })
                })
                .when(!self_update_avail, |d| {
                    d.child(status_pill(
                        palette,
                        "○",
                        lang_format!(lang, "자체 업데이트 {self_update_reason}", "Self-update: {self_update_reason}"),
                        StatusTone::Idle,
                    ))
                }),
        ));
        if !self_update_avail
            && let Some(cmd) = self
                .updates
                .as_ref()
                .and_then(|u| u.command.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            upd_card = upd_card.child(
                div()
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .font_family(MONO_FONT_FAMILY)
                    .text_color(rgb(palette.fg3))
                    .child(lang_format!(
                        lang,
                        "수동 업데이트 명령: {cmd}",
                        "Manual update command: {cmd}"
                    )),
            );
        }
        if let Some(notes) = &self.update_notes {
            let summary = notes
                .body
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.chars().take(240).collect::<String>())
                .unwrap_or_else(|| {
                    if notes.notes.is_empty() {
                        lang.text(
                            "표시할 릴리스 노트가 없습니다.",
                            "No release notes to show.",
                        )
                        .to_string()
                    } else {
                        lang_format!(
                            lang,
                            "{}개의 릴리스 항목",
                            "{} release entries",
                            notes.notes.len()
                        )
                    }
                });
            upd_card = upd_card.child(
                div()
                    .w_full()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg2))
                    .child(summary),
            );
        }
        col = col.child(upd_card);

        let net_enabled = self.network_status.as_ref().is_some_and(|n| n.enabled);
        let net_port = self.network_status.as_ref().map(|n| n.port).unwrap_or(0);
        let has_pw = self.network_status.as_ref().is_some_and(|n| n.has_password);

        let mut net_card = Self::render_section_card(
            palette,
            lang.text(
                "원격 접속 네트워크 · 비밀번호",
                "Remote access network and password",
            ),
            Some(lang.text(
                "원격 접속 허용 여부와 접속 비밀번호를 관리합니다.",
                "Manage whether remote access is allowed and its password.",
            )),
        );
        let remote_encrypted_avail =
            desk_protocol::is_remote_encrypted_available(self.capabilities.as_ref());
        let remote_encrypted_hint = if remote_encrypted_avail {
            lang.text(
                "서버 기능 표지(remote.encrypted)가 활성화되어 종단 간 암호화 중계(인바운드 포트 0개)를 사용할 수 있습니다.",
                "Server capability remote.encrypted is available for zero-inbound E2EE relay.",
            )
            .to_string()
        } else {
            let reason_label = self
                .capabilities
                .as_ref()
                .and_then(|c| c.items.get(desk_protocol::REMOTE_ENCRYPTED_CAPABILITY_ID))
                .and_then(|state| match state {
                    CapabilityState::Unavailable { reason } => {
                        Some(capability_reason(*reason, lang))
                    }
                    CapabilityState::Available => None,
                })
                .unwrap_or_else(|| lang.text("미개방", "Unavailable"));
            lang_format!(
                lang,
                "서버 기능 표지(remote.encrypted) 상태: {reason_label}. 서버에서 활성화될 때까지 암호화 원격 페어링이 잠깁니다.",
                "Server capability remote.encrypted: {reason_label}. Encrypted remote pairing stays locked until enabled."
            )
        };
        net_card = net_card
            .child(Self::render_setting_row(
                palette,
                lang.text("원격 암호화 중계 (E2EE)", "Encrypted remote relay (E2EE)"),
                Some(remote_encrypted_hint),
                div()
                    .id("settings-remote-encrypted-capability")
                    .child(status_pill(
                        palette,
                        if remote_encrypted_avail { "✓" } else { "○" },
                        if remote_encrypted_avail {
                            lang.text("사용 가능", "Available")
                        } else {
                            lang.text("잠김", "Locked")
                        },
                        if remote_encrypted_avail {
                            StatusTone::Done
                        } else {
                            StatusTone::Idle
                        },
                    )),
            ))
            .child(Self::render_setting_row(
                palette,
                lang.text("원격 HTTP 접속 허용", "Allow remote HTTP access"),
                Some(if net_port > 0 {
                    lang_format!(lang, "수신 포트: {net_port}", "Listening port: {net_port}")
                } else {
                    lang.text(
                        "로컬 서버 기본 포트 사용",
                        "Uses the local server's default port",
                    )
                    .to_string()
                }),
                Self::render_toggle_button(
                    "settings-net-enabled",
                    net_enabled,
                    lang.text("켜짐", "On"),
                    lang.text("꺼짐", "Off"),
                    palette,
                    move |this, _, _| {
                        (this.callbacks.on_update_network)(NetworkPutRequest {
                            enabled: Some(!net_enabled),
                            ..Default::default()
                        });
                    },
                    cx,
                ),
            ))
            .child(Self::render_setting_row(
                palette,
                lang.text("접속 비밀번호 상태", "Access password"),
                Some(
                    lang.text(
                        "최소 8자 이상이며, 변경 시 원격 기기 세션이 재인증됩니다.",
                        "At least 8 characters. Changing it makes remote devices sign in again.",
                    )
                    .to_string(),
                ),
                if has_pw {
                    status_pill(palette, "●", lang.text("설정됨", "Set"), StatusTone::Done)
                } else {
                    status_pill(
                        palette,
                        "○",
                        lang.text("미설정", "Not set"),
                        StatusTone::Idle,
                    )
                },
            ))
            .child(
                render_wrap_row()
                    .child(div().flex_1().min_w(px(dim::legacy::D220)).child(
                        self.render_input_box(
                            SettingsInputSpec {
                                id: "settings-network-password-input",
                                field: SettingsTextField::NetworkPassword,
                                placeholder: lang.text(
                                    "새 비밀번호 (8자 이상)",
                                    "New password (at least 8 characters)",
                                ),
                                masked: true,
                            },
                            palette,
                            is_focused,
                            caret_visible,
                            cx,
                        ),
                    ))
                    .child(Self::render_action_button(
                        "settings-network-password-save",
                        if has_pw {
                            lang.text("비밀번호 변경", "Change password")
                        } else {
                            lang.text("비밀번호 설정", "Set password")
                        },
                        true,
                        palette,
                        |this, _, cx| this.submit_network_password(cx),
                        cx,
                    )),
            );
        col = col.child(net_card);
        col = col.child(self.render_connected_devices_card(palette, cx));

        col
    }

    pub fn effective_connected_devices(&self) -> Vec<RemoteDevice> {
        if !self.connected_devices.is_empty() {
            return self.connected_devices.clone();
        }
        self.network_status
            .as_ref()
            .map(|status| {
                status
                    .devices
                    .iter()
                    .filter_map(|raw| serde_json::from_value::<RemoteDevice>(raw.clone()).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn render_connected_devices_card(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let devices = self.effective_connected_devices();
        let count = devices.len();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let mut card = Self::render_section_card(
            palette,
            lang.text("연결된 기기 · 권한 범위", "Connected devices and permissions"),
            Some(lang.text("모바일이나 원격에서 연결된 기기와 허용된 권한 범위를 확인하고 해제합니다.", "Check devices connected by phone or remotely and what they are allowed to do, or disconnect them.")),
        );

        let mut toolbar = render_wrap_row_between_clamped().child(status_pill(
            palette,
            if count > 0 { "●" } else { "○" },
            SharedString::from(lang_format!(
                lang,
                "연결 기기 {count}대",
                "{count} connected devices"
            )),
            if count > 0 {
                StatusTone::Done
            } else {
                StatusTone::Idle
            },
        ));

        let is_remote = settings_privacy::is_remote_client_connection(self.client_slot.as_ref());
        let mut actions = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(Self::render_action_button(
                "settings-net-devices-refresh",
                lang.text("새로고침", "Refresh"),
                false,
                palette,
                |this, _, _| (this.callbacks.on_refresh_network_devices)(),
                cx,
            ));

        if count > 0 && !is_remote {
            actions = actions.child(
                div()
                    .id("settings-net-devices-revoke-all")
                    .flex_shrink_0()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(danger_fg)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, _| {
                        (this.callbacks.on_revoke_all_network_devices)();
                    }))
                    .child(lang.text("모두 해제", "Disconnect all")),
            );
        }
        toolbar = toolbar.child(actions);
        card = card.child(toolbar);

        if devices.is_empty() {
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S3U))
                    .py(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T11_5))
                    .line_height(px(type_scale::legacy::LH_17_5))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("연결된 원격 기기가 없습니다. 모바일 연결 화면에서 QR로 기기를 연결할 수 있습니다.", "No remote devices connected. You can connect one with a QR code on the mobile connection screen.")),
            );
            return card;
        }

        let mut list = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U));
        for (ix, device) in devices.iter().enumerate() {
            let display_name = format_remote_device_name(&device.label, lang);
            let scope_summary = device_scope_summary(device.scope.as_deref(), lang);
            let host_meta = device
                .address
                .as_deref()
                .or(device.bound_host.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let subtitle = match host_meta {
                Some(host) => format!("{scope_summary} · {host}"),
                None => scope_summary.to_string(),
            };
            let revoke_id = device.id.clone();

            let row = div()
                .id(("settings-connected-device", ix))
                .w_full()
                .min_w_0()
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D180))
                        .max_w_full()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            render_wrap_row_tight_clamped()
                                .child(
                                    div()
                                        .min_w(px(dim::legacy::D120))
                                        .max_w_full()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(display_name),
                                )
                                .child(render_device_scope_pill(
                                    palette,
                                    device.scope.as_deref(),
                                    lang,
                                ))
                                .when(device.current, |r| {
                                    r.child(status_pill(
                                        palette,
                                        "●",
                                        lang.text("현재 기기", "This device"),
                                        StatusTone::Done,
                                    ))
                                })
                                .when(device.biometric_key_registered, |r| {
                                    r.child(status_pill(
                                        palette,
                                        "✓",
                                        lang.text("생체인증", "Biometrics"),
                                        StatusTone::Done,
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::legacy::LH_16_5))
                                .text_color(rgb(palette.fg3))
                                .child(subtitle),
                        ),
                )
                .when(!is_remote, |row| {
                    row.child(
                        div()
                            .id(("settings-revoke-device", ix))
                            .flex_shrink_0()
                            .px(px(space::S2_5U))
                            .py(px(space::legacy::PX5))
                            .rounded(px(radius::MD))
                            .bg(danger_bg)
                            .border_1()
                            .border_color(danger_border)
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(danger_fg)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, _| {
                                (this.callbacks.on_revoke_network_device)(revoke_id.clone());
                            }))
                            .child(lang.text("연결 해제", "Disconnect")),
                    )
                });
            list = list.child(row);
        }
        card.child(list)
    }

    fn render_shortcuts_tab(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let mut col = render_section_stack();

        let header_card = div()
            .w_full()
            .min_w_0()
            .p(px(space::S3U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.surface_card))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .shadow(palette.lift_1())
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .child(
                render_fill_column_wide()
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang_format!(
                                lang,
                                "현재 운영체제: {ACTIVE_OS_SHORTCUT_LABEL}",
                                "Current operating system: {ACTIVE_OS_SHORTCUT_LABEL}"
                            )),
                    )
                    .when(self.shortcuts_preview_mac != IS_MACOS, |d| {
                        d.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(lang.text(
                                    "다른 운영체제 표기법을 미리 보고 있습니다.",
                                    "Previewing another operating system's notation.",
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1U))
                    .child(Self::render_pill_button(
                        "settings-shortcuts-os-mac",
                        "macOS",
                        self.shortcuts_preview_mac,
                        palette,
                        |this, _, cx| {
                            this.shortcuts_preview_mac = true;
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_pill_button(
                        "settings-shortcuts-os-other",
                        "Windows · Linux",
                        !self.shortcuts_preview_mac,
                        palette,
                        |this, _, cx| {
                            this.shortcuts_preview_mac = false;
                            cx.notify();
                        },
                        cx,
                    )),
            );
        col = col.child(header_card);

        let mut grid = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S3U));
        for group in ShortcutGroup::ALL {
            let mut group_card = div()
                .flex_1()
                .min_w(px(dim::legacy::D260))
                .p(px(space::S3_5U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow(palette.lift_1())
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child(group.title_ko(lang)),
                );
            for entry in SHORTCUT_ENTRIES.iter().filter(|e| e.group == group) {
                let formatted = if entry.binding_keystroke.is_none() {
                    entry.key.to_string()
                } else {
                    format_shortcut_for_os(self.shortcuts_preview_mac, entry.mods, entry.key)
                };
                group_card = group_card.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(space::S2U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_sunk))
                        .border_1()
                        .border_color(rgba(palette.border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2_5U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.text_secondary))
                                .child(lang.text(entry.label_ko, entry.label_en)),
                        )
                        .child(kbd_chip(palette, formatted)),
                );
            }
            grid = grid.child(group_card);
        }
        col = col.child(grid);

        col
    }

    fn render_code_review_tab(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let callbacks = CodeReviewCallbacks {
            on_load_status: self.callbacks.on_load_code_review_status.clone(),
            on_save_policy: self.callbacks.on_save_code_review_policy.clone(),
            on_set_floor: self.callbacks.on_set_code_review_floor.clone(),
            on_open_accounts: self.callbacks.on_open_provider_accounts.clone(),
        };
        let element = render_code_review_settings(
            CodeReviewRenderInputs {
                state: &self.code_review,
                projects: &self.projects,
                af_state: self.af_state.as_ref(),
                capabilities: self.capabilities.as_ref(),
                palette,
            },
            callbacks,
            cx,
            |this| &mut this.code_review,
            |this| this.capabilities.clone(),
        );
        render_section_stack()
            .child(self.probe_children("code-review-tab", div().w_full().min_w_0().child(element)))
    }

    pub fn render_pane_content(
        &mut self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let lang = self.display_lang;
        let mut tabs_bar = div()
            .w_full()
            .min_w_0()
            .p(px(space::S1_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border(px(border::HAIRLINE))
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for tab in SettingsTab::ALL {
            if tab == SettingsTab::CodeReview
                && !self.is_capability_available(CapabilityId::AfParallelReview)
                && self.active_tab != SettingsTab::CodeReview
            {
                continue;
            }
            let active = self.active_tab == tab;
            let show_updates_dot = tab == SettingsTab::UpdatesNetwork
                && !active
                && self.current_sidebar_update_notice().is_some();
            let pill = Self::render_pill_button(
                format!("settings-tab-{tab:?}"),
                tab.label(self.display_lang),
                active,
                palette,
                move |this, _, cx| {
                    this.active_tab = tab;
                    this.active_field = None;
                    this.app_update.close_install_guide();
                    this.refresh_active_tab_data(cx);
                    cx.notify();
                },
                cx,
            );
            tabs_bar = if show_updates_dot {
                tabs_bar.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .child(pill)
                        .child(crate::app_updates::render_update_notice_dot(
                            "settings-tab-updates-dot",
                            palette,
                        )),
                )
            } else {
                tabs_bar.child(pill)
            };
        }

        let notice_banner = self.notice.as_ref().map(|(msg, is_err)| {
            let (fg, bg, border) = if *is_err {
                danger_pill_colors(palette)
            } else {
                (
                    rgb(palette.done),
                    palette.tint_bg(palette.done),
                    palette.tint_border(palette.done),
                )
            };
            div()
                .w_full()
                .min_w_0()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(bg)
                .border(px(border::HAIRLINE))
                .border_color(border)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(fg)
                .child(msg.clone())
        });

        let body = match self.active_tab {
            SettingsTab::General => self.render_general_tab(palette, is_focused, caret_visible, cx),
            SettingsTab::Models => self.render_models_tab(palette, is_focused, caret_visible, cx),
            SettingsTab::CodeReview => self.render_code_review_tab(palette, cx),
            SettingsTab::Environment => {
                self.render_environment_tab(palette, is_focused, caret_visible, cx)
            }
            SettingsTab::Media => self.render_media_tab(palette, cx),
            SettingsTab::UpdatesNetwork => {
                self.render_updates_network_tab(palette, is_focused, caret_visible, cx)
            }
            SettingsTab::Shortcuts => self.render_shortcuts_tab(palette, cx),
            SettingsTab::About => self.render_about_tab(palette, is_focused, caret_visible, cx),
        };

        let inline_guide = if self.render_inline_guide_modal && self.app_update.guide_open {
            self.app_update.available_version().map(|target| {
                let official_url = crate::app_updates::validated_official_release_url(
                    self.update_notes.as_ref(),
                    &target,
                );
                let pane_for_close = cx.entity().clone();
                crate::app_updates::render_mac_manual_install_guide_modal(
                    &target,
                    official_url.as_deref(),
                    palette,
                    self.app_update_layout_probe.clone(),
                    Arc::new(move |app| {
                        pane_for_close.update(app, |this, cx| {
                            this.close_app_update_guide(cx);
                        });
                    }),
                    lang,
                )
            })
        } else {
            None
        };

        div()
            .id("settings-pane-root")
            .relative()
            .key_context("SettingsPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .max_w(px(crate::theme::thread_layout::READING_MAX_WIDTH_PX))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .when(!self.grouped_navigation, |root| {
                root.child(self.probe_children("settings-tabs", tabs_bar))
            })
            .when_some(notice_banner, |d, b| d.child(b))
            .child(self.probe_children("settings-body", body))
            .children(inline_guide)
    }
}

impl EntityInputHandler for SettingsPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.active_composer_mut()?
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let buf = self.active_composer()?;
        Some(UTF16Selection {
            range: buf.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.active_composer()?.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(buf) = self.active_composer_mut() {
            buf.unmark_text();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], "");
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_text_in_range(range_utf16, &single);
            self.personal.draft_edited();
            self.notice = None;
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], "");
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_and_mark_text_in_range(range_utf16, &single, new_selected_range_utf16);
            self.personal.draft_edited();
            self.notice = None;
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let field = self.active_field?;
        let bounds = self.field_bounds.get(&field).copied()?;
        let caret_x = self
            .field_caret_x
            .get(&field)
            .copied()
            .unwrap_or_else(|| bounds.left() + px(space::S2_5U));
        Some(Bounds::new(
            Point::new(caret_x, bounds.top() + px(space::S1_5U)),
            size(px(space::S0_5U), px(space::legacy::PX18)),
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

struct SettingsTextInputHook {
    pane: Entity<SettingsPane>,
    field: SettingsTextField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    masked: bool,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    pane_focused: bool,
}

impl IntoElement for SettingsTextInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

const SETTINGS_FIELD_INPUT_STYLE: SingleLineInputStyle = SingleLineInputStyle {
    height: component_size::CONTROL_MD,
    font_size: type_scale::UI,
    line_height: type_scale::LH_UI,
    pad_x: space::S2_5U,
    pad_y: space::S2U,
    caret_height: space::S4U,
};

impl gpui::Element for SettingsTextInputHook {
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
            request_single_line_input_layout(SETTINGS_FIELD_INPUT_STYLE.height, window, cx),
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
            SETTINGS_FIELD_INPUT_STYLE,
            window,
        );
        let field = self.field;
        self.pane.update(cx, |pane, _| {
            pane.field_bounds.insert(field, bounds);
            pane.field_caret_x.insert(field, caret_x);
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
            let focus_handle = self.pane.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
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
                self.is_active && self.pane_focused,
                self.palette,
                SETTINGS_FIELD_INPUT_STYLE,
                window,
                cx,
            );
        }
    }
}

impl Render for SettingsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && self.active_field.is_some() && window.is_window_active(),
            cx,
        );
        let palette = ThemePalette::for_mode(self.theme_mode);
        self.render_pane_content(palette, is_focused, caret_visible, cx)
    }
}

/// Measured GPUI bounding box record for a rendered `SettingsPane` tab at a viewport size.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct SettingsLayoutMeasurement {
    pub lang: NaraDisplayLang,
    pub theme: ThemeMode,
    pub tab: SettingsTab,
    pub window_width: f32,
    pub window_height: f32,
    pub container_width: f32,
    pub outer_left: f32,
    pub outer_right: f32,
    pub root_left: f32,
    pub root_right: f32,
    pub root_width: f32,
    pub root_height: f32,
}

/// Runs real GPUI + CoreText + Taffy prepaint layout measurement across all tabs and viewports.
#[allow(dead_code)]
pub fn measure_settings_pane_layout_in_window(
    window: &mut Window,
    cx: &mut App,
) -> Result<Vec<SettingsLayoutMeasurement>, String> {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use desk_protocol::{ActiveImageEngine, ImageEngineInfo, ImageUsageSummary, SecretEntryStatus};
    use gpui::{AvailableSpace, point};

    let sample_providers = vec![
        ProviderInfo {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            capabilities: json!({ "reasoningEffort": true, "oneShot": true }),
            models: vec![
                json!({
                    "id": "opus",
                    "label": "Claude Opus 5.5",
                    "efforts": ["low", "medium", "high"],
                    "defaultEffort": "medium",
                    "isDefault": true
                }),
                json!({
                    "id": "sonnet",
                    "label": "Claude Sonnet",
                    "efforts": ["low", "medium", "high"],
                    "defaultEffort": "medium"
                }),
            ],
            dropped_models: None,
        },
        ProviderInfo {
            id: "codex".to_string(),
            display_name: "Codex".to_string(),
            capabilities: json!({ "reasoningEffort": true }),
            models: vec![json!({
                "id": "gpt-6.2",
                "label": "GPT-6.2",
                "efforts": ["low", "medium", "high"],
                "defaultEffort": "high",
                "isDefault": true
            })],
            dropped_models: None,
        },
    ];
    let sample_projects = vec![Project {
        id: "proj-1".to_string(),
        name: "AgentFlow Desk".to_string(),
        slug: "agentflow-desk".to_string(),
        path: "/tmp/agentflow-desk".to_string(),
        is_git_repo: true,
        project_mode: None,
        code_scope_globs: Vec::new(),
        default_branch: Some("main".to_string()),
        default_provider: Some("claude".to_string()),
        default_model: Some("opus".to_string()),
        default_effort: Some("medium".to_string()),
        default_accounts: Default::default(),
        autonomy: Some("auto".to_string()),
        autonomy_mode: "assisted".to_string(),
        factory_limits: None,
        pinned: true,
        sort_order: 0,
        kind: "github".to_string(),
        github: None,
        created_at: "2026-11-30T00:00:00Z".to_string(),
        updated_at: "2026-11-30T00:00:00Z".to_string(),
        archived_at: None,
        kill_switch: false,
    }];

    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let pane = cx.new(|cx| {
        let mut p = SettingsPane::new(cx, factory_stop.clone(), SettingsPaneCallbacks::default());
        p.sync_from_snapshot(
            &json!({
                "appearance": { "language": "ko" },
                "providers": { "httpEndpointHosts": ["api.example.com", "models.internal.example.org"] },
                "models": {
                    "hidden": { "claude": ["sonnet"] },
                    "custom": { "claude": [{ "id": "claude-custom-x", "label": "Custom X" }] }
                }
            }),
            &sample_providers,
            &sample_projects,
            Some(&AfState {
                state_root: Some("/tmp/af-state-root".to_string()),
                host_state_root: None,
                state_root_mismatch: Some(false),
                state_root_warning: None,
                projects: Vec::new(),
                cards: Vec::new(),
                runs: Vec::new(),
                requests: Vec::new(),
                hold: None,
                scope: None,
                recovery: None,
                presets: None,
                unregistered_scopes: Some(Vec::new()),
                attach: None,
            }),
            "0.9.1",
            cx,
        );
        p.secrets = SecretsListResponse {
            secrets: vec![SecretEntryStatus {
                key: "openai.apiKey".to_string(),
                configured: Some(true),
                set: None,
            }],
            ..Default::default()
        };
        p.image_engines = Some(ImageEnginesResponse {
            engines: vec![
                ImageEngineInfo {
                    id: "openai".to_string(),
                    label: "OpenAI Images".to_string(),
                    available: true,
                    reason: None,
                    default_model: Some("gpt-image-1".to_string()),
                },
                ImageEngineInfo {
                    id: "gemini".to_string(),
                    label: "Gemini".to_string(),
                    available: false,
                    reason: Some("API key required".to_string()),
                    default_model: Some("imagen-3".to_string()),
                },
            ],
            active: Some(ActiveImageEngine {
                engine: Some("openai".to_string()),
                reason: None,
            }),
            daily_cap: Some(50),
            usage: Some(ImageUsageSummary {
                total: 3,
                by_project: BTreeMap::new(),
            }),
        });
        p.updates = Some(UpdateStatusResponse {
            current_version: Some("0.9.1".to_string()),
            available: Some(true),
            latest: Some("0.9.2".to_string()),
            can_rollback: Some(true),
            ..Default::default()
        });
        p.github_connection = Some(GitHubConnectionResponse {
            connected: true,
            login: Some("octocat".to_string()),
            source: Some("cli".to_string()),
            ..Default::default()
        });
        p.computer_status = Some(ComputerStatusDto {
            platform: "macos".to_string(),
            helper_available: true,
            helper_path: Some(
                "/Applications/AgentFlow.app/Contents/Helpers/AgentFlowComputerUse.app".to_string(),
            ),
            accessibility_granted: true,
            screen_recording_granted: false,
            permissions_verified: Some(true),
            accessibility_state: PermissionProbeState::Granted,
            screen_recording_state: PermissionProbeState::Denied,
            session_locked: true,
            signing: None,
            active_sessions: Vec::new(),
            estop_active: false,
        });
        p.capabilities = Some(Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::AfParallelReview.id().to_string(),
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::VoiceSpeech.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: desk_protocol::CapabilityUnavailableReason::NotBuilt,
                    },
                ),
            ]),
            ..Default::default()
        });
        p.connected_devices = vec![RemoteDevice {
            id: "device-1".to_string(),
            scope: Some("mobile:readonly".to_string()),
            ..Default::default()
        }];
        let mut review_models = HashMap::new();
        review_models.insert(
            "claude".to_string(),
            vec![desk_protocol::AfReviewModelOption {
                id: "claude-opus-5-5".to_string(),
                label: Some("Opus 5.5".to_string()),
                efforts: vec!["medium".to_string(), "high".to_string()],
                default_effort: Some("high".to_string()),
            }],
        );
        let mut review_effort = HashMap::new();
        review_effort.insert("claude".to_string(), true);
        p.code_review.selected_project_id = "proj-1".to_string();
        p.code_review.apply_status_result(
            "proj-1",
            None,
            Ok(AfReviewStatusResponse {
                project_id: "proj-1".to_string(),
                supports_review_config: true,
                supports_policy_config: true,
                degraded_reason: None,
                kit_capabilities: vec!["afdesk/6".to_string(), "afdesk/9".to_string()],
                profile: Some("default".to_string()),
                backend: Some("sandbox".to_string()),
                floor: "cross_provider".to_string(),
                required: 2,
                usable_count: 2,
                legacy_max_slot_cap: Some(2),
                runner_max_parallel_cap: Some(3),
                max_parallel_cap: 3,
                recommended_max_parallel: 2,
                effective_max_parallel: Some(2),
                independent_provider_count: Some(2),
                min_rounds_cap: Some(1),
                max_rounds_cap: Some(3),
                drift: "none".to_string(),
                revision: Some("rev-1".to_string()),
                policy: Some(desk_protocol::ReviewPolicy {
                    revision: Some("rev-1".to_string()),
                    parallel: true,
                    max_rounds: 2,
                    slots: vec![desk_protocol::ReviewSlot {
                        id: "slot-1".to_string(),
                        primary: desk_protocol::ReviewCandidate {
                            provider: "claude".to_string(),
                            account_id: "acc-1".to_string(),
                            model: Some("claude-opus-5-5".to_string()),
                            effort: Some("high".to_string()),
                        },
                        backups: vec![desk_protocol::ReviewCandidate {
                            provider: "codex".to_string(),
                            account_id: "acc-2".to_string(),
                            model: None,
                            effort: None,
                        }],
                    }],
                }),
                has_extended_policy: true,
                policy_parse_error: None,
                stack_policies: Vec::new(),
                stack_conflict: false,
                declared: desk_protocol::AfReviewDeclaredConfig::default(),
                units: vec![
                    desk_protocol::AfReviewUnit {
                        provider: "claude".to_string(),
                        pinned: true,
                        version: Some("2.1".to_string()),
                        launcher: Some("claude".to_string()),
                        credential: "oauth".to_string(),
                        logged_in: Some(true),
                        login_expires_at: None,
                        disabled: false,
                        usable: true,
                        reason: None,
                        supports_effort: true,
                        account_count: 1,
                        account_labels: vec!["Work".to_string()],
                        account_ids: Some(vec!["acc-1".to_string()]),
                    },
                    desk_protocol::AfReviewUnit {
                        provider: "codex".to_string(),
                        pinned: true,
                        version: Some("0.160".to_string()),
                        launcher: Some("codex".to_string()),
                        credential: "oauth".to_string(),
                        logged_in: Some(true),
                        login_expires_at: None,
                        disabled: false,
                        usable: true,
                        reason: None,
                        supports_effort: true,
                        account_count: 1,
                        account_labels: vec!["Codex".to_string()],
                        account_ids: Some(vec!["acc-2".to_string()]),
                    },
                ],
                available_models: review_models,
                supports_effort: review_effort,
                checked_at: "2026-12-16T00:00:00Z".to_string(),
            }),
        );
        p
    });

    let viewports = [
        (900.0_f32, 640.0_f32),
        (1024.0, 700.0),
        (1120.0, 720.0),
        (1280.0, 800.0),
        (1440.0, 900.0),
    ];
    let looks = [
        (NaraDisplayLang::Ko, ThemeMode::Dark),
        (NaraDisplayLang::Ko, ThemeMode::Light),
        (NaraDisplayLang::En, ThemeMode::Dark),
        (NaraDisplayLang::En, ThemeMode::Light),
    ];
    let mut measurements =
        Vec::with_capacity(looks.len() * SettingsTab::ALL.len() * viewports.len());
    let bounds_overlap = |a: &Bounds<Pixels>, b: &Bounds<Pixels>| -> bool {
        let al = f32::from(a.left());
        let ar = f32::from(a.right());
        let at = f32::from(a.top());
        let ab = f32::from(a.bottom());
        let bl = f32::from(b.left());
        let br = f32::from(b.right());
        let bt = f32::from(b.top());
        let bb = f32::from(b.bottom());
        al < br - 0.5 && bl < ar - 0.5 && at < bb - 0.5 && bt < ab - 0.5
    };

    for (lang, mode) in looks {
        for tab in SettingsTab::ALL {
            let variants: &[(&str, &str)] = match tab {
                SettingsTab::General => &[("auto", "default"), ("auto", "custom")],
                SettingsTab::Environment => &[("auto", "default"), ("full", "default")],
                _ => &[("auto", "default")],
            };
            factory_stop.update(cx, |ctrl, _| ctrl.display_lang = lang);
            for &(autonomy_default, style_preset) in variants {
                pane.update(cx, |p, cx| {
                    p.apply_display_lang(lang);
                    p.theme_mode = mode;
                    p.active_tab = tab;
                    p.computer_feedback = Some((
                        lang.text(
                            "손쉬운 사용 설정 화면을 열었습니다.",
                            "Opened the Accessibility settings.",
                        )
                        .to_string(),
                        false,
                    ));
                    p.settings.autonomy.default = autonomy_default.to_string();
                    p.settings.response_style.preset = style_preset.to_string();
                    p.response_style_ui.custom_editor_open = style_preset == "custom";
                    if style_preset == "custom" {
                        p.settings.response_style.custom_text =
                            "핵심 결론을 먼저 말하고 근거를 짧게 정리해 주세요.".to_string();
                        p.sync_response_style_input_from_settings();
                    }
                    cx.notify();
                });

                for (win_w, win_h) in viewports {
                    let container_w = (win_w - 260.0).min(win_w);
                    let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> =
                        Rc::new(RefCell::new(None));
                    let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                        Rc::new(RefCell::new(Vec::new()));
                    let probe_slot: SettingsLayoutProbe = Rc::new(RefCell::new(Vec::new()));

                    let outer_capture = Rc::clone(&outer_slot);
                    let inner_capture = Rc::clone(&children_slot);

                    let content = pane.update(cx, |p, cx| {
                        p.layout_probe = Some(Rc::clone(&probe_slot));
                        p.render_pane_content(ThemePalette::for_mode(mode), true, true, cx)
                    });
                    let measured_content = div()
                        .w_full()
                        .max_w(px(crate::theme::settings_layout::CARD_MAX_WIDTH_PX))
                        .min_w_0()
                        .on_children_prepainted(move |children, _, _| {
                            inner_capture.borrow_mut().extend(children);
                        })
                        .child(content);
                    let mut root = div()
                        .w(px(container_w))
                        .px(px(space::S6U))
                        .py(px(space::S6U))
                        .flex()
                        .justify_center()
                        .on_children_prepainted(move |children, _, _| {
                            if let Some(first) = children.first().copied() {
                                *outer_capture.borrow_mut() = Some(first);
                            }
                        })
                        .child(measured_content)
                        .into_any_element();

                    let available = size(
                        AvailableSpace::Definite(px(container_w)),
                        AvailableSpace::Definite(px(win_h)),
                    );
                    #[cfg(feature = "gallery-observe")]
                    window.observe_begin();
                    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);
                    #[cfg(feature = "gallery-observe")]
                    {
                        let nodes = window.observe_take();
                        let korean: Vec<&str> = nodes
                            .iter()
                            .filter_map(|node| node.text.as_ref().map(|text| text.text.as_str()))
                            .filter(|text| {
                                *text != UiCopyKey::SettingsLanguageKo.en()
                                    && crate::ui_components::nara::has_hangul(text)
                            })
                            .collect();
                        if nodes.is_empty()
                            || (lang == NaraDisplayLang::En
                                && style_preset == "default"
                                && !korean.is_empty())
                        {
                            return Err(format!(
                                "English {tab:?} at {win_w}x{win_h}: nodes={} korean={korean:?}",
                                nodes.len()
                            ));
                        }
                    }
                    pane.update(cx, |p, _| {
                        p.layout_probe = None;
                    });

                    let root_bounds = outer_slot.borrow().ok_or_else(|| {
                        format!("missing root bounds for {tab:?} at {win_w}x{win_h}")
                    })?;
                    let inner_children = children_slot.borrow();
                    if inner_children.is_empty() {
                        return Err(format!(
                            "missing inner children for {tab:?} at {win_w}x{win_h}"
                        ));
                    }

                    let outer_left = 24.0_f32;
                    let outer_right = container_w - 24.0_f32;
                    let root_left = f32::from(root_bounds.left());
                    let root_right = f32::from(root_bounds.right());
                    let root_width = f32::from(root_bounds.size.width);
                    let root_height = f32::from(root_bounds.size.height);

                    if root_width <= 0.0 || root_height <= 0.0 {
                        return Err(format!(
                            "zero-size settings pane on {tab:?} at {win_w}x{win_h} ({lang:?}/{mode:?}): {root_width}x{root_height}"
                        ));
                    }
                    if root_left < outer_left - 0.5 || root_right > outer_right + 0.5 {
                        return Err(format!(
                            "horizontal overflow on {tab:?} at {win_w}x{win_h} ({lang:?}/{mode:?}): root=[{root_left}..{root_right}] outer=[{outer_left}..{outer_right}]"
                        ));
                    }
                    if let (Some(first_c), Some(last_c)) =
                        (inner_children.first(), inner_children.last())
                    {
                        let top_pad = f32::from(first_c.top()) - f32::from(root_bounds.top());
                        let bottom_pad =
                            f32::from(root_bounds.bottom()) - f32::from(last_c.bottom());
                        if (top_pad - bottom_pad).abs() > 1.5 {
                            return Err(format!(
                                "asymmetric vertical padding on {tab:?} ({autonomy_default}) at {win_w}x{win_h} ({lang:?}/{mode:?}): top={top_pad:.1} bottom={bottom_pad:.1}"
                            ));
                        }
                    }
                    for (c_ix, child_bounds) in inner_children.iter().enumerate() {
                        let c_left = f32::from(child_bounds.left());
                        let c_right = f32::from(child_bounds.right());
                        let c_w = f32::from(child_bounds.size.width);
                        let c_h = f32::from(child_bounds.size.height);
                        if c_w <= 0.0 || c_h <= 0.0 {
                            return Err(format!(
                                "zero-size child #{c_ix} on {tab:?} at {win_w}x{win_h} ({lang:?}/{mode:?}): {c_w}x{c_h}"
                            ));
                        }
                        if c_w < 28.0 && c_h > 44.0 {
                            return Err(format!(
                                "vertical crush child #{c_ix} on {tab:?} at {win_w}x{win_h} ({lang:?}/{mode:?}): {c_w:.1}x{c_h:.1}"
                            ));
                        }
                        if c_left < root_left - 0.5 || c_right > root_right + 0.5 {
                            return Err(format!(
                                "child #{c_ix} overflow on {tab:?} at {win_w}x{win_h} ({lang:?}/{mode:?}): child=[{c_left}..{c_right}] root=[{root_left}..{root_right}]"
                            ));
                        }
                    }

                    let probed = probe_slot.borrow();
                    if tab == SettingsTab::General {
                        for req in [
                            "response-style-card",
                            "response-style-pills",
                            "response-style-desc",
                            "computer-control-card",
                            "computer-control-rows",
                            "computer-control-actions",
                            "computer-control-feedback",
                        ] {
                            if !probed.iter().any(|(tag, _)| tag.starts_with(req)) {
                                return Err(format!(
                                    "missing probe tag '{req}' on General ({style_preset}) at {win_w}x{win_h} ({lang:?}/{mode:?})"
                                ));
                            }
                        }
                        if style_preset == "custom"
                            && !probed
                                .iter()
                                .any(|(tag, _)| tag.starts_with("response-style-custom-row"))
                        {
                            return Err(format!(
                                "missing probe tag 'response-style-custom-row' on General (custom) at {win_w}x{win_h} ({lang:?}/{mode:?})"
                            ));
                        }
                        let card_b = probed
                            .iter()
                            .find(|(tag, _)| tag == "response-style-card[0]")
                            .map(|(_, b)| *b)
                            .ok_or_else(|| {
                                format!(
                                    "missing response-style-card[0] on General ({style_preset}) at {win_w}x{win_h} ({lang:?}/{mode:?})"
                                )
                            })?;
                        let pills: Vec<Bounds<Pixels>> = probed
                            .iter()
                            .filter(|(tag, _)| tag.starts_with("response-style-pills["))
                            .map(|(_, b)| *b)
                            .collect();
                        if pills.len() != RESPONSE_STYLE_PRESETS.len() {
                            return Err(format!(
                                "expected {} response-style pills, got {} on General ({style_preset}) at {win_w}x{win_h} ({lang:?}/{mode:?})",
                                RESPONSE_STYLE_PRESETS.len(),
                                pills.len()
                            ));
                        }
                        let min_pill_w = match lang {
                            NaraDisplayLang::Ko => 52.0,
                            NaraDisplayLang::En => 36.0,
                        };
                        for (i, pill) in pills.iter().enumerate() {
                            let pw = f32::from(pill.size.width);
                            let ph = f32::from(pill.size.height);
                            if pw < min_pill_w || !(16.0..=36.0).contains(&ph) {
                                return Err(format!(
                                    "response-style pill #{i} wrapped or crushed ({pw:.1}x{ph:.1}) on General ({style_preset}) at {win_w}x{win_h} ({lang:?}/{mode:?})"
                                ));
                            }
                            if f32::from(pill.left()) < f32::from(card_b.left()) - 0.5
                                || f32::from(pill.right()) > f32::from(card_b.right()) + 0.5
                            {
                                return Err(format!(
                                    "response-style pill #{i} clipped outside card on General ({style_preset}) at {win_w}x{win_h} ({lang:?}/{mode:?})"
                                ));
                            }
                            for (j, other) in pills.iter().enumerate().take(i) {
                                if bounds_overlap(pill, other) {
                                    return Err(format!(
                                        "response-style pills #{j} and #{i} overlap on General ({style_preset}) at {win_w}x{win_h} ({lang:?}/{mode:?})"
                                    ));
                                }
                            }
                        }
                        let desc_b = probed
                            .iter()
                            .find(|(tag, _)| tag == "response-style-desc[0]")
                            .map(|(_, b)| *b)
                            .ok_or_else(|| {
                                format!(
                                    "missing response-style-desc[0] on General ({style_preset}) at {win_w}x{win_h} ({lang:?}/{mode:?})"
                                )
                            })?;
                        if f32::from(desc_b.size.width) < 200.0
                            || f32::from(desc_b.size.height) < 16.0
                            || f32::from(desc_b.left()) < f32::from(card_b.left()) - 0.5
                            || f32::from(desc_b.right()) > f32::from(card_b.right()) + 0.5
                        {
                            return Err(format!(
                                "response-style-desc invalid bounds {:?} inside card {:?} at {win_w}x{win_h} ({lang:?}/{mode:?})",
                                desc_b, card_b
                            ));
                        }
                        for (i, pill) in pills.iter().enumerate() {
                            if bounds_overlap(pill, &desc_b) {
                                return Err(format!(
                                    "response-style pill #{i} overlaps description on General ({style_preset}) at {win_w}x{win_h} ({lang:?}/{mode:?})"
                                ));
                            }
                        }
                        let pill_summary: Vec<String> = pills
                            .iter()
                            .map(|b| {
                                format!(
                                    "{:.1}x{:.1}",
                                    f32::from(b.size.width),
                                    f32::from(b.size.height)
                                )
                            })
                            .collect();
                        if style_preset == "custom" {
                            let custom_items: Vec<Bounds<Pixels>> = probed
                                .iter()
                                .filter(|(tag, _)| tag.starts_with("response-style-custom-row["))
                                .map(|(_, b)| *b)
                                .collect();
                            if custom_items.len() != 2 {
                                return Err(format!(
                                    "expected 2 items in response-style-custom-row, got {} at {win_w}x{win_h} ({lang:?}/{mode:?})",
                                    custom_items.len()
                                ));
                            }
                            let inp = custom_items[0];
                            let btn = custom_items[1];
                            let (iw, ih) = (f32::from(inp.size.width), f32::from(inp.size.height));
                            let (bw, bh) = (f32::from(btn.size.width), f32::from(btn.size.height));
                            if iw < 200.0
                                || !(28.0..=40.0).contains(&ih)
                                || bw < 54.0
                                || !(16.0..=38.0).contains(&bh)
                                || bounds_overlap(&inp, &btn)
                                || bounds_overlap(&desc_b, &inp)
                                || bounds_overlap(&desc_b, &btn)
                                || f32::from(inp.right()) > f32::from(card_b.right()) + 0.5
                                || f32::from(btn.right()) > f32::from(card_b.right()) + 0.5
                            {
                                return Err(format!(
                                    "response-style-custom-row invalid inp={iw:.1}x{ih:.1} btn={bw:.1}x{bh:.1} at {win_w}x{win_h} ({lang:?}/{mode:?})"
                                ));
                            }
                            let meta_items: Vec<Bounds<Pixels>> = probed
                                .iter()
                                .filter(|(tag, _)| tag.starts_with("response-style-custom-meta["))
                                .map(|(_, b)| *b)
                                .collect();
                            if meta_items.len() != 2
                                || bounds_overlap(&meta_items[0], &meta_items[1])
                                || bounds_overlap(&inp, &meta_items[0])
                                || bounds_overlap(&btn, &meta_items[1])
                                || !(12.0..=28.0).contains(&f32::from(meta_items[1].size.height))
                            {
                                return Err(format!(
                                    "response-style-custom-meta invalid {:?} at {win_w}x{win_h} ({lang:?}/{mode:?})",
                                    meta_items
                                ));
                            }
                            println!(
                                "response_style_layout {style_preset}/{lang:?}/{mode:?}@{win_w:.0}x{win_h:.0}: card={:.1}x{:.1} pills=[{}] desc={:.1}x{:.1} input={iw:.1}x{ih:.1} apply={bw:.1}x{bh:.1} counter={:.1}x{:.1}",
                                f32::from(card_b.size.width),
                                f32::from(card_b.size.height),
                                pill_summary.join(", "),
                                f32::from(desc_b.size.width),
                                f32::from(desc_b.size.height),
                                f32::from(meta_items[1].size.width),
                                f32::from(meta_items[1].size.height),
                            );
                        } else {
                            println!(
                                "response_style_layout {style_preset}/{lang:?}/{mode:?}@{win_w:.0}x{win_h:.0}: card={:.1}x{:.1} pills=[{}] desc={:.1}x{:.1}",
                                f32::from(card_b.size.width),
                                f32::from(card_b.size.height),
                                pill_summary.join(", "),
                                f32::from(desc_b.size.width),
                                f32::from(desc_b.size.height),
                            );
                        }
                    }
                    if tab == SettingsTab::Models {
                        let failover_toggle_count = probed
                            .iter()
                            .filter(|(tag, _)| tag.starts_with("account-failover-toggles["))
                            .count();
                        if failover_toggle_count != 0 {
                            return Err(format!(
                                "expected 0 legacy account-failover-toggles on Models, got {failover_toggle_count} at {win_w}x{win_h} ({lang:?}/{mode:?})"
                            ));
                        }
                    }
                    if tab == SettingsTab::Environment {
                        for req in [
                            "perm-scope-policy",
                            "perm-scope-table",
                            "autonomy-grid",
                            "autonomy-card-hdr",
                            "autonomy-guard-notice",
                            "proj-autonomy-pills",
                        ] {
                            if !probed.iter().any(|(tag, _)| tag.starts_with(req)) {
                                return Err(format!(
                                    "missing probe tag '{req}' on Environment ({autonomy_default}) at {win_w}x{win_h} ({lang:?}/{mode:?})"
                                ));
                            }
                        }
                    }
                    for (tag, pb) in probed.iter() {
                        let pw = f32::from(pb.size.width);
                        let ph = f32::from(pb.size.height);
                        let pl = f32::from(pb.left());
                        let pr = f32::from(pb.right());
                        if pw <= 0.0 || ph <= 0.0 {
                            return Err(format!(
                                "zero-size probe {tag} on {tab:?} ({autonomy_default}) at {win_w}x{win_h} ({lang:?}/{mode:?}): {pw}x{ph}"
                            ));
                        }
                        if pw < 28.0 && ph > 44.0 {
                            return Err(format!(
                                "vertical crush probe {tag} on {tab:?} ({autonomy_default}) at {win_w}x{win_h} ({lang:?}/{mode:?}): {pw:.1}x{ph:.1}"
                            ));
                        }
                        if pl < root_left - 0.5 || pr > root_right + 0.5 {
                            return Err(format!(
                                "probe overflow {tag} on {tab:?} ({autonomy_default}) at {win_w}x{win_h} ({lang:?}/{mode:?}): [{pl:.1}..{pr:.1}] outside [{root_left:.1}..{root_right:.1}]"
                            ));
                        }
                    }

                    if autonomy_default == "auto" && style_preset == "default" {
                        measurements.push(SettingsLayoutMeasurement {
                            lang,
                            theme: mode,
                            tab,
                            window_width: win_w,
                            window_height: win_h,
                            container_width: container_w,
                            outer_left,
                            outer_right,
                            root_left,
                            root_right,
                            root_width,
                            root_height,
                        });
                    }
                }
            }
        }
    }

    let recorded_patches: Arc<std::sync::Mutex<Vec<Value>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded_clone = Arc::clone(&recorded_patches);
    let gated_pane = cx.new(|cx| {
        let mut p = SettingsPane::new(
            cx,
            factory_stop.clone(),
            SettingsPaneCallbacks {
                on_patch_settings: Arc::new(move |patch| {
                    if let Ok(mut guard) = recorded_clone.lock() {
                        guard.push(patch);
                    }
                    true
                }),
                ..SettingsPaneCallbacks::default()
            },
        );
        p.sync_from_snapshot(
            &json!({}),
            &sample_providers,
            &sample_projects,
            None,
            "0.9.1",
            cx,
        );
        p
    });
    let disabled_caps = Capabilities {
        schema: desk_protocol::CAPABILITIES_SCHEMA,
        items: BTreeMap::from([
            (
                CapabilityId::SessionsPrFeedback.id().to_string(),
                CapabilityState::Unavailable {
                    reason: desk_protocol::CapabilityUnavailableReason::Disabled,
                },
            ),
            (
                CapabilityId::SettingsUtilityModel.id().to_string(),
                CapabilityState::Unavailable {
                    reason: desk_protocol::CapabilityUnavailableReason::Disabled,
                },
            ),
        ]),
        ..Default::default()
    };
    let enabled_caps = Capabilities {
        schema: desk_protocol::CAPABILITIES_SCHEMA,
        items: BTreeMap::from([
            (
                CapabilityId::SessionsPrFeedback.id().to_string(),
                CapabilityState::Available,
            ),
            (
                CapabilityId::SettingsUtilityModel.id().to_string(),
                CapabilityState::Available,
            ),
        ]),
        ..Default::default()
    };
    gated_pane.update(cx, |p, cx| {
        p.set_capabilities(None, cx);
        p.cycle_utility_provider(cx);
    });
    let none_ok = gated_pane.read(cx);
    if none_ok.is_capability_available(CapabilityId::SessionsPrFeedback)
        || none_ok.is_capability_available(CapabilityId::SettingsUtilityModel)
        || none_ok.settings.utility_model.provider != "auto"
        || !recorded_patches.lock().expect("patches").is_empty()
    {
        return Err("SettingsPane must fail closed when capabilities are None".to_string());
    }
    gated_pane.update(cx, |p, cx| {
        p.set_capabilities(Some(disabled_caps), cx);
        p.cycle_utility_provider(cx);
    });
    let disabled_ok = gated_pane.read(cx);
    if disabled_ok.is_capability_available(CapabilityId::SessionsPrFeedback)
        || disabled_ok.is_capability_available(CapabilityId::SettingsUtilityModel)
        || disabled_ok.settings.utility_model.provider != "auto"
        || !recorded_patches.lock().expect("patches").is_empty()
    {
        return Err("SettingsPane must block utility_model cycling when Disabled".to_string());
    }
    gated_pane.update(cx, |p, cx| {
        p.set_capabilities(Some(enabled_caps), cx);
        p.cycle_utility_provider(cx);
    });
    let enabled_ok = gated_pane.read(cx);
    let patch_count = recorded_patches.lock().expect("patches").len();
    if !enabled_ok.is_capability_available(CapabilityId::SessionsPrFeedback)
        || !enabled_ok.is_capability_available(CapabilityId::SettingsUtilityModel)
        || enabled_ok.settings.utility_model.provider != "claude"
        || patch_count != 1
    {
        return Err(format!(
            "SettingsPane failed to cycle utility_model when Available (provider={}, patches={patch_count})",
            enabled_ok.settings.utility_model.provider
        ));
    }
    gated_pane.update(cx, |p, cx| p.cycle_utility_provider(cx));
    if gated_pane.read(cx).settings.utility_model.provider != "auto" {
        return Err(
            "SettingsPane must not offer providers without one-shot calls as utility model"
                .to_string(),
        );
    }

    Ok(measurements)
}

fn resolve_image_engine_choices(
    report: Option<&ImageEnginesResponse>,
    selected_engine: &str,
    lang: NaraDisplayLang,
) -> Vec<(String, String)> {
    let mut choices: Vec<(String, String)> =
        vec![("auto".to_string(), lang.text("자동", "Auto").to_string())];
    if let Some(report) = report {
        for engine in &report.engines {
            let id = engine.id.trim();
            if !id.is_empty()
                && id != "auto"
                && id != "none"
                && !choices.iter().any(|(existing, _)| existing == id)
            {
                let label = if engine.label.trim().is_empty() {
                    id.to_string()
                } else {
                    engine.label.clone()
                };
                choices.push((id.to_string(), label));
            }
        }
    }
    let selected = selected_engine.trim();
    if !selected.is_empty()
        && selected != "auto"
        && selected != "none"
        && !choices.iter().any(|(existing, _)| existing == selected)
    {
        choices.push((selected.to_string(), selected.to_string()));
    }
    choices.push(("none".to_string(), lang.text("끄기", "Off").to_string()));
    choices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_role_choice_is_explicit_and_rejects_stale_entries() {
        use crate::model_picker::PickerModelOption;
        let model = |id: &str, is_default| PickerModelOption {
            service_tiers: Vec::new(),
            id: id.into(),
            label: id.into(),
            resolved_id: None,
            description: None,
            efforts: vec!["high".into()],
            default_effort: None,
            is_default,
        };
        let provider = PickerProvider {
            id: "alpha".into(),
            display_name: "Alpha".into(),
            discovery_status: None,
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            supports_effort: true,
            models: vec![model("first", false), model("default", true)],
            dropped_models: Default::default(),
        };
        let choice = |id| SettingsPane::role_choice(&[&provider], "alpha", id);
        assert_eq!(choice(None).unwrap().model.as_deref(), Some("default"));
        let picked = choice(Some("first")).unwrap();
        assert_eq!(picked.model.as_deref(), Some("first"));
        assert_eq!(picked.effort.as_deref(), Some("high"));
        assert!(choice(Some("gone")).is_none());
        assert!(SettingsPane::role_choice(&[], "alpha", None).is_none());
        assert_eq!(
            SettingsPane::role_choice(&[], "auto", None),
            Some(desk_protocol::RoleDefaults::default())
        );
    }

    #[test]
    fn settings_tabs_and_shortcut_cheatsheet_cover_all_groups() {
        assert_eq!(SettingsTab::ALL.len(), 8);
        for group in ShortcutGroup::ALL {
            assert!(
                SHORTCUT_ENTRIES.iter().any(|entry| entry.group == group),
                "missing shortcuts for group {group:?}"
            );
        }
        assert_eq!(
            format_shortcut_for_os(true, ShortcutMods::HALT, "."),
            "⌃⌥⌘."
        );
        assert_eq!(
            format_shortcut_for_os(false, ShortcutMods::HALT, "."),
            "Ctrl+Alt+."
        );
    }

    #[test]
    fn settings_pane_validators_and_korean_copy_invariants() {
        assert!(is_valid_http_endpoint_host("api.example.com"));
        assert!(!is_valid_http_endpoint_host("host.local"));
        assert!(validate_secret_key("openai.apiKey").is_ok());
        assert!(validate_secret_key("bad/key").is_err());
        assert!(validate_network_password("short").is_err());
        assert!(validate_network_password("long-enough-pw").is_ok());

        let prod_src = include_str!("settings_pane.rs")
            .split("\n#[cfg(test)]\nmod tests")
            .next()
            .unwrap_or("");
        let forbidden_noun = concat!("공급", "자");
        let forbidden_brand = concat!("code", "den");
        assert!(!prod_src.contains(forbidden_noun));
        assert!(!prod_src.to_ascii_lowercase().contains(forbidden_brand));
        for stale in [
            "상태 뿌리",
            "루트 디렉터리",
            "글로벌 킬 스위치",
            "자동 설치",
            "원격 HTTPS 엔드포인트",
            "당신",
            "AI 제공자",
            "사용자 승인",
        ] {
            assert!(!prod_src.contains(stale), "stale literal copy: {stale}");
        }
        assert!(!prod_src.contains(concat!("rgb", "(0x")));
        assert!(!prod_src.contains(concat!("rgba", "(0x")));
        for required in [
            "Nara 데이터 폴더",
            "저장 폴더 경로",
            "버전 확인",
            "자동 작업 전체 정지",
            "허용된 외부 모델 주소(HTTPS)",
            "자동 · 워크스페이스 편집 (기본 권장)",
            "전체 허용 (위험 · 모든 확인 건너뛰기)",
            "응답 말투",
            "말투 적용",
        ] {
            assert!(
                prod_src.contains(required),
                "missing updated copy: {required}"
            );
        }
    }

    #[test]
    fn effective_project_autonomy_prefers_session_autonomy_over_workflow_assisted() {
        let mut proj = Project {
            code_scope_globs: Vec::new(),
            project_mode: None,
            id: "p1".to_string(),
            name: "P1".to_string(),
            slug: "p1".to_string(),
            path: "/tmp/p1".to_string(),
            is_git_repo: true,
            default_branch: None,
            default_provider: None,
            default_model: None,
            default_effort: None,
            default_accounts: Default::default(),
            autonomy: None,
            autonomy_mode: "assisted".to_string(),
            factory_limits: None,
            pinned: false,
            sort_order: 0,
            kind: "local".to_string(),
            github: None,
            created_at: String::new(),
            updated_at: String::new(),
            archived_at: None,
            kill_switch: false,
        };
        assert_eq!(resolve_project_autonomy(&proj, "auto"), "auto");
        assert_eq!(resolve_project_autonomy(&proj, "full"), "full");
        assert_eq!(resolve_project_autonomy(&proj, "unknown"), "auto");

        proj.autonomy_mode = "full".to_string();
        assert_eq!(resolve_project_autonomy(&proj, "auto"), "auto");

        proj.autonomy_mode = "dark_factory".to_string();
        assert_eq!(resolve_project_autonomy(&proj, "read_only"), "read_only");

        proj.autonomy = Some("  FULL ".to_string());
        assert_eq!(resolve_project_autonomy(&proj, "auto"), "full");

        assert_eq!(
            normalize_autonomy_level(Some("ReadOnly")),
            Some("read_only")
        );
        assert_eq!(
            normalize_autonomy_level(Some(" read-only ")),
            Some("read_only")
        );
        assert_eq!(
            normalize_autonomy_level(Some("SUPERVISED")),
            Some("supervised")
        );
    }

    #[test]
    fn computer_control_badges_and_feedback_sanitization() {
        assert_eq!(
            computer_permission_badge(
                PermissionProbeState::Granted,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            ("✓", "허용됨", StatusTone::Done)
        );
        assert_eq!(
            computer_permission_badge(
                PermissionProbeState::Denied,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            ("◉", "권한 필요", StatusTone::Needs)
        );
        assert_eq!(
            computer_permission_badge(
                PermissionProbeState::Unverifiable,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            ("?", "확인할 수 없음", StatusTone::Idle)
        );
        assert_eq!(
            computer_helper_badge(true, crate::ui_components::nara::NaraDisplayLang::Ko),
            ("✓", "준비됨", StatusTone::Done)
        );
        assert_eq!(
            computer_helper_badge(false, crate::ui_components::nara::NaraDisplayLang::Ko),
            ("⊘", "설치 필요", StatusTone::Failed)
        );

        let (ok_msg, ok_err) = sanitize_computer_feedback(
            Ok("손쉬운 사용 설정 화면을 열었습니다.".to_string()),
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert!(!ok_err);
        assert_eq!(ok_msg, "손쉬운 사용 설정 화면을 열었습니다.");

        let (raw_ok, raw_ok_err) = sanitize_computer_feedback(
            Ok("{\"ok\":true}".to_string()),
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert!(!raw_ok_err);
        assert_eq!(raw_ok, "요청을 처리했습니다.");

        let (raw_err, is_err) = sanitize_computer_feedback(
            Err("HTTP 500 Internal Server Error".to_string()),
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert!(is_err);
        assert!(!raw_err.contains("HTTP"));
        assert!(raw_err.contains("컴퓨터 제어"));

        let (ko_err, ko_is_err) = sanitize_computer_feedback(
            Err("권한 초기화에 실패했습니다.".to_string()),
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert!(ko_is_err);
        assert_eq!(ko_err, "권한 초기화에 실패했습니다.");
    }

    #[test]
    fn response_style_custom_buffer_syncs_only_when_not_actively_editing() {
        let mut buf = ComposerBuffer::default();
        sync_response_style_custom_buffer(None, "핵심만 먼저 말해 주세요.", &mut buf);
        assert_eq!(buf.text(), "핵심만 먼저 말해 주세요.");

        sync_response_style_custom_buffer(
            Some(SettingsTextField::ResponseStyleCustom),
            "서버에서 온 다른 값",
            &mut buf,
        );
        assert_eq!(buf.text(), "핵심만 먼저 말해 주세요.");

        sync_response_style_custom_buffer(
            Some(SettingsTextField::SecretKey),
            "서버에서 온 다른 값",
            &mut buf,
        );
        assert_eq!(buf.text(), "서버에서 온 다른 값");

        assert!(
            validate_response_style_custom_text(
                "   ",
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .is_err()
        );
        assert_eq!(
            validate_response_style_custom_text(
                "  짧게 설명해 주세요. ",
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .unwrap(),
            "짧게 설명해 주세요."
        );
        let at_limit = "가".repeat(MAX_RESPONSE_STYLE_CUSTOM_CHARS);
        assert_eq!(
            validate_response_style_custom_text(
                &at_limit,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .unwrap()
            .chars()
            .count(),
            MAX_RESPONSE_STYLE_CUSTOM_CHARS
        );
        let over_limit = "가".repeat(MAX_RESPONSE_STYLE_CUSTOM_CHARS + 1);
        assert!(
            validate_response_style_custom_text(
                &over_limit,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .is_err()
        );
    }

    #[test]
    fn response_style_snapshot_preserves_custom_editor_and_in_flight_patch() {
        let mut ui = ResponseStyleUiState::default();
        let mut current = ResponseStyleSettings::default();
        let mut input = ComposerBuffer::default();

        ui.custom_editor_open = true;
        input.replace_text_in_range(None, "작성 중인 말투");
        ui.apply_snapshot(
            &mut current,
            ResponseStyleSettings {
                preset: "default".to_string(),
                custom_text: String::new(),
            },
            None,
            &mut input,
        );
        assert!(ui.custom_editor_open);
        assert!(ui.is_custom_editor_visible(&current));
        assert_eq!(input.text(), "작성 중인 말투");

        ui.custom_editor_open = false;
        ui.pending_patch = true;
        current.preset = "concise".to_string();
        ui.apply_snapshot(
            &mut current,
            ResponseStyleSettings {
                preset: "default".to_string(),
                custom_text: String::new(),
            },
            None,
            &mut input,
        );
        assert!(ui.pending_patch);
        assert_eq!(current.preset, "concise");

        assert!(ui.apply_settings_error(&mut current));
        assert!(!ui.pending_patch);
        assert_eq!(current.preset, "default");

        ui.pending_patch = true;
        current.preset = "friendly".to_string();
        let saved = ui.apply_settings_document(
            &mut current,
            ResponseStyleSettings {
                preset: "friendly".to_string(),
                custom_text: String::new(),
            },
            None,
            &mut input,
        );
        assert!(saved);
        assert!(!ui.pending_patch);
        assert_eq!(current.preset, "friendly");
    }

    #[test]
    fn settings_sync_protects_all_optimistic_mutations_and_rolls_back_on_error() {
        let mut sync = SettingsSyncState::default();
        let mut current = SettingsDocument::default();
        let mut confirmed = SettingsDocument::default();
        confirmed.token_saver.default = TokenSaverLevel::Off;
        confirmed.appearance.language = "ko".to_string();
        confirmed.followups.enabled = true;
        confirmed.sessions.auto_retry = false;
        confirmed.response_style.preset = "default".to_string();

        sync.apply_snapshot(&mut current, confirmed.clone());
        assert_eq!(current.token_saver.default, TokenSaverLevel::Off);

        current.token_saver.default = TokenSaverLevel::Ultra;
        assert!(!sync.apply_patch_dispatch(&mut current, false));
        assert_eq!(sync.pending_patches, 0);
        assert_eq!(current.token_saver.default, TokenSaverLevel::Off);

        assert!(sync.apply_patch_dispatch(&mut current, true));
        current.token_saver.default = TokenSaverLevel::Ultra;
        current.appearance.language = "en".to_string();
        current.followups.enabled = false;
        current.sessions.auto_retry = true;
        current.response_style.preset = "concise".to_string();

        sync.apply_snapshot(&mut current, confirmed.clone());
        assert_eq!(current.token_saver.default, TokenSaverLevel::Ultra);
        assert_eq!(current.appearance.language, "en");
        assert!(!current.followups.enabled);
        assert!(current.sessions.auto_retry);
        assert_eq!(current.response_style.preset, "concise");

        assert!(sync.apply_settings_error(&mut current, true));
        assert_eq!(current.token_saver.default, TokenSaverLevel::Off);
        assert_eq!(current.appearance.language, "ko");
        assert!(current.followups.enabled);
        assert!(!current.sessions.auto_retry);
        assert_eq!(current.response_style.preset, "default");

        assert!(sync.apply_patch_dispatch(&mut current, true));
        current.token_saver.default = TokenSaverLevel::Full;
        sync.apply_settings_document(&mut current, confirmed.clone(), false);
        assert_eq!(sync.pending_patches, 1);
        assert_eq!(current.token_saver.default, TokenSaverLevel::Full);
        assert!(!sync.apply_settings_error(&mut current, false));
        assert_eq!(sync.pending_patches, 1);
        assert_eq!(current.token_saver.default, TokenSaverLevel::Full);
        let mut saved = confirmed;
        saved.token_saver.default = TokenSaverLevel::Full;
        sync.apply_settings_document(&mut current, saved, true);
        assert_eq!(sync.pending_patches, 0);
        assert_eq!(current.token_saver.default, TokenSaverLevel::Full);
    }

    #[test]
    fn settings_snapshot_ignores_legacy_account_failover_and_preserves_active_controls() {
        let defaults = SettingsDocument::default();
        assert!(!defaults.providers.auto_switch_on_limit);
        assert!(!defaults.mobile.allow_conversation_account_switch);
        assert!(!defaults.mobile.allow_account_management);

        let parsed = SettingsDocument::from_snapshot_value(&json!({
            "providers": {
                "default": "codex",
                "autoSwitchOnLimit": false,
                "disabled": ["agy"],
                "accountFailover": {
                    "claude": { "autoSwitchOnLimit": true, "backupAccountIds": ["c1", "c2"] },
                    "codex": { "autoSwitchOnLimit": true, "backupAccountIds": ["x1"] },
                    "agy": { "autoSwitchOnLimit": true, "backupAccountIds": ["a1"] }
                }
            },
            "mobile": {
                "allowConversationAccountSwitch": true,
                "allowAccountManagement": true
            }
        }));
        assert!(!parsed.providers.auto_switch_on_limit);
        assert_eq!(parsed.providers.default, "codex");
        assert_eq!(parsed.providers.disabled, vec!["agy".to_string()]);
        assert!(parsed.mobile.allow_conversation_account_switch);
        assert!(parsed.mobile.allow_account_management);

        let serialized = serde_json::to_value(&parsed).expect("serialize settings document");
        let providers_obj = serialized
            .get("providers")
            .and_then(Value::as_object)
            .expect("providers object");
        assert!(!providers_obj.contains_key("accountFailover"));
        assert_eq!(
            providers_obj
                .get("autoSwitchOnLimit")
                .and_then(Value::as_bool),
            Some(false)
        );

        let legacy_only = SettingsDocument::from_snapshot_value(&json!({
            "providers": {
                "accountFailover": {
                    "claude": { "autoSwitchOnLimit": true, "backupAccountIds": ["c1"] }
                }
            }
        }));
        assert!(!legacy_only.providers.auto_switch_on_limit);
        assert!(!legacy_only.mobile.allow_conversation_account_switch);
        assert!(!legacy_only.mobile.allow_account_management);
    }

    #[test]
    fn settings_sync_rolls_back_unrelated_controls_on_error_and_survives_stale_snapshot_race() {
        let mut settings_sync = SettingsSyncState::default();
        let mut current = SettingsDocument::default();

        current.mobile.allow_conversation_account_switch = true;
        assert!(!settings_sync.apply_patch_dispatch(&mut current, false));
        assert_eq!(settings_sync.pending_patches, 0);
        assert!(!current.mobile.allow_conversation_account_switch);

        current.mobile.allow_conversation_account_switch = true;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        assert_eq!(settings_sync.pending_patches, 1);

        let stale_snapshot = SettingsDocument::from_snapshot_value(&json!({
            "providers": {
                "default": "agy",
                "autoSwitchOnLimit": false,
                "accountFailover": {
                    "claude": { "autoSwitchOnLimit": true, "backupAccountIds": ["c1"] }
                }
            },
            "mobile": {
                "allowConversationAccountSwitch": false
            }
        }));
        settings_sync.apply_snapshot(&mut current, stale_snapshot);
        assert!(current.mobile.allow_conversation_account_switch);
        assert_eq!(current.providers.default, "auto");
        assert!(!current.providers.auto_switch_on_limit);

        let mut confirmed_mobile = SettingsDocument::default();
        confirmed_mobile.mobile.allow_conversation_account_switch = true;
        settings_sync.apply_settings_document(&mut current, confirmed_mobile, true);
        assert_eq!(settings_sync.pending_patches, 0);
        assert!(current.mobile.allow_conversation_account_switch);

        current.providers.default = "codex".to_string();
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        assert!(settings_sync.apply_settings_error(&mut current, true));
        assert_eq!(settings_sync.pending_patches, 0);
        assert_eq!(current.providers.default, "auto");
        assert!(current.mobile.allow_conversation_account_switch);
        assert!(!current.providers.auto_switch_on_limit);
    }

    #[test]
    fn settings_pane_gates_voice_images_and_updates_capabilities_honestly() {
        use std::collections::BTreeMap;

        use desk_protocol::{CAPABILITIES_SCHEMA, CapabilityUnavailableReason};

        assert_eq!(
            resolve_pane_capability_state(None, CapabilityId::ImagesConnectionTest),
            None
        );
        assert_eq!(
            pane_capability_unavailable_text(
                None,
                CapabilityId::AppSelfUpdate,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "서버 기능 확인 중"
        );
        assert!(!should_refresh_voice_inventory(None));

        let unavailable_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::ImagesConnectionTest.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::NotBuilt,
                    },
                ),
                (
                    CapabilityId::AppSelfUpdate.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
                (
                    CapabilityId::VoiceSpeech.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::NotBuilt,
                    },
                ),
                (
                    CapabilityId::VoiceLocalStt.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::NotBuilt,
                    },
                ),
            ]),
            ..Default::default()
        };
        assert_eq!(
            pane_capability_unavailable_text(
                Some(&unavailable_caps),
                CapabilityId::ImagesConnectionTest,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "미지원 기능"
        );
        assert_eq!(
            pane_capability_unavailable_text(
                Some(&unavailable_caps),
                CapabilityId::AppSelfUpdate,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "비활성화됨"
        );
        assert!(!should_refresh_voice_inventory(Some(&unavailable_caps)));

        let future_schema_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA + 1,
            items: BTreeMap::from([(
                CapabilityId::VoiceSpeech.id().to_string(),
                CapabilityState::Available,
            )]),
            ..Default::default()
        };
        assert!(!should_refresh_voice_inventory(Some(&future_schema_caps)));

        let available_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::ImagesConnectionTest.id().to_string(),
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::AppSelfUpdate.id().to_string(),
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::VoiceSpeech.id().to_string(),
                    CapabilityState::Available,
                ),
            ]),
            ..Default::default()
        };
        assert_eq!(
            resolve_pane_capability_state(
                Some(&available_caps),
                CapabilityId::ImagesConnectionTest
            ),
            Some(CapabilityState::Available)
        );
        assert_eq!(
            resolve_pane_capability_state(Some(&available_caps), CapabilityId::AppSelfUpdate),
            Some(CapabilityState::Available)
        );
        assert!(should_refresh_voice_inventory(Some(&available_caps)));
        assert_eq!(
            resolve_pane_capability_state(Some(&available_caps), CapabilityId::VoiceLocalStt),
            Some(CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::NotBuilt,
            })
        );
    }

    #[test]
    fn adr35_pr10_settings_pane_gates_pr_feedback_and_utility_model() {
        use std::collections::BTreeMap;

        use desk_protocol::{CAPABILITIES_SCHEMA, CapabilityUnavailableReason};

        let info = |id: &str, capabilities| ProviderInfo {
            id: id.to_string(),
            display_name: id.to_string(),
            capabilities,
            models: vec![
                json!({ "id": "large", "label": "Large" }),
                json!({ "id": "small", "label": "Small" }),
            ],
            dropped_models: None,
        };
        let infos = [
            info("future-c", json!({})),
            info("future-b", json!({ "oneShot": false })),
            info("future-a", json!({ "oneShot": true })),
        ];
        let one_shot = SettingsPane::one_shot_provider_ids(&infos);
        let display_only = info("future-d", json!({ "oneShot": true, "followups": false }));
        assert_eq!(
            SettingsPane::followup_provider_ids(&[infos[2].clone(), display_only]),
            ["future-a"]
        );
        let providers = crate::model_picker::parse_picker_providers(&infos);
        let refs: Vec<&PickerProvider> = providers.iter().collect();

        assert_eq!(
            SettingsPane::resolve_next_utility_model_choice(None, "auto", &refs, &one_shot),
            None
        );

        let disabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::SessionsPrFeedback.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
                (
                    CapabilityId::SettingsUtilityModel.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
            ]),
            ..Default::default()
        };
        assert_eq!(
            SettingsPane::resolve_next_utility_model_choice(
                Some(&disabled_caps),
                "auto",
                &refs,
                &one_shot
            ),
            None
        );

        let enabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::SessionsPrFeedback.id().to_string(),
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::SettingsUtilityModel.id().to_string(),
                    CapabilityState::Available,
                ),
            ]),
            ..Default::default()
        };
        assert_eq!(
            SettingsPane::resolve_next_utility_model_choice(
                Some(&enabled_caps),
                "auto",
                &refs,
                &one_shot
            ),
            Some(("future-a".to_string(), Some("small".to_string())))
        );
        assert_eq!(
            SettingsPane::resolve_next_utility_model_choice(
                Some(&enabled_caps),
                "future-a",
                &refs,
                &one_shot
            ),
            Some(("auto".to_string(), None))
        );
    }

    #[test]
    fn parse_compaction_threshold_percent_accepts_only_integers_in_1_to_100() {
        assert_eq!(parse_compaction_threshold_percent("1"), Some(1));
        assert_eq!(parse_compaction_threshold_percent(" 50 "), Some(50));
        assert_eq!(parse_compaction_threshold_percent("100"), Some(100));
        assert_eq!(parse_compaction_threshold_percent("0"), None);
        assert_eq!(parse_compaction_threshold_percent("101"), None);
        assert_eq!(parse_compaction_threshold_percent("-10"), None);
        assert_eq!(parse_compaction_threshold_percent("50.5"), None);
        assert_eq!(parse_compaction_threshold_percent("abc"), None);
        assert_eq!(parse_compaction_threshold_percent(""), None);
    }

    #[test]
    fn parse_idle_compaction_min_used_percent_accepts_only_integers_in_40_to_90() {
        assert_eq!(parse_idle_compaction_min_used_percent("39"), None);
        assert_eq!(parse_idle_compaction_min_used_percent("40"), Some(40));
        assert_eq!(parse_idle_compaction_min_used_percent(" 50 "), Some(50));
        assert_eq!(parse_idle_compaction_min_used_percent("90"), Some(90));
        assert_eq!(parse_idle_compaction_min_used_percent("91"), None);
        assert_eq!(parse_idle_compaction_min_used_percent("50.5"), None);
        assert_eq!(parse_idle_compaction_min_used_percent("abc"), None);
        assert_eq!(parse_idle_compaction_min_used_percent(""), None);
        assert!(IDLE_COMPACTION_CLARIFICATION_KO.contains("Claude"));
        assert!(IDLE_COMPACTION_CLARIFICATION_KO.contains("1시간 캐시"));
        assert!(!IDLE_COMPACTION_CLARIFICATION_KO.contains("Codex"));
        assert!(!IDLE_COMPACTION_CLARIFICATION_KO.contains("AGY"));
    }

    #[test]
    fn language_patch_rolls_back_immediately_during_concurrent_non_language_patch() {
        let mut sync = SettingsSyncState::default();
        let mut lang_sync = LanguagePatchTracker::default();
        let mut current = SettingsDocument::default();
        let mut display_lang;

        assert!(sync.apply_patch_dispatch(&mut current, true));
        assert_eq!(lang_sync.record_dispatch(None), None);

        assert!(sync.apply_patch_dispatch(&mut current, true));
        let en_seq = lang_sync.record_dispatch(Some(NaraDisplayLang::En));
        display_lang = NaraDisplayLang::En;
        apply_lang_to_document(&mut current, NaraDisplayLang::En);

        assert_eq!(sync.pending_patches, 2);
        let _ = sync.apply_settings_error(&mut current, true);
        lang_sync.apply_error(&mut current, &mut display_lang, en_seq);

        assert_eq!(sync.pending_patches, 1);
        assert_eq!(display_lang, NaraDisplayLang::Ko);
        assert_eq!(current.effective_language(), "ko");
        assert_eq!(lang_sync.committed_lang, NaraDisplayLang::Ko);
    }

    #[test]
    fn language_patch_ignores_out_of_order_ko_en_ko_responses() {
        let mut sync = SettingsSyncState::default();
        let mut lang_sync = LanguagePatchTracker::default();
        let mut current = SettingsDocument::default();
        let mut display_lang;

        assert!(sync.apply_patch_dispatch(&mut current, true));
        let seq1_ko = lang_sync.record_dispatch(Some(NaraDisplayLang::Ko));
        assert!(sync.apply_patch_dispatch(&mut current, true));
        let seq2_en = lang_sync.record_dispatch(Some(NaraDisplayLang::En));
        assert!(sync.apply_patch_dispatch(&mut current, true));
        let seq3_ko = lang_sync.record_dispatch(Some(NaraDisplayLang::Ko));

        display_lang = NaraDisplayLang::Ko;
        apply_lang_to_document(&mut current, NaraDisplayLang::Ko);

        sync.pending_patches = sync.pending_patches.saturating_sub(1);
        lang_sync.apply_document(
            &mut sync.confirmed,
            &mut current,
            &mut display_lang,
            NaraDisplayLang::Ko,
            (true, false, seq3_ko),
        );
        assert_eq!(display_lang, NaraDisplayLang::Ko);
        assert_eq!(lang_sync.committed_lang, NaraDisplayLang::Ko);

        sync.pending_patches = sync.pending_patches.saturating_sub(1);
        lang_sync.apply_document(
            &mut sync.confirmed,
            &mut current,
            &mut display_lang,
            NaraDisplayLang::En,
            (true, false, seq2_en),
        );
        assert_eq!(display_lang, NaraDisplayLang::Ko);
        assert_eq!(lang_sync.committed_lang, NaraDisplayLang::Ko);
        assert_eq!(current.effective_language(), "ko");

        sync.pending_patches = sync.pending_patches.saturating_sub(1);
        lang_sync.apply_document(
            &mut sync.confirmed,
            &mut current,
            &mut display_lang,
            NaraDisplayLang::Ko,
            (true, true, seq1_ko),
        );
        assert_eq!(display_lang, NaraDisplayLang::Ko);
        assert_eq!(lang_sync.committed_lang, NaraDisplayLang::Ko);
        assert_eq!(current.effective_language(), "ko");
    }

    #[test]
    fn language_patch_error_for_stale_request_does_not_overwrite_newer_choice() {
        let mut sync = SettingsSyncState::default();
        let mut lang_sync = LanguagePatchTracker::default();
        let mut current = SettingsDocument::default();
        let mut display_lang;

        assert!(sync.apply_patch_dispatch(&mut current, true));
        let seq1_en = lang_sync.record_dispatch(Some(NaraDisplayLang::En));
        assert!(sync.apply_patch_dispatch(&mut current, true));
        let seq2_en = lang_sync.record_dispatch(Some(NaraDisplayLang::En));
        display_lang = NaraDisplayLang::En;
        apply_lang_to_document(&mut current, NaraDisplayLang::En);

        let _ = sync.apply_settings_error(&mut current, true);
        lang_sync.apply_error(&mut current, &mut display_lang, seq1_en);
        assert_eq!(display_lang, NaraDisplayLang::En);
        assert_eq!(current.effective_language(), "en");

        sync.pending_patches = sync.pending_patches.saturating_sub(1);
        lang_sync.apply_document(
            &mut sync.confirmed,
            &mut current,
            &mut display_lang,
            NaraDisplayLang::En,
            (true, true, seq2_en),
        );
        assert_eq!(display_lang, NaraDisplayLang::En);
        assert_eq!(lang_sync.committed_lang, NaraDisplayLang::En);
    }

    #[test]
    fn language_patch_converges_to_committed_lang_when_latest_fails_before_earlier_succeeds() {
        let mut sync = SettingsSyncState::default();
        let mut lang_sync = LanguagePatchTracker::default();
        let mut current = SettingsDocument::default();
        let mut display_lang;

        assert!(sync.apply_patch_dispatch(&mut current, true));
        let seq1_en = lang_sync.record_dispatch(Some(NaraDisplayLang::En));
        assert!(sync.apply_patch_dispatch(&mut current, true));
        let seq2_ko = lang_sync.record_dispatch(Some(NaraDisplayLang::Ko));
        display_lang = NaraDisplayLang::Ko;
        apply_lang_to_document(&mut current, NaraDisplayLang::Ko);

        let _ = sync.apply_settings_error(&mut current, true);
        lang_sync.apply_error(&mut current, &mut display_lang, seq2_ko);
        assert_eq!(display_lang, NaraDisplayLang::Ko);
        assert_eq!(lang_sync.committed_lang, NaraDisplayLang::Ko);

        sync.pending_patches = sync.pending_patches.saturating_sub(1);
        lang_sync.apply_document(
            &mut sync.confirmed,
            &mut current,
            &mut display_lang,
            NaraDisplayLang::En,
            (true, true, seq1_en),
        );
        assert_eq!(lang_sync.committed_lang, NaraDisplayLang::En);
        assert_eq!(display_lang, NaraDisplayLang::En);
        assert_eq!(current.effective_language(), "en");
    }

    #[test]
    fn language_patch_clear_pending_allows_next_snapshot_to_sync_display_lang() {
        let mut sync = SettingsSyncState::default();
        let mut lang_sync = LanguagePatchTracker::default();
        let mut current = SettingsDocument::default();
        let mut display_lang = NaraDisplayLang::En;
        assert!(sync.apply_patch_dispatch(&mut current, true));
        let _ = lang_sync.record_dispatch(Some(NaraDisplayLang::En));
        apply_lang_to_document(&mut current, NaraDisplayLang::En);
        assert!(!lang_sync.pending_language_patches.is_empty());
        assert!(!lang_sync.pending_patch_is_language.is_empty());

        sync.pending_patches = 0;
        lang_sync.clear_pending();
        assert!(lang_sync.pending_language_patches.is_empty());
        assert!(lang_sync.pending_patch_is_language.is_empty());

        lang_sync.apply_document(
            &mut sync.confirmed,
            &mut current,
            &mut display_lang,
            NaraDisplayLang::Ko,
            (false, true, None),
        );
        assert_eq!(lang_sync.committed_lang, NaraDisplayLang::Ko);
        assert_eq!(display_lang, NaraDisplayLang::Ko);
        assert_eq!(current.effective_language(), "ko");
    }

    #[test]
    fn settings_sync_rolls_back_mobile_account_management_and_ignores_stale_snapshot() {
        let mut settings_sync = SettingsSyncState::default();
        let mut current = SettingsDocument::default();
        assert!(!current.mobile.allow_account_management);

        current.mobile.allow_account_management = true;
        assert!(!settings_sync.apply_patch_dispatch(&mut current, false));
        assert_eq!(settings_sync.pending_patches, 0);
        assert!(!current.mobile.allow_account_management);

        current.mobile.allow_account_management = true;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        assert_eq!(settings_sync.pending_patches, 1);

        let stale_snapshot = SettingsDocument::from_snapshot_value(&json!({
            "mobile": {
                "allowAccountManagement": false
            }
        }));
        settings_sync.apply_snapshot(&mut current, stale_snapshot);
        assert!(current.mobile.allow_account_management);

        assert!(settings_sync.apply_settings_error(&mut current, true));
        assert_eq!(settings_sync.pending_patches, 0);
        assert!(!current.mobile.allow_account_management);

        current.mobile.allow_account_management = true;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        let mut confirmed = SettingsDocument::default();
        confirmed.mobile.allow_account_management = true;
        settings_sync.apply_settings_document(&mut current, confirmed, true);
        assert_eq!(settings_sync.pending_patches, 0);
        assert!(current.mobile.allow_account_management);

        current.mobile.allow_account_management = false;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        assert!(settings_sync.apply_settings_error(&mut current, true));
        assert_eq!(settings_sync.pending_patches, 0);
        assert!(current.mobile.allow_account_management);
    }

    #[test]
    fn settings_sync_rolls_back_only_the_failed_notification_category() {
        let mut queue = PendingPatchQueue::default();
        let mut current = SettingsDocument::default();
        let confirmed = current.clone();
        let mut style = ResponseStyleUiState::default();
        for category in [
            NotificationCategoryKey::NeedsYou,
            NotificationCategoryKey::Failure,
        ] {
            category.set(&mut current.notifications.categories, false);
            queue.push(PendingSettingsPatchKind::NotificationCategory(category));
        }
        queue.resolve_patch_error(&mut current, &confirmed, &mut style);
        assert!(current.notifications.categories.needs_you);
        assert!(!current.notifications.categories.failure);
        let first =
            PendingSettingsPatchKind::NotificationCategory(NotificationCategoryKey::NeedsYou);
        let second =
            PendingSettingsPatchKind::NotificationCategory(NotificationCategoryKey::Failure);
        assert!(!queue.has(first) && queue.has(second));
        current.notifications.categories.needs_you = false;
        queue.push(first);
        queue.resolve_patch_success(
            &mut current,
            &confirmed,
            &mut style,
            ResponseStyleSettings::default(),
            None,
            &mut ComposerBuffer::new(),
        );
        assert!(current.notifications.categories.failure);
        assert!(!current.notifications.categories.needs_you);
        assert!(queue.has(first) && !queue.has(second));
    }

    #[test]
    fn mobile_secret_requests_follow_the_server_answer_and_open_only_for_the_local_owner() {
        use SecretRequestSettingAccess as Access;
        assert_eq!(Access::default(), Access::Disconnected);
        assert_eq!(Access::resolve(false, false, false), Access::Disconnected);
        assert_eq!(Access::resolve(true, true, false), Access::Remote);
        assert_eq!(Access::resolve(true, false, true), Access::ReadOnly);
        assert_eq!(Access::resolve(true, false, false), Access::LocalOwner);
        for access in [Access::Disconnected, Access::Remote, Access::ReadOnly] {
            assert!(access.lock_label(NaraDisplayLang::Ko).is_some());
        }

        let mut sync = SettingsSyncState::default();
        let mut queue = PendingPatchQueue::default();
        let mut current = SettingsDocument::default();
        let mut style = ResponseStyleUiState::default();
        let mut style_input = ComposerBuffer::new();
        let kind = PendingSettingsPatchKind::MobileSecretRequests { requested: true };

        assert!(sync.apply_patch_dispatch(&mut current, true));
        queue.push(kind);
        assert!(queue.has_mobile_secret_requests());
        assert!(!current.mobile.allow_secret_requests);
        assert!(sync.apply_settings_error(&mut current, true));
        let failed = queue.resolve_patch_error(&mut current, &sync.confirmed, &mut style);
        assert_eq!(failed, Some(kind));
        assert!(!queue.has_mobile_secret_requests());
        assert!(!current.mobile.allow_secret_requests);

        assert!(sync.apply_patch_dispatch(&mut current, true));
        queue.push(kind);
        let mut confirmed = SettingsDocument::default();
        confirmed.mobile.allow_secret_requests = true;
        sync.apply_settings_document(&mut current, confirmed, true);
        queue.resolve_patch_success(
            &mut current,
            &sync.confirmed,
            &mut style,
            ResponseStyleSettings::default(),
            None,
            &mut style_input,
        );
        assert!(current.mobile.allow_secret_requests);
    }

    #[test]
    fn concurrent_mobile_and_response_style_patches_resolve_independently() {
        let mut settings_sync = SettingsSyncState::default();
        let mut current = SettingsDocument::default();
        current.response_style.preset = "default".to_string();
        settings_sync.confirmed = current.clone();
        let mut style_ui = ResponseStyleUiState {
            confirmed: current.response_style.clone(),
            pending_patch: false,
            custom_editor_open: false,
        };
        let mut style_input = ComposerBuffer::new();
        let mut queue = PendingPatchQueue::default();

        current.mobile.allow_account_management = true;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        queue.push(PendingSettingsPatchKind::MobileAccountManagement);

        current.response_style.preset = "concise".to_string();
        style_ui.pending_patch = true;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        queue.push(PendingSettingsPatchKind::ResponseStyle);

        let mut mobile_ok_doc = settings_sync.confirmed.clone();
        mobile_ok_doc.mobile.allow_account_management = true;
        let mobile_ok_style = mobile_ok_doc.response_style.clone();
        settings_sync.apply_settings_document(&mut current, mobile_ok_doc, true);
        let (popped, saved_style) = queue.resolve_patch_success(
            &mut current,
            &settings_sync.confirmed,
            &mut style_ui,
            mobile_ok_style,
            None,
            &mut style_input,
        );
        assert_eq!(
            popped,
            Some(PendingSettingsPatchKind::MobileAccountManagement)
        );
        assert!(!saved_style);
        assert!(style_ui.pending_patch);
        assert_eq!(current.response_style.preset, "concise");
        assert!(current.mobile.allow_account_management);

        assert!(settings_sync.apply_settings_error(&mut current, true));
        let err_popped =
            queue.resolve_patch_error(&mut current, &settings_sync.confirmed, &mut style_ui);
        assert_eq!(err_popped, Some(PendingSettingsPatchKind::ResponseStyle));
        assert!(!style_ui.pending_patch);
        assert_eq!(current.response_style.preset, "default");
        assert!(current.mobile.allow_account_management);

        current.mobile.allow_account_management = false;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        queue.push(PendingSettingsPatchKind::MobileAccountManagement);

        current.response_style.preset = "friendly".to_string();
        style_ui.pending_patch = true;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        queue.push(PendingSettingsPatchKind::ResponseStyle);

        assert!(settings_sync.apply_settings_error(&mut current, true));
        let mobile_err_popped =
            queue.resolve_patch_error(&mut current, &settings_sync.confirmed, &mut style_ui);
        assert_eq!(
            mobile_err_popped,
            Some(PendingSettingsPatchKind::MobileAccountManagement)
        );
        assert!(current.mobile.allow_account_management);
        assert!(style_ui.pending_patch);
        assert_eq!(current.response_style.preset, "friendly");

        let mut style_ok_doc = settings_sync.confirmed.clone();
        style_ok_doc.response_style.preset = "friendly".to_string();
        let style_ok_style = style_ok_doc.response_style.clone();
        settings_sync.apply_settings_document(&mut current, style_ok_doc, true);
        let (style_popped, saved_style) = queue.resolve_patch_success(
            &mut current,
            &settings_sync.confirmed,
            &mut style_ui,
            style_ok_style,
            None,
            &mut style_input,
        );
        assert_eq!(style_popped, Some(PendingSettingsPatchKind::ResponseStyle));
        assert!(saved_style);
        assert!(!style_ui.pending_patch);
        assert_eq!(current.response_style.preset, "friendly");
        assert!(current.mobile.allow_account_management);

        current.updates.mode = UpdateMode::Auto;
        current.updates.check = None;
        settings_sync.confirmed.updates = current.updates.clone();

        current.mobile.allow_account_management = false;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        queue.push(PendingSettingsPatchKind::MobileAccountManagement);

        current.updates.mode = UpdateMode::Off;
        current.updates.check = None;
        assert!(settings_sync.apply_patch_dispatch(&mut current, true));
        queue.push(PendingSettingsPatchKind::UpdateMode);

        let mut mobile_saved = settings_sync.confirmed.clone();
        mobile_saved.mobile.allow_account_management = false;
        let mobile_saved_style = mobile_saved.response_style.clone();
        settings_sync.apply_settings_document(&mut current, mobile_saved, true);
        let (popped_mobile, _) = queue.resolve_patch_success(
            &mut current,
            &settings_sync.confirmed,
            &mut style_ui,
            mobile_saved_style,
            None,
            &mut style_input,
        );
        assert_eq!(
            popped_mobile,
            Some(PendingSettingsPatchKind::MobileAccountManagement)
        );
        assert_eq!(current.updates.effective_mode(), UpdateMode::Off);

        assert!(settings_sync.apply_settings_error(&mut current, true));
        let popped_update_err =
            queue.resolve_patch_error(&mut current, &settings_sync.confirmed, &mut style_ui);
        assert_eq!(
            popped_update_err,
            Some(PendingSettingsPatchKind::UpdateMode)
        );
        assert_eq!(current.updates.effective_mode(), UpdateMode::Auto);

        current.updates.mode = UpdateMode::Notify;
        assert!(!settings_sync.apply_patch_dispatch(&mut current, false));
        queue.resolve_dispatch_failure(
            PendingSettingsPatchKind::UpdateMode,
            &mut current,
            &settings_sync.confirmed,
            &mut style_ui,
        );
        assert_eq!(current.updates.effective_mode(), UpdateMode::Auto);
    }

    #[test]
    fn image_engine_choices_use_server_engines_and_include_synthetic_provider() {
        use desk_protocol::{ImageEngineInfo, ImageEnginesResponse};

        let report = ImageEnginesResponse {
            engines: vec![
                ImageEngineInfo {
                    id: "acme-ai".to_string(),
                    label: "Acme Image".to_string(),
                    available: true,
                    reason: None,
                    default_model: None,
                },
                ImageEngineInfo {
                    id: "gemini".to_string(),
                    label: "Gemini".to_string(),
                    available: false,
                    reason: None,
                    default_model: None,
                },
            ],
            active: None,
            daily_cap: None,
            usage: None,
        };
        let choices = resolve_image_engine_choices(Some(&report), "acme-ai", NaraDisplayLang::En);
        assert_eq!(
            choices,
            vec![
                ("auto".to_string(), "Auto".to_string()),
                ("acme-ai".to_string(), "Acme Image".to_string()),
                ("gemini".to_string(), "Gemini".to_string()),
                ("none".to_string(), "Off".to_string()),
            ]
        );
        let fallback = resolve_image_engine_choices(None, "acme-fallback", NaraDisplayLang::En);
        assert_eq!(
            fallback,
            vec![
                ("auto".to_string(), "Auto".to_string()),
                ("acme-fallback".to_string(), "acme-fallback".to_string()),
                ("none".to_string(), "Off".to_string()),
            ]
        );
    }

    #[test]
    fn projects_modes_edit_gate_and_code_scope_glob_validation() {
        let mut proj = Project {
            id: "p1".to_string(),
            name: "P1".to_string(),
            slug: "p1".to_string(),
            path: "/tmp/p1".to_string(),
            is_git_repo: true,
            project_mode: Some("coding".to_string()),
            code_scope_globs: Vec::new(),
            default_branch: None,
            default_provider: None,
            default_model: None,
            default_effort: None,
            default_accounts: Default::default(),
            autonomy: None,
            autonomy_mode: String::new(),
            factory_limits: None,
            pinned: false,
            sort_order: 0,
            kind: "local".to_string(),
            github: None,
            created_at: String::new(),
            updated_at: String::new(),
            archived_at: None,
            kill_switch: false,
        };
        assert!(can_edit_project_mode(
            true,
            &proj,
            SecretRequestSettingAccess::LocalOwner
        ));
        assert!(!can_edit_project_mode(
            false,
            &proj,
            SecretRequestSettingAccess::LocalOwner
        ));
        assert!(!can_edit_project_mode(
            true,
            &proj,
            SecretRequestSettingAccess::Remote
        ));
        assert!(!can_edit_project_mode(
            true,
            &proj,
            SecretRequestSettingAccess::ReadOnly
        ));
        assert!(!can_edit_project_mode(
            true,
            &proj,
            SecretRequestSettingAccess::Disconnected
        ));
        proj.project_mode = Some("unknown".to_string());
        assert!(!can_edit_project_mode(
            true,
            &proj,
            SecretRequestSettingAccess::LocalOwner
        ));
        proj.project_mode = None;
        assert!(!can_edit_project_mode(
            true,
            &proj,
            SecretRequestSettingAccess::LocalOwner
        ));

        assert_eq!(
            parse_and_validate_code_scope_globs("src/**, apps/web/**\npackages/lib/**"),
            Ok(vec![
                "src/**".to_string(),
                "apps/web/**".to_string(),
                "packages/lib/**".to_string(),
            ])
        );
        assert!(parse_and_validate_code_scope_globs("  , \n ").is_err());
        assert!(parse_and_validate_code_scope_globs("/abs/**, src/**").is_err());
        assert!(parse_and_validate_code_scope_globs("src/../secret/**").is_err());
        assert!(parse_and_validate_code_scope_globs("..").is_err());
        assert_eq!(
            parse_and_validate_code_scope_globs("docs..v2/**"),
            Ok(vec!["docs..v2/**".to_string()])
        );
        assert_eq!(
            parse_and_validate_code_scope_globs(
                "src/**/*.{rs,ts}, apps/{web,api}/**/*.{ts,tsx}\npackages/core/**"
            ),
            Ok(vec![
                "src/**/*.{rs,ts}".to_string(),
                "apps/{web,api}/**/*.{ts,tsx}".to_string(),
                "packages/core/**".to_string(),
            ])
        );
        assert_eq!(
            parse_and_validate_code_scope_globs("src/**/*.{rs,{ts,tsx}}\nlib/**, docs/**"),
            Ok(vec![
                "src/**/*.{rs,{ts,tsx}}".to_string(),
                "lib/**".to_string(),
                "docs/**".to_string(),
            ])
        );
        assert_eq!(
            parse_and_validate_code_scope_globs("src/**/{unclosed\napps/web/**, docs/**"),
            Ok(vec![
                "src/**/{unclosed".to_string(),
                "apps/web/**".to_string(),
                "docs/**".to_string(),
            ])
        );
    }

    #[test]
    fn code_scope_globs_sync_on_project_switch_and_patch_clears_unknown_mode() {
        let proj_a = Project {
            id: "p-a".to_string(),
            name: "A".to_string(),
            slug: "a".to_string(),
            path: "/tmp/a".to_string(),
            is_git_repo: true,
            project_mode: Some("mixed".to_string()),
            code_scope_globs: vec!["src/**/*.{rs,ts}".to_string()],
            default_branch: Some("main".to_string()),
            default_provider: None,
            default_model: None,
            default_effort: None,
            default_accounts: Default::default(),
            autonomy: None,
            autonomy_mode: String::new(),
            factory_limits: None,
            pinned: false,
            sort_order: 0,
            kind: "local".to_string(),
            github: None,
            created_at: String::new(),
            updated_at: String::new(),
            archived_at: None,
            kill_switch: false,
        };
        let proj_b = Project {
            id: "p-b".to_string(),
            name: "B".to_string(),
            path: "/tmp/b".to_string(),
            project_mode: Some("general".to_string()),
            code_scope_globs: vec!["docs/**".to_string()],
            ..proj_a.clone()
        };
        let projects = vec![proj_a.clone(), proj_b];
        let mut loaded_for = None;
        let mut input = ComposerBuffer::new();
        sync_project_code_scope_globs_state(
            Some("p-a"),
            &projects,
            &mut loaded_for,
            &mut input,
            false,
        );
        assert_eq!(loaded_for.as_deref(), Some("p-a"));
        assert_eq!(input.text(), "src/**/*.{rs,ts}");
        assert!(!is_selected_project_general(Some("p-a"), &projects));

        input.replace_text_in_range(None, "edited/**");
        sync_project_code_scope_globs_state(
            Some("p-b"),
            &projects,
            &mut loaded_for,
            &mut input,
            true,
        );
        assert_eq!(loaded_for.as_deref(), Some("p-b"));
        assert_eq!(input.text(), "docs/**");
        assert!(is_selected_project_general(Some("p-b"), &projects));

        sync_project_code_scope_globs_state(None, &projects, &mut loaded_for, &mut input, true);
        assert_eq!(loaded_for, None);
        assert_eq!(input.text(), "");
        assert!(!is_selected_project_general(None, &projects));

        let mut patched = proj_a;
        patched.project_mode = Some("coding".to_string());
        let unknown_res = ProjectPatchResult {
            id: "p-a".to_string(),
            name: "A".to_string(),
            default_provider: None,
            default_model: None,
            default_effort: None,
            autonomy: None,
            autonomy_mode: String::new(),
            agent_ci_env: None,
            project_mode: None,
            code_scope_globs: Vec::new(),
        };
        apply_project_patch_fields(&mut patched, &unknown_res);
        assert_eq!(patched.project_mode, None);
        assert!(patched.code_scope_globs.is_empty());
        assert!(!can_edit_project_mode(
            true,
            &patched,
            SecretRequestSettingAccess::LocalOwner
        ));

        patched.project_mode = Some("coding".to_string());
        let invalid_res = ProjectPatchResult {
            project_mode: Some("unknown".to_string()),
            ..unknown_res
        };
        apply_project_patch_fields(&mut patched, &invalid_res);
        assert_eq!(patched.project_mode, None);
    }

    #[test]
    fn limit_resume_split_ui_requires_both_capabilities_and_support_field() {
        use desk_protocol::{
            CAPABILITIES_SCHEMA, CapabilityUnavailableReason,
            SESSIONS_LIMIT_RESET_NOTIFY_CAPABILITY_ID, SESSIONS_LIMIT_RESUME_POLICY_CAPABILITY_ID,
        };

        let mut settings = SettingsDocument::default();
        assert_eq!(settings.sessions.limit_resume_mode, None);
        assert!(!limit_resume_split_ui_enabled(None, &settings));

        let mut caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            ..Default::default()
        };
        caps.items.insert(
            SESSIONS_LIMIT_RESUME_POLICY_CAPABILITY_ID.to_string(),
            CapabilityState::Available,
        );
        caps.items.insert(
            SESSIONS_LIMIT_RESET_NOTIFY_CAPABILITY_ID.to_string(),
            CapabilityState::Available,
        );
        assert!(
            !limit_resume_split_ui_enabled(Some(&caps), &settings),
            "must stay closed without sessions.limitResumeMode support field"
        );

        settings.sessions.limit_resume_mode = Some(LimitResumeMode::Notify);
        assert!(limit_resume_split_ui_enabled(Some(&caps), &settings));

        caps.items.insert(
            SESSIONS_LIMIT_RESET_NOTIFY_CAPABILITY_ID.to_string(),
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            },
        );
        assert!(!limit_resume_split_ui_enabled(Some(&caps), &settings));

        assert_eq!(
            build_sessions_auto_retry_patch(false, false, Some(LimitResumeMode::AutoResume)),
            json!({ "sessions": { "autoRetry": false } })
        );
        assert_eq!(
            build_sessions_auto_retry_patch(true, false, Some(LimitResumeMode::AutoResume)),
            json!({ "sessions": { "autoRetry": false, "limitResumeMode": "auto_resume" } })
        );
        assert_eq!(
            build_sessions_auto_retry_patch(true, true, Some(LimitResumeMode::AutoResume)),
            json!({ "sessions": { "autoRetry": true } })
        );
    }

    #[test]
    fn pending_patch_queue_rolls_back_limit_resume_mode_and_transient_retry_on_error() {
        let mut queue = PendingPatchQueue::default();
        let mut current = SettingsDocument::default();
        let mut confirmed = SettingsDocument::default();
        confirmed.sessions.limit_resume_mode = Some(LimitResumeMode::Notify);
        confirmed.sessions.auto_retry = true;
        current.sessions.limit_resume_mode = Some(LimitResumeMode::AutoResume);
        current.sessions.auto_retry = false;
        let mut style_ui = ResponseStyleUiState::default();

        queue.push(PendingSettingsPatchKind::LimitResumeMode {
            requested: LimitResumeMode::AutoResume,
        });
        queue.push(PendingSettingsPatchKind::TransientAutoRetry { requested: false });
        assert!(queue.has_limit_resume_mode());
        assert!(queue.has_transient_auto_retry());

        let popped_mode = queue.resolve_patch_error(&mut current, &confirmed, &mut style_ui);
        assert_eq!(
            popped_mode,
            Some(PendingSettingsPatchKind::LimitResumeMode {
                requested: LimitResumeMode::AutoResume
            })
        );
        assert_eq!(
            current.sessions.limit_resume_mode,
            Some(LimitResumeMode::Notify)
        );
        assert!(!current.sessions.auto_retry);

        let popped_retry = queue.resolve_patch_error(&mut current, &confirmed, &mut style_ui);
        assert_eq!(
            popped_retry,
            Some(PendingSettingsPatchKind::TransientAutoRetry { requested: false })
        );
        assert!(current.sessions.auto_retry);
    }
}
