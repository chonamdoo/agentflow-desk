use crate::theme::{component_size, dim, opacity};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::bots::{BotMessagePhase, BotSubagentConfig, BotSubagentSpec, is_final_phase};
use desk_protocol::realtime::{BotChatPhase, BotChatProgress};
use desk_protocol::{
    ActiveComputerSessionDto, AutomationItemRecord, BotApprovalCard, BotBrowserScreenshotEvent,
    BotBrowserStepEvent, BotBrowserWallEvent, BotCapability, BotChannelBinding,
    BotChannelBindingMode, BotIntegrationAuthKind, BotIntegrationRecord, BotProviderBinding,
    BotProviderPreference, BotResponseStreamCleaner, BotRoutineSummary, BotSkillItem, BotToneFile,
    BotWorkloadScope, ComputerStatusDto, ExternalConnectorStatus, GenUiBlock, GenUiField, HostMode,
    McpPreviewServer, ProviderRegistry, QaJobState, QaPlatform, QaRequest, QaRequestState,
    QaVerdict, QuietRunAction, QuietRunWatcher, RecoveryDecision, RecoveryFailureKind,
    RecoveryPolicy, RoomDetail, RoomMemberRef, RoomMessage, RoomMessagesPage, RoomMode,
    RoomProgressEvent, RoomReplyTarget, RoomSendMode, RoomSummary, SendRoomMessageRequest,
    SessionLiveness, ToolOutputBlobResponse, UntrustedWebSnippet, UpdateRoomRequest,
    WorkflowDefinitionRecord, WorkflowDryRunResponse, WorkflowRunRecord, WorkflowRunStepsResponse,
    clean_bot_response, extract_untrusted_web_snippets, is_broken_stream, is_target_fence_info,
    merge_room_messages_page, project_bot_liveness, read_firing,
};
use desk_protocol::{
    BotDirectWriteScope, BotSummary, BotWriteScopeReason, EffectiveWriteScopeView,
};
use gpui::{
    Animation, AnimationExt, AnyElement, AnyView, App, Bounds, ClipboardItem, Context, Corner,
    CursorStyle, DispatchPhase, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    ExternalPaths, FocusHandle, Focusable, FontWeight, Hitbox, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, ListAlignment, ListOffset, ListState,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    ScrollHandle, ScrollWheelEvent, SharedString, Styled, StyledText, TextAlign, UTF16Selection,
    Window, WrappedLine, actions, anchored, deferred, div, list, prelude::*, px, rgb, rgba, size,
};

use crate::backend::BotChatSettings;

#[path = "bot_workflows_view.rs"]
mod bot_workflows_view;
use crate::bot_avatars::{
    ResolvedBotAvatar, render_composite_group_avatar, render_resolved_bot_avatar,
    resolve_bot_avatar,
};
use crate::composer::{
    COMPOSER_MAX_HEIGHT_PX, ComposerAttachment, ComposerBuffer, ComposerDragState, CursorBlink,
    add_composer_attachments, add_composer_clipboard_images, build_composer_text_runs,
    clamp_composer_scroll, cleanup_clipboard_temp_attachment, clipboard_item_images,
    compose_prompt_with_attachments, compute_wrapped_caret, hit_test_wrapped_lines,
    paint_wrapped_selection, remove_composer_attachment, render_attach_button,
    render_attachment_chips, render_composer_card, visual_vertical_move_utf8,
};
use crate::connections_pane::connector_kind_label;
use crate::evidence_decision_card::BlockProvenance;
use crate::features::qa::state::{
    OverallQaVerdict, QaSessionCapability, attempt_reason_code, blocked_reason_info,
    can_approve_qa_request, can_discard_qa, compute_qa_overall_verdict,
    latest_attempt_for_platform,
};
use crate::genui_view::{
    GenUiCallbacks, GenUiChoiceHandler, GenUiFormSubmitHandler, GenUiLayoutProbe,
    GenUiRenderContext, GenUiToggleHandler, RoomActionProposalClick,
    RoomActionProposalClickHandler, RoomActionProposalRenderCtx, parse_inline_a2ui_block,
    render_genui_block, render_room_action_proposal_card,
};
use crate::icons::{IconName, icon_svg};
use crate::media_preview::{
    OpenImagePreviewHandler, OpenLoopbackUrlHandler, extract_chat_media_references,
    render_chat_image_gallery, render_chat_loopback_links,
};
use crate::model_picker::{
    ModelPickerHandlers, ModelPickerPopover, ModelSelection, PickerProvider, effort_label_ko,
    format_picker_trigger_label, normalize_selection, render_model_picker_anchored_overlay,
    render_model_picker_fallback_overlay, render_model_picker_popover, render_model_picker_trigger,
};
use crate::selectable_text::{
    ChatTextSelection, ContextMenuTarget, SelectableLinkClickHandler, SelectableText,
    SharedChatTextSelection, context_menu_divider, context_menu_item, context_menu_section_label,
    excerpt_for_followup, make_block_id, matches_chat_search, render_copy_chip,
    selection_highlight_color,
};
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, amber_rimmed_card, danger_pill_colors,
    dashed_unfilled_pill, motion, primary_action_style, radius, space, spacing, status_badge,
    status_pill, type_scale,
};
use crate::thread_pane::{
    MarkdownBlockStyle, MarkdownBlockTextCtx, MessageBlock, StreamingMarkdownCache,
    THREAD_READING_MAX_WIDTH_PX, open_safe_markdown_link, parse_message_blocks,
    parse_streaming_message_blocks, render_composer_stop_button, render_inline_markdown_with_links,
    render_markdown_blockquote_block, render_markdown_heading_block, render_markdown_list_block,
    render_markdown_table_block,
};
use crate::ui_components::{
    BotCallDisplayKind, BotCallToggleHandler, BotChatToolEventPayload, BotExecutionMode,
    BotMentionCandidate, MentionSegment, UserMessageBubbleStyle, apply_at_mention,
    explain_bot_approval_reason_ko, extract_at_mention_query, filter_mention_candidates,
    format_bot_model_badge, format_provider_display_name, parse_bot_call_events,
    parse_mention_segments, render_approval_reason_callout, render_bot_call_row,
    render_bot_mention_popup, render_bot_model_badge, render_mcp_preview_tray,
    render_user_message_bubble, render_user_message_with_mentions, render_wrap_chip_row,
    truncate_utf8_chars,
};
use crate::working_card::{
    WORKING_LATE_THRESHOLD_MS, WorkingBotIdentity, WorkingCardCallbacks, WorkingCardData,
    WorkingDetails, WorkingHeaderKind, WorkingRoomData, WorkingRoomEntry, WorkingStage,
    WorkingStep, WorkingStepKind, WorkingVisualState, default_failed_note, default_late_note,
    default_stopped_note, format_done_summary, render_working_card, render_working_room,
};

actions!(
    bots_pane,
    [
        BotsComposerPaste,
        BotsCopySelection,
        BotsCutSelection,
        BotsSelectAll,
        BotsFindInChat
    ]
);

const INSPECTOR_WIDTH_PX: f32 = 296.0;
const COMPOSER_FONT_SIZE_PX: f32 = type_scale::BODY;
const COMPOSER_LINE_HEIGHT_PX: f32 = type_scale::LH_BODY;
const COMPOSER_PAD_X_PX: f32 = 0.0;
const COMPOSER_PAD_Y_PX: f32 = space::S1_5U;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BotsInspectorTab {
    #[default]
    Overview,
    Permissions,
    History,
}

impl BotsInspectorTab {
    pub const ALL: [Self; 3] = [Self::Overview, Self::Permissions, Self::History];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "개요",
            Self::Permissions => "권한",
            Self::History => "기록",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotApprovalMode {
    AskEveryTime,
    DraftOnly,
    AllowListed,
    AskDangerousOnly,
}

impl BotApprovalMode {
    pub const ALL: [Self; 4] = [
        Self::AskEveryTime,
        Self::DraftOnly,
        Self::AllowListed,
        Self::AskDangerousOnly,
    ];

    pub fn from_bot(approval_mode: Option<&str>, autonomy_level: u8) -> Self {
        if let Some(raw) = approval_mode {
            match raw.trim().to_ascii_lowercase().as_str() {
                "ask_every_time"
                | "ask"
                | "manual"
                | "매번 묻기"
                | "매번 확인"
                | "할 때마다 물어봄" => {
                    return Self::AskEveryTime;
                }
                "auto_review"
                | "draft_only"
                | "review"
                | "policy"
                | "자동 검토"
                | "위험할 때만 확인"
                | "초안만 만들고 멈춤" => {
                    return Self::DraftOnly;
                }
                "allow_listed"
                | "do_not_ask"
                | "auto"
                | "preapproved"
                | "autonomous"
                | "묻지 않음"
                | "바로 실행"
                | "정해 둔 것만 알아서" => {
                    if autonomy_level >= 3 {
                        return Self::AskDangerousOnly;
                    }
                    return Self::AllowListed;
                }
                "ask_dangerous_only"
                | "ask_dangerous"
                | "delegated"
                | "맡김"
                | "맡김 — 위험한 것만 물어봄" => {
                    return Self::AskDangerousOnly;
                }
                _ => {}
            }
        }
        match autonomy_level {
            0 => Self::AskEveryTime,
            1 => Self::DraftOnly,
            2 => Self::AllowListed,
            _ => Self::AskDangerousOnly,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AskEveryTime => "할 때마다 물어봄",
            Self::DraftOnly => "초안만 만들고 멈춤",
            Self::AllowListed => "정해 둔 것만 알아서",
            Self::AskDangerousOnly => "맡김 — 위험한 것만 물어봄",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::AskEveryTime => "물어봄",
            Self::DraftOnly => "초안까지",
            Self::AllowListed => "정해 둔 것만",
            Self::AskDangerousOnly => "맡김",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::AskEveryTime => "바깥에 무언가를 남기는 동작은 전부 먼저 묻습니다.",
            Self::DraftOnly => "만들어 두기까지 하고, 내보내지는 않습니다.",
            Self::AllowListed => "허용해 둔 동작은 묻지 않고, 나머지는 묻습니다.",
            Self::AskDangerousOnly => "돈·삭제·자격 증명만 남기고 알아서 합니다.",
        }
    }

    pub fn wire_value(self) -> &'static str {
        match self {
            Self::AskEveryTime => "ask_every_time",
            Self::DraftOnly => "auto_review",
            Self::AllowListed => "do_not_ask",
            Self::AskDangerousOnly => "ask_dangerous_only",
        }
    }

    pub fn autonomy_level(self) -> u8 {
        match self {
            Self::AskEveryTime => 0,
            Self::DraftOnly => 1,
            Self::AllowListed => 2,
            Self::AskDangerousOnly => 3,
        }
    }

    pub fn tone(self) -> StatusTone {
        match self {
            Self::AskEveryTime => StatusTone::Needs,
            Self::DraftOnly => StatusTone::Running,
            Self::AllowListed | Self::AskDangerousOnly => StatusTone::Done,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotWriteMode {
    ReadOnly,
    WorkspaceWrite,
}

impl BotWriteMode {
    pub const ALL: [Self; 2] = [Self::ReadOnly, Self::WorkspaceWrite];

    pub fn from_wire(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("workspace_write") => Self::WorkspaceWrite,
            _ => Self::ReadOnly,
        }
    }

    pub fn wire_value(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::WorkspaceWrite => "workspace_write",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "읽기 전용",
            Self::WorkspaceWrite => "작업 폴더 수정",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ReadOnly => "파일 읽기·분석만 합니다.",
            Self::WorkspaceWrite => {
                "전용 작업 폴더 안에서 파일을 만들고 수정합니다. 프로젝트 저장소 안에서는 읽기 전용입니다."
            }
        }
    }

    pub fn tone(self) -> StatusTone {
        match self {
            Self::ReadOnly => StatusTone::Idle,
            Self::WorkspaceWrite => StatusTone::Done,
        }
    }
}

pub const WRITE_SCOPE_ROW_LABEL: &str = "기본 1:1 대화 권한";
pub const WRITE_SCOPE_NOTICE_REPO_TREE: &str = "프로젝트 저장소에 연결된 봇은 1:1 대화에서 읽기 전용으로 동작합니다. 저장소를 바꾸려면 코딩 작업으로 맡기세요.";
pub const WRITE_SCOPE_NOTICE_UNAVAILABLE: &str = "이 프로바이더는 읽기 전용 실행을 지원하지 않아 이 봇의 1:1 대화를 시작할 수 없습니다. Claude나 Codex를 고르세요.";
pub const WRITE_SCOPE_NOTICE_UNAVAILABLE_REPO_TREE: &str = "프로젝트 저장소에 연결된 봇은 1:1 대화를 읽기 전용으로만 실행하는데, 이 프로바이더는 읽기 전용 실행을 지원하지 않아 시작할 수 없습니다. Claude나 Codex로 바꾸세요.";
pub const WRITE_SCOPE_NOTICE_UNAVAILABLE_UNVERIFIED: &str = "작업 폴더를 확인하지 못해 이 봇의 1:1 대화는 읽기 전용으로만 실행하는데, 이 프로바이더는 읽기 전용 실행을 지원하지 않아 시작할 수 없습니다. Claude나 Codex로 바꾸세요.";
pub const WRITE_SCOPE_NOTICE_UNVERIFIED: &str =
    "작업 폴더를 확인하지 못해 이 봇의 1:1 대화는 읽기 전용으로 동작합니다.";
pub const WRITE_SCOPE_NOTICE_UNRECOGNIZED: &str = "이 앱이 알아보지 못하는 권한 값이라 읽기 전용으로 표시합니다. 앱을 최신 버전으로 업데이트하세요.";
pub const WRITE_SCOPE_NOTICE_READ_ONLY_MISMATCH: &str =
    "이 봇의 1:1 대화는 설정과 달리 읽기 전용으로 동작합니다.";
pub const WRITE_SCOPE_NOTICE_WRITE_MISMATCH: &str =
    "이 봇의 1:1 대화는 설정과 달리 작업 폴더 수정이 허용됩니다.";
pub const WRITE_SCOPE_SESSION_NOTE: &str =
    "딥 드릴 설정을 바꿔서 이 봇의 1:1 대화 권한이 위와 다를 수 있습니다.";
const WRITE_SCOPE_UNAVAILABLE_LABEL: &str = "사용할 수 없음";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectiveWriteScopeLine {
    pub label: &'static str,
    pub notice: Option<&'static str>,
}

pub fn effective_write_scope_line(
    configured: BotWriteMode,
    scope: Option<&EffectiveWriteScopeView>,
) -> Option<EffectiveWriteScopeLine> {
    let line = match scope? {
        EffectiveWriteScopeView::Known(known) => match &known.direct {
            BotDirectWriteScope::WorkspaceWrite => EffectiveWriteScopeLine {
                label: BotWriteMode::WorkspaceWrite.label(),
                notice: (configured != BotWriteMode::WorkspaceWrite)
                    .then_some(WRITE_SCOPE_NOTICE_WRITE_MISMATCH),
            },
            BotDirectWriteScope::ReadOnly { reason } => EffectiveWriteScopeLine {
                label: BotWriteMode::ReadOnly.label(),
                notice: match reason {
                    BotWriteScopeReason::AsConfigured => (configured != BotWriteMode::ReadOnly)
                        .then_some(WRITE_SCOPE_NOTICE_READ_ONLY_MISMATCH),
                    BotWriteScopeReason::RepoTree => Some(WRITE_SCOPE_NOTICE_REPO_TREE),
                    BotWriteScopeReason::WorkspaceUnverified => Some(WRITE_SCOPE_NOTICE_UNVERIFIED),
                },
            },
            BotDirectWriteScope::Unavailable { reason, .. } => EffectiveWriteScopeLine {
                label: WRITE_SCOPE_UNAVAILABLE_LABEL,
                notice: Some(match reason {
                    BotWriteScopeReason::RepoTree => WRITE_SCOPE_NOTICE_UNAVAILABLE_REPO_TREE,
                    BotWriteScopeReason::WorkspaceUnverified => {
                        WRITE_SCOPE_NOTICE_UNAVAILABLE_UNVERIFIED
                    }
                    _ => WRITE_SCOPE_NOTICE_UNAVAILABLE,
                }),
            },
        },
        EffectiveWriteScopeView::Unrecognized(_) => EffectiveWriteScopeLine {
            label: BotWriteMode::ReadOnly.label(),
            notice: Some(WRITE_SCOPE_NOTICE_UNRECOGNIZED),
        },
    };
    Some(line)
}

pub fn write_scope_session_note(
    configured: BotWriteMode,
    bot_default: bool,
    session: bool,
) -> Option<&'static str> {
    (configured == BotWriteMode::WorkspaceWrite && bot_default != session)
        .then_some(WRITE_SCOPE_SESSION_NOTE)
}

pub fn effective_write_scope_raw(scope: Option<&EffectiveWriteScopeView>) -> String {
    scope
        .and_then(|scope| serde_json::to_string(scope).ok())
        .unwrap_or_else(|| "-".to_string())
}

pub fn inspector_width_px(viewport_width: f32) -> f32 {
    let pane_w = (viewport_width - 260.0).max(320.0);
    if pane_w < 780.0 {
        (pane_w * 0.36).clamp(220.0, INSPECTOR_WIDTH_PX)
    } else {
        INSPECTOR_WIDTH_PX
    }
}

fn render_effective_write_scope(
    configured: BotWriteMode,
    scope: Option<&EffectiveWriteScopeView>,
    session_note: Option<&'static str>,
    palette: &'static ThemePalette,
    probe: Option<LayoutProbe>,
) -> Option<gpui::Div> {
    let line = effective_write_scope_line(configured, scope)?;
    let head = div()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .when_some(probe, |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = probe.lock() {
                    if let Some(b) = children.first().copied() {
                        map.insert("bots-write-scope-effective", b);
                    }
                    match children.get(1).copied() {
                        Some(b) => {
                            map.insert("bots-write-scope-notice", b);
                        }
                        None => {
                            map.remove("bots-write-scope-notice");
                        }
                    }
                }
            })
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S1_5U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .child(WRITE_SCOPE_ROW_LABEL)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(line.label),
                ),
        )
        .when_some(line.notice, |el, notice| {
            el.child(
                div()
                    .id("bots-write-scope-notice")
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(palette.tint_bg(palette.tone_hex(StatusTone::Needs)))
                    .border_1()
                    .border_color(palette.tint_border(palette.tone_hex(StatusTone::Needs)))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg))
                    .child(notice),
            )
        });
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(head)
            .when_some(session_note, |el, note| {
                el.child(
                    div()
                        .id("bots-write-scope-session-note")
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(note),
                )
            }),
    )
}

/// Default page size when fetching initial or older bot/room transcript pages.
pub const DEFAULT_TRANSCRIPT_PAGE_LIMIT: usize = 40;
/// Maximum number of inactive bot/room transcripts kept cached in memory.
pub const MAX_INACTIVE_TRANSCRIPTS: usize = 5;
/// Maximum number of messages kept per inactive bot/room transcript.
pub const MAX_INACTIVE_MESSAGES_PER_TRANSCRIPT: usize = 200;
/// Maximum cumulative byte budget for inactive cached transcripts (`32 MiB`).
pub const MAX_INACTIVE_TRANSCRIPT_BYTES: usize = 32 * 1024 * 1024;
/// Maximum inline preview size for truncated tool outputs (`16 KiB`).
pub const TOOL_OUTPUT_PREVIEW_MAX_BYTES: usize = 16 * 1024;

/// Callback invoked to load a cursor-paged 1:1 bot transcript page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotMessagesPageRequest {
    pub bot_id: String,
    pub conversation_id: Option<String>,
    pub before_seq: Option<String>,
    pub limit: usize,
    pub request_generation: Option<u64>,
}

pub type LoadBotMessagesPageHandler = Arc<dyn Fn(BotMessagesPageRequest) + Send + Sync>;
/// Callback invoked to load a cursor-paged group room transcript page.
pub type LoadRoomMessagesPageHandler = Arc<dyn Fn(String, Option<String>, usize) + Send + Sync>;
/// Callback invoked to load a truncated tool output blob on demand.
pub type LoadToolOutputBlobHandler = Arc<dyn Fn(String) + Send + Sync>;

/// Cursor-paged 1:1 bot chat page update applied to [`BotsPane`].
#[derive(Debug, Clone)]
pub struct BotMessagesPageUpdate {
    pub requested_at: Instant,
    pub request_generation: Option<u64>,
    pub requested_conversation_id: Option<String>,
    pub response_conversation_id: Option<String>,
    pub before_seq: Option<String>,
    pub messages: Vec<BotChatMessageView>,
    pub has_more: bool,
    pub next_before_seq: Option<String>,
}

/// Pagination cursor state for a 1:1 bot or group room transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranscriptPagingState {
    pub has_more: bool,
    pub next_before_seq: Option<String>,
    pub loading_older: bool,
    pub in_flight_before_seq: Option<String>,
    pub in_flight_conversation_id: Option<String>,
    pub paging_epoch: u64,
}

fn parse_decimal_cursor_u128(raw: Option<&str>) -> Option<u128> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<u128>().ok())
}

fn min_decimal_cursor(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(left), Some(right)) => {
            match (
                parse_decimal_cursor_u128(Some(left.as_str())),
                parse_decimal_cursor_u128(Some(right.as_str())),
            ) {
                (Some(lv), Some(rv)) => {
                    if lv <= rv {
                        Some(left)
                    } else {
                        Some(right)
                    }
                }
                _ => Some(left),
            }
        }
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    }
}

/// Converts a raw tool-output fetch error into plain Korean copy without exposing raw HTTP status codes (`ADR-0003`).
pub fn humanize_tool_blob_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("404") || lower.contains("not_found") || lower.contains("not found") {
        "저장된 전체 출력을 찾을 수 없습니다.".to_string()
    } else if lower.contains("timeout")
        || lower.contains("timed out")
        || lower.contains("connect")
        || lower.contains("connection")
        || lower.contains("network")
    {
        "서버와 연결할 수 없어 전체 출력을 불러오지 못했습니다. 잠시 후 다시 시도해 주세요."
            .to_string()
    } else {
        "전체 출력을 불러오지 못했습니다. 잠시 후 다시 시도해 주세요.".to_string()
    }
}

/// Converts a raw transcript page-load error into plain Korean copy without exposing raw HTTP status codes (`ADR-0003`).
pub fn humanize_history_page_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("timeout")
        || lower.contains("timed out")
        || lower.contains("connect")
        || lower.contains("connection")
        || lower.contains("network")
    {
        "서버와 연결할 수 없어 이전 대화를 불러오지 못했습니다. 잠시 후 다시 시도해 주세요."
            .to_string()
    } else {
        "이전 대화를 불러오지 못했습니다. 잠시 후 다시 시도해 주세요.".to_string()
    }
}

/// Cache key distinguishing inactive 1:1 bot and group room transcripts for Dual LRU eviction.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TranscriptCacheKey {
    Bot(String),
    Room(String),
}

/// On-demand loading state for a truncated tool output blob (`GET /api/bots/tool-output/:blobId`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolOutputBlobViewState {
    Loading,
    Loaded {
        content: String,
        byte_len: u64,
        truncated: bool,
        expanded: bool,
    },
    Error(String),
}

/// Mutable transcript and blob stores passed to [`TranscriptLruCache::enforce_caps`].
pub struct TranscriptCacheStores<'a> {
    pub messages_by_bot: &'a mut HashMap<String, Vec<BotChatMessageView>>,
    pub room_details: &'a mut HashMap<String, RoomDetail>,
    pub bot_paging: &'a mut HashMap<String, TranscriptPagingState>,
    pub room_paging: &'a mut HashMap<String, TranscriptPagingState>,
    pub tool_output_blobs: &'a mut HashMap<String, ToolOutputBlobViewState>,
    pub tool_output_blobs_order: &'a mut VecDeque<String>,
}

/// Estimates heap and struct memory usage of cached tool output blobs for the 32 MiB LRU budget.
pub fn estimate_tool_output_blobs_bytes(blobs: &HashMap<String, ToolOutputBlobViewState>) -> usize {
    blobs
        .iter()
        .map(|(k, v)| {
            let value_bytes = match v {
                ToolOutputBlobViewState::Loading => 32,
                ToolOutputBlobViewState::Loaded { content, .. } => content.len() + 64,
                ToolOutputBlobViewState::Error(msg) => msg.len() + 48,
            };
            k.len() + value_bytes
        })
        .sum()
}

fn collect_referenced_blob_ids(
    messages_by_bot: &HashMap<String, Vec<BotChatMessageView>>,
    room_details: &HashMap<String, RoomDetail>,
) -> HashSet<String> {
    let mut referenced = HashSet::new();
    for msgs in messages_by_bot.values() {
        for msg in msgs {
            if let Some(id) = msg
                .tool_output_blob_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                referenced.insert(id.to_string());
            }
        }
    }
    for detail in room_details.values() {
        for msg in &detail.messages {
            if let Some(id) = msg
                .tool_output_blob_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                referenced.insert(id.to_string());
            }
            for ev in &msg.tool_events {
                if let Some(obj) = ev.as_object()
                    && let Some(id) = obj
                        .get("toolOutputBlobId")
                        .or_else(|| obj.get("tool_output_blob_id"))
                        .or_else(|| obj.get("blobRef"))
                        .or_else(|| obj.get("blob_ref"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    referenced.insert(id.to_string());
                }
            }
        }
    }
    referenced
}

/// Dual-cap LRU tracker enforcing both `5 × 200` message caps and `32 MiB` inactive + blob byte budget.
#[derive(Debug, Default)]
pub struct TranscriptLruCache {
    order: VecDeque<TranscriptCacheKey>,
}

impl TranscriptLruCache {
    pub fn touch(&mut self, key: TranscriptCacheKey) {
        self.order.retain(|existing| existing != &key);
        self.order.push_back(key);
    }

    pub fn remove(&mut self, key: &TranscriptCacheKey) {
        self.order.retain(|existing| existing != key);
    }

    /// Enforces `<= 200` messages per inactive entry, `<= 5` inactive transcripts, and `<= 32 MiB` total inactive + blob bytes.
    pub fn enforce_caps(
        &mut self,
        active: Option<&TranscriptCacheKey>,
        stores: &mut TranscriptCacheStores<'_>,
    ) -> Vec<TranscriptCacheKey> {
        for bot_id in stores.messages_by_bot.keys() {
            let key = TranscriptCacheKey::Bot(bot_id.clone());
            if !self.order.contains(&key) {
                self.order.push_back(key);
            }
        }
        for room_id in stores.room_details.keys() {
            let key = TranscriptCacheKey::Room(room_id.clone());
            if !self.order.contains(&key) {
                self.order.push_back(key);
            }
        }
        self.order.retain(|key| match key {
            TranscriptCacheKey::Bot(id) => stores.messages_by_bot.contains_key(id),
            TranscriptCacheKey::Room(id) => stores.room_details.contains_key(id),
        });

        for (bot_id, msgs) in stores.messages_by_bot.iter_mut() {
            let key = TranscriptCacheKey::Bot(bot_id.clone());
            if active == Some(&key) {
                continue;
            }
            if msgs.len() > MAX_INACTIVE_MESSAGES_PER_TRANSCRIPT {
                let excess = msgs.len() - MAX_INACTIVE_MESSAGES_PER_TRANSCRIPT;
                msgs.drain(..excess);
                let paging = stores.bot_paging.entry(bot_id.clone()).or_default();
                paging.has_more = true;
                paging.loading_older = false;
                paging.in_flight_before_seq = None;
                paging.paging_epoch = paging.paging_epoch.saturating_add(1);
                if let Some(oldest_cursor) = msgs.first().and_then(|m| m.page_seq.clone()) {
                    paging.next_before_seq = Some(oldest_cursor);
                }
            }
        }
        for (room_id, detail) in stores.room_details.iter_mut() {
            let key = TranscriptCacheKey::Room(room_id.clone());
            if active == Some(&key) {
                continue;
            }
            if detail.messages.len() > MAX_INACTIVE_MESSAGES_PER_TRANSCRIPT {
                let excess = detail.messages.len() - MAX_INACTIVE_MESSAGES_PER_TRANSCRIPT;
                detail.messages.drain(..excess);
                let paging = stores.room_paging.entry(room_id.clone()).or_default();
                paging.has_more = true;
                paging.loading_older = false;
                paging.in_flight_before_seq = None;
                paging.paging_epoch = paging.paging_epoch.saturating_add(1);
                if let Some(oldest_seq) = detail.messages.first().and_then(|m| m.seq_order) {
                    paging.next_before_seq = Some(oldest_seq.to_string());
                }
            }
        }

        let mut evicted = Vec::new();
        loop {
            let referenced_blobs =
                collect_referenced_blob_ids(stores.messages_by_bot, stores.room_details);
            stores
                .tool_output_blobs
                .retain(|blob_id, _| referenced_blobs.contains(blob_id));
            stores
                .tool_output_blobs_order
                .retain(|blob_id| stores.tool_output_blobs.contains_key(blob_id));

            let (inactive_count, inactive_bytes) = self.inactive_usage(
                active,
                stores.messages_by_bot,
                stores.room_details,
                stores.tool_output_blobs,
            );
            if inactive_count <= MAX_INACTIVE_TRANSCRIPTS
                && inactive_bytes <= MAX_INACTIVE_TRANSCRIPT_BYTES
            {
                break;
            }
            let victim_pos = self
                .order
                .iter()
                .position(|candidate| active != Some(candidate));
            if let Some(pos) = victim_pos
                && let Some(victim) = self.order.remove(pos)
            {
                match &victim {
                    TranscriptCacheKey::Bot(bot_id) => {
                        stores.messages_by_bot.remove(bot_id);
                        stores.bot_paging.remove(bot_id);
                    }
                    TranscriptCacheKey::Room(room_id) => {
                        stores.room_details.remove(room_id);
                        stores.room_paging.remove(room_id);
                    }
                }
                evicted.push(victim);
                continue;
            }
            if inactive_bytes > MAX_INACTIVE_TRANSCRIPT_BYTES {
                let oldest_blob = stores
                    .tool_output_blobs_order
                    .pop_front()
                    .or_else(|| stores.tool_output_blobs.keys().next().cloned());
                if let Some(blob_id) = oldest_blob {
                    stores.tool_output_blobs.remove(&blob_id);
                    continue;
                }
            }
            break;
        }
        evicted
    }

    pub fn inactive_usage(
        &self,
        active: Option<&TranscriptCacheKey>,
        messages_by_bot: &HashMap<String, Vec<BotChatMessageView>>,
        room_details: &HashMap<String, RoomDetail>,
        tool_output_blobs: &HashMap<String, ToolOutputBlobViewState>,
    ) -> (usize, usize) {
        let mut count = 0usize;
        let mut bytes = estimate_tool_output_blobs_bytes(tool_output_blobs);
        for key in &self.order {
            if active == Some(key) {
                continue;
            }
            match key {
                TranscriptCacheKey::Bot(bot_id) => {
                    if let Some(msgs) = messages_by_bot.get(bot_id) {
                        count += 1;
                        bytes = bytes.saturating_add(estimate_bot_transcript_bytes(msgs));
                    }
                }
                TranscriptCacheKey::Room(room_id) => {
                    if let Some(detail) = room_details.get(room_id) {
                        count += 1;
                        bytes = bytes.saturating_add(estimate_room_transcript_bytes(detail));
                    }
                }
            }
        }
        (count, bytes)
    }
}

/// Estimates heap and struct memory usage of cached 1:1 bot messages for the 32 MiB LRU budget.
pub fn estimate_bot_transcript_bytes(messages: &[BotChatMessageView]) -> usize {
    messages
        .iter()
        .map(|m| {
            let tool_bytes: usize = m
                .tool_events
                .iter()
                .map(|t| {
                    t.tool.len()
                        + t.name.as_deref().map_or(0, str::len)
                        + t.detail.as_deref().map_or(0, str::len)
                        + t.summary.as_deref().map_or(0, str::len)
                        + 64
                })
                .sum();
            std::mem::size_of::<BotChatMessageView>()
                + m.message_id.len()
                + m.role.len()
                + m.content.len()
                + m.created_label.as_deref().map_or(0, str::len)
                + m.page_seq.as_deref().map_or(0, str::len)
                + m.tool_output_blob_id.as_deref().map_or(0, str::len)
                + m.work_titles.iter().map(String::len).sum::<usize>()
                + tool_bytes
        })
        .sum()
}

/// Estimates heap and struct memory usage of a cached group room transcript for the 32 MiB LRU budget.
pub fn estimate_room_transcript_bytes(detail: &RoomDetail) -> usize {
    detail
        .messages
        .iter()
        .map(|m| {
            let tool_bytes: usize = m.tool_events.iter().map(|v| v.to_string().len()).sum();
            std::mem::size_of::<RoomMessage>()
                + m.message_id.len()
                + m.room_id.len()
                + m.content.len()
                + m.handoff_summary.as_deref().map_or(0, str::len)
                + m.tool_output_blob_id.as_deref().map_or(0, str::len)
                + tool_bytes
        })
        .sum()
}

/// Computes the post-prepend `ListOffset` that pins the previously visible row at the exact same pixel offset.
pub fn compute_prepend_anchor_offset(
    anchor: ListOffset,
    preamble_before: usize,
    preamble_after: usize,
    prepended_count: usize,
) -> ListOffset {
    if anchor.item_ix >= preamble_before {
        let shifted = anchor
            .item_ix
            .saturating_sub(preamble_before)
            .saturating_add(preamble_after)
            .saturating_add(prepended_count);
        ListOffset {
            item_ix: shifted,
            offset_in_item: anchor.offset_in_item,
        }
    } else {
        ListOffset {
            item_ix: preamble_after.saturating_add(prepended_count),
            offset_in_item: px(0.0),
        }
    }
}

/// Splices prepended older rows and preamble transitions at index `0` while preserving the visible scroll anchor (`|Δ| <= 1.5px`).
/// Returns `(next_anchor, pending_visual_y_adjust)` where `pending_visual_y_adjust` preserves the pixel Y of the first real message after a header-anchored prepend.
pub fn splice_prepend_preserving_anchor(
    list_state: &ListState,
    preamble_before: usize,
    preamble_after: usize,
    prepended_count: usize,
) -> (ListOffset, Option<(usize, Pixels)>) {
    let anchor = list_state.logical_scroll_top();
    let was_above_messages = anchor.item_ix < preamble_before;
    let viewport_top = list_state.viewport_bounds().origin.y;
    let first_msg_screen_y = if was_above_messages {
        list_state
            .bounds_for_item(preamble_before)
            .map(|b| b.origin.y - viewport_top)
    } else {
        None
    };

    if prepended_count > 0 || preamble_before != preamble_after {
        let old_end = preamble_before.min(list_state.item_count());
        let new_prefix_count = preamble_after.saturating_add(prepended_count);
        list_state.splice(0..old_end, new_prefix_count);
    }

    let next_anchor =
        compute_prepend_anchor_offset(anchor, preamble_before, preamble_after, prepended_count);
    if prepended_count > 0 || preamble_before != preamble_after {
        list_state.scroll_to(next_anchor);
    }
    let pending_adjust = if was_above_messages {
        first_msg_screen_y
            .filter(|y| *y > px(space::legacy::PX0_5))
            .map(|desired_y| (preamble_after.saturating_add(prepended_count), desired_y))
    } else {
        None
    };
    (next_anchor, pending_adjust)
}

fn sync_virtual_list_structure(
    list_state: &ListState,
    preamble_slot: &std::cell::Cell<usize>,
    new_preamble: usize,
    target_total_rows: usize,
) {
    let old_preamble = preamble_slot.get();
    let current = list_state.item_count();
    if current > 0 && old_preamble != new_preamble {
        let old_end = old_preamble.min(current);
        list_state.splice(0..old_end, new_preamble);
    }
    preamble_slot.set(new_preamble);
    let updated_current = list_state.item_count();
    if updated_current == target_total_rows {
        return;
    }
    if target_total_rows > updated_current {
        list_state.splice(
            updated_current..updated_current,
            target_total_rows - updated_current,
        );
    } else {
        list_state.splice(target_total_rows..updated_current, 0);
    }
}

/// Truncates a tool output string to at most `max_bytes` along a UTF-8 character boundary.
pub fn truncate_tool_output_preview(raw: &str, max_bytes: usize) -> (String, bool) {
    if raw.len() <= max_bytes {
        return (raw.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    (raw[..end].to_string(), true)
}

/// Returns `true` when `incoming` should replace `existing` without letting a stale GET overwrite a newer server revision.
fn normalized_non_empty_id(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotMessagePageTargetRequest<'a> {
    pub bot_id: &'a str,
    pub conversation_id: Option<&'a str>,
    pub request_generation: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotMessagePageTargetState<'a> {
    pub active_bot_id: Option<&'a str>,
    pub active_conversation_id: Option<&'a str>,
    pub current_generation: u64,
}

pub fn resolve_bot_message_target(
    state: BotMessagePageTargetState<'_>,
    req: BotMessagePageTargetRequest<'_>,
    resp_conversation_id: Option<&str>,
) -> Option<String> {
    let active_bot_id = normalized_non_empty_id(state.active_bot_id)?;
    if req.bot_id.trim() != active_bot_id {
        return None;
    }
    if let Some(req_gen) = req.request_generation
        && req_gen != state.current_generation
    {
        return None;
    }
    let active_conv = normalized_non_empty_id(state.active_conversation_id);
    let req_conv = normalized_non_empty_id(req.conversation_id);
    let resp_conv = normalized_non_empty_id(resp_conversation_id);
    if req_conv != active_conv {
        return None;
    }
    if let Some(bound_conv) = req_conv {
        return match resp_conv {
            None => Some(bound_conv.to_string()),
            Some(rc) if rc == bound_conv => Some(bound_conv.to_string()),
            Some(_) => None,
        };
    }
    resp_conv.map(str::to_string)
}

pub fn filter_bot_messages_for_conversation(
    target_conversation_id: &str,
    messages: Vec<BotChatMessageView>,
) -> Vec<BotChatMessageView> {
    let Some(target) = normalized_non_empty_id(Some(target_conversation_id)) else {
        return Vec::new();
    };
    messages
        .into_iter()
        .filter(|msg| normalized_non_empty_id(msg.conversation_id.as_deref()) == Some(target))
        .collect()
}

pub fn ws_event_matches_active_conversation(
    active_conversation_id: Option<&str>,
    event_conversation_id: Option<&str>,
) -> bool {
    let Some(event_conv) = normalized_non_empty_id(event_conversation_id) else {
        return false;
    };
    let Some(active_conv) = normalized_non_empty_id(active_conversation_id) else {
        return false;
    };
    event_conv == active_conv
}

pub fn is_final_bot_view_message(msg: &BotChatMessageView) -> bool {
    is_final_phase(msg.phase, msg.is_final)
}

pub fn is_streaming_bot_view_message(msg: &BotChatMessageView) -> bool {
    if !msg.role.trim().eq_ignore_ascii_case("assistant") {
        return false;
    }
    if is_final_bot_view_message(msg) {
        return false;
    }
    msg.local_stream_active
        || matches!(
            msg.phase,
            BotMessagePhase::Pending | BotMessagePhase::Pass1 | BotMessagePhase::Pass2
        )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotStreamDescriptor<'a> {
    pub message_id: &'a str,
    pub conversation_id: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotTerminalStreamEvent<'a> {
    pub message_id: &'a str,
    pub conversation_id: &'a str,
    pub phase: BotMessagePhase,
    pub is_final: Option<bool>,
}

pub fn should_release_bot_stream(
    stream: BotStreamDescriptor<'_>,
    merged: &[BotChatMessageView],
    terminal: Option<BotTerminalStreamEvent<'_>>,
) -> bool {
    let Some(stream_conv) = normalized_non_empty_id(Some(stream.conversation_id)) else {
        return false;
    };
    if let Some(ev) = terminal
        && ev.message_id == stream.message_id
        && normalized_non_empty_id(Some(ev.conversation_id)) == Some(stream_conv)
        && is_final_phase(ev.phase, ev.is_final)
    {
        return true;
    }
    merged.iter().any(|row| {
        row.message_id == stream.message_id
            && normalized_non_empty_id(row.conversation_id.as_deref()) == Some(stream_conv)
            && is_final_bot_view_message(row)
    })
}

pub fn should_replace_bot_view_message(
    existing: &BotChatMessageView,
    incoming: &BotChatMessageView,
) -> bool {
    let old_rev = existing.content_revision.unwrap_or(0);
    let new_rev = incoming.content_revision.unwrap_or(0);
    if new_rev != old_rev {
        return new_rev > old_rev;
    }
    if is_final_bot_view_message(existing) && !is_final_bot_view_message(incoming) {
        return false;
    }
    true
}

fn merge_authoritative_bot_view_metadata(
    target: &mut BotChatMessageView,
    incoming: &BotChatMessageView,
) {
    if target.page_seq.is_none() && incoming.page_seq.is_some() {
        target.page_seq = incoming.page_seq.clone();
    }
    if target.tool_output_blob_id.is_none() && incoming.tool_output_blob_id.is_some() {
        target.tool_output_blob_id = incoming.tool_output_blob_id.clone();
    }
    target.truncated = target.truncated || incoming.truncated;
    if target.created_label.is_none() && incoming.created_label.is_some() {
        target.created_label = incoming.created_label.clone();
    }
    if target.work_titles.is_empty() && !incoming.work_titles.is_empty() {
        target.work_titles = incoming.work_titles.clone();
    }
    if target.tool_events.is_empty() && !incoming.tool_events.is_empty() {
        target.tool_events = incoming.tool_events.clone();
    }
}

fn bot_view_order_key(msg: &BotChatMessageView) -> Option<u128> {
    msg.page_seq
        .as_deref()
        .and_then(|s| s.trim().parse::<u128>().ok())
}

/// Merges a paged batch of `BotChatMessageView` items into existing messages while guarding server `content_revision`.
pub fn merge_bot_view_messages_page(
    existing: &[BotChatMessageView],
    incoming: &[BotChatMessageView],
    incoming_is_older_page: bool,
) -> (Vec<BotChatMessageView>, usize) {
    let first_existing_key = existing.iter().filter_map(bot_view_order_key).min();
    let mut merged: Vec<BotChatMessageView> = Vec::with_capacity(existing.len() + incoming.len());
    let mut index_by_id: HashMap<String, usize> =
        HashMap::with_capacity(existing.len() + incoming.len());
    for msg in existing {
        let ix = merged.len();
        index_by_id.insert(msg.message_id.clone(), ix);
        merged.push(msg.clone());
    }

    let mut prepended_prefix: Vec<BotChatMessageView> = Vec::new();
    let mut trailing_suffix: Vec<BotChatMessageView> = Vec::new();
    let mut seen_new: HashSet<String> = HashSet::new();
    let mut prepended_count = 0usize;

    for msg in incoming {
        if let Some(&ix) = index_by_id.get(&msg.message_id) {
            if should_replace_bot_view_message(&merged[ix], msg) {
                let prev = merged[ix].clone();
                let mut next = msg.clone();
                next.local_stream_active = if is_final_bot_view_message(&next) {
                    false
                } else {
                    prev.local_stream_active || next.local_stream_active
                };
                merge_authoritative_bot_view_metadata(&mut next, &prev);
                merged[ix] = next;
            } else {
                merge_authoritative_bot_view_metadata(&mut merged[ix], msg);
            }
            continue;
        }
        if !seen_new.insert(msg.message_id.clone()) {
            continue;
        }
        let is_before = match (bot_view_order_key(msg), first_existing_key) {
            (Some(in_key), Some(first_key)) => in_key < first_key,
            _ => incoming_is_older_page && !existing.is_empty(),
        };
        if is_before {
            prepended_count += 1;
            prepended_prefix.push(msg.clone());
        } else {
            trailing_suffix.push(msg.clone());
        }
    }

    let mut combined =
        Vec::with_capacity(prepended_prefix.len() + merged.len() + trailing_suffix.len());
    combined.extend(prepended_prefix);
    combined.extend(merged);
    combined.extend(trailing_suffix);

    if combined.iter().all(|m| bot_view_order_key(m).is_some()) {
        combined.sort_by(|a, b| {
            bot_view_order_key(a)
                .cmp(&bot_view_order_key(b))
                .then_with(|| a.message_id.cmp(&b.message_id))
        });
    }
    (combined, prepended_count)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotChatMessageView {
    pub message_id: String,
    pub conversation_id: Option<String>,
    pub role: String,
    pub content: String,
    pub created_label: Option<String>,
    pub work_titles: Vec<String>,
    pub tool_events: Vec<BotChatToolEventPayload>,
    pub page_seq: Option<String>,
    pub content_revision: Option<u64>,
    pub phase: BotMessagePhase,
    pub is_final: Option<bool>,
    pub tool_output_blob_id: Option<String>,
    pub truncated: bool,
    pub local_stream_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotListItemView {
    pub bot_id: String,
    pub slug: String,
    pub execution_mode: Option<String>,
    pub name: String,
    pub role: String,
    pub origin_template_id: Option<String>,
    pub conversation_id: Option<String>,
    pub avatar_seed: Option<String>,
    pub exec_host_id: Option<String>,
    pub state: String,
    pub autonomy_level: u8,
    pub approval_mode: Option<String>,
    pub write_mode: Option<String>,
    pub effective_write_scope: Option<EffectiveWriteScopeView>,
    pub exec_tier: u8,
    pub policy_epoch: u64,
    pub soul_sha256: Option<String>,
    pub instructions_md: Option<String>,
    pub is_primary: bool,
}

impl BotListItemView {
    pub fn from_summary(bot: BotSummary) -> Self {
        let is_primary = bot.is_primary();
        let name = if !bot.display_name.trim().is_empty() {
            bot.display_name
        } else if !bot.slug.trim().is_empty() {
            bot.slug.clone()
        } else {
            bot.bot_id.clone()
        };
        Self {
            bot_id: bot.bot_id,
            slug: bot.slug,
            execution_mode: bot.execution_mode,
            name,
            role: bot.role,
            origin_template_id: bot.origin_template_id,
            conversation_id: bot.conversation_id,
            avatar_seed: bot.avatar_seed,
            exec_host_id: bot.exec_host_id,
            state: bot.state,
            autonomy_level: bot.autonomy_level,
            approval_mode: bot.approval_mode,
            write_mode: bot.write_mode,
            effective_write_scope: bot.effective_write_scope,
            exec_tier: bot.exec_tier,
            policy_epoch: bot.policy_epoch,
            soul_sha256: bot.soul_sha256,
            instructions_md: bot.instructions_md.filter(|s| !s.trim().is_empty()),
            is_primary,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotRunItemView {
    pub run_id: String,
    pub state: String,
    pub prompt: String,
    pub summary: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default)]
pub struct BotBrowserViewState {
    pub read_enabled: bool,
    pub interact_enabled: bool,
    pub steps: Vec<BotBrowserStepEvent>,
    pub latest_screenshot: Option<(BotBrowserScreenshotEvent, Option<Arc<gpui::Image>>)>,
    pub active_wall: Option<BotBrowserWallEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomLiveSpeakerState {
    pub bot_id: String,
    pub display_name: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub hop: Option<u32>,
    pub phase: String,
    pub label: String,
    pub started_at_ms: u64,
    pub last_activity_ms: u64,
    pub finished: bool,
    pub failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerControlBannerModel {
    pub status_glyph: &'static str,
    pub status_label: &'static str,
    pub status_tone: StatusTone,
    pub toggle_label: &'static str,
    pub toggle_mode: &'static str,
    pub detail_line: String,
}

pub fn build_computer_control_banner(
    session: &ActiveComputerSessionDto,
) -> Option<ComputerControlBannerModel> {
    if !session.is_active() {
        return None;
    }
    let (status_glyph, status_label, status_tone, toggle_label, toggle_mode) =
        if session.is_user_takeover() {
            (
                "◉",
                "직접 제어 중",
                StatusTone::Needs,
                "봇에게 돌려주기",
                "release_to_bot",
            )
        } else {
            (
                "◐",
                "컴퓨터 제어 중",
                StatusTone::Running,
                "직접 제어",
                "user_takeover",
            )
        };
    let app = session
        .active_app
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let summary = session
        .last_action_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let detail_line = match (app, summary) {
        (Some(app_name), Some(action)) => format!("{app_name} · {action}"),
        (Some(app_name), None) => format!("실행 앱: {app_name}"),
        (None, Some(action)) => action.to_string(),
        (None, None) => "화면과 입력을 제어하고 있습니다.".to_string(),
    };
    Some(ComputerControlBannerModel {
        status_glyph,
        status_label,
        status_tone,
        toggle_label,
        toggle_mode,
        detail_line,
    })
}

#[derive(Clone)]
pub struct BotsPaneCallbacks {
    pub on_run_prompt: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_toggle_state: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_set_approval_mode: Arc<dyn Fn(String, String, u8) + Send + Sync>,
    pub on_toggle_estop: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_refresh: Arc<dyn Fn() + Send + Sync>,
    pub on_resync_bot: Arc<dyn Fn(String) + Send + Sync>,
    pub on_open_web_bots: Arc<dyn Fn() + Send + Sync>,
    pub on_open_confirm: Arc<dyn Fn() + Send + Sync>,
    pub on_open_new_session: Arc<dyn Fn() + Send + Sync>,
    pub on_submit_genui: Arc<dyn Fn(String, String, serde_json::Value) + Send + Sync>,
    pub on_set_browser_capabilities: Arc<dyn Fn(String, bool, bool) + Send + Sync>,
    pub on_resolve_browser_wall: Arc<dyn Fn(String, String, Option<String>) + Send + Sync>,
    pub on_open_mcp_settings: Arc<dyn Fn() + Send + Sync>,
    pub on_open_routine_modal: Arc<dyn Fn(String, Option<BotRoutineSummary>) + Send + Sync>,
    pub on_toggle_routine_paused: Arc<dyn Fn(String, String, bool) + Send + Sync>,
    pub on_delete_routine: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_dry_run_routine: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_open_workflow_modal: Arc<dyn Fn(String, Option<WorkflowDefinitionRecord>) + Send + Sync>,
    pub on_dry_run_workflow: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_run_workflow: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_delete_workflow: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_inspect_workflow_run: Arc<dyn Fn(String) + Send + Sync>,
    pub on_cancel_workflow_run: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_complete_workflow_handoff: Arc<dyn Fn(String, String, String, bool) + Send + Sync>,
    pub on_upsert_binding: Arc<dyn Fn(String, String, BotChannelBindingMode, bool) + Send + Sync>,
    pub on_delete_binding: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_approve_send_preview: Arc<dyn Fn(BotApprovalCard) + Send + Sync>,
    pub on_decide_bot_approval: Arc<dyn Fn(BotApprovalCard, bool) + Send + Sync>,
    pub on_deny_bot_approval: Arc<dyn Fn(BotApprovalCard) + Send + Sync>,
    #[allow(dead_code)]
    pub on_update_execution_mode: Arc<dyn Fn(String, BotExecutionMode) + Send + Sync>,
    pub on_edit_bot_instructions: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_update_bot_avatar: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_update_bot_model: Arc<dyn Fn(String, String, Option<String>) + Send + Sync>,
    pub on_delete_bot: Arc<dyn Fn(String) + Send + Sync>,
    pub on_open_connections: Arc<dyn Fn() + Send + Sync>,
    pub on_approve_qa_request: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_discard_qa_request: Arc<dyn Fn(String) + Send + Sync>,
    pub on_rerun_qa_job: Arc<dyn Fn(String, QaPlatform) + Send + Sync>,
    pub on_open_task_qa: Arc<dyn Fn(String) + Send + Sync>,
    pub on_send_room_message:
        Arc<dyn Fn(String, crate::room_outbox::Session, crate::room_outbox::Action) + Send + Sync>,
    pub on_advance_room: Arc<dyn Fn(String, Option<i64>) + Send + Sync>,
    pub on_halt_room: Arc<dyn Fn(String) + Send + Sync>,
    pub on_update_room: Arc<dyn Fn(String, UpdateRoomRequest) + Send + Sync>,
    pub on_archive_room: Arc<dyn Fn(String) + Send + Sync>,
    pub on_open_image_preview: OpenImagePreviewHandler,
    pub on_open_loopback_url: OpenLoopbackUrlHandler,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinPackCopy {
    pub pack_id: &'static str,
    pub canonical_role: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub starters: [&'static str; 2],
}

const BUILTIN_PACKS: [BuiltinPackCopy; 8] = [
    BuiltinPackCopy {
        pack_id: "research_watch",
        canonical_role: "research_watch",
        title: "자료 조사·모니터링 봇",
        summary: "허용된 피드와 문서의 변화를 자동 모델 호출 없이 감지하고, 출처를 밝힌 조사 보고서를 작성합니다.",
        starters: [
            "등록된 피드에서 최근 바뀐 내용을 출처와 함께 요약해 주세요.",
            "최근 변경 사항을 정리한 조사 보고서 초안을 만들고, 확인되지 않은 항목을 따로 표시해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "content_studio",
        canonical_role: "content",
        title: "콘텐츠 스튜디오 봇",
        summary: "정해진 플랫폼 규칙에 맞춰 멀티 슬라이드 카드뉴스, PDF 발표 자료, 소셜 초안을 만듭니다. 모든 결과물은 사람의 검수 승인을 거쳐야 합니다.",
        starters: [
            "새 기능 안내용 5장 카드뉴스 구성안과 본문 초안을 만들어 주세요.",
            "검수용 PDF 발표 자료 초안을 정리해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "inbox_triage",
        canonical_role: "inbox_calendar_draft",
        title: "받은편지함·일정 초안 봇",
        summary: "확인된 메일 스레드를 읽고 사람이 검토할 회신 초안만 작성합니다. 외부 전송 권한이 없어 메일을 직접 보낼 수 없습니다.",
        starters: [
            "읽지 않은 스레드를 긴급도순으로 정리하고 답장이 필요한 항목을 알려 주세요.",
            "오늘 우선 처리할 메일의 회신 초안을 작성해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "ops_incident",
        canonical_role: "ops_incident",
        title: "운영·장애 분류 봇",
        summary: "알림 로그와 운영 문서를 대조해 장애 보고서를 작성하고, 코드 수정은 코딩을 거쳐 검증 작업으로 맡깁니다.",
        starters: [
            "최근 알림 로그를 시간순으로 정리해 장애 원인과 근거를 요약해 주세요.",
            "장애 보고서 초안을 작성하고 코드 수정 요청서를 정리해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "data_analyst",
        canonical_role: "data_analysis",
        title: "데이터 분석 봇",
        summary: "격리된 SQLite 환경에서 표 데이터를 분석하고, 합계를 대조한 CSV 파일과 결과 보고서를 만듭니다.",
        starters: [
            "SQLite에서 최근 CSV 데이터의 일별 합계와 누락 항목을 대조해 주세요.",
            "최근 내보낸 데이터로 주요 지표 요약과 보고서 초안을 만들어 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "coding_coordinator",
        canonical_role: "coding",
        title: "코딩",
        summary: "여러 저장소를 읽기 전용으로 조사하고, 그룹 대화·외부 채널이나 고정 스킬·모델 프리셋에서 소유자 승인 후 코딩 작업을 위임합니다. 완료는 검증 결과가 확인될 때만 인정합니다.",
        starters: [
            "등록된 저장소를 읽기 전용으로 점검하고 수정 작업 요약과 수락 기준을 작성해 주세요.",
            "열린 PR과 CI 상태를 확인하고 검증이 완료된 작업만 정리해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "tinkerbot",
        canonical_role: "tool_builder",
        title: "도구 명세 도우미 봇",
        summary: "선언형 HTTP 도구 명세 초안을 작성합니다. 생성된 결과물은 사람이 직접 검수해 승인하기 전까지 실행되지 않는 비활성 상태로 유지됩니다.",
        starters: [
            "공개 HTTPS API를 조회하는 읽기 전용 HTTP 도구 명세 초안을 작성해 주세요.",
            "제안된 HTTP 도구 명세의 입력·출력 스키마와 필요한 시크릿 항목을 점검해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "eggbot",
        canonical_role: "ops_doctor",
        title: "루틴·사용량 자동 점검 봇",
        summary: "모델 호출 0회로 사용량과 루틴 실행 기록을 진단합니다. 사전 확인 추가, SQLite 분리, 실행 주기 조정처럼 토큰을 아낄 개선안을 제안합니다.",
        starters: [
            "모델 호출 0회로 루틴 실행 기록을 점검하고 불필요한 반복 호출을 찾아 주세요.",
            "최근 토큰 사용량과 큰 CSV 처리 기록을 분석해 절감 방안을 정리해 주세요.",
        ],
    },
];

const FALLBACK_ALIASES: [(&str, &str); 20] = [
    ("research & watch bot", "research_watch"),
    ("자료 조사·모니터링 봇", "research_watch"),
    ("content studio bot", "content_studio"),
    ("콘텐츠 스튜디오 봇", "content_studio"),
    ("inbox & calendar read-and-draft bot", "inbox_triage"),
    ("받은편지함·일정 초안 봇", "inbox_triage"),
    ("받은함·일정 초안 봇", "inbox_triage"),
    ("ops & incident triage bot", "ops_incident"),
    ("운영·장애 분류 봇", "ops_incident"),
    ("data analyst bot", "data_analyst"),
    ("데이터 분석 봇", "data_analyst"),
    ("coding coordinator bot", "coding_coordinator"),
    ("코딩", "coding_coordinator"),
    ("코딩 봇", "coding_coordinator"),
    ("코딩 조정 봇", "coding_coordinator"),
    ("tinkerbot (inert tool spec builder)", "tinkerbot"),
    ("tinkerbot (http 도구 명세 작성)", "tinkerbot"),
    ("dr. eggbot (0-llm routine doctor)", "eggbot"),
    ("dr. eggbot (0-llm 루틴 진단)", "eggbot"),
    ("dr. eggbot (자동 점검 봇)", "eggbot"),
];

fn normalize_identifier(raw: &str) -> String {
    raw.trim().to_lowercase().replace('-', "_")
}

fn find_builtin_pack_by_id(raw: &str) -> Option<&'static BuiltinPackCopy> {
    let normalized = normalize_identifier(raw);
    if normalized.is_empty() {
        return None;
    }
    BUILTIN_PACKS.iter().find(|pack| pack.pack_id == normalized)
}

fn find_builtin_pack_by_alias(raw: &str) -> Option<&'static BuiltinPackCopy> {
    let normalized = raw.trim().to_lowercase();
    if normalized.is_empty() {
        return None;
    }
    if let Some(direct) = find_builtin_pack_by_id(&normalized) {
        return Some(direct);
    }
    FALLBACK_ALIASES
        .iter()
        .find(|(alias, _)| *alias == normalized)
        .and_then(|(_, pack_id)| find_builtin_pack_by_id(pack_id))
}

pub fn resolve_builtin_pack_copy(bot: &BotListItemView) -> Option<&'static BuiltinPackCopy> {
    if let Some(origin) = bot.origin_template_id.as_deref() {
        let trimmed = origin.trim();
        if !trimmed.is_empty() {
            return find_builtin_pack_by_id(trimmed);
        }
    }

    let candidate = find_builtin_pack_by_alias(&bot.name)?;
    let normalized_role = normalize_identifier(&bot.role);
    if normalized_role == candidate.canonical_role {
        Some(candidate)
    } else {
        None
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct StarterAutoFillState {
    auto_filled: Option<(String, String)>,
    dirty_bot_id: Option<String>,
    prev_bot_id: Option<String>,
}

impl StarterAutoFillState {
    fn sync(
        &mut self,
        composer: &mut ComposerBuffer,
        active_bot: Option<&BotListItemView>,
        runs_len: usize,
        estop_active: bool,
    ) {
        let Some(bot) = active_bot else {
            if let Some((_, val)) = &self.auto_filled
                && composer.text() == val
            {
                composer.clear();
                self.auto_filled = None;
            }
            self.prev_bot_id = None;
            return;
        };

        let active_bot_id = bot.bot_id.as_str();
        if self.prev_bot_id.as_deref() != Some(active_bot_id) {
            self.prev_bot_id = Some(active_bot_id.to_string());
            self.dirty_bot_id = None;
        }

        let current_text = composer.text().to_string();
        let matches_untouched = matches!(
            &self.auto_filled,
            Some((id, val)) if id == active_bot_id && val == &current_text
        );
        let is_prev_on_switch = matches!(
            &self.auto_filled,
            Some((id, val)) if id != active_bot_id && val == &current_text
        );

        let first_starter = resolve_builtin_pack_copy(bot).map(|copy| copy.starters[0]);
        let is_paused = is_bot_paused(bot);
        let can_auto_fill = !estop_active && !is_paused && runs_len == 0 && first_starter.is_some();

        if !can_auto_fill {
            if matches_untouched || is_prev_on_switch {
                composer.clear();
                self.auto_filled = None;
            }
            return;
        }

        if self.dirty_bot_id.as_deref() == Some(active_bot_id) {
            return;
        }

        if let Some(starter) = first_starter
            && (current_text.is_empty() || matches_untouched || is_prev_on_switch)
        {
            if current_text != starter {
                set_composer_text(composer, starter);
            }
            self.auto_filled = Some((active_bot_id.to_string(), starter.to_string()));
        }
    }

    fn is_untouched_auto_fill(&self, current_text: &str) -> bool {
        matches!(&self.auto_filled, Some((_, val)) if val == current_text)
    }

    fn mark_manual_edit(&mut self, active_bot_id: Option<&str>) {
        self.dirty_bot_id = active_bot_id.map(str::to_string);
        self.auto_filled = None;
    }

    fn clear_prompt(&mut self, composer: &mut ComposerBuffer, active_bot_id: Option<&str>) {
        self.dirty_bot_id = active_bot_id.map(str::to_string);
        self.auto_filled = None;
        composer.clear();
    }

    fn pick_starter(
        &mut self,
        composer: &mut ComposerBuffer,
        active_bot_id: Option<&str>,
        starter: &str,
    ) {
        self.dirty_bot_id = active_bot_id.map(str::to_string);
        self.auto_filled = None;
        set_composer_text(composer, starter);
    }
}

fn set_composer_text(composer: &mut ComposerBuffer, value: &str) {
    composer.clear();
    if !value.is_empty() {
        composer.replace_text_in_range(None, value);
    }
}

fn is_bot_paused(bot: &BotListItemView) -> bool {
    matches!(
        bot.state.trim().to_ascii_lowercase().as_str(),
        "paused" | "estopped" | "archived"
    )
}

fn is_bot_estopped(bot: &BotListItemView) -> bool {
    bot.state.trim().eq_ignore_ascii_case("estopped")
}

fn is_bot_archived(bot: &BotListItemView) -> bool {
    bot.state.trim().eq_ignore_ascii_case("archived")
}

fn is_schedule_only_bot(bot: &BotListItemView) -> bool {
    let s = bot.slug.trim().to_ascii_lowercase();
    let r = bot.role.trim().to_ascii_lowercase();
    let t = bot
        .origin_template_id
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(s.as_str(), "scheduler" | "schedule" | "cron")
        || s.starts_with("schedule-")
        || s.starts_with("scheduler-")
        || s.starts_with("routine-")
        || s.starts_with("cron-")
        || s.starts_with("daily-watch")
        || s.starts_with("repo-watch")
        || s.starts_with("competitor-watch")
        || t.starts_with("schedule")
        || t.starts_with("routine")
        || t.starts_with("daily-watch")
        || t.starts_with("repo-watch")
        || matches!(r.as_str(), "schedule_only" | "routine_only")
        || r.contains("스케줄 전용")
        || r.contains("예약 실행 전용")
        || r.contains("자동 감시 전용")
}

fn is_room_eligible_bot(bot: &BotListItemView) -> bool {
    !is_bot_archived(bot) && !is_bot_estopped(bot) && !is_schedule_only_bot(bot)
}

pub fn outdated_template_bots(bots: &[BotListItemView]) -> Vec<(String, &'static str)> {
    bots.iter()
        .filter(|bot| !is_bot_archived(bot) && !is_bot_estopped(bot))
        .filter_map(|bot| {
            let latest = crate::add_bot_modal::resolve_latest_template_instructions(
                &bot.slug,
                bot.origin_template_id.as_deref(),
                &bot.name,
            )?;
            let current = bot
                .instructions_md
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            (current != Some(latest.trim())).then(|| (bot.bot_id.clone(), latest))
        })
        .collect()
}

pub fn legacy_upgradeable_bots(bots: &[BotListItemView]) -> Vec<(String, &'static str)> {
    bots.iter()
        .filter(|bot| !is_bot_archived(bot) && !is_bot_estopped(bot))
        .filter_map(|bot| {
            if !crate::add_bot_modal::is_legacy_or_empty_bot_instructions(
                bot.instructions_md.as_deref(),
            ) {
                return None;
            }
            let latest = crate::add_bot_modal::resolve_latest_template_instructions(
                &bot.slug,
                bot.origin_template_id.as_deref(),
                &bot.name,
            )?;
            let current = bot
                .instructions_md
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            (current != Some(latest.trim())).then(|| (bot.bot_id.clone(), latest))
        })
        .collect()
}

fn is_default_deep_drill_bot(bot: &BotListItemView) -> bool {
    if bot
        .execution_mode
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("rewrite_and_execute"))
    {
        return true;
    }
    let slug = bot.slug.trim();
    slug == "deep-drill" || slug.starts_with("deep-drill-")
}

pub fn display_bot_title(bot: &BotListItemView) -> &str {
    resolve_builtin_pack_copy(bot)
        .map(|copy| copy.title)
        .unwrap_or(bot.name.as_str())
}

fn bot_role_subtitle(bot: &BotListItemView) -> &str {
    match normalize_identifier(&bot.role).as_str() {
        "research_watch" => "자료 조사 · 모니터링",
        "content" => "콘텐츠 제작 · 검수",
        "inbox_calendar_draft" => "메일 · 일정 초안",
        "ops_incident" => "운영 · 장애 분류",
        "data_analysis" => "데이터 분석 · 리포트",
        "coding" => "코딩 · 전 프로젝트 재사용",
        "tool_builder" => "HTTP 도구 명세",
        "ops_doctor" => "자동 점검 봇",
        _ if !bot.role.trim().is_empty() => bot.role.as_str(),
        _ => "전 프로젝트 재사용 봇",
    }
}

#[cfg(test)]
fn autonomy_mode_label(level: u8) -> &'static str {
    BotApprovalMode::from_bot(None, level).label()
}

#[cfg(test)]
fn autonomy_tone(level: u8) -> StatusTone {
    BotApprovalMode::from_bot(None, level).tone()
}

fn format_exec_tier(exec_tier: u8) -> String {
    format!("tier-{exec_tier}")
}

fn shows_safety_banner(bot: &BotListItemView) -> bool {
    BotApprovalMode::from_bot(bot.approval_mode.as_deref(), bot.autonomy_level)
        == BotApprovalMode::AskEveryTime
}

fn bot_avatar_palette_index(bot: &BotListItemView, palette_len: usize) -> usize {
    if palette_len == 0 {
        return 0;
    }
    let fallback_key = format!("{}{}", bot.bot_id, bot.role);
    match resolve_bot_avatar(bot.avatar_seed.as_deref(), &fallback_key, palette_len) {
        ResolvedBotAvatar::Preset(idx) => idx,
        ResolvedBotAvatar::Custom(_) => {
            let mut hash: u64 = 0xcbf29ce484222325;
            for byte in fallback_key.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            (hash as usize) % palette_len
        }
    }
}

fn badge_for_bot_state(state: &str) -> StatusBadgeSpec {
    match state.trim().to_ascii_lowercase().as_str() {
        "active" => StatusBadgeSpec {
            glyph: "●",
            label: "대기",
            tone: StatusTone::Done,
        },
        "running" | "working" | "thinking" | "browsing" | "delegating" => StatusBadgeSpec {
            glyph: "◐",
            label: "실행 중",
            tone: StatusTone::Running,
        },
        "waiting" | "needs_you" | "waiting_approval" | "waiting_human_wall" => StatusBadgeSpec {
            glyph: "◉",
            label: "확인 필요",
            tone: StatusTone::Needs,
        },
        "paused" => StatusBadgeSpec {
            glyph: "⏸",
            label: "멈춤",
            tone: StatusTone::Failed,
        },
        "estopped" => StatusBadgeSpec {
            glyph: "⊘",
            label: "전체 정지",
            tone: StatusTone::Failed,
        },
        "archived" => StatusBadgeSpec {
            glyph: "▣",
            label: "숨김",
            tone: StatusTone::Idle,
        },
        "error" | "failed" => StatusBadgeSpec {
            glyph: "⊘",
            label: "오류",
            tone: StatusTone::Failed,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "대기",
            tone: StatusTone::Idle,
        },
    }
}

fn roster_status_badge(
    bot: &BotListItemView,
    runs: &[BotRunItemView],
    pending_approvals: &[BotApprovalCard],
) -> StatusBadgeSpec {
    let base = badge_for_bot_state(&bot.state);
    if !bot.state.trim().eq_ignore_ascii_case("active") {
        return base;
    }
    if runs
        .iter()
        .any(|run| badge_for_run_state(&run.state).tone == StatusTone::Running)
    {
        return StatusBadgeSpec {
            glyph: "◐",
            label: "실행 중",
            tone: StatusTone::Running,
        };
    }
    if !pending_approvals.is_empty() {
        return StatusBadgeSpec {
            glyph: "◉",
            label: "확인 필요",
            tone: StatusTone::Needs,
        };
    }
    base
}

fn filter_inline_confirm_cards(
    cards: &[BotApprovalCard],
    dismissed_card_ids: &[String],
) -> Vec<BotApprovalCard> {
    cards
        .iter()
        .filter(|card| {
            card.send_preview.is_none() && !dismissed_card_ids.iter().any(|id| id == &card.card_id)
        })
        .cloned()
        .collect()
}

pub fn format_bot_approval_prompt(card: &BotApprovalCard, runs: &[BotRunItemView]) -> String {
    let matching_run = runs.iter().find(|run| run.run_id == card.run_id);
    let raw_detail = matching_run
        .and_then(|run| run.summary.as_deref())
        .map(humanize_bot_summary)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            matching_run
                .map(|run| humanize_bot_summary(&run.prompt))
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            card.bot_explanation
                .as_deref()
                .map(humanize_bot_summary)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            let target = humanize_bot_summary(&card.descriptor.target);
            (!target.is_empty()).then_some(target)
        });
    match raw_detail {
        Some(detail) if detail.starts_with("실행 전 확인이 필요합니다") => detail,
        Some(detail) => format!("실행 전 확인이 필요합니다 · {detail}"),
        None => "실행 전 확인이 필요합니다".to_string(),
    }
}

fn badge_for_run_state(state: &str) -> StatusBadgeSpec {
    match state.trim().to_ascii_lowercase().as_str() {
        "done" | "completed" | "succeeded" => StatusBadgeSpec {
            glyph: "✓",
            label: "완료",
            tone: StatusTone::Done,
        },
        "quiet_skip" => StatusBadgeSpec {
            glyph: "○",
            label: "변경 없음",
            tone: StatusTone::Idle,
        },
        "running" | "working" | "active" | "precheck" | "verifying" => StatusBadgeSpec {
            glyph: "◐",
            label: "실행 중",
            tone: StatusTone::Running,
        },
        "estopped" => StatusBadgeSpec {
            glyph: "⊘",
            label: "전체 정지",
            tone: StatusTone::Failed,
        },
        "failed" | "error" | "blocked" => StatusBadgeSpec {
            glyph: "⊘",
            label: "실패",
            tone: StatusTone::Failed,
        },
        "waiting" | "queued" | "needs_you" | "pending" | "waiting_approval"
        | "waiting_human_wall" | "waiting_delegation" | "awaiting_signoff" => StatusBadgeSpec {
            glyph: "◉",
            label: "대기 중",
            tone: StatusTone::Needs,
        },
        "cancelled" | "aborted" => StatusBadgeSpec {
            glyph: "✕",
            label: "취소됨",
            tone: StatusTone::Refusal,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "기록",
            tone: StatusTone::Idle,
        },
    }
}

fn format_run_timestamp(created_at: i64) -> String {
    if created_at <= 0 {
        return "-".to_string();
    }
    let secs = if created_at > 10_000_000_000 {
        created_at / 1000
    } else {
        created_at
    };
    let day_secs = secs.rem_euclid(86_400);
    let hours = day_secs / 3_600;
    let minutes = (day_secs % 3_600) / 60;
    let seconds = day_secs % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02} UTC")
}

fn estimate_composer_rows(text: &str) -> usize {
    if text.is_empty() {
        return 3;
    }
    let mut rows = 0usize;
    for line in text.split('\n') {
        let chars = line.chars().count();
        rows += chars.div_ceil(44).max(1);
    }
    rows.clamp(3, 6)
}

pub fn humanize_bot_summary(raw: &str) -> String {
    let raw = read_firing(raw).unwrap_or(raw);
    let cleaned = clean_bot_response(raw);
    let mut text = strip_bracketed_project_tags(cleaned.trim());
    text = strip_autonomy_level_tags(&text);
    text = scrub_legacy_bot_jargon(&text);
    text = collapse_inline_spaces(&text);
    if text.is_empty() {
        return String::new();
    }

    let lower = text.to_ascii_lowercase();
    let prefix = "owner confirmation required";
    if lower.starts_with(prefix) {
        let mut rest = text[prefix.len()..].trim();
        if let Some(after_colon) = rest.strip_prefix(':') {
            rest = after_colon.trim();
        }
        rest = strip_matching_outer_quotes(rest);
        if rest.is_empty() {
            return "실행 전 확인이 필요합니다".to_string();
        }
        return format!("실행 전 확인이 필요합니다 · {rest}");
    }

    text
}

fn scrub_legacy_bot_jargon(input: &str) -> String {
    let mut text = desk_protocol::bot_guard::scrub_legacy_brand(input)
        .replace("af에 위임할", "프로젝트에 맡길")
        .replace("af에 위임하는", "프로젝트에 맡기는")
        .replace("af에 위임합니다", "프로젝트에 맡깁니다")
        .replace("af에 위임", "프로젝트에 맡기기")
        .replace("af 위임", "작업 맡기기");

    for token in [
        "af_delegate_only",
        "af_delegate",
        "af_run",
        "run.done",
        "L0",
        "L1",
        "L2",
        "L3",
        "l0",
        "l1",
        "l2",
        "l3",
        "af",
        "AF",
    ] {
        text = strip_standalone_ascii_token(&text, token);
    }

    strip_empty_inline_backticks(&text)
}

fn strip_empty_inline_backticks(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut ticks = 0usize;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            if ticks >= 3 {
                out.push_str(&input[i..i + ticks]);
                i += ticks;
                continue;
            }
            if ticks == 2 {
                i += 2;
                continue;
            }
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'`' && (j + 1 >= bytes.len() || bytes[j + 1] != b'`')
            {
                i = j + 1;
                continue;
            }
            out.push('`');
            i += 1;
            continue;
        }
        let ch = input[i..].chars().next().expect("valid utf8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_ascii_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn strip_standalone_ascii_token(input: &str, token: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let t_bytes = token.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if i + t_bytes.len() <= bytes.len() && &bytes[i..i + t_bytes.len()] == t_bytes {
            let left_ok = i == 0 || !is_ascii_ident_char(bytes[i - 1]);
            let right_idx = i + t_bytes.len();
            let right_ok = right_idx == bytes.len() || !is_ascii_ident_char(bytes[right_idx]);
            if left_ok && right_ok {
                i = right_idx;
                continue;
            }
        }
        let ch = input[i..].chars().next().expect("valid utf8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn strip_bracketed_project_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open_ix) = rest.find('[') {
        let after_open = &rest[open_ix + 1..];
        let trimmed_lower = after_open.trim_start().to_ascii_lowercase();
        if trimmed_lower.starts_with("project:")
            && let Some(close_rel) = after_open.find(']')
        {
            out.push_str(rest[..open_ix].trim_end());
            let remainder = &after_open[close_rel + 1..];
            if !out.is_empty() && !remainder.trim_start().is_empty() {
                out.push(' ');
            }
            rest = remainder.trim_start();
            continue;
        }
        out.push_str(&rest[..open_ix + 1]);
        rest = after_open;
    }
    out.push_str(rest);
    out.trim().to_string()
}

fn strip_autonomy_level_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'('
            && i + 3 < bytes.len()
            && (bytes[i + 1] == b'L' || bytes[i + 1] == b'l')
            && matches!(bytes[i + 2], b'0'..=b'3')
            && bytes[i + 3] == b')'
        {
            i += 4;
            continue;
        }
        let ch = input[i..].chars().next().expect("valid utf8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn collapse_inline_spaces(input: &str) -> String {
    let mut lines = Vec::new();
    for line in input.lines() {
        let mut collapsed = String::with_capacity(line.len());
        let mut prev_space = false;
        for ch in line.trim().chars() {
            if ch == ' ' || ch == '\t' {
                if !prev_space {
                    collapsed.push(' ');
                    prev_space = true;
                }
            } else {
                collapsed.push(ch);
                prev_space = false;
            }
        }
        let fixed = collapsed.replace(" :", ":");
        lines.push(fixed);
    }
    lines.join("\n").trim().to_string()
}

fn strip_matching_outer_quotes(input: &str) -> &str {
    let trimmed = input.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        return trimmed[1..trimmed.len() - 1].trim();
    }
    trimmed
}

fn short_run_id(run_id: &str) -> String {
    let trimmed = run_id.trim();
    if trimmed.chars().count() <= 12 {
        return trimmed.to_string();
    }
    let prefix = crate::ui_components::truncate_utf8_chars(trimmed, 8);
    format!("#{prefix}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BotWorkingTurnState {
    started_at_ms: u64,
    last_activity_ms: u64,
    final_elapsed_ms: Option<u64>,
    outcome: Option<WorkingVisualState>,
    details_expanded: bool,
    last_prompt: Option<String>,
    attachment_only: bool,
    streaming_message_id: Option<String>,
    error_detail: Option<String>,
    phase_label: Option<String>,
}

fn cleanup_unreferenced_clipboard_attachments(
    candidates: &[ComposerAttachment],
    pending_attachments: &[ComposerAttachment],
    last_working_attachments_by_bot: &HashMap<String, Vec<ComposerAttachment>>,
) {
    for att in candidates {
        let kept_in_pending = pending_attachments.iter().any(|k| k.path == att.path);
        let kept_in_retry = last_working_attachments_by_bot
            .values()
            .flatten()
            .any(|k| k.path == att.path);
        if !kept_in_pending && !kept_in_retry {
            cleanup_clipboard_temp_attachment(&att.path);
        }
    }
}

fn resolve_bot_retry_payload(
    turn: Option<&BotWorkingTurnState>,
    retry_attachments: &[ComposerAttachment],
    messages: &[BotChatMessageView],
    runs: &[BotRunItemView],
) -> Option<(String, bool, Vec<ComposerAttachment>)> {
    if let Some(turn) = turn {
        if turn.attachment_only && !retry_attachments.is_empty() {
            return Some((String::new(), true, retry_attachments.to_vec()));
        }
        if let Some(prompt) = turn
            .last_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some((prompt.to_string(), false, retry_attachments.to_vec()));
        }
    }
    let fallback_prompt = messages
        .iter()
        .rev()
        .find(|m| m.role.trim().eq_ignore_ascii_case("user"))
        .map(|m| m.content.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            runs.first()
                .map(|r| r.prompt.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    if let Some(prompt) = fallback_prompt {
        return Some((prompt, false, retry_attachments.to_vec()));
    }
    if !retry_attachments.is_empty() {
        return Some((String::new(), true, retry_attachments.to_vec()));
    }
    None
}

enum BotInlineA2UiAction {
    SelectChoice {
        bot_id: String,
        block_id: String,
        label: String,
    },
    RoomSelectChoice {
        room_id: String,
        turn_seq: Option<i64>,
        block_id: String,
        label: String,
    },
    SubmitForm {
        bot_id: String,
        room_id: Option<String>,
        room_turn_seq: Option<i64>,
        block_id: String,
        title: String,
        fields: Vec<GenUiField>,
        values: HashMap<String, String>,
    },
    Toggle {
        block_id: String,
        toggle_id: String,
        enabled: bool,
    },
    CommitRoomActionCard(RoomActionProposalClick),
}

pub fn remove_bot_from_roster(
    bots: &mut Vec<BotListItemView>,
    selected_bot_id: &mut Option<String>,
    bot_id: &str,
) -> bool {
    bots.retain(|b| b.bot_id != bot_id);
    let was_selected = selected_bot_id.as_deref() == Some(bot_id);
    if was_selected {
        *selected_bot_id = bots
            .iter()
            .find(|b| b.is_primary)
            .or_else(|| bots.first())
            .map(|b| b.bot_id.clone());
    }
    was_selected
}

type RunBotPromptHandler = Arc<dyn Fn(String, String, Option<bool>) + Send + Sync>;
type RunBotPromptWithAttachmentsHandler =
    Arc<dyn Fn(String, String, Option<bool>, Vec<ComposerAttachment>) + Send + Sync>;
type StopBotConversationHandler = Arc<dyn Fn(String, Option<String>) + Send + Sync>;
type UpgradeBotInstructionsHandler = Arc<dyn Fn(Vec<(String, String)>) + Send + Sync>;
type BotFileUploadHandler = Arc<dyn Fn(String, String, String) + Send + Sync>;

#[derive(Default)]
struct RoomDelivery {
    session: Option<crate::room_outbox::Session>,
    suspended: bool,
    sending: bool,
    pending: Option<crate::room_outbox::Preview>,
    error: Option<String>,
    draft: Option<(String, Vec<ComposerAttachment>)>,
    submitted: Option<(String, Vec<ComposerAttachment>)>,
}

impl RoomDelivery {
    fn settle_submitted(
        &mut self,
        saved: bool,
        pending_attachments: &[ComposerAttachment],
        last_working_attachments_by_bot: &HashMap<String, Vec<ComposerAttachment>>,
    ) {
        let Some(submitted) = self.submitted.take() else {
            return;
        };
        if !saved && self.draft.is_none() {
            self.draft = Some(submitted);
            return;
        }
        cleanup_unreferenced_clipboard_attachments(
            &submitted.1,
            pending_attachments,
            last_working_attachments_by_bot,
        );
    }
}
pub type RoomHaltBotHandler = Arc<dyn Fn(String, Option<String>) + Send + Sync>;

pub struct BotsPane {
    pub focus_handle: FocusHandle,
    theme_mode: ThemeMode,
    bots: Vec<BotListItemView>,
    selected_bot_id: Option<String>,
    active_conversation_id_by_bot: HashMap<String, String>,
    bot_request_gen_by_bot: HashMap<String, u64>,
    runs_by_bot: HashMap<String, Vec<BotRunItemView>>,
    pub(crate) messages_by_bot: HashMap<String, Vec<BotChatMessageView>>,
    message_snapshot_at: HashMap<String, Instant>,
    chat_resynced_at: Option<Instant>,
    chat_done_at: HashMap<(String, String), Instant>,
    chat_passes_by_bot: HashMap<String, HashSet<String>>,
    finished_chat_messages_by_bot: HashMap<String, HashSet<String>>,
    settings_by_bot: HashMap<String, (Instant, BotChatSettings)>,
    updating_execution_modes: HashSet<String>,
    upgrading_template_bot_ids: HashSet<String>,
    genui_blocks_by_bot: HashMap<String, Vec<GenUiBlock>>,
    browser_state_by_bot: HashMap<String, BotBrowserViewState>,
    routines_by_bot: HashMap<String, Vec<BotRoutineSummary>>,
    workflows_by_bot: HashMap<String, Vec<WorkflowDefinitionRecord>>,
    workflow_runs_by_bot: HashMap<String, Vec<WorkflowRunRecord>>,
    workflow_trace_by_run: HashMap<String, WorkflowRunStepsResponse>,
    selected_workflow_run_id: Option<String>,
    routine_dry_run_notice: Option<String>,
    workflow_dry_run_notice: Option<WorkflowDryRunResponse>,
    available_connectors: Vec<ExternalConnectorStatus>,
    bindings_by_bot: HashMap<String, Vec<BotChannelBinding>>,
    integrations_by_bot: HashMap<String, Vec<BotIntegrationRecord>>,
    automations_by_bot: HashMap<String, Vec<AutomationItemRecord>>,
    skills_by_bot: HashMap<String, Vec<BotSkillItem>>,
    tone_files_by_bot: HashMap<String, Option<BotToneFile>>,
    mcp_preview_by_bot: HashMap<String, Vec<McpPreviewServer>>,
    approval_cards_by_bot: HashMap<String, Vec<BotApprovalCard>>,
    qa_requests: Vec<QaRequest>,
    rooms: Vec<RoomSummary>,
    room_details: HashMap<String, RoomDetail>,
    room_progress_by_room: HashMap<String, HashMap<String, RoomLiveSpeakerState>>,
    active_room_id: Option<String>,
    room_members_editor_open: bool,
    room_members_editor_room_id: Option<String>,
    room_members_draft_ids: Vec<String>,
    room_send_mode_by_room: HashMap<String, RoomSendModeArm>,
    room_reply_target_by_room: HashMap<String, RoomReplyTarget>,
    room_reply_picker_open: bool,
    pub room_reply_picker_trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    committing_room_card_ids: HashSet<String>,
    selected_run_id: Option<String>,
    dismissed_confirm_card_ids: Vec<String>,
    pub inspector_open: bool,
    pub inspector_tab: BotsInspectorTab,
    diagnostics_open: bool,
    estop_active: bool,
    busy: bool,
    error_message: Option<String>,
    pub(crate) composer: ComposerBuffer,
    pending_attachments: Vec<ComposerAttachment>,
    last_submitted_draft: Option<(String, Vec<ComposerAttachment>)>,
    last_working_attachments_by_bot: HashMap<String, Vec<ComposerAttachment>>,
    cursor_blink: CursorBlink,
    auto_fill: StarterAutoFillState,
    runs_scroll: ScrollHandle,
    pub bot_list_state: ListState,
    pub room_list_state: ListState,
    bot_list_preamble_count: std::cell::Cell<usize>,
    room_list_preamble_count: std::cell::Cell<usize>,
    bot_pending_anchor: std::cell::RefCell<Option<(usize, Pixels)>>,
    room_pending_anchor: std::cell::RefCell<Option<(usize, Pixels)>>,
    pub bot_paging_by_bot: HashMap<String, TranscriptPagingState>,
    pub room_paging_by_room: HashMap<String, TranscriptPagingState>,
    transcript_lru: TranscriptLruCache,
    tool_output_blobs: HashMap<String, ToolOutputBlobViewState>,
    tool_output_blobs_order: VecDeque<String>,
    pending_scroll_to_bottom: bool,
    follow_submitted_scroll_bot_id: Option<String>,
    inspector_scroll: ScrollHandle,
    composer_bounds: Option<Bounds<Pixels>>,
    composer_caret_pos: Option<Point<Pixels>>,
    composer_lines: Rc<Vec<WrappedLine>>,
    composer_drag: ComposerDragState,
    composer_scroll_y: Pixels,
    composer_content_height: Pixels,
    composer_viewport_height: Pixels,
    text_selection: SharedChatTextSelection,
    last_delta_seq_by_msg: HashMap<(String, String), u64>,
    stream_cleaners_by_msg: HashMap<(String, String), BotResponseStreamCleaner>,
    liveness_epoch: Instant,
    last_liveness_tick_ms: u64,
    quiet_watchers: HashMap<String, QuietRunWatcher>,
    working_turns_by_bot: HashMap<String, BotWorkingTurnState>,
    recovery_policies: HashMap<String, RecoveryPolicy>,
    liveness_poll_gen: u64,
    liveness_poll_task: Option<gpui::Task<()>>,
    was_window_active: bool,
    copied_item_id: Option<String>,
    copy_feedback_gen: u64,
    search_open: bool,
    search_focused: bool,
    search_composer: ComposerBuffer,
    search_cursor_blink: CursorBlink,
    search_bounds: Option<Bounds<Pixels>>,
    search_caret_x: Option<Pixels>,
    context_menu: Option<ContextMenuTarget>,
    remote_destination: Option<String>,
    host_mode: HostMode,
    connected: bool,
    registry: ProviderRegistry,
    picker_providers: Vec<PickerProvider>,
    auth_needed_providers: HashSet<String>,
    model_picker_open: bool,
    model_picker_tab_provider: Option<String>,
    pub model_picker_trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    bot_model_pref_by_bot: HashMap<String, ModelSelection>,
    optimistic_bot_models: HashMap<String, ModelSelection>,
    raw_subagent_configs_by_bot: HashMap<String, BotSubagentConfig>,
    subagent_configs_by_bot: HashMap<String, BotSubagentConfig>,
    subagent_editor_open_by_bot: HashSet<String>,
    subagent_refreshing_providers: HashSet<String>,
    subagent_auto_refreshed_providers: HashSet<String>,
    mention_candidates: Vec<BotMentionCandidate>,
    mention_active_index: usize,
    mention_dismissed_start: Option<usize>,
    slash_skill_active_index: usize,
    slash_skill_dismissed_start: Option<usize>,
    expanded_bot_calls: HashSet<String>,
    submitted_inline_a2ui_labels: HashMap<String, String>,
    inline_a2ui_toggle_overrides: HashMap<String, HashMap<String, bool>>,
    last_inline_a2ui_submit: Option<String>,
    inline_a2ui_tx: async_channel::Sender<BotInlineA2UiAction>,
    _inline_a2ui_task: gpui::Task<()>,
    callbacks: BotsPaneCallbacks,
    expanded_pass_messages: HashSet<String>,
    pub on_summarize_room_chain: Option<Arc<dyn Fn(String, bool) + Send + Sync>>,
    pub on_delete_room_queue_item: Option<Arc<dyn Fn(String, String) + Send + Sync>>,
    pub on_refresh_models: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_connect_provider: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_save_subagent_config: Option<Arc<dyn Fn(String, BotSubagentConfig) + Send + Sync>>,
    pub on_computer_takeover: Option<Arc<dyn Fn(String, String) + Send + Sync>>,
    pub on_computer_stop: Option<Arc<dyn Fn(String) + Send + Sync>>,
    computer_sessions_by_bot: HashMap<String, ActiveComputerSessionDto>,
    computer_action_in_flight: bool,
    pub on_run_prompt_with_deep_drill: Option<RunBotPromptHandler>,
    pub on_run_prompt_with_attachments: Option<RunBotPromptWithAttachmentsHandler>,
    pub on_set_write_mode: Option<Arc<dyn Fn(String, String) + Send + Sync>>,
    pub on_stop_bot_conversation: Option<StopBotConversationHandler>,
    bot_deep_drill_overrides: HashMap<String, bool>,
    room_deep_drill_by_room: HashMap<String, bool>,
    room_deliveries: HashMap<String, RoomDelivery>,
    before_room_drafts: HashMap<String, (String, Vec<ComposerAttachment>)>,
    pub on_halt_room_bot: Option<RoomHaltBotHandler>,
    pub on_commit_room_card: Option<RoomActionProposalClickHandler>,
    pub on_load_bot_messages_page: Option<LoadBotMessagesPageHandler>,
    pub on_load_room_messages_page: Option<LoadRoomMessagesPageHandler>,
    pub on_load_tool_output_blob: Option<LoadToolOutputBlobHandler>,
    pub on_upgrade_bot_instructions: Option<UpgradeBotInstructionsHandler>,
    pub on_import_bot_skill_zip: Option<BotFileUploadHandler>,
    pub on_unpin_bot_skill: Option<Arc<dyn Fn(String, String) + Send + Sync>>,
    pub on_upload_bot_tone: Option<BotFileUploadHandler>,
    pub on_remove_bot_tone: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_open_room_workspace: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub workspace_root: Option<PathBuf>,
    streaming_md_cache: Arc<Mutex<StreamingMarkdownCache>>,
    pub layout_probe: Option<LayoutProbe>,
    pub genui_layout_probe: Option<GenUiLayoutProbe>,
}

pub type LayoutProbe = std::sync::Arc<
    std::sync::Mutex<std::collections::BTreeMap<&'static str, gpui::Bounds<gpui::Pixels>>>,
>;

impl BotsPane {
    pub fn new(cx: &mut Context<Self>, callbacks: BotsPaneCallbacks) -> Self {
        let (inline_a2ui_tx, inline_a2ui_rx) = async_channel::unbounded::<BotInlineA2UiAction>();
        let inline_a2ui_task = cx.spawn(async move |this, cx| {
            while let Ok(action) = inline_a2ui_rx.recv().await {
                if this
                    .update(cx, |pane, cx| {
                        pane.handle_inline_a2ui_action(action, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            bots: Vec::new(),
            selected_bot_id: None,
            active_conversation_id_by_bot: HashMap::new(),
            bot_request_gen_by_bot: HashMap::new(),
            runs_by_bot: HashMap::new(),
            messages_by_bot: HashMap::new(),
            message_snapshot_at: HashMap::new(),
            chat_resynced_at: None,
            chat_done_at: HashMap::new(),
            chat_passes_by_bot: HashMap::new(),
            finished_chat_messages_by_bot: HashMap::new(),
            settings_by_bot: HashMap::new(),
            updating_execution_modes: HashSet::new(),
            upgrading_template_bot_ids: HashSet::new(),
            genui_blocks_by_bot: HashMap::new(),
            browser_state_by_bot: HashMap::new(),
            routines_by_bot: HashMap::new(),
            workflows_by_bot: HashMap::new(),
            workflow_runs_by_bot: HashMap::new(),
            workflow_trace_by_run: HashMap::new(),
            selected_workflow_run_id: None,
            routine_dry_run_notice: None,
            workflow_dry_run_notice: None,
            available_connectors: Vec::new(),
            bindings_by_bot: HashMap::new(),
            integrations_by_bot: HashMap::new(),
            automations_by_bot: HashMap::new(),
            skills_by_bot: HashMap::new(),
            tone_files_by_bot: HashMap::new(),
            mcp_preview_by_bot: HashMap::new(),
            approval_cards_by_bot: HashMap::new(),
            qa_requests: Vec::new(),
            rooms: Vec::new(),
            room_details: HashMap::new(),
            room_progress_by_room: HashMap::new(),
            active_room_id: None,
            room_members_editor_open: false,
            room_members_editor_room_id: None,
            room_members_draft_ids: Vec::new(),
            room_send_mode_by_room: HashMap::new(),
            room_reply_target_by_room: HashMap::new(),
            room_reply_picker_open: false,
            room_reply_picker_trigger_bounds: Arc::new(Mutex::new(None)),
            committing_room_card_ids: HashSet::new(),
            selected_run_id: None,
            dismissed_confirm_card_ids: Vec::new(),
            inspector_open: false,
            inspector_tab: BotsInspectorTab::Overview,
            diagnostics_open: false,
            estop_active: false,
            busy: false,
            error_message: None,
            composer: ComposerBuffer::new(),
            pending_attachments: Vec::new(),
            last_submitted_draft: None,
            last_working_attachments_by_bot: HashMap::new(),
            cursor_blink: CursorBlink::default(),
            auto_fill: StarterAutoFillState::default(),
            runs_scroll: ScrollHandle::new(),
            bot_list_state: ListState::new(0, ListAlignment::Bottom, px(dim::legacy::D400)),
            room_list_state: ListState::new(0, ListAlignment::Bottom, px(dim::legacy::D400)),
            bot_list_preamble_count: std::cell::Cell::new(0),
            room_list_preamble_count: std::cell::Cell::new(0),
            bot_pending_anchor: std::cell::RefCell::new(None),
            room_pending_anchor: std::cell::RefCell::new(None),
            bot_paging_by_bot: HashMap::new(),
            room_paging_by_room: HashMap::new(),
            transcript_lru: TranscriptLruCache::default(),
            tool_output_blobs: HashMap::new(),
            tool_output_blobs_order: VecDeque::new(),
            pending_scroll_to_bottom: false,
            follow_submitted_scroll_bot_id: None,
            inspector_scroll: ScrollHandle::new(),
            composer_bounds: None,
            composer_caret_pos: None,
            composer_lines: Rc::new(Vec::new()),
            composer_drag: ComposerDragState::default(),
            composer_scroll_y: px(0.0),
            composer_content_height: px(COMPOSER_LINE_HEIGHT_PX),
            composer_viewport_height: px(space::legacy::PX44),
            text_selection: ChatTextSelection::shared(),
            last_delta_seq_by_msg: HashMap::new(),
            stream_cleaners_by_msg: HashMap::new(),
            liveness_epoch: Instant::now(),
            last_liveness_tick_ms: 0,
            quiet_watchers: HashMap::new(),
            working_turns_by_bot: HashMap::new(),
            recovery_policies: HashMap::new(),
            liveness_poll_gen: 0,
            liveness_poll_task: None,
            was_window_active: true,
            copied_item_id: None,
            copy_feedback_gen: 0,
            search_open: false,
            search_focused: false,
            search_composer: ComposerBuffer::new(),
            search_cursor_blink: CursorBlink::default(),
            search_bounds: None,
            search_caret_x: None,
            context_menu: None,
            remote_destination: None,
            host_mode: HostMode::Normal,
            connected: true,
            registry: ProviderRegistry::default(),
            picker_providers: Vec::new(),
            auth_needed_providers: HashSet::new(),
            model_picker_open: false,
            model_picker_tab_provider: None,
            model_picker_trigger_bounds: Arc::new(Mutex::new(None)),
            bot_model_pref_by_bot: HashMap::new(),
            optimistic_bot_models: HashMap::new(),
            raw_subagent_configs_by_bot: HashMap::new(),
            subagent_configs_by_bot: HashMap::new(),
            subagent_editor_open_by_bot: HashSet::new(),
            subagent_refreshing_providers: HashSet::new(),
            subagent_auto_refreshed_providers: HashSet::new(),
            mention_candidates: Vec::new(),
            mention_active_index: 0,
            mention_dismissed_start: None,
            slash_skill_active_index: 0,
            slash_skill_dismissed_start: None,
            expanded_bot_calls: HashSet::new(),
            submitted_inline_a2ui_labels: HashMap::new(),
            inline_a2ui_toggle_overrides: HashMap::new(),
            last_inline_a2ui_submit: None,
            inline_a2ui_tx,
            _inline_a2ui_task: inline_a2ui_task,
            callbacks,
            expanded_pass_messages: HashSet::new(),
            on_summarize_room_chain: None,
            on_delete_room_queue_item: None,
            on_refresh_models: None,
            on_connect_provider: None,
            on_save_subagent_config: None,
            on_computer_takeover: None,
            on_computer_stop: None,
            computer_sessions_by_bot: HashMap::new(),
            computer_action_in_flight: false,
            on_run_prompt_with_deep_drill: None,
            on_run_prompt_with_attachments: None,
            on_set_write_mode: None,
            on_stop_bot_conversation: None,
            bot_deep_drill_overrides: HashMap::new(),
            room_deep_drill_by_room: HashMap::new(),
            room_deliveries: HashMap::new(),
            before_room_drafts: HashMap::new(),
            on_halt_room_bot: None,
            on_commit_room_card: None,
            on_load_bot_messages_page: None,
            on_load_room_messages_page: None,
            on_load_tool_output_blob: None,
            on_upgrade_bot_instructions: None,
            on_import_bot_skill_zip: None,
            on_unpin_bot_skill: None,
            on_upload_bot_tone: None,
            on_remove_bot_tone: None,
            on_open_room_workspace: None,
            workspace_root: None,
            streaming_md_cache: Arc::new(Mutex::new(StreamingMarkdownCache::default())),
            layout_probe: None,
            genui_layout_probe: None,
        }
    }

    pub fn set_cloud_context(
        &mut self,
        remote_destination: Option<String>,
        host_mode: HostMode,
        connected: bool,
        cx: &mut Context<Self>,
    ) {
        if self.remote_destination != remote_destination
            || self.host_mode != host_mode
            || self.connected != connected
        {
            self.remote_destination = remote_destination;
            self.host_mode = host_mode;
            self.connected = connected;
            cx.notify();
        }
    }

    pub fn set_computer_status(&mut self, status: &ComputerStatusDto, cx: &mut Context<Self>) {
        let mut next = HashMap::new();
        for session in &status.active_sessions {
            if session.is_active() {
                next.insert(session.bot_id.clone(), session.clone());
            }
        }
        if self.computer_sessions_by_bot != next {
            self.computer_sessions_by_bot = next;
            cx.notify();
        }
    }

    pub fn apply_computer_session_update(
        &mut self,
        session: ActiveComputerSessionDto,
        cx: &mut Context<Self>,
    ) {
        let bot_id = session.bot_id.trim().to_string();
        if bot_id.is_empty() {
            return;
        }
        let changed = if session.is_active() {
            let existing = self.computer_sessions_by_bot.get(&bot_id);
            if existing != Some(&session) {
                self.computer_sessions_by_bot.insert(bot_id, session);
                true
            } else {
                false
            }
        } else {
            self.computer_sessions_by_bot.remove(&bot_id).is_some()
        };
        if changed {
            cx.notify();
        }
    }

    pub fn finish_computer_action(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        let was_in_flight = self.computer_action_in_flight;
        self.computer_action_in_flight = false;
        if let Some(err) = error {
            self.set_error(Some(err), cx);
        } else if was_in_flight {
            cx.notify();
        }
    }

    pub fn active_computer_session(&self, bot_id: &str) -> Option<&ActiveComputerSessionDto> {
        self.computer_sessions_by_bot
            .get(bot_id)
            .filter(|session| session.is_active())
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.theme_mode = mode;
        cx.notify();
    }

    pub fn set_mention_candidates(
        &mut self,
        candidates: Vec<BotMentionCandidate>,
        cx: &mut Context<Self>,
    ) {
        if self.mention_candidates != candidates {
            self.mention_candidates = candidates;
            self.mention_active_index = 0;
            cx.notify();
        }
    }

    fn reset_mention_nav(&mut self) {
        self.mention_active_index = 0;
        self.mention_dismissed_start = None;
    }

    fn active_mention_popup(&self) -> Option<(Range<usize>, Vec<BotMentionCandidate>, usize)> {
        if self.is_input_disabled() || self.composer.is_composing() || self.search_focused {
            return None;
        }
        let cursor_byte = self.composer.selected_range().end;
        let (range, query) = extract_at_mention_query(self.composer.text(), cursor_byte)?;
        if self.mention_dismissed_start == Some(range.start) {
            return None;
        }
        let active_room = self.active_room_and_messages().map(|(room, _)| room);
        let scoped =
            scope_mention_candidates_for_room(&self.mention_candidates, active_room.as_ref());
        let filtered: Vec<BotMentionCandidate> = filter_mention_candidates(&scoped, &query)
            .into_iter()
            .cloned()
            .collect();
        if filtered.is_empty() {
            return None;
        }
        let active_ix = self.mention_active_index.min(filtered.len() - 1);
        Some((range, filtered, active_ix))
    }

    fn apply_mention_pick(
        &mut self,
        range: Range<usize>,
        display_name: &str,
        cx: &mut Context<Self>,
    ) {
        let active_id = self.selected_bot_id.clone();
        self.auto_fill.mark_manual_edit(active_id.as_deref());
        let (next_text, next_cursor) = apply_at_mention(self.composer.text(), range, display_name);
        set_composer_text(&mut self.composer, &next_text);
        self.composer.set_cursor_utf8(next_cursor);
        self.reset_mention_nav();
        self.reset_slash_skill_nav();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn reset_slash_skill_nav(&mut self) {
        self.slash_skill_active_index = 0;
        self.slash_skill_dismissed_start = None;
    }

    fn active_slash_skill_popup(&self) -> Option<(Range<usize>, Vec<BotSkillItem>, usize)> {
        if self.is_input_disabled()
            || self.active_room_id.is_some()
            || self.composer.is_composing()
            || self.search_focused
        {
            return None;
        }
        let bot_id = self.selected_bot_id.as_deref()?;
        let skills = self.skills_by_bot.get(bot_id)?;
        if skills.is_empty() {
            return None;
        }
        let cursor_byte = self.composer.selected_range().end;
        let (range, query) = crate::bot_genui_skills_view::extract_slash_skill_query(
            self.composer.text(),
            cursor_byte,
        )?;
        if self.slash_skill_dismissed_start == Some(range.start) {
            return None;
        }
        let filtered: Vec<BotSkillItem> =
            crate::bot_genui_skills_view::filter_slash_skill_candidates(skills, &query)
                .into_iter()
                .cloned()
                .collect();
        if filtered.is_empty() {
            return None;
        }
        let active_ix = self.slash_skill_active_index.min(filtered.len() - 1);
        Some((range, filtered, active_ix))
    }

    fn apply_slash_skill_pick(
        &mut self,
        range: Range<usize>,
        skill_id: &str,
        cx: &mut Context<Self>,
    ) {
        let active_id = self.selected_bot_id.clone();
        self.auto_fill.mark_manual_edit(active_id.as_deref());
        let (next_text, next_cursor) = crate::bot_genui_skills_view::apply_slash_skill_pick(
            self.composer.text(),
            range,
            skill_id,
        );
        set_composer_text(&mut self.composer, &next_text);
        self.composer.set_cursor_utf8(next_cursor);
        self.reset_slash_skill_nav();
        self.reset_mention_nav();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn toggle_bot_call_expanded(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.expanded_bot_calls.remove(&key) {
            self.expanded_bot_calls.insert(key);
        }
        cx.notify();
    }

    pub fn set_bots(
        &mut self,
        bots: Vec<BotListItemView>,
        selected_bot_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let prev_selected = self.selected_bot_id.clone();
        let next_selected = selected_bot_id
            .filter(|id| bots.iter().any(|b| &b.bot_id == id))
            .or_else(|| {
                self.selected_bot_id
                    .as_ref()
                    .filter(|id| bots.iter().any(|b| &b.bot_id == *id))
                    .cloned()
            })
            .or_else(|| bots.iter().find(|b| b.is_primary).map(|b| b.bot_id.clone()))
            .or_else(|| bots.first().map(|b| b.bot_id.clone()));

        let mut switched_conversations: Vec<String> = Vec::new();
        for bot in &bots {
            if let Some(cid) = normalized_non_empty_id(bot.conversation_id.as_deref()) {
                let prev = self.active_conversation_id_by_bot.get(&bot.bot_id);
                if prev.map(String::as_str) != Some(cid) {
                    if prev.is_some() {
                        switched_conversations.push(bot.bot_id.clone());
                    }
                    self.active_conversation_id_by_bot
                        .insert(bot.bot_id.clone(), cid.to_string());
                }
            }
        }
        let removed_bot_ids: Vec<String> = self
            .bots
            .iter()
            .filter(|prev| !bots.iter().any(|next| next.bot_id == prev.bot_id))
            .map(|prev| prev.bot_id.clone())
            .collect();
        self.bots = bots;
        self.selected_bot_id = next_selected;

        for removed_id in &removed_bot_ids {
            self.prune_bot_caches(removed_id);
        }

        for switched_bot_id in switched_conversations {
            self.reset_bot_conversation_scope(&switched_bot_id);
        }

        if prev_selected != self.selected_bot_id {
            if let Some(prev_id) = prev_selected.as_deref() {
                self.bump_bot_request_generation(prev_id);
            }
            if let Some(next_id) = self.selected_bot_id.clone() {
                self.bump_bot_request_generation(&next_id);
            }
            self.selected_run_id = None;
            self.context_menu = None;
            self.pending_scroll_to_bottom = false;
            self.follow_submitted_scroll_bot_id = None;
            if self.selected_bot_id.is_none() {
                self.inspector_open = false;
            }
            self.text_selection.borrow_mut().clear();
            self.reset_bot_list_state();
        }
        self.sync_liveness_watchers(cx);
        self.sync_auto_fill();
        cx.notify();
    }

    fn prune_bot_caches(&mut self, bot_id: &str) {
        self.mention_candidates.retain(|c| c.bot_id != bot_id);
        self.runs_by_bot.remove(bot_id);
        self.messages_by_bot.remove(bot_id);
        self.active_conversation_id_by_bot.remove(bot_id);
        self.bot_request_gen_by_bot.remove(bot_id);
        self.message_snapshot_at.remove(bot_id);
        self.chat_done_at.retain(|(bid, _), _| bid != bot_id);
        self.chat_passes_by_bot.remove(bot_id);
        self.finished_chat_messages_by_bot.remove(bot_id);
        self.settings_by_bot.remove(bot_id);
        self.updating_execution_modes.remove(bot_id);
        self.upgrading_template_bot_ids.remove(bot_id);
        self.genui_blocks_by_bot.remove(bot_id);
        self.browser_state_by_bot.remove(bot_id);
        self.routines_by_bot.remove(bot_id);
        self.workflows_by_bot.remove(bot_id);
        self.workflow_runs_by_bot.remove(bot_id);
        self.bindings_by_bot.remove(bot_id);
        self.integrations_by_bot.remove(bot_id);
        self.automations_by_bot.remove(bot_id);
        self.skills_by_bot.remove(bot_id);
        self.tone_files_by_bot.remove(bot_id);
        self.mcp_preview_by_bot.remove(bot_id);
        self.approval_cards_by_bot.remove(bot_id);
        self.last_delta_seq_by_msg
            .retain(|(bid, _), _| bid != bot_id);
        self.stream_cleaners_by_msg
            .retain(|(bid, _), _| bid != bot_id);
        self.quiet_watchers.remove(bot_id);
        self.working_turns_by_bot.remove(bot_id);
        self.recovery_policies.remove(bot_id);
        self.bot_model_pref_by_bot.remove(bot_id);
        self.optimistic_bot_models.remove(bot_id);
        self.subagent_configs_by_bot.remove(bot_id);
        self.subagent_editor_open_by_bot.remove(bot_id);
        self.bot_paging_by_bot.remove(bot_id);
        self.transcript_lru
            .remove(&TranscriptCacheKey::Bot(bot_id.to_string()));
    }

    pub fn remove_bot(&mut self, bot_id: &str, cx: &mut Context<Self>) -> bool {
        let was_selected =
            remove_bot_from_roster(&mut self.bots, &mut self.selected_bot_id, bot_id);
        self.prune_bot_caches(bot_id);
        if was_selected {
            self.selected_run_id = None;
            self.context_menu = None;
            self.pending_scroll_to_bottom = false;
            self.follow_submitted_scroll_bot_id = None;
            self.inspector_open = false;
            self.text_selection.borrow_mut().clear();
            self.reset_bot_list_state();
        }
        self.sync_liveness_watchers(cx);
        self.sync_auto_fill();
        cx.notify();
        was_selected
    }

    fn reset_bot_list_state(&mut self) {
        self.bot_list_state.reset(0);
        self.bot_list_preamble_count.set(0);
        *self.bot_pending_anchor.borrow_mut() = None;
    }

    fn reset_room_list_state(&mut self) {
        self.room_list_state.reset(0);
        self.room_list_preamble_count.set(0);
        *self.room_pending_anchor.borrow_mut() = None;
    }

    fn active_transcript_cache_key(&self) -> Option<TranscriptCacheKey> {
        if let Some(room_id) = self.active_room_id.as_ref() {
            Some(TranscriptCacheKey::Room(room_id.clone()))
        } else {
            self.selected_bot_id
                .as_ref()
                .map(|bot_id| TranscriptCacheKey::Bot(bot_id.clone()))
        }
    }

    /// Enforces Dual LRU caps (`5 × 200` messages and `32 MiB` inactive + blob byte budget) on cached transcripts.
    pub fn enforce_transcript_lru_caps(&mut self) -> Vec<TranscriptCacheKey> {
        let active = self.active_transcript_cache_key();
        let mut stores = TranscriptCacheStores {
            messages_by_bot: &mut self.messages_by_bot,
            room_details: &mut self.room_details,
            bot_paging: &mut self.bot_paging_by_bot,
            room_paging: &mut self.room_paging_by_room,
            tool_output_blobs: &mut self.tool_output_blobs,
            tool_output_blobs_order: &mut self.tool_output_blobs_order,
        };
        self.transcript_lru
            .enforce_caps(active.as_ref(), &mut stores)
    }

    fn is_room_following_latest(&self) -> bool {
        if self.pending_scroll_to_bottom {
            return true;
        }
        let count = self.room_list_state.item_count();
        if count == 0 {
            return true;
        }
        self.room_list_state.logical_scroll_top().item_ix >= count.saturating_sub(1)
    }

    fn scroll_chat_to_bottom(&self) {
        let max_y = self.runs_scroll.max_offset().height;
        self.runs_scroll.set_offset(gpui::point(px(0.0), -max_y));
        if self.active_room_id.is_some() {
            let count = self.room_list_state.item_count();
            if count > 0 {
                self.room_list_state.scroll_to_reveal_item(count - 1);
            }
        } else {
            let count = self.bot_list_state.item_count();
            if count > 0 {
                self.bot_list_state.scroll_to_reveal_item(count - 1);
            }
        }
    }

    fn request_scroll_to_bottom_if_following(&mut self, bot_id: &str) {
        if self.selected_bot_id.as_deref() == Some(bot_id)
            && (self.pending_scroll_to_bottom
                || self.follow_submitted_scroll_bot_id.as_deref() == Some(bot_id))
        {
            self.pending_scroll_to_bottom = true;
            self.scroll_chat_to_bottom();
        }
    }

    pub fn set_runs(&mut self, bot_id: &str, runs: Vec<BotRunItemView>, cx: &mut Context<Self>) {
        self.runs_by_bot.insert(bot_id.to_string(), runs);
        self.sync_liveness_watchers(cx);
        if self.selected_bot_id.as_deref() == Some(bot_id) {
            if let Some(sel) = &self.selected_run_id
                && !self
                    .runs_by_bot
                    .get(bot_id)
                    .is_some_and(|list| list.iter().any(|r| &r.run_id == sel))
            {
                self.selected_run_id = None;
            }
            self.sync_auto_fill();
            self.request_scroll_to_bottom_if_following(bot_id);
        }
        cx.notify();
    }

    pub fn active_conversation_id(&self, bot_id: &str) -> Option<&str> {
        self.active_conversation_id_by_bot
            .get(bot_id)
            .map(String::as_str)
    }

    pub fn current_request_generation(&self, bot_id: &str) -> u64 {
        self.bot_request_gen_by_bot
            .get(bot_id)
            .copied()
            .unwrap_or(0)
    }

    fn bump_bot_request_generation(&mut self, bot_id: &str) -> u64 {
        let entry = self
            .bot_request_gen_by_bot
            .entry(bot_id.to_string())
            .or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    fn reset_bot_conversation_scope(&mut self, bot_id: &str) {
        self.bump_bot_request_generation(bot_id);
        self.messages_by_bot.remove(bot_id);
        self.message_snapshot_at.remove(bot_id);
        self.chat_done_at.retain(|(bid, _), _| bid != bot_id);
        self.last_delta_seq_by_msg
            .retain(|(bid, _), _| bid != bot_id);
        self.stream_cleaners_by_msg
            .retain(|(bid, _), _| bid != bot_id);
        self.chat_passes_by_bot.remove(bot_id);
        self.finished_chat_messages_by_bot.remove(bot_id);
        let paging = self
            .bot_paging_by_bot
            .entry(bot_id.to_string())
            .or_default();
        paging.has_more = false;
        paging.next_before_seq = None;
        paging.loading_older = false;
        paging.in_flight_before_seq = None;
        paging.in_flight_conversation_id = None;
        paging.paging_epoch = paging.paging_epoch.saturating_add(1);
        if self.selected_bot_id.as_deref() == Some(bot_id) {
            self.reset_bot_list_state();
        }
    }

    pub fn reset_chat_streams(&mut self) {
        self.chat_resynced_at = Some(Instant::now());
        self.last_delta_seq_by_msg.clear();
        self.stream_cleaners_by_msg.clear();
        self.chat_done_at.clear();
        self.chat_passes_by_bot.clear();
        self.finished_chat_messages_by_bot.clear();
        let mut known_bots: HashSet<String> = self
            .bots
            .iter()
            .map(|b| b.bot_id.clone())
            .chain(self.messages_by_bot.keys().cloned())
            .chain(self.active_conversation_id_by_bot.keys().cloned())
            .chain(self.bot_request_gen_by_bot.keys().cloned())
            .collect();
        if let Some(selected) = self.selected_bot_id.clone() {
            known_bots.insert(selected);
        }
        for bot_id in known_bots {
            self.bump_bot_request_generation(&bot_id);
        }
        for paging in self.bot_paging_by_bot.values_mut() {
            paging.loading_older = false;
            paging.in_flight_before_seq = None;
            paging.in_flight_conversation_id = None;
            paging.paging_epoch = paging.paging_epoch.saturating_add(1);
        }
        for messages in self.messages_by_bot.values_mut() {
            for msg in messages.iter_mut() {
                msg.local_stream_active = false;
            }
        }
    }

    pub fn set_messages(
        &mut self,
        bot_id: &str,
        requested_at: Instant,
        requested_conversation_id: Option<String>,
        request_generation: Option<u64>,
        messages: Vec<BotChatMessageView>,
        cx: &mut Context<Self>,
    ) {
        let current_generation = self.current_request_generation(bot_id);
        let Some(target_conv_id) = resolve_bot_message_target(
            BotMessagePageTargetState {
                active_bot_id: self.selected_bot_id.as_deref(),
                active_conversation_id: self.active_conversation_id(bot_id),
                current_generation,
            },
            BotMessagePageTargetRequest {
                bot_id,
                conversation_id: requested_conversation_id.as_deref(),
                request_generation,
            },
            None,
        ) else {
            return;
        };
        if self
            .chat_resynced_at
            .is_some_and(|last| last > requested_at)
            || self
                .message_snapshot_at
                .get(bot_id)
                .is_some_and(|last| *last > requested_at)
        {
            return;
        }
        self.active_conversation_id_by_bot
            .insert(bot_id.to_string(), target_conv_id.clone());
        self.message_snapshot_at
            .insert(bot_id.to_string(), requested_at);
        self.chat_done_at
            .retain(|(id, _), done_at| id != bot_id || *done_at >= requested_at);
        let filtered = filter_bot_messages_for_conversation(&target_conv_id, messages);
        let previous = self.messages_by_bot.entry(bot_id.to_string()).or_default();
        let live_tail: Vec<BotChatMessageView> = previous
            .drain(..)
            .filter(|message| {
                let key = (bot_id.to_string(), message.message_id.clone());
                self.stream_cleaners_by_msg.contains_key(&key)
                    || self.chat_done_at.contains_key(&key)
            })
            .collect();
        let (merged, _) = merge_bot_view_messages_page(&live_tail, &filtered, false);
        *previous = merged;
        self.transcript_lru
            .touch(TranscriptCacheKey::Bot(bot_id.to_string()));
        self.enforce_transcript_lru_caps();
        let runs = self
            .runs_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let messages_slice = self
            .messages_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if let Some(outcome) = reconcile_bot_messages_progress_state(
            BotMessageReconcileInput {
                bot_id,
                active_conversation_id: &target_conv_id,
                messages: messages_slice,
                runs,
            },
            &mut self.chat_passes_by_bot,
            &mut self.finished_chat_messages_by_bot,
            &self.working_turns_by_bot,
            &self.quiet_watchers,
        ) {
            self.finish_chat_turn(bot_id, outcome, cx);
            self.sync_liveness_watchers(cx);
        }
        if self.selected_bot_id.as_deref() == Some(bot_id) {
            self.sync_auto_fill();
            self.request_scroll_to_bottom_if_following(bot_id);
        }
        cx.notify();
    }

    fn bot_feed_preamble_count(&self, bot_id: &str, paging: &TranscriptPagingState) -> usize {
        let has_load_older = paging.has_more || paging.loading_older;
        let has_genui = self
            .genui_blocks_by_bot
            .get(bot_id)
            .is_some_and(|blocks| !visible_genui_blocks(blocks).is_empty());
        let has_browser = self.browser_state_by_bot.get(bot_id).is_some_and(|s| {
            !s.steps.is_empty() || s.latest_screenshot.is_some() || s.active_wall.is_some()
        });
        usize::from(has_load_older) + usize::from(has_genui || has_browser)
    }

    /// Applies a cursor-paged `GET /api/bots/:id/messages` response, guarding `contentRevision`, request cursor, and scroll anchor.
    pub fn apply_bot_messages_page(
        &mut self,
        bot_id: &str,
        update: BotMessagesPageUpdate,
        cx: &mut Context<Self>,
    ) {
        let BotMessagesPageUpdate {
            requested_at,
            request_generation,
            requested_conversation_id,
            response_conversation_id,
            before_seq,
            messages,
            has_more,
            next_before_seq,
        } = update;
        let is_older_page = before_seq.is_some();
        let prev_paging = self
            .bot_paging_by_bot
            .get(bot_id)
            .cloned()
            .unwrap_or_default();

        let current_generation = self.current_request_generation(bot_id);
        let Some(target_conv_id) = resolve_bot_message_target(
            BotMessagePageTargetState {
                active_bot_id: self.selected_bot_id.as_deref(),
                active_conversation_id: self.active_conversation_id(bot_id),
                current_generation,
            },
            BotMessagePageTargetRequest {
                bot_id,
                conversation_id: requested_conversation_id.as_deref(),
                request_generation,
            },
            response_conversation_id.as_deref(),
        ) else {
            return;
        };

        if is_older_page {
            if !prev_paging.loading_older
                || prev_paging.in_flight_before_seq.as_deref() != before_seq.as_deref()
                || prev_paging
                    .in_flight_conversation_id
                    .as_deref()
                    .is_some_and(|cid| cid != target_conv_id.as_str())
            {
                return;
            }
        } else if self
            .chat_resynced_at
            .is_some_and(|last| last > requested_at)
            || self
                .message_snapshot_at
                .get(bot_id)
                .is_some_and(|last| *last > requested_at)
        {
            return;
        }
        self.active_conversation_id_by_bot
            .insert(bot_id.to_string(), target_conv_id.clone());
        if !is_older_page {
            self.message_snapshot_at
                .insert(bot_id.to_string(), requested_at);
            self.chat_done_at
                .retain(|(id, _), done_at| id != bot_id || *done_at >= requested_at);
        }

        let preamble_before = self.bot_feed_preamble_count(bot_id, &prev_paging);
        let filtered_messages = filter_bot_messages_for_conversation(&target_conv_id, messages);

        let existing = self
            .messages_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let existing_oldest_cursor = prev_paging
            .next_before_seq
            .clone()
            .or_else(|| existing.first().and_then(|m| m.page_seq.clone()));
        let incoming_oldest_cursor = next_before_seq
            .clone()
            .or_else(|| filtered_messages.first().and_then(|m| m.page_seq.clone()));

        let (merged, prepended_count) =
            merge_bot_view_messages_page(existing, &filtered_messages, is_older_page);
        let merged_oldest_cursor = merged.first().and_then(|m| m.page_seq.clone());

        let updated_paging = if is_older_page {
            TranscriptPagingState {
                has_more,
                next_before_seq: next_before_seq.or(merged_oldest_cursor),
                loading_older: false,
                in_flight_before_seq: None,
                in_flight_conversation_id: None,
                paging_epoch: prev_paging.paging_epoch,
            }
        } else {
            let already_has_older_loaded = match (
                parse_decimal_cursor_u128(existing_oldest_cursor.as_deref()),
                parse_decimal_cursor_u128(incoming_oldest_cursor.as_deref()),
            ) {
                (Some(old_k), Some(in_k)) => old_k < in_k,
                _ => false,
            };
            if already_has_older_loaded {
                TranscriptPagingState {
                    has_more: prev_paging.has_more,
                    next_before_seq: min_decimal_cursor(
                        existing_oldest_cursor,
                        merged_oldest_cursor,
                    ),
                    loading_older: prev_paging.loading_older,
                    in_flight_before_seq: prev_paging.in_flight_before_seq,
                    in_flight_conversation_id: prev_paging.in_flight_conversation_id,
                    paging_epoch: prev_paging.paging_epoch,
                }
            } else {
                TranscriptPagingState {
                    has_more,
                    next_before_seq: min_decimal_cursor(
                        incoming_oldest_cursor,
                        merged_oldest_cursor,
                    ),
                    loading_older: prev_paging.loading_older,
                    in_flight_before_seq: prev_paging.in_flight_before_seq,
                    in_flight_conversation_id: prev_paging.in_flight_conversation_id,
                    paging_epoch: prev_paging.paging_epoch,
                }
            }
        };
        let preamble_after = self.bot_feed_preamble_count(bot_id, &updated_paging);

        self.messages_by_bot.insert(bot_id.to_string(), merged);
        self.bot_paging_by_bot
            .insert(bot_id.to_string(), updated_paging);
        self.transcript_lru
            .touch(TranscriptCacheKey::Bot(bot_id.to_string()));
        self.enforce_transcript_lru_caps();
        let runs = self
            .runs_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let messages_slice = self
            .messages_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if let Some(outcome) = reconcile_bot_messages_progress_state(
            BotMessageReconcileInput {
                bot_id,
                active_conversation_id: &target_conv_id,
                messages: messages_slice,
                runs,
            },
            &mut self.chat_passes_by_bot,
            &mut self.finished_chat_messages_by_bot,
            &self.working_turns_by_bot,
            &self.quiet_watchers,
        ) {
            self.finish_chat_turn(bot_id, outcome, cx);
            self.sync_liveness_watchers(cx);
        }

        if self.selected_bot_id.as_deref() == Some(bot_id) && self.active_room_id.is_none() {
            if (is_older_page && prepended_count > 0) || preamble_before != preamble_after {
                let (_, pending_adjust) = splice_prepend_preserving_anchor(
                    &self.bot_list_state,
                    preamble_before,
                    preamble_after,
                    prepended_count,
                );
                self.bot_list_preamble_count.set(preamble_after);
                if let Some(adj) = pending_adjust {
                    *self.bot_pending_anchor.borrow_mut() = Some(adj);
                }
            }
            self.sync_auto_fill();
            if !is_older_page {
                self.request_scroll_to_bottom_if_following(bot_id);
            }
        }
        cx.notify();
    }

    pub fn set_bot_messages_page_load_failed(
        &mut self,
        bot_id: &str,
        before_seq: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(paging) = self.bot_paging_by_bot.get_mut(bot_id)
            && (before_seq.is_none() || paging.in_flight_before_seq.as_deref() == before_seq)
        {
            paging.loading_older = false;
            paging.in_flight_before_seq = None;
            paging.in_flight_conversation_id = None;
            cx.notify();
        }
    }

    pub fn request_load_older_bot_messages(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        let Some(handler) = self.on_load_bot_messages_page.clone() else {
            return;
        };
        let active_conv = self.active_conversation_id(bot_id).map(str::to_string);
        let request_generation = *self
            .bot_request_gen_by_bot
            .entry(bot_id.to_string())
            .or_insert(0);
        let paging = self
            .bot_paging_by_bot
            .entry(bot_id.to_string())
            .or_default();
        if paging.loading_older || !paging.has_more {
            return;
        }
        let cursor = paging.next_before_seq.clone().or_else(|| {
            self.messages_by_bot
                .get(bot_id)
                .and_then(|msgs| msgs.first())
                .and_then(|m| m.page_seq.clone())
        });
        let Some(before_seq) = cursor else {
            return;
        };
        paging.loading_older = true;
        paging.in_flight_before_seq = Some(before_seq.clone());
        paging.in_flight_conversation_id = active_conv.clone();
        handler(BotMessagesPageRequest {
            bot_id: bot_id.to_string(),
            conversation_id: active_conv,
            before_seq: Some(before_seq),
            limit: DEFAULT_TRANSCRIPT_PAGE_LIMIT,
            request_generation: Some(request_generation),
        });
        cx.notify();
    }

    /// Stores a fetched tool output blob response (`GET /api/bots/tool-output/:blobId`) and enforces the 32 MiB LRU cap.
    pub fn set_tool_output_blob_result(
        &mut self,
        blob_id: String,
        result: Result<ToolOutputBlobResponse, String>,
        cx: &mut Context<Self>,
    ) {
        self.tool_output_blobs_order
            .retain(|existing| existing != &blob_id);
        self.tool_output_blobs_order.push_back(blob_id.clone());
        match result {
            Ok(resp) => {
                self.tool_output_blobs.insert(
                    blob_id,
                    ToolOutputBlobViewState::Loaded {
                        content: resp.content,
                        byte_len: resp.byte_len,
                        truncated: resp.truncated,
                        expanded: true,
                    },
                );
            }
            Err(err) => {
                self.tool_output_blobs.insert(
                    blob_id,
                    ToolOutputBlobViewState::Error(humanize_tool_blob_error(&err)),
                );
            }
        }
        self.enforce_transcript_lru_caps();
        cx.notify();
    }

    /// Toggles expansion for a loaded tool output blob or fetches it on demand when not yet loaded.
    pub fn request_or_toggle_tool_output_blob(&mut self, blob_id: String, cx: &mut Context<Self>) {
        if let Some(ToolOutputBlobViewState::Loaded { expanded, .. }) =
            self.tool_output_blobs.get_mut(&blob_id)
        {
            *expanded = !*expanded;
            cx.notify();
            return;
        }
        if matches!(
            self.tool_output_blobs.get(&blob_id),
            Some(ToolOutputBlobViewState::Loading)
        ) {
            return;
        }
        if let Some(handler) = self.on_load_tool_output_blob.clone() {
            self.tool_output_blobs
                .insert(blob_id.clone(), ToolOutputBlobViewState::Loading);
            handler(blob_id);
            cx.notify();
        }
    }

    pub fn set_bot_settings(
        &mut self,
        bot_id: &str,
        requested_at: Instant,
        settings: BotChatSettings,
        cx: &mut Context<Self>,
    ) {
        if self
            .settings_by_bot
            .get(bot_id)
            .is_some_and(|(last, _)| *last > requested_at)
        {
            return;
        }
        let normalized_instructions = settings
            .instructions_md
            .clone()
            .filter(|s| !s.trim().is_empty());
        if let Some(bot) = self.bots.iter_mut().find(|b| b.bot_id == bot_id) {
            bot.instructions_md = normalized_instructions;
        }
        self.settings_by_bot
            .insert(bot_id.to_string(), (requested_at, settings));
        cx.notify();
    }

    pub fn apply_bot_instructions_snapshots(
        &mut self,
        snapshots: Vec<(String, Option<String>, Option<String>)>,
        requested_at: Instant,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for (bot_id, instructions_md, execution_mode) in snapshots {
            if self
                .settings_by_bot
                .get(&bot_id)
                .is_some_and(|(last, _)| *last > requested_at)
            {
                continue;
            }
            let normalized = instructions_md.filter(|s| !s.trim().is_empty());
            if let Some(bot) = self.bots.iter_mut().find(|b| b.bot_id == bot_id)
                && bot.instructions_md != normalized
            {
                bot.instructions_md = normalized.clone();
                changed = true;
            }
            let entry = self
                .settings_by_bot
                .entry(bot_id)
                .or_insert_with(|| (requested_at, BotChatSettings::default()));
            entry.0 = requested_at;
            if entry.1.instructions_md != normalized {
                entry.1.instructions_md = normalized;
                changed = true;
            }
            if let Some(mode) = execution_mode {
                entry.1.execution_mode = Some(mode);
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn trigger_upgrade_outdated_template_bots(&mut self, cx: &mut Context<Self>) {
        if self.busy || !self.upgrading_template_bot_ids.is_empty() {
            return;
        }
        let Some(handler) = self.on_upgrade_bot_instructions.clone() else {
            return;
        };
        let upgrades: Vec<(String, String)> = outdated_template_bots(&self.bots)
            .into_iter()
            .map(|(bot_id, latest)| (bot_id, latest.to_string()))
            .collect();
        if upgrades.is_empty() {
            return;
        }
        for (bot_id, _) in &upgrades {
            self.upgrading_template_bot_ids.insert(bot_id.clone());
        }
        handler(upgrades);
        cx.notify();
    }

    pub fn finish_bot_settings_patch(
        &mut self,
        bot_id: &str,
        result: Result<BotChatSettings, String>,
        cx: &mut Context<Self>,
    ) {
        self.updating_execution_modes.remove(bot_id);
        self.upgrading_template_bot_ids.remove(bot_id);
        match result {
            Ok(update) => {
                let (timestamp, settings) = self
                    .settings_by_bot
                    .entry(bot_id.to_string())
                    .or_insert_with(|| (Instant::now(), BotChatSettings::default()));
                *timestamp = Instant::now();
                settings.execution_mode = update.execution_mode.or(settings.execution_mode.take());
                if let Some(instructions) = update.instructions_md {
                    let normalized = (!instructions.trim().is_empty()).then_some(instructions);
                    settings.instructions_md = normalized.clone();
                    if let Some(bot) = self.bots.iter_mut().find(|b| b.bot_id == bot_id) {
                        bot.instructions_md = normalized;
                    }
                }
            }
            Err(message) if self.selected_bot_id.as_deref() == Some(bot_id) => {
                self.error_message = Some(message);
            }
            Err(_) => {}
        }
        cx.notify();
    }

    pub fn upsert_created_bot(
        &mut self,
        bot: BotListItemView,
        candidate: BotMentionCandidate,
        cx: &mut Context<Self>,
    ) {
        if let Some(cid) = normalized_non_empty_id(bot.conversation_id.as_deref()) {
            let changed = self
                .active_conversation_id_by_bot
                .insert(bot.bot_id.clone(), cid.to_string())
                .is_some_and(|prev| prev != cid);
            if changed {
                self.reset_bot_conversation_scope(&bot.bot_id);
            }
        }
        self.bots.retain(|current| current.bot_id != bot.bot_id);
        self.mention_candidates
            .retain(|current| current.bot_id != bot.bot_id);
        self.bots.push(bot);
        self.mention_candidates.push(candidate);
        cx.notify();
    }

    pub fn apply_chat_progress(
        &mut self,
        bot_id: &str,
        conversation_id: Option<&str>,
        progress: BotChatProgress,
        cx: &mut Context<Self>,
    ) {
        let now = self.now_ms();
        let active_conversation_id = self
            .active_conversation_id_by_bot
            .get(bot_id)
            .map(String::as_str);
        let messages_slice = self
            .messages_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        match apply_bot_chat_progress_state(
            BotChatProgressInput {
                bot_id,
                active_conversation_id,
                event_conversation_id: conversation_id,
                progress: &progress,
                now_ms: now,
                messages: messages_slice,
            },
            &mut self.chat_passes_by_bot,
            &mut self.finished_chat_messages_by_bot,
            &mut self.quiet_watchers,
            &mut self.working_turns_by_bot,
        ) {
            BotChatProgressOutcome::Ignored => return,
            BotChatProgressOutcome::Updated => {
                if let Some(policy) = self.recovery_policies.get_mut(bot_id) {
                    policy.reset();
                }
                self.sync_liveness_watchers(cx);
            }
            BotChatProgressOutcome::Finished(outcome) => {
                if let Some(entry) = self.messages_by_bot.get_mut(bot_id)
                    && let Some(existing) = entry
                        .iter_mut()
                        .find(|m| m.message_id == progress.message_id)
                {
                    existing.local_stream_active = false;
                    existing.phase = progress.phase.to_message_phase();
                    existing.is_final = Some(true);
                }
                self.finish_chat_turn(bot_id, outcome, cx);
                self.sync_liveness_watchers(cx);
            }
        }
        cx.notify();
    }

    pub fn apply_chat_delta(
        &mut self,
        bot_id: &str,
        conversation_id: Option<&str>,
        message_id: &str,
        seq: u64,
        delta: &str,
        cx: &mut Context<Self>,
    ) {
        let active_conv = self.active_conversation_id(bot_id);
        if !ws_event_matches_active_conversation(active_conv, conversation_id) {
            return;
        }
        let Some(bound_conv) = normalized_non_empty_id(conversation_id).map(str::to_string) else {
            return;
        };
        let key = (bot_id.to_string(), message_id.to_string());
        if seq > 0 {
            if let Some(&last_seq) = self.last_delta_seq_by_msg.get(&key)
                && seq <= last_seq
            {
                return;
            }
            self.last_delta_seq_by_msg.insert(key.clone(), seq);
        }
        let now = self.now_ms();
        self.quiet_watchers
            .entry(bot_id.to_string())
            .or_default()
            .on_activity(now);
        self.working_turns_by_bot
            .entry(bot_id.to_string())
            .and_modify(|turn| {
                turn.last_activity_ms = now;
                turn.outcome = None;
                turn.final_elapsed_ms = None;
                turn.streaming_message_id = Some(message_id.to_string());
                turn.error_detail = None;
            })
            .or_insert_with(|| BotWorkingTurnState {
                started_at_ms: now,
                last_activity_ms: now,
                final_elapsed_ms: None,
                outcome: None,
                details_expanded: false,
                last_prompt: None,
                attachment_only: false,
                streaming_message_id: Some(message_id.to_string()),
                error_detail: None,
                phase_label: None,
            });
        if let Some(policy) = self.recovery_policies.get_mut(bot_id) {
            policy.reset();
        }
        self.sync_liveness_poll_timer(cx);
        let cleaned_delta = self
            .stream_cleaners_by_msg
            .entry(key)
            .or_default()
            .push(delta);
        let entry = self.messages_by_bot.entry(bot_id.to_string()).or_default();
        if let Some(existing) = entry.iter_mut().find(|m| m.message_id == message_id) {
            if !is_final_bot_view_message(existing) && !cleaned_delta.is_empty() {
                existing.content.push_str(&cleaned_delta);
                existing.local_stream_active = true;
            }
            if existing.conversation_id.is_none() {
                existing.conversation_id = Some(bound_conv);
            }
        } else {
            entry.push(BotChatMessageView {
                message_id: message_id.to_string(),
                conversation_id: Some(bound_conv),
                role: "assistant".to_string(),
                content: cleaned_delta,
                created_label: None,
                phase: BotMessagePhase::Pass1,
                is_final: Some(false),
                local_stream_active: true,
                ..Default::default()
            });
        }
        self.request_scroll_to_bottom_if_following(bot_id);
        cx.notify();
    }

    pub fn apply_chat_done(
        &mut self,
        bot_id: &str,
        conversation_id: Option<&str>,
        message_id: &str,
        content: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let active_conv = self.active_conversation_id(bot_id);
        if !ws_event_matches_active_conversation(active_conv, conversation_id) {
            return false;
        }
        let Some(bound_conv) = normalized_non_empty_id(conversation_id).map(str::to_string) else {
            return false;
        };
        let key = (bot_id.to_string(), message_id.to_string());
        self.last_delta_seq_by_msg.remove(&key);
        self.chat_done_at.insert(key.clone(), Instant::now());
        let flushed_tail = self
            .stream_cleaners_by_msg
            .remove(&key)
            .map(|mut cleaner| cleaner.finish())
            .unwrap_or_default();
        let cleaned_content = clean_bot_response(content);
        let entry = self.messages_by_bot.entry(bot_id.to_string()).or_default();
        if let Some(existing) = entry.iter_mut().find(|m| m.message_id == message_id) {
            if !cleaned_content.is_empty() {
                existing.content = cleaned_content;
            } else if !flushed_tail.is_empty() {
                existing.content.push_str(&flushed_tail);
            }
            existing.conversation_id = Some(bound_conv);
            existing.phase = BotMessagePhase::Done;
            existing.is_final = Some(true);
            existing.local_stream_active = false;
        } else {
            let final_content = if !cleaned_content.is_empty() {
                cleaned_content
            } else {
                flushed_tail
            };
            entry.push(BotChatMessageView {
                message_id: message_id.to_string(),
                conversation_id: Some(bound_conv),
                role: "assistant".to_string(),
                content: final_content,
                phase: BotMessagePhase::Done,
                is_final: Some(true),
                local_stream_active: false,
                ..Default::default()
            });
        }
        self.finished_chat_messages_by_bot
            .entry(bot_id.to_string())
            .or_default()
            .insert(message_id.to_string());
        if let Some(passes) = self.chat_passes_by_bot.get_mut(bot_id) {
            passes.remove(message_id);
            if passes.is_empty() {
                self.chat_passes_by_bot.remove(bot_id);
            }
        }
        self.finish_chat_turn(bot_id, WorkingVisualState::Done, cx);
        if self.selected_bot_id.as_deref() == Some(bot_id) {
            self.sync_auto_fill();
            self.request_scroll_to_bottom_if_following(bot_id);
        }
        if self.follow_submitted_scroll_bot_id.as_deref() == Some(bot_id) {
            self.follow_submitted_scroll_bot_id = None;
        }
        cx.notify();
        true
    }

    fn finish_chat_turn(
        &mut self,
        bot_id: &str,
        outcome: WorkingVisualState,
        cx: &mut Context<Self>,
    ) {
        let now = self.now_ms();
        if let Some(turn) = self.working_turns_by_bot.get_mut(bot_id) {
            turn.last_activity_ms = now;
            turn.final_elapsed_ms = Some(now.saturating_sub(turn.started_at_ms));
            turn.outcome = Some(outcome);
            turn.streaming_message_id = None;
            turn.error_detail = None;
            turn.phase_label = None;
        }
        if let Some(watcher) = self.quiet_watchers.get_mut(bot_id) {
            watcher.stop();
        }
        if let Some(policy) = self.recovery_policies.get_mut(bot_id) {
            policy.reset();
        }
        self.sync_liveness_poll_timer(cx);
    }

    pub fn select_bot_external(&mut self, bot_id: String, cx: &mut Context<Self>) {
        let prev_selected = self.selected_bot_id.clone();
        let changed = self.active_room_id.is_some()
            || self.selected_bot_id.as_deref() != Some(bot_id.as_str());
        self.selected_bot_id = Some(bot_id.clone());
        self.change_composer_room(None);
        self.computer_action_in_flight = false;
        self.selected_run_id = None;
        self.diagnostics_open = false;
        self.context_menu = None;
        self.room_reply_picker_open = false;
        self.composer_drag.end_drag();
        self.pending_scroll_to_bottom = false;
        self.follow_submitted_scroll_bot_id = None;
        self.text_selection.borrow_mut().clear();
        self.transcript_lru
            .touch(TranscriptCacheKey::Bot(bot_id.clone()));
        self.enforce_transcript_lru_caps();
        if changed {
            if let Some(prev_id) = prev_selected.as_deref()
                && prev_id != bot_id.as_str()
            {
                self.bump_bot_request_generation(prev_id);
            }
            let request_generation = self.bump_bot_request_generation(&bot_id);
            self.reset_bot_list_state();
            if !self.messages_by_bot.contains_key(&bot_id)
                && let Some(handler) = self.on_load_bot_messages_page.clone()
            {
                let active_conv = self.active_conversation_id(&bot_id).map(str::to_string);
                handler(BotMessagesPageRequest {
                    bot_id,
                    conversation_id: active_conv,
                    before_seq: None,
                    limit: DEFAULT_TRANSCRIPT_PAGE_LIMIT,
                    request_generation: Some(request_generation),
                });
            }
        }
        self.sync_auto_fill();
        cx.notify();
    }

    pub fn prefill_bot_composer(&mut self, bot_id: &str, prompt: &str, cx: &mut Context<Self>) {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return;
        }
        self.search_focused = false;
        self.composer_drag.end_drag();
        let existing = self.composer.text().trim().to_string();
        let next_text =
            if existing.is_empty() || self.auto_fill.is_untouched_auto_fill(self.composer.text()) {
                trimmed.to_string()
            } else if existing.contains(trimmed) {
                existing
            } else {
                format!("{existing}\n\n{trimmed}")
            };
        set_composer_text(&mut self.composer, &next_text);
        self.auto_fill.mark_manual_edit(Some(bot_id));
        self.composer_scroll_y = px(0.0);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    pub fn set_qa_requests(&mut self, requests: Vec<QaRequest>, cx: &mut Context<Self>) {
        self.qa_requests = requests;
        cx.notify();
    }

    pub fn set_rooms(&mut self, rooms: Vec<RoomSummary>, cx: &mut Context<Self>) {
        self.rooms = rooms;
        prune_room_send_modes(&mut self.room_send_mode_by_room, &self.rooms);
        prune_room_reply_targets(&mut self.room_reply_target_by_room, &self.rooms);
        if let Some(active) = &self.active_room_id
            && !self.rooms.iter().any(|r| &r.room_id == active)
        {
            self.change_composer_room(None);
            self.room_reply_picker_open = false;
            self.composer_drag.end_drag();
            self.reset_room_list_state();
            self.reset_bot_list_state();
        }
        cx.notify();
    }

    pub fn set_room_reply_target(
        &mut self,
        room_id: &str,
        target: Option<RoomReplyTarget>,
        cx: &mut Context<Self>,
    ) {
        match target {
            Some(next) => {
                self.room_reply_target_by_room
                    .insert(room_id.to_string(), next);
            }
            None => {
                self.room_reply_target_by_room.remove(room_id);
            }
        }
        self.room_reply_picker_open = false;
        cx.notify();
    }

    pub fn effective_room_reply_target(&self, room: &RoomSummary) -> Option<RoomReplyTarget> {
        let target = self.room_reply_target_by_room.get(&room.room_id)?;
        match target {
            RoomReplyTarget::All => Some(RoomReplyTarget::All),
            RoomReplyTarget::Bot { bot_id } => room
                .member_bot_ids()
                .iter()
                .any(|id| id == bot_id)
                .then(|| RoomReplyTarget::Bot {
                    bot_id: bot_id.clone(),
                }),
        }
    }

    pub fn room_reply_target_label(&self, room: &RoomSummary) -> String {
        match self.effective_room_reply_target(room) {
            Some(RoomReplyTarget::All) => "답장: 모든 봇".to_string(),
            Some(RoomReplyTarget::Bot { bot_id }) => {
                let name = self
                    .bots
                    .iter()
                    .find(|b| b.bot_id == bot_id)
                    .map(display_bot_title)
                    .unwrap_or(bot_id.as_str());
                format!("답장: {name}")
            }
            None => "답장: 자동".to_string(),
        }
    }

    fn room_model_picker_bot_id(&self, room: &RoomSummary) -> Option<String> {
        let member_ids = room.member_bot_ids();
        if let Some(RoomReplyTarget::Bot { bot_id }) = self.effective_room_reply_target(room) {
            return Some(bot_id);
        }
        if let Some(coord) = room
            .coordinator_bot_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && member_ids.iter().any(|m| m == id))
        {
            return Some(coord.to_string());
        }
        member_ids.into_iter().next()
    }

    fn toggle_room_reply_picker(&mut self, cx: &mut Context<Self>) {
        self.room_reply_picker_open = !self.room_reply_picker_open;
        if self.room_reply_picker_open {
            self.model_picker_open = false;
        }
        cx.notify();
    }

    fn close_room_reply_picker(&mut self, cx: &mut Context<Self>) {
        if self.room_reply_picker_open {
            self.room_reply_picker_open = false;
            cx.notify();
        }
    }

    fn open_room_workspace_folder(&self, raw_path: &str) {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') || trimmed.starts_with('-') {
            return;
        }
        if let Some(cb) = self.on_open_room_workspace.as_ref() {
            cb(trimmed.to_string());
            return;
        }
        if !Path::new(trimmed).is_dir() {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("open").arg(trimmed).spawn();
        }
        #[cfg(target_os = "windows")]
        {
            let _ = std::process::Command::new("explorer").arg(trimmed).spawn();
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = std::process::Command::new("xdg-open").arg(trimmed).spawn();
        }
    }

    pub fn build_room_reply_picker_popover(
        &self,
        room: &RoomSummary,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const ROOM_REPLY_PICKER_MEMBER_LIST_MAX_H_PX: f32 = dim::legacy::D256;
        let active_target = self.effective_room_reply_target(room);
        let room_id = room.room_id.clone();
        let member_ids = room.member_bot_ids();
        let has_members = !member_ids.is_empty();

        let tb_out = self.room_reply_picker_trigger_bounds.clone();
        let popover_probe = self.layout_probe.clone();
        let mut popover = div()
            .when_some(popover_probe, |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("room-reply-opt-auto", b);
                        }
                        if let Some(b) = children.get(1).copied() {
                            map.insert("room-reply-opt-all", b);
                        }
                        if has_members && let Some(b) = children.last().copied() {
                            map.insert("room-reply-picker-members", b);
                        }
                    }
                })
            })
            .id("room-reply-picker-popover")
            .occlude()
            .w(px(dim::legacy::D248))
            .max_w(px(dim::legacy::D280))
            .p(px(space::S1_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .flex()
            .flex_col()
            .gap(px(space::S0_5U))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                if tb_out
                    .lock()
                    .ok()
                    .and_then(|g| *g)
                    .is_some_and(|b| b.contains(&ev.position))
                {
                    return;
                }
                this.close_room_reply_picker(cx);
            }));

        let rid_auto = room_id.clone();
        let auto_selected = active_target.is_none();
        popover = popover.child(
            div()
                .id("room-reply-opt-auto")
                .flex_shrink_0()
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
                .rounded(px(radius::MD))
                .bg(if auto_selected {
                    rgb(palette.s2)
                } else {
                    rgb(palette.s1)
                })
                .hover(|s| s.bg(rgb(palette.s2)))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_room_reply_target(&rid_auto, None, cx);
                    this.focus_handle.focus(window);
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX1))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child("자동 (기본)"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child("룸 모드 순서 및 @멘션 규칙 적용"),
                        ),
                )
                .when(auto_selected, |d| {
                    d.child(icon_svg(
                        IconName::Check,
                        12.0,
                        Hsla::from(rgb(palette.ember)),
                    ))
                }),
        );

        let rid_all = room_id.clone();
        let all_selected = matches!(active_target, Some(RoomReplyTarget::All));
        popover = popover.child(
            div()
                .id("room-reply-opt-all")
                .flex_shrink_0()
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
                .rounded(px(radius::MD))
                .bg(if all_selected {
                    rgb(palette.s2)
                } else {
                    rgb(palette.s1)
                })
                .hover(|s| s.bg(rgb(palette.s2)))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_room_reply_target(&rid_all, Some(RoomReplyTarget::All), cx);
                    this.focus_handle.focus(window);
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX1))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child("모든 봇"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child("참여 봇 전체 순차 응답 (읽기 전용)"),
                        ),
                )
                .when(all_selected, |d| {
                    d.child(icon_svg(
                        IconName::Check,
                        12.0,
                        Hsla::from(rgb(palette.ember)),
                    ))
                }),
        );

        if has_members {
            popover = popover.child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .h(px(space::legacy::PX1))
                    .my(px(space::S1U))
                    .bg(rgba(palette.line)),
            );

            let mut members_list = div().w_full().flex().flex_col().gap(px(space::S0_5U));
            for (idx, member_id) in member_ids.into_iter().enumerate() {
                let bot_view = self.bots.iter().find(|b| b.bot_id == member_id);
                let title = bot_view
                    .map(|b| display_bot_title(b).to_string())
                    .unwrap_or_else(|| member_id.clone());
                let avatar = resolve_bot_avatar(
                    bot_view.and_then(|b| b.avatar_seed.as_deref()),
                    &member_id,
                    palette.agents.len(),
                );
                let selected = matches!(
                    active_target.as_ref(),
                    Some(RoomReplyTarget::Bot { bot_id }) if bot_id == &member_id
                );
                let rid_member = room_id.clone();
                let target_bot_id = member_id.clone();
                let row_bg = if selected { palette.s2 } else { palette.s1 };
                members_list = members_list.child(
                    div()
                        .id(("room-reply-opt-bot", idx))
                        .flex_shrink_0()
                        .w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX6_5))
                        .rounded(px(radius::MD))
                        .bg(rgb(row_bg))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_room_reply_target(
                                &rid_member,
                                Some(RoomReplyTarget::Bot {
                                    bot_id: target_bot_id.clone(),
                                }),
                                cx,
                            );
                            this.focus_handle.focus(window);
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(space::legacy::PX7))
                                .overflow_hidden()
                                .child(render_resolved_bot_avatar(
                                    &avatar, palette, None, 18.0, row_bg,
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(rgb(palette.fg))
                                        .child(title),
                                ),
                        )
                        .when(selected, |d| {
                            d.child(icon_svg(
                                IconName::Check,
                                12.0,
                                Hsla::from(rgb(palette.ember)),
                            ))
                        }),
                );
            }

            popover = popover.child(
                div()
                    .id("room-reply-picker-members")
                    .block()
                    .w_full()
                    .min_h_0()
                    .max_h(px(ROOM_REPLY_PICKER_MEMBER_LIST_MAX_H_PX))
                    .overflow_y_scroll()
                    .child(members_list),
            );
        }

        popover.into_any_element()
    }

    pub fn room_send_mode_for(&self, room: &RoomSummary) -> RoomSendMode {
        room_send_mode_in_map(&self.room_send_mode_by_room, room)
    }

    pub fn set_room_send_mode(&mut self, room: &RoomSummary, mode: RoomSendMode) {
        set_room_send_mode_in_map(&mut self.room_send_mode_by_room, room, mode);
    }

    pub fn set_room_detail(&mut self, mut detail: RoomDetail, cx: &mut Context<Self>) {
        let rid = detail.room.room_id.clone();
        if let Some(slot) = self.rooms.iter_mut().find(|r| r.room_id == rid) {
            *slot = detail.room.clone();
        } else {
            self.rooms.push(detail.room.clone());
        }
        if room_state_is_settled(&detail.room.state) {
            self.room_progress_by_room.remove(&rid);
        }
        disarm_stale_room_send_mode(&mut self.room_send_mode_by_room, &detail.room);
        let prev_paging = self
            .room_paging_by_room
            .get(&rid)
            .cloned()
            .unwrap_or_default();
        let preamble_before = usize::from(prev_paging.has_more || prev_paging.loading_older);
        let mut prepended_from_detail = 0usize;
        if let Some(existing_detail) = self.room_details.get(&rid)
            && !existing_detail.messages.is_empty()
        {
            let (merged, prepended) =
                merge_room_messages_page(&existing_detail.messages, &detail.messages);
            detail.messages = merged;
            prepended_from_detail = prepended;
        }
        if let Some(has_more_flag) = detail.room.has_more_before {
            let paging = self.room_paging_by_room.entry(rid.clone()).or_default();
            if !paging.has_more && has_more_flag {
                paging.has_more = true;
            }
            if paging.next_before_seq.is_none()
                && let Some(first_seq) = detail.messages.first().and_then(|m| m.seq_order)
            {
                paging.next_before_seq = Some(first_seq.to_string());
            }
        }
        let preamble_after = self
            .room_paging_by_room
            .get(&rid)
            .map(|p| usize::from(p.has_more || p.loading_older))
            .unwrap_or(0);
        self.room_details.insert(rid.clone(), detail);
        self.transcript_lru
            .touch(TranscriptCacheKey::Room(rid.clone()));
        self.enforce_transcript_lru_caps();
        if self.active_room_id.as_deref() == Some(rid.as_str())
            && (prepended_from_detail > 0 || preamble_before != preamble_after)
        {
            let (_, pending_adjust) = splice_prepend_preserving_anchor(
                &self.room_list_state,
                preamble_before,
                preamble_after,
                prepended_from_detail,
            );
            self.room_list_preamble_count.set(preamble_after);
            if let Some(adj) = pending_adjust {
                *self.room_pending_anchor.borrow_mut() = Some(adj);
            }
        }
        self.sync_liveness_poll_timer(cx);
        cx.notify();
    }

    /// Applies a cursor-paged `GET /api/bots/rooms/:id/messages` response, validating in-flight cursor and preserving scroll anchor.
    pub fn apply_room_messages_page(
        &mut self,
        room_id: &str,
        before_seq: Option<&str>,
        page: RoomMessagesPage,
        cx: &mut Context<Self>,
    ) {
        let is_older_page = before_seq.is_some();
        let prev_paging = self
            .room_paging_by_room
            .get(room_id)
            .cloned()
            .unwrap_or_default();
        if is_older_page
            && (!prev_paging.loading_older
                || prev_paging.in_flight_before_seq.as_deref() != before_seq)
        {
            return;
        }
        let preamble_before = usize::from(prev_paging.has_more || prev_paging.loading_older);

        let existing_messages = self
            .room_details
            .get(room_id)
            .map(|d| d.messages.as_slice())
            .or_else(|| {
                self.rooms
                    .iter()
                    .find(|r| r.room_id == room_id)
                    .map(|r| r.messages.as_slice())
            })
            .unwrap_or(&[]);
        let existing_oldest_cursor = prev_paging.next_before_seq.clone().or_else(|| {
            existing_messages
                .first()
                .and_then(|m| m.seq_order)
                .map(|s| s.to_string())
        });
        let incoming_oldest_cursor = page.next_before_seq.clone().or_else(|| {
            page.messages
                .first()
                .and_then(|m| m.seq_order)
                .map(|s| s.to_string())
        });

        let (merged, prepended_count) = merge_room_messages_page(existing_messages, &page.messages);
        let merged_oldest_cursor = merged
            .first()
            .and_then(|m| m.seq_order)
            .map(|s| s.to_string());

        let updated_paging = if is_older_page {
            TranscriptPagingState {
                has_more: page.has_more,
                next_before_seq: page.next_before_seq.or(merged_oldest_cursor),
                loading_older: false,
                in_flight_before_seq: None,
                in_flight_conversation_id: None,
                paging_epoch: prev_paging.paging_epoch,
            }
        } else {
            let already_has_older_loaded = match (
                parse_decimal_cursor_u128(existing_oldest_cursor.as_deref()),
                parse_decimal_cursor_u128(incoming_oldest_cursor.as_deref()),
            ) {
                (Some(old_k), Some(in_k)) => old_k < in_k,
                _ => false,
            };
            if already_has_older_loaded {
                TranscriptPagingState {
                    has_more: prev_paging.has_more,
                    next_before_seq: min_decimal_cursor(
                        existing_oldest_cursor,
                        merged_oldest_cursor,
                    ),
                    loading_older: prev_paging.loading_older,
                    in_flight_before_seq: prev_paging.in_flight_before_seq,
                    in_flight_conversation_id: prev_paging.in_flight_conversation_id,
                    paging_epoch: prev_paging.paging_epoch,
                }
            } else {
                TranscriptPagingState {
                    has_more: page.has_more,
                    next_before_seq: min_decimal_cursor(
                        incoming_oldest_cursor,
                        merged_oldest_cursor,
                    ),
                    loading_older: prev_paging.loading_older,
                    in_flight_before_seq: prev_paging.in_flight_before_seq,
                    in_flight_conversation_id: prev_paging.in_flight_conversation_id,
                    paging_epoch: prev_paging.paging_epoch,
                }
            }
        };
        let preamble_after = usize::from(updated_paging.has_more || updated_paging.loading_older);

        if let Some(detail) = self.room_details.get_mut(room_id) {
            detail.messages = merged;
        } else if let Some(summary) = self.rooms.iter().find(|r| r.room_id == room_id).cloned() {
            self.room_details.insert(
                room_id.to_string(),
                RoomDetail {
                    room: summary,
                    messages: merged,
                },
            );
        }
        self.room_paging_by_room
            .insert(room_id.to_string(), updated_paging);
        self.transcript_lru
            .touch(TranscriptCacheKey::Room(room_id.to_string()));
        self.enforce_transcript_lru_caps();

        if self.active_room_id.as_deref() == Some(room_id)
            && ((is_older_page && prepended_count > 0) || preamble_before != preamble_after)
        {
            let (_, pending_adjust) = splice_prepend_preserving_anchor(
                &self.room_list_state,
                preamble_before,
                preamble_after,
                prepended_count,
            );
            self.room_list_preamble_count.set(preamble_after);
            if let Some(adj) = pending_adjust {
                *self.room_pending_anchor.borrow_mut() = Some(adj);
            }
        }
        cx.notify();
    }

    pub fn set_room_messages_page_load_failed(
        &mut self,
        room_id: &str,
        before_seq: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(paging) = self.room_paging_by_room.get_mut(room_id)
            && (before_seq.is_none() || paging.in_flight_before_seq.as_deref() == before_seq)
        {
            paging.loading_older = false;
            paging.in_flight_before_seq = None;
            cx.notify();
        }
    }

    pub fn request_load_older_room_messages(&mut self, room_id: &str, cx: &mut Context<Self>) {
        let Some(handler) = self.on_load_room_messages_page.clone() else {
            return;
        };
        let paging = self
            .room_paging_by_room
            .entry(room_id.to_string())
            .or_default();
        if paging.loading_older || !paging.has_more {
            return;
        }
        let cursor = paging.next_before_seq.clone().or_else(|| {
            self.room_details
                .get(room_id)
                .and_then(|d| d.messages.first())
                .and_then(|m| m.seq_order)
                .map(|s| s.to_string())
        });
        let Some(before_seq) = cursor else {
            return;
        };
        paging.loading_older = true;
        paging.in_flight_before_seq = Some(before_seq.clone());
        handler(
            room_id.to_string(),
            Some(before_seq),
            DEFAULT_TRANSCRIPT_PAGE_LIMIT,
        );
        cx.notify();
    }

    pub fn select_room(&mut self, room_id: Option<String>, cx: &mut Context<Self>) {
        let changed = self.active_room_id != room_id;
        if changed {
            self.room_members_editor_open = false;
            self.room_members_editor_room_id = None;
            self.room_members_draft_ids.clear();
            self.reset_room_list_state();
            if room_id.is_none() {
                self.reset_bot_list_state();
            }
        }
        self.change_composer_room(room_id.clone());
        self.context_menu = None;
        self.model_picker_open = false;
        self.room_reply_picker_open = false;
        self.composer_drag.end_drag();
        self.pending_scroll_to_bottom = false;
        self.text_selection.borrow_mut().clear();
        if let Some(rid) = room_id {
            self.transcript_lru
                .touch(TranscriptCacheKey::Room(rid.clone()));
            self.enforce_transcript_lru_caps();
            if changed
                && !self.room_details.contains_key(&rid)
                && let Some(handler) = self.on_load_room_messages_page.clone()
            {
                handler(rid, None, DEFAULT_TRANSCRIPT_PAGE_LIMIT);
            }
        } else if let Some(bot_id) = self.selected_bot_id.clone() {
            self.transcript_lru
                .touch(TranscriptCacheKey::Bot(bot_id.clone()));
            self.enforce_transcript_lru_caps();
            if changed {
                let request_generation = self.bump_bot_request_generation(&bot_id);
                if !self.messages_by_bot.contains_key(&bot_id)
                    && let Some(handler) = self.on_load_bot_messages_page.clone()
                {
                    let active_conv = self.active_conversation_id(&bot_id).map(str::to_string);
                    handler(BotMessagesPageRequest {
                        bot_id,
                        conversation_id: active_conv,
                        before_seq: None,
                        limit: DEFAULT_TRANSCRIPT_PAGE_LIMIT,
                        request_generation: Some(request_generation),
                    });
                }
            }
        }
        cx.notify();
    }

    pub fn active_room_id(&self) -> Option<&str> {
        self.active_room_id.as_deref()
    }

    pub fn room_summary_by_id(&self, room_id: &str) -> Option<&RoomSummary> {
        self.room_details
            .get(room_id)
            .map(|d| &d.room)
            .or_else(|| self.rooms.iter().find(|r| r.room_id == room_id))
    }

    pub fn seed_bot_model_preferences(
        &mut self,
        prefs: Vec<(
            String,
            Option<BotProviderPreference>,
            Option<BotProviderBinding>,
        )>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for (bot_id, pref, binding) in prefs {
            let resolved_harness = pref
                .as_ref()
                .and_then(|p| p.harness.as_deref())
                .or_else(|| binding.as_ref().and_then(|b| b.harness.as_deref()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let resolved_model = pref
                .as_ref()
                .and_then(|p| p.model.as_deref())
                .or_else(|| binding.as_ref().and_then(|b| b.model.as_deref()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            if let Some(provider) = resolved_harness {
                let sel = ModelSelection {
                    provider,
                    model: resolved_model,
                    effort: None,
                };
                if self.bot_model_pref_by_bot.get(&bot_id) != Some(&sel) {
                    self.bot_model_pref_by_bot.insert(bot_id, sel);
                    changed = true;
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub fn bot_model_badge(&self, bot_id: &str) -> Option<String> {
        let sel = self
            .optimistic_bot_models
            .get(bot_id)
            .or_else(|| self.bot_model_pref_by_bot.get(bot_id))?;
        format_bot_model_badge(&self.registry, Some(&sel.provider), sel.model.as_deref())
    }

    pub fn apply_room_progress_event(&mut self, ev: RoomProgressEvent, cx: &mut Context<Self>) {
        let room_meta = self
            .room_details
            .get(&ev.room_id)
            .map(|d| (d.room.state.as_str(), d.room.active_chain_id.as_deref()))
            .or_else(|| {
                self.rooms
                    .iter()
                    .find(|r| r.room_id == ev.room_id)
                    .map(|r| (r.state.as_str(), r.active_chain_id.as_deref()))
            });
        let (room_state, active_chain_id) = match room_meta {
            Some((state, chain)) => (Some(state), chain),
            None => (None, None),
        };
        if !should_accept_room_progress_event(room_state, active_chain_id, ev.chain_id.as_deref()) {
            return;
        }
        disarm_room_send_mode_on_turn_change(
            &mut self.room_send_mode_by_room,
            &ev.room_id,
            None,
            ev.chain_id.as_deref(),
            None,
        );
        let now = self.now_ms();
        let phase_lower = ev.phase.trim().to_ascii_lowercase();
        let is_done = phase_lower == "done";
        let is_failed = phase_lower == "failed";
        if let Some(provider) = ev
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !self.bot_model_pref_by_bot.contains_key(&ev.bot_id)
        {
            self.bot_model_pref_by_bot.insert(
                ev.bot_id.clone(),
                ModelSelection {
                    provider: provider.to_string(),
                    model: ev.model.clone(),
                    effort: None,
                },
            );
        }

        let speakers = self
            .room_progress_by_room
            .entry(ev.room_id.clone())
            .or_default();
        if is_done || is_failed {
            if let Some(entry) = speakers.get_mut(&ev.bot_id) {
                entry.last_activity_ms = now;
                entry.phase = ev.phase.clone();
                if !ev.label.trim().is_empty() {
                    entry.label = ev.label.clone();
                }
                entry.finished = true;
                entry.failed = is_failed;
            }
        } else {
            speakers
                .entry(ev.bot_id.clone())
                .and_modify(|entry| {
                    if entry.finished {
                        entry.started_at_ms = now;
                        entry.last_activity_ms = now;
                        entry.finished = false;
                        entry.failed = false;
                    }
                    if !ev.heartbeat {
                        entry.last_activity_ms = now;
                    }
                    entry.phase = ev.phase.clone();
                    if !ev.label.trim().is_empty() {
                        entry.label = ev.label.clone();
                    }
                    if ev.provider.is_some() {
                        entry.provider = ev.provider.clone();
                    }
                    if ev.model.is_some() {
                        entry.model = ev.model.clone();
                    }
                    if ev.hop.is_some() {
                        entry.hop = ev.hop;
                    }
                })
                .or_insert_with(|| RoomLiveSpeakerState {
                    bot_id: ev.bot_id.clone(),
                    display_name: ev.display_name.clone(),
                    provider: ev.provider.clone(),
                    model: ev.model.clone(),
                    hop: ev.hop,
                    phase: ev.phase.clone(),
                    label: ev.label.clone(),
                    started_at_ms: now,
                    last_activity_ms: now,
                    finished: false,
                    failed: false,
                });

            if let Some(room) = self.rooms.iter_mut().find(|r| r.room_id == ev.room_id) {
                room.turn_owner = Some(ev.bot_id.clone());
                if let Some(hop) = ev.hop {
                    room.hop_count = room.hop_count.max(hop);
                }
            }
            if let Some(detail) = self.room_details.get_mut(&ev.room_id) {
                detail.room.turn_owner = Some(ev.bot_id.clone());
                if let Some(hop) = ev.hop {
                    detail.room.hop_count = detail.room.hop_count.max(hop);
                }
            }
        }
        self.sync_liveness_poll_timer(cx);
        cx.notify();
    }

    pub fn apply_room_message_event(
        &mut self,
        room_id: String,
        chain_id: Option<String>,
        state: Option<String>,
        turn_seq: Option<i64>,
        message: Option<RoomMessage>,
        cx: &mut Context<Self>,
    ) {
        if let Some(room) = self.rooms.iter_mut().find(|r| r.room_id == room_id) {
            if let Some(st) = &state {
                room.state = st.clone();
            }
            if let Some(ts) = turn_seq {
                room.turn_seq = ts;
            }
            if let Some(cid) = &chain_id {
                room.active_chain_id = Some(cid.clone());
            }
        }
        if let Some(msg) = message {
            if let Some(bot_id) = msg.sender_bot_id.as_deref()
                && !msg.is_user_sender()
            {
                if let Some(speakers) = self.room_progress_by_room.get_mut(&room_id)
                    && let Some(entry) = speakers.get_mut(bot_id)
                {
                    entry.finished = true;
                    entry.failed = msg.status.as_deref() == Some("failed");
                }
                if let Some(provider) = msg
                    .provider
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    && !self.bot_model_pref_by_bot.contains_key(bot_id)
                {
                    self.bot_model_pref_by_bot.insert(
                        bot_id.to_string(),
                        ModelSelection {
                            provider: provider.to_string(),
                            model: msg.model.clone(),
                            effort: None,
                        },
                    );
                }
            }

            let follow_latest = msg.is_user_sender() || self.is_room_following_latest();
            if let Some(detail) = self.room_details.get_mut(&room_id) {
                if let Some(st) = &state {
                    detail.room.state = st.clone();
                }
                if let Some(ts) = turn_seq {
                    detail.room.turn_seq = ts;
                }
                if let Some(cid) = &chain_id {
                    detail.room.active_chain_id = Some(cid.clone());
                }
                if let Some(hop) = msg.hop {
                    detail.room.hop_count = detail.room.hop_count.max(hop);
                }
                upsert_room_message(&mut detail.messages, msg);
            }
            if self.active_room_id.as_deref() == Some(room_id.as_str()) && follow_latest {
                self.pending_scroll_to_bottom = true;
                self.scroll_chat_to_bottom();
            }
        }
        if state.as_deref().is_some_and(room_state_is_settled) {
            self.room_progress_by_room.remove(&room_id);
        }
        disarm_room_send_mode_on_turn_change(
            &mut self.room_send_mode_by_room,
            &room_id,
            turn_seq,
            chain_id.as_deref(),
            state.as_deref(),
        );
        self.sync_liveness_poll_timer(cx);
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_room_updated_event(
        &mut self,
        room_id: String,
        event_type: String,
        name: Option<String>,
        mode: Option<String>,
        state: Option<String>,
        turn_owner: Option<String>,
        turn_seq: Option<i64>,
        hop_count: Option<u32>,
        max_hops: Option<u32>,
        active_chain_id: Option<String>,
        halt_reason: Option<String>,
        members: Option<Vec<RoomMemberRef>>,
        cx: &mut Context<Self>,
    ) {
        let is_archived = event_type == "room.archived"
            || state
                .as_deref()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("ARCHIVED"));
        if is_archived {
            self.rooms.retain(|r| r.room_id != room_id);
            self.room_details.remove(&room_id);
            self.room_paging_by_room.remove(&room_id);
            self.transcript_lru
                .remove(&TranscriptCacheKey::Room(room_id.clone()));
            self.room_progress_by_room.remove(&room_id);
            self.room_send_mode_by_room.remove(&room_id);
            if self.active_room_id.as_deref() == Some(room_id.as_str()) {
                self.change_composer_room(None);
                self.reset_room_list_state();
                self.reset_bot_list_state();
            }
            self.sync_liveness_poll_timer(cx);
            cx.notify();
            return;
        }

        let patch_summary = |room: &mut RoomSummary| {
            if let Some(n) = &name {
                room.name = n.clone();
            }
            if let Some(m) = &mode {
                room.mode = m.clone();
            }
            if let Some(st) = &state {
                room.state = st.clone();
            }
            if turn_owner.is_some() {
                room.turn_owner = turn_owner.clone();
            } else if state.as_deref().is_some_and(room_state_is_settled) {
                room.turn_owner = None;
            }
            if let Some(ts) = turn_seq {
                room.turn_seq = ts;
            }
            if let Some(hc) = hop_count {
                room.hop_count = hc;
            }
            if let Some(mh) = max_hops {
                room.max_hops = mh;
            }
            if active_chain_id.is_some() {
                room.active_chain_id = active_chain_id.clone();
            }
            if halt_reason.is_some() {
                room.halt_reason = halt_reason.clone();
            }
            if let Some(mems) = &members {
                room.members = mems.clone();
            }
        };

        if let Some(room) = self.rooms.iter_mut().find(|r| r.room_id == room_id) {
            patch_summary(room);
        }
        if let Some(detail) = self.room_details.get_mut(&room_id) {
            patch_summary(&mut detail.room);
        }
        if state.as_deref().is_some_and(room_state_is_settled) {
            self.room_progress_by_room.remove(&room_id);
        }
        disarm_room_send_mode_on_turn_change(
            &mut self.room_send_mode_by_room,
            &room_id,
            turn_seq,
            active_chain_id.as_deref(),
            state.as_deref(),
        );
        self.sync_liveness_poll_timer(cx);
        cx.notify();
    }

    fn toggle_room_members_editor(&mut self, room: &RoomSummary, cx: &mut Context<Self>) {
        if self.room_members_editor_open
            && self.room_members_editor_room_id.as_deref() == Some(room.room_id.as_str())
        {
            self.room_members_editor_open = false;
            self.room_members_editor_room_id = None;
            self.room_members_draft_ids.clear();
        } else {
            self.room_members_editor_open = true;
            self.room_members_editor_room_id = Some(room.room_id.clone());
            self.room_members_draft_ids = room.member_bot_ids();
        }
        cx.notify();
    }

    fn active_room_and_messages(&self) -> Option<(RoomSummary, Vec<RoomMessage>)> {
        let (room, msgs) = self.active_room_and_messages_ref()?;
        Some((room.clone(), msgs.to_vec()))
    }

    fn active_room_and_messages_ref(&self) -> Option<(&RoomSummary, &[RoomMessage])> {
        let rid = self.active_room_id.as_deref()?;
        if let Some(detail) = self.room_details.get(rid) {
            return Some((&detail.room, detail.messages.as_slice()));
        }
        let room = self.rooms.iter().find(|r| r.room_id == rid)?;
        Some((room, room.messages.as_slice()))
    }

    pub fn bots(&self) -> &[BotListItemView] {
        &self.bots
    }

    pub fn bot_display_name(&self, bot_id: &str) -> Option<String> {
        self.bots
            .iter()
            .find(|b| b.bot_id == bot_id)
            .map(|b| display_bot_title(b).to_string())
    }

    pub fn active_bot_title(&self) -> Option<String> {
        if let Some((room, _)) = self.active_room_and_messages() {
            return Some(format!("그룹 대화 · {}", room.name));
        }
        self.active_bot()
            .map(|bot| display_bot_title(bot).to_string())
    }

    pub fn picker_snapshot(&self) -> Vec<crate::add_bot_modal::PickerBotEntry> {
        use crate::add_bot_modal::{PickerBotEntry, PickerBotMessageEntry, PickerBotRunEntry};
        self.bots
            .iter()
            .map(|bot| {
                let runs = self
                    .runs_by_bot
                    .get(&bot.bot_id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let active_runs = runs
                    .iter()
                    .filter(|r| {
                        matches!(
                            r.state.trim().to_ascii_uppercase().as_str(),
                            "RUNNING" | "QUEUED" | "WAITING_APPROVAL" | "NEEDS_YOU"
                        )
                    })
                    .take(3)
                    .map(|r| {
                        let running = r.state.trim().eq_ignore_ascii_case("RUNNING");
                        PickerBotRunEntry {
                            title: r.prompt.clone(),
                            state_label: if running { "진행 중" } else { "대기" }.to_string(),
                            running,
                        }
                    })
                    .collect();
                let last_message = self
                    .messages_by_bot
                    .get(&bot.bot_id)
                    .and_then(|msgs| msgs.last())
                    .map(|msg| PickerBotMessageEntry {
                        preview: humanize_bot_summary(&msg.content),
                        timestamp_label: msg
                            .created_label
                            .clone()
                            .unwrap_or_else(|| "최근 대화".to_string()),
                    });
                PickerBotEntry {
                    bot_id: bot.bot_id.clone(),
                    slug: bot.slug.clone(),
                    name: display_bot_title(bot).to_string(),
                    role: bot_role_subtitle(bot).to_string(),
                    avatar_seed: bot.avatar_seed.clone(),
                    origin_template_id: bot.origin_template_id.clone(),
                    state: bot.state.clone(),
                    autonomy_level: bot.autonomy_level,
                    exec_host_id: bot.exec_host_id.clone(),
                    provider_badge: self.bot_model_badge(&bot.bot_id),
                    active_runs,
                    last_message,
                }
            })
            .collect()
    }

    pub fn set_genui_blocks(
        &mut self,
        bot_id: &str,
        blocks: Vec<GenUiBlock>,
        cx: &mut Context<Self>,
    ) {
        self.genui_blocks_by_bot.insert(bot_id.to_string(), blocks);
        cx.notify();
    }

    pub fn set_browser_capabilities(
        &mut self,
        bot_id: &str,
        capabilities: &[BotCapability],
        cx: &mut Context<Self>,
    ) {
        let entry = self
            .browser_state_by_bot
            .entry(bot_id.to_string())
            .or_default();
        entry.read_enabled = capabilities
            .iter()
            .any(|cap| cap.capability == "browser.read");
        entry.interact_enabled = entry.read_enabled
            && capabilities
                .iter()
                .any(|cap| cap.capability == "browser.interact");
        cx.notify();
    }

    pub fn apply_browser_step(&mut self, event: BotBrowserStepEvent, cx: &mut Context<Self>) {
        let bot_id = event.bot_id.clone();
        let entry = self.browser_state_by_bot.entry(bot_id).or_default();
        if event.kind == "close" && event.status == "succeeded" {
            entry.active_wall = None;
        }
        entry.steps.push(event);
        if entry.steps.len() > 8 {
            let drain = entry.steps.len() - 8;
            entry.steps.drain(..drain);
        }
        cx.notify();
    }

    pub fn apply_browser_screenshot(
        &mut self,
        event: BotBrowserScreenshotEvent,
        png_bytes: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        let bot_id = event.bot_id.clone();
        let decoded = png_bytes
            .filter(|bytes| !bytes.is_empty())
            .map(|bytes| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes)));
        let entry = self.browser_state_by_bot.entry(bot_id).or_default();
        entry.latest_screenshot = Some((event, decoded));
        cx.notify();
    }

    pub fn apply_browser_wall(&mut self, event: BotBrowserWallEvent, cx: &mut Context<Self>) {
        let bot_id = event.bot_id.clone();
        let entry = self.browser_state_by_bot.entry(bot_id).or_default();
        entry.active_wall = Some(event);
        cx.notify();
    }

    pub fn clear_browser_wall(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self.browser_state_by_bot.get_mut(bot_id) {
            entry.active_wall = None;
        }
        cx.notify();
    }

    pub fn set_routines(
        &mut self,
        bot_id: &str,
        routines: Vec<BotRoutineSummary>,
        cx: &mut Context<Self>,
    ) {
        self.routines_by_bot.insert(bot_id.to_string(), routines);
        cx.notify();
    }

    pub fn set_bot_integrations_and_automations(
        &mut self,
        bot_id: &str,
        integrations: Vec<BotIntegrationRecord>,
        automations: Vec<AutomationItemRecord>,
        cx: &mut Context<Self>,
    ) {
        self.integrations_by_bot
            .insert(bot_id.to_string(), integrations);
        self.automations_by_bot
            .insert(bot_id.to_string(), automations);
        cx.notify();
    }

    pub fn set_bot_skills(
        &mut self,
        bot_id: &str,
        skills: Vec<BotSkillItem>,
        cx: &mut Context<Self>,
    ) {
        if self.selected_bot_id.as_deref() == Some(bot_id)
            && self.skills_by_bot.get(bot_id) != Some(&skills)
        {
            self.slash_skill_active_index = 0;
        }
        self.skills_by_bot.insert(bot_id.to_string(), skills);
        cx.notify();
    }

    pub fn set_bot_tone_file(
        &mut self,
        bot_id: &str,
        tone_file: Option<BotToneFile>,
        cx: &mut Context<Self>,
    ) {
        self.tone_files_by_bot.insert(bot_id.to_string(), tone_file);
        cx.notify();
    }

    pub fn set_mcp_preview_for_bot(
        &mut self,
        bot_id: &str,
        servers: Vec<McpPreviewServer>,
        cx: &mut Context<Self>,
    ) {
        self.mcp_preview_by_bot.insert(bot_id.to_string(), servers);
        cx.notify();
    }

    pub fn set_workflows(
        &mut self,
        bot_id: &str,
        workflows: Vec<WorkflowDefinitionRecord>,
        workflow_runs: Vec<WorkflowRunRecord>,
        cx: &mut Context<Self>,
    ) {
        self.workflows_by_bot.insert(bot_id.to_string(), workflows);
        self.workflow_runs_by_bot
            .insert(bot_id.to_string(), workflow_runs);
        cx.notify();
    }

    fn effective_subagent_config(&self, raw: &BotSubagentConfig) -> BotSubagentConfig {
        if self.registry.is_empty() {
            raw.normalized()
        } else {
            normalize_subagent_config_for_mode(&self.registry, raw)
        }
    }

    pub fn set_registry(&mut self, registry: ProviderRegistry, cx: &mut Context<Self>) {
        if self.registry != registry {
            self.registry = registry;
            self.subagent_configs_by_bot = self
                .raw_subagent_configs_by_bot
                .iter()
                .map(|(bot_id, raw)| (bot_id.clone(), self.effective_subagent_config(raw)))
                .collect();
            cx.notify();
        }
    }

    pub fn set_picker_providers(&mut self, providers: Vec<PickerProvider>, cx: &mut Context<Self>) {
        let changed = self.picker_providers != providers;
        if changed {
            self.picker_providers = providers;
        }
        let cleared = retain_pending_subagent_refresh_providers(
            &self.registry,
            &self.picker_providers,
            &mut self.subagent_refreshing_providers,
        );
        if changed || cleared {
            cx.notify();
        }
    }

    pub fn set_auth_needed_providers(
        &mut self,
        providers: HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        if self.auth_needed_providers != providers {
            self.auth_needed_providers = providers;
            cx.notify();
        }
    }

    pub fn set_bot_subagent_config(
        &mut self,
        bot_id: &str,
        config: Option<BotSubagentConfig>,
        cx: &mut Context<Self>,
    ) {
        if let Some(cfg) = config {
            self.raw_subagent_configs_by_bot
                .insert(bot_id.to_string(), cfg.normalized());
            let effective = self.effective_subagent_config(&cfg);
            self.subagent_configs_by_bot
                .insert(bot_id.to_string(), effective);
        } else {
            self.raw_subagent_configs_by_bot.remove(bot_id);
            self.subagent_configs_by_bot.remove(bot_id);
        }
        cx.notify();
    }

    #[allow(dead_code)]
    pub fn bot_subagent_config(&self, bot_id: &str) -> Option<&BotSubagentConfig> {
        self.subagent_configs_by_bot.get(bot_id)
    }

    pub fn open_subagent_config_inspector(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        self.inspector_open = true;
        self.inspector_tab = BotsInspectorTab::Overview;
        self.subagent_editor_open_by_bot.insert(bot_id.to_string());
        self.maybe_auto_refresh_subagent_slots_for_bot(bot_id, cx);
        cx.notify();
    }

    fn trigger_subagent_model_refresh(
        &mut self,
        provider_id: &str,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(canonical) = begin_subagent_model_refresh(
            &self.registry,
            &mut self.subagent_refreshing_providers,
            &mut self.subagent_auto_refreshed_providers,
            provider_id,
            force,
        ) else {
            return;
        };
        if let Some(refresh) = &self.on_refresh_models {
            refresh(canonical);
        }
        cx.notify();
    }

    fn maybe_auto_refresh_subagent_models(&mut self, harness: &str, cx: &mut Context<Self>) {
        let providers = self.effective_subagent_providers();
        if let Some(pid) =
            pending_subagent_model_refresh_provider_id(&self.registry, &providers, harness)
        {
            self.trigger_subagent_model_refresh(&pid, false, cx);
        }
    }

    fn maybe_auto_refresh_subagent_slots_for_bot(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        let harnesses: Vec<String> = self
            .subagent_configs_by_bot
            .get(bot_id)
            .map(|cfg| cfg.sub_agents.iter().map(|s| s.harness.clone()).collect())
            .unwrap_or_default();
        for harness in harnesses {
            self.maybe_auto_refresh_subagent_models(&harness, cx);
        }
    }

    fn is_subagent_provider_refreshing(&self, harness: &str) -> bool {
        let canonical = self.registry.normalize_or_raw(harness).to_ascii_lowercase();
        self.subagent_refreshing_providers.contains(&canonical)
    }

    fn effective_subagent_providers(&self) -> Vec<PickerProvider> {
        if !self.picker_providers.is_empty() {
            return self.picker_providers.clone();
        }
        self.registry
            .descriptors()
            .iter()
            .map(|desc| PickerProvider {
                id: desc.id.clone(),
                display_name: if desc.display_name.trim().is_empty() {
                    desc.id.clone()
                } else {
                    desc.display_name.clone()
                },
                supports_effort: desc.capabilities.reasoning_effort,
                discovery_status: None,
                discovery_error: None,
                models: Vec::new(),
            })
            .collect()
    }

    fn mutate_bot_subagent_config(
        &mut self,
        bot_id: &str,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut BotSubagentConfig, &[PickerProvider]),
    ) {
        if self.registry.is_empty() {
            return;
        }
        let providers = self.effective_subagent_providers();
        let entry = self
            .subagent_configs_by_bot
            .entry(bot_id.to_string())
            .or_default();
        f(entry, &providers);
        let updated = normalize_subagent_config_for_mode(&self.registry, entry);
        *entry = updated.clone();
        self.raw_subagent_configs_by_bot
            .insert(bot_id.to_string(), updated.clone());
        if let Some(save) = &self.on_save_subagent_config {
            save(bot_id.to_string(), updated);
        }
        cx.notify();
    }

    pub fn set_bot_model_preference(
        &mut self,
        bot_id: &str,
        detail_loaded: bool,
        pref: Option<BotProviderPreference>,
        binding: Option<BotProviderBinding>,
        cx: &mut Context<Self>,
    ) {
        if !detail_loaded {
            return;
        }
        let resolved_harness = pref
            .as_ref()
            .and_then(|p| p.harness.as_deref())
            .or_else(|| binding.as_ref().and_then(|b| b.harness.as_deref()))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let resolved_model = pref
            .as_ref()
            .and_then(|p| p.model.as_deref())
            .or_else(|| binding.as_ref().and_then(|b| b.model.as_deref()))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        if let Some(provider) = resolved_harness {
            let sel = ModelSelection {
                provider,
                model: resolved_model,
                effort: None,
            };
            self.bot_model_pref_by_bot.insert(bot_id.to_string(), sel);
        } else {
            self.bot_model_pref_by_bot.remove(bot_id);
        }
        self.optimistic_bot_models.remove(bot_id);
        cx.notify();
    }

    pub fn rollback_bot_model_patch(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        if self.optimistic_bot_models.remove(bot_id).is_some() {
            cx.notify();
        }
    }

    pub fn rollback_failed_inline_a2ui(&mut self, cx: &mut Context<Self>) {
        if let Some(block_id) = self.last_inline_a2ui_submit.take() {
            self.submitted_inline_a2ui_labels.remove(&block_id);
            cx.notify();
        }
    }

    fn handle_inline_a2ui_action(&mut self, action: BotInlineA2UiAction, cx: &mut Context<Self>) {
        match action {
            BotInlineA2UiAction::SelectChoice {
                bot_id,
                block_id,
                label,
            } => {
                if self.is_input_disabled() || label.trim().is_empty() {
                    return;
                }
                self.submitted_inline_a2ui_labels
                    .insert(block_id.clone(), label.clone());
                self.last_inline_a2ui_submit = Some(block_id);
                let now = self.now_ms();
                self.quiet_watchers
                    .entry(bot_id.clone())
                    .or_default()
                    .on_activity(now);
                self.working_turns_by_bot.insert(
                    bot_id.clone(),
                    BotWorkingTurnState {
                        started_at_ms: now,
                        last_activity_ms: now,
                        final_elapsed_ms: None,
                        outcome: None,
                        details_expanded: false,
                        last_prompt: Some(label.clone()),
                        attachment_only: false,
                        streaming_message_id: None,
                        error_detail: None,
                        phase_label: None,
                    },
                );
                if let Some(policy) = self.recovery_policies.get_mut(&bot_id) {
                    policy.reset();
                }
                self.sync_liveness_poll_timer(cx);
                self.pending_scroll_to_bottom = true;
                self.follow_submitted_scroll_bot_id = Some(bot_id.clone());
                self.scroll_chat_to_bottom();
                (self.callbacks.on_run_prompt)(bot_id, label);
                cx.notify();
            }
            BotInlineA2UiAction::RoomSelectChoice {
                room_id,
                turn_seq,
                block_id,
                label,
            } => {
                if self.is_input_disabled() || label.trim().is_empty() {
                    return;
                }
                self.submitted_inline_a2ui_labels
                    .insert(block_id.clone(), label.clone());
                self.last_inline_a2ui_submit = Some(block_id);
                self.pending_scroll_to_bottom = true;
                self.scroll_chat_to_bottom();
                self.dispatch_room_message(
                    room_id,
                    SendRoomMessageRequest {
                        content: label,
                        sender_bot_id: None,
                        turn_seq,
                        send_mode: None,
                        resume: None,
                        deep_drill: None,
                        reply_target: None,
                        attachments: Vec::new(),
                    },
                );
                cx.notify();
            }
            BotInlineA2UiAction::SubmitForm {
                bot_id,
                room_id,
                room_turn_seq,
                block_id,
                title,
                fields,
                values,
            } => {
                if self.is_input_disabled() {
                    return;
                }
                match crate::bot_genui_skills_view::format_bot_a2ui_form_reply(
                    &title, &fields, &values,
                ) {
                    Ok((summary, reply_text)) => {
                        self.submitted_inline_a2ui_labels
                            .insert(block_id.clone(), format!("제출 완료 · {summary}"));
                        self.last_inline_a2ui_submit = Some(block_id);
                        self.pending_scroll_to_bottom = true;
                        if let Some(rid) = room_id {
                            self.scroll_chat_to_bottom();
                            self.dispatch_room_message(
                                rid,
                                SendRoomMessageRequest {
                                    content: reply_text,
                                    sender_bot_id: None,
                                    turn_seq: room_turn_seq,
                                    send_mode: None,
                                    resume: None,
                                    deep_drill: None,
                                    reply_target: None,
                                    attachments: Vec::new(),
                                },
                            );
                        } else {
                            let now = self.now_ms();
                            self.quiet_watchers
                                .entry(bot_id.clone())
                                .or_default()
                                .on_activity(now);
                            self.working_turns_by_bot.insert(
                                bot_id.clone(),
                                BotWorkingTurnState {
                                    started_at_ms: now,
                                    last_activity_ms: now,
                                    final_elapsed_ms: None,
                                    outcome: None,
                                    details_expanded: false,
                                    last_prompt: Some(reply_text.clone()),
                                    attachment_only: false,
                                    streaming_message_id: None,
                                    error_detail: None,
                                    phase_label: None,
                                },
                            );
                            if let Some(policy) = self.recovery_policies.get_mut(&bot_id) {
                                policy.reset();
                            }
                            self.sync_liveness_poll_timer(cx);
                            self.follow_submitted_scroll_bot_id = Some(bot_id.clone());
                            self.scroll_chat_to_bottom();
                            (self.callbacks.on_run_prompt)(bot_id, reply_text);
                        }
                        cx.notify();
                    }
                    Err(msg) => {
                        self.set_error(Some(msg), cx);
                    }
                }
            }
            BotInlineA2UiAction::Toggle {
                block_id,
                toggle_id,
                enabled,
            } => {
                self.inline_a2ui_toggle_overrides
                    .entry(block_id)
                    .or_default()
                    .insert(toggle_id, enabled);
                cx.notify();
            }
            BotInlineA2UiAction::CommitRoomActionCard(click) => {
                if !self.connected
                    || self.host_mode != HostMode::Normal
                    || self.estop_active
                    || self.busy
                    || self.committing_room_card_ids.contains(&click.card_id)
                {
                    return;
                }
                self.committing_room_card_ids.insert(click.card_id.clone());
                if let Some(handler) = self.on_commit_room_card.clone() {
                    handler(click);
                } else {
                    self.committing_room_card_ids.remove(&click.card_id);
                }
                cx.notify();
            }
        }
    }

    pub fn mark_room_card_commit_finished(&mut self, card_id: &str, cx: &mut Context<Self>) {
        if self.committing_room_card_ids.remove(card_id) {
            cx.notify();
        }
    }

    fn bot_deep_drill_enabled(&self, bot: &BotListItemView) -> bool {
        self.bot_deep_drill_overrides
            .get(&bot.bot_id)
            .copied()
            .unwrap_or_else(|| is_default_deep_drill_bot(bot))
    }

    pub(crate) fn toggle_bot_deep_drill(&mut self, bot: &BotListItemView, cx: &mut Context<Self>) {
        let next = !self.bot_deep_drill_enabled(bot);
        self.bot_deep_drill_overrides
            .insert(bot.bot_id.clone(), next);
        cx.notify();
    }

    fn room_deep_drill_enabled(&self, room_id: &str) -> bool {
        self.room_deep_drill_by_room
            .get(room_id)
            .copied()
            .unwrap_or(false)
    }

    fn toggle_room_deep_drill(&mut self, room_id: &str, cx: &mut Context<Self>) {
        let next = !self.room_deep_drill_enabled(room_id);
        self.room_deep_drill_by_room
            .insert(room_id.to_string(), next);
        cx.notify();
    }

    fn dispatch_bot_prompt(&self, bot_id: String, prompt: String, deep_drill: Option<bool>) {
        if let Some(handler) = self.on_run_prompt_with_deep_drill.as_ref() {
            handler(bot_id, prompt, deep_drill);
        } else {
            (self.callbacks.on_run_prompt)(bot_id, prompt);
        }
    }

    fn dispatch_bot_prompt_with_attachments(
        &self,
        bot_id: String,
        prompt: String,
        deep_drill: Option<bool>,
        attachments: Vec<ComposerAttachment>,
    ) {
        if let Some(handler) = self.on_run_prompt_with_attachments.as_ref() {
            handler(bot_id, prompt, deep_drill, attachments);
        } else if let Some(fallback) = compose_prompt_with_attachments(&prompt, &attachments) {
            self.dispatch_bot_prompt(bot_id, fallback, deep_drill);
        }
    }

    fn park_composer(&mut self) {
        if self.composer.text().is_empty() && self.pending_attachments.is_empty() {
            return;
        }
        let draft = (
            self.composer.take_for_send().unwrap_or_default(),
            std::mem::take(&mut self.pending_attachments),
        );
        self.composer.clear();
        if let Some(id) = &self.active_room_id {
            self.room_deliveries.entry(id.clone()).or_default().draft = Some(draft);
        } else if let Some(id) = &self.selected_bot_id {
            self.before_room_drafts.insert(id.clone(), draft);
        }
    }

    fn change_composer_room(&mut self, room_id: Option<String>) {
        if self.active_room_id == room_id {
            return;
        }
        self.park_composer();
        self.active_room_id = room_id;
        if self.active_room_id.is_some() {
            self.restore_room_draft();
        } else if let Some(id) = &self.selected_bot_id
            && let Some((text, files)) = self.before_room_drafts.remove(id)
        {
            self.composer.restore_if_empty(&text);
            self.pending_attachments = files;
        }
    }

    pub(crate) fn reset_room_delivery(&mut self, cx: &mut Context<Self>) {
        if self.active_room_id.is_some() {
            self.park_composer();
        }
        for (_, (_, files)) in self.before_room_drafts.drain() {
            cleanup_unreferenced_clipboard_attachments(
                &files,
                &self.pending_attachments,
                &self.last_working_attachments_by_bot,
            );
        }
        self.room_deliveries.retain(|_, delivery| {
            delivery.suspended = true;
            delivery.pending = None;
            delivery.error = None;
            delivery.sending || delivery.draft.is_some()
        });
        cx.notify();
    }

    pub(crate) fn retire_room_send(&mut self, id: &str, issued: &crate::room_outbox::Session) {
        if let Some(delivery) = self.room_deliveries.get_mut(id)
            && delivery.sending
            && delivery
                .session
                .as_ref()
                .is_some_and(|prior| prior.matches(issued) && prior.generation == issued.generation)
        {
            delivery.sending = false;
            delivery.suspended = true;
            delivery.settle_submitted(
                issued.saved,
                &self.pending_attachments,
                &self.last_working_attachments_by_bot,
            );
        }
    }

    fn restore_room_draft(&mut self) {
        if let Some(id) = self.active_room_id.as_ref()
            && let Some(delivery) = self.room_deliveries.get_mut(id)
            && !delivery.sending
            && !delivery.suspended
            && delivery.pending.is_none()
            && self.composer.text().is_empty()
            && self.pending_attachments.is_empty()
            && let Some((text, files)) = delivery.draft.take()
        {
            self.composer.restore_if_empty(&text);
            self.pending_attachments = files;
        }
    }

    pub(crate) fn room_delivery_changed(
        &mut self,
        room_id: String,
        scope: crate::room_outbox::Session,
        pending: Result<Option<crate::room_outbox::Preview>, String>,
        outcome: Option<Option<String>>,
        cx: &mut Context<Self>,
    ) {
        let active = self.active_room_id.as_ref() == Some(&room_id);
        let delivery = self.room_deliveries.entry(room_id).or_default();
        if let Some(prior) = delivery.session.as_ref() {
            if scope.generation < prior.generation {
                return;
            }
            if !prior.matches(&scope) {
                if outcome.is_some() {
                    return;
                }
                if active {
                    self.composer.clear();
                    let files = std::mem::take(&mut self.pending_attachments);
                    cleanup_unreferenced_clipboard_attachments(
                        &files,
                        &self.pending_attachments,
                        &self.last_working_attachments_by_bot,
                    );
                }
                for (_, files) in [delivery.draft.take(), delivery.submitted.take()]
                    .into_iter()
                    .flatten()
                {
                    cleanup_unreferenced_clipboard_attachments(
                        &files,
                        &self.pending_attachments,
                        &self.last_working_attachments_by_bot,
                    );
                }
                *delivery = RoomDelivery::default();
            } else if outcome.is_none()
                && (delivery.sending
                    || (prior.generation == scope.generation && prior.revision > scope.revision))
            {
                return;
            }
        }
        let consumed = scope.saved;
        delivery.session = Some(scope);
        delivery.sending = false;
        delivery.suspended = false;
        delivery.error = outcome.flatten();
        match pending {
            Ok(preview) => delivery.pending = preview,
            Err(err) => {
                delivery.error = Some(err);
                delivery.suspended = true;
                delivery.pending = None;
            }
        }
        delivery.settle_submitted(
            consumed,
            &self.pending_attachments,
            &self.last_working_attachments_by_bot,
        );
        self.restore_room_draft();
        cx.notify();
    }

    fn dispatch_room_message(&mut self, room_id: String, req: SendRoomMessageRequest) {
        self.submit_room_action(room_id, crate::room_outbox::Action::Send(req, Vec::new()));
    }

    fn submit_room_action(&mut self, room_id: String, action: crate::room_outbox::Action) {
        if self.host_mode != HostMode::Normal
            || self.estop_active
            || self.busy
            || self.active_room_id.as_ref() != Some(&room_id)
        {
            return;
        }
        let Some(delivery) = self.room_deliveries.get_mut(&room_id) else {
            return;
        };
        let Some(mut session) = delivery.session.clone() else {
            return;
        };
        if delivery.sending || delivery.suspended {
            return;
        }
        session.online = self.connected;
        session.saved = false;
        match &action {
            crate::room_outbox::Action::Send(..) if delivery.pending.is_some() => return,
            crate::room_outbox::Action::Retry(id) | crate::room_outbox::Action::Discard(id)
                if delivery
                    .pending
                    .as_ref()
                    .is_none_or(|saved| &saved.id != id) =>
            {
                return;
            }
            _ => {}
        }
        delivery.sending = true;
        delivery.error = None;
        (self.callbacks.on_send_room_message)(room_id, session, action);
    }

    fn dispatch_halt_room(&self, room_id: String, bot_id: Option<String>) {
        if let Some(handler) = self.on_halt_room_bot.as_ref() {
            handler(room_id, bot_id);
        } else {
            (self.callbacks.on_halt_room)(room_id);
        }
    }

    fn resume_halted_room(&mut self, room: &RoomSummary, cx: &mut Context<Self>) {
        if !self.connected || self.host_mode != HostMode::Normal || self.estop_active || self.busy {
            return;
        }
        self.error_message = None;
        self.pending_scroll_to_bottom = true;
        self.scroll_chat_to_bottom();
        self.dispatch_room_message(
            room.room_id.clone(),
            SendRoomMessageRequest {
                content: "다시 이어서 실행해 주세요.".to_string(),
                sender_bot_id: None,
                turn_seq: Some(room.turn_seq),
                send_mode: None,
                resume: Some(true),
                deep_drill: None,
                reply_target: None,
                attachments: Vec::new(),
            },
        );
        cx.notify();
    }

    fn effective_bot_model_selection(&self, bot_id: &str) -> Option<ModelSelection> {
        self.optimistic_bot_models
            .get(bot_id)
            .or_else(|| self.bot_model_pref_by_bot.get(bot_id))
            .cloned()
            .or_else(|| {
                self.picker_providers.first().map(|p| ModelSelection {
                    provider: p.id.clone(),
                    model: p
                        .models
                        .iter()
                        .find(|m| m.is_default)
                        .or_else(|| p.models.first())
                        .map(|m| m.id.clone()),
                    effort: None,
                })
            })
    }

    fn toggle_model_picker(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        if self.model_picker_open {
            self.model_picker_open = false;
        } else {
            self.room_reply_picker_open = false;
            self.model_picker_open = true;
            if let Some(sel) = self.effective_bot_model_selection(bot_id) {
                self.model_picker_tab_provider = Some(sel.provider);
            } else if let Some(first) = self.picker_providers.first() {
                self.model_picker_tab_provider = Some(first.id.clone());
            }
        }
        cx.notify();
    }

    fn close_model_picker(&mut self, cx: &mut Context<Self>) {
        if self.model_picker_open {
            self.model_picker_open = false;
            cx.notify();
        }
    }

    fn switch_model_picker_tab(&mut self, provider_id: String, cx: &mut Context<Self>) {
        self.model_picker_tab_provider = Some(provider_id);
        cx.notify();
    }

    fn select_bot_model(&mut self, bot_id: &str, next: ModelSelection, cx: &mut Context<Self>) {
        let Some(normalized) = normalize_selection(&self.picker_providers, &next, false) else {
            self.close_model_picker(cx);
            return;
        };
        self.optimistic_bot_models
            .insert(bot_id.to_string(), normalized.clone());
        self.model_picker_tab_provider = Some(normalized.provider.clone());
        self.model_picker_open = false;
        (self.callbacks.on_update_bot_model)(
            bot_id.to_string(),
            normalized.provider,
            normalized.model,
        );
        cx.notify();
    }

    fn build_model_picker_popover(
        &self,
        bot_id: &str,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current_sel = self.effective_bot_model_selection(bot_id);
        let pane_for_close = cx.entity().clone();
        let pane_for_tab = cx.entity().clone();
        let pane_for_pick = cx.entity().clone();
        let bid_pick = bot_id.to_string();
        let on_refresh = self.on_refresh_models.clone().map(|cb| {
            let handler: crate::model_picker::ModelTabSwitchHandler =
                Arc::new(move |pid, _, _| cb(pid));
            handler
        });
        let on_connect = self.on_connect_provider.clone().map(|cb| {
            let handler: crate::model_picker::ModelTabSwitchHandler =
                Arc::new(move |pid, _, _| cb(pid));
            handler
        });
        render_model_picker_popover(
            ModelPickerPopover {
                id_prefix: "bots-model-popover",
                providers: &self.picker_providers,
                selection: current_sel.as_ref(),
                active_tab_provider: self.model_picker_tab_provider.as_deref(),
                lock_provider_for_session: false,
                show_effort: false,
                palette,
                trigger_bounds: self.model_picker_trigger_bounds.clone(),
                auth_needed_providers: Some(&self.auth_needed_providers),
            },
            ModelPickerHandlers {
                on_switch_tab: Arc::new(move |pid, _, app| {
                    pane_for_tab.update(app, |this, cx| {
                        this.switch_model_picker_tab(pid, cx);
                    });
                }),
                on_select: Arc::new(move |sel, _, app| {
                    let bid = bid_pick.clone();
                    pane_for_pick.update(app, |this, cx| {
                        this.select_bot_model(&bid, sel, cx);
                    });
                }),
                on_close: Arc::new(move |_, app| {
                    pane_for_close.update(app, |this, cx| {
                        this.close_model_picker(cx);
                    });
                }),
                on_refresh,
                on_connect,
            },
        )
    }

    pub fn has_loaded_workflow_trace(&self, run_id: &str) -> bool {
        self.selected_workflow_run_id.as_deref() == Some(run_id)
            || self.workflow_trace_by_run.contains_key(run_id)
    }

    pub fn set_workflow_run_trace(
        &mut self,
        trace: WorkflowRunStepsResponse,
        select_in_ui: bool,
        cx: &mut Context<Self>,
    ) {
        let run_id = trace.workflow_run.workflow_run_id.clone();
        if select_in_ui {
            self.selected_workflow_run_id = Some(run_id.clone());
        }
        self.workflow_trace_by_run.insert(run_id, trace);
        cx.notify();
    }

    pub fn set_routine_dry_run_notice(&mut self, notice: Option<String>, cx: &mut Context<Self>) {
        self.routine_dry_run_notice = notice;
        cx.notify();
    }

    pub fn set_workflow_dry_run_notice(
        &mut self,
        notice: Option<WorkflowDryRunResponse>,
        cx: &mut Context<Self>,
    ) {
        self.workflow_dry_run_notice = notice;
        cx.notify();
    }

    pub fn workflows_for_bot(&self, bot_id: &str) -> Vec<WorkflowDefinitionRecord> {
        self.workflows_by_bot
            .get(bot_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_available_connectors(
        &mut self,
        connectors: Vec<ExternalConnectorStatus>,
        cx: &mut Context<Self>,
    ) {
        self.available_connectors = connectors;
        cx.notify();
    }

    pub fn set_bot_bindings(
        &mut self,
        bot_id: &str,
        bindings: Vec<BotChannelBinding>,
        cx: &mut Context<Self>,
    ) {
        self.bindings_by_bot.insert(bot_id.to_string(), bindings);
        cx.notify();
    }

    pub fn set_bot_approval_cards(&mut self, cards: Vec<BotApprovalCard>, cx: &mut Context<Self>) {
        self.approval_cards_by_bot.clear();
        for card in cards {
            self.approval_cards_by_bot
                .entry(card.bot_id.clone())
                .or_default()
                .push(card);
        }
        self.dismissed_confirm_card_ids.retain(|id| {
            self.approval_cards_by_bot
                .values()
                .flatten()
                .any(|card| &card.card_id == id)
        });
        cx.notify();
    }

    pub fn remove_bot_approval_card_optimistic(&mut self, card_id: &str, cx: &mut Context<Self>) {
        let mut changed = false;
        for cards in self.approval_cards_by_bot.values_mut() {
            let before = cards.len();
            cards.retain(|c| c.card_id != card_id);
            if cards.len() != before {
                changed = true;
            }
        }
        self.approval_cards_by_bot
            .retain(|_, cards| !cards.is_empty());
        if !self
            .dismissed_confirm_card_ids
            .iter()
            .any(|id| id == card_id)
        {
            self.dismissed_confirm_card_ids.push(card_id.to_string());
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn approval_cards_for_bot(&self, bot_id: &str) -> &[BotApprovalCard] {
        self.approval_cards_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
    pub fn set_estop(&mut self, active: bool, cx: &mut Context<Self>) {
        self.estop_active = active;
        self.sync_liveness_watchers(cx);
        self.sync_auto_fill();
        cx.notify();
    }

    pub fn estop_active(&self) -> bool {
        self.estop_active
    }

    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    fn open_bot_avatar_picker(&mut self, bot_id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("캐릭터 이미지 선택".into()),
        });
        let on_update = self.callbacks.on_update_bot_avatar.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let imported = cx
                .background_executor()
                .spawn(async move { crate::bot_avatars::import_custom_avatar_file(&path) })
                .await;
            match imported {
                Ok((seed, _img)) => {
                    let seed_for_cb = seed.clone();
                    let bot_id_for_cb = bot_id.clone();
                    let _ = this.update(cx, |pane, cx| {
                        if let Some(bot) = pane.bots.iter_mut().find(|b| b.bot_id == bot_id) {
                            bot.avatar_seed = Some(seed);
                            cx.notify();
                        }
                    });
                    on_update(bot_id_for_cb, seed_for_cb);
                }
                Err(err) => {
                    let _ = this.update(cx, |pane, cx| {
                        pane.error_message = Some(err);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn open_bot_tone_picker(&mut self, bot_id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(on_upload) = self.on_upload_bot_tone.clone() else {
            return;
        };
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("말투 파일 선택 (.md, .txt)".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let loaded = cx
                .background_executor()
                .spawn(async move { read_bot_tone_file(&path) })
                .await;
            match loaded {
                Ok((filename, content)) => on_upload(bot_id, filename, content),
                Err(err) => {
                    let _ = this.update(cx, |pane, cx| {
                        pane.error_message = Some(err);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn open_bot_skill_zip_picker(&mut self, bot_id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(on_import) = self.on_import_bot_skill_zip.clone() else {
            return;
        };
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("스킬 ZIP 패키지 선택 (.zip)".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let loaded = cx
                .background_executor()
                .spawn(async move { read_bot_skill_zip_file(&path) })
                .await;
            match loaded {
                Ok((filename, zip_base64)) => on_import(bot_id, zip_base64, filename),
                Err(err) => {
                    let _ = this.update(cx, |pane, cx| {
                        pane.error_message = Some(err);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    pub fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        if let Some(ref err_text) = error
            && is_broken_stream(err_text)
            && let Some(bot) = self.active_bot().cloned()
        {
            let now = self.now_ms();
            let watcher = self.quiet_watchers.entry(bot.bot_id.clone()).or_default();
            if !watcher.is_active() {
                watcher.start(now);
            }
            watcher.mark_broken_stream();
            let scope = BotWorkloadScope::classify(&bot.role, false);
            if scope == BotWorkloadScope::NonCodingBot {
                let decision = self
                    .recovery_policies
                    .entry(bot.bot_id.clone())
                    .or_default()
                    .record_failure(scope, RecoveryFailureKind::BrokenStream);
                if matches!(decision, RecoveryDecision::RetryOnce { .. }) {
                    (self.callbacks.on_resync_bot)(bot.bot_id.clone());
                }
            }
            self.error_message = None;
            self.sync_liveness_poll_timer(cx);
            cx.notify();
            return;
        }
        let now = self.now_ms();
        if let Some(ref err_text) = error {
            if let Some((orig_text, orig_attachments)) = self.last_submitted_draft.take() {
                self.composer.restore_if_empty(&orig_text);
                if self.pending_attachments.is_empty() && !orig_attachments.is_empty() {
                    self.pending_attachments = orig_attachments;
                } else {
                    cleanup_unreferenced_clipboard_attachments(
                        &orig_attachments,
                        &self.pending_attachments,
                        &self.last_working_attachments_by_bot,
                    );
                }
            }
            if let Some(bot) = self.active_bot().cloned()
                && let Some(turn) = self.working_turns_by_bot.get_mut(&bot.bot_id)
                && turn.outcome.is_none()
            {
                turn.final_elapsed_ms = Some(now.saturating_sub(turn.started_at_ms));
                turn.outcome = Some(WorkingVisualState::Failed);
                turn.error_detail = Some(err_text.clone());
            }
        } else if let Some((_, prev_attachments)) = self.last_submitted_draft.take() {
            cleanup_unreferenced_clipboard_attachments(
                &prev_attachments,
                &self.pending_attachments,
                &self.last_working_attachments_by_bot,
            );
        }
        self.error_message = error;
        cx.notify();
    }

    pub fn notify_wake(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms();
        self.notify_wake_at(now);
        cx.notify();
    }

    fn now_ms(&self) -> u64 {
        self.liveness_epoch
            .elapsed()
            .as_millis()
            .min(u64::MAX as u128) as u64
    }

    fn notify_wake_at(&mut self, now_ms: u64) {
        self.last_liveness_tick_ms = now_ms;
        for watcher in self.quiet_watchers.values_mut() {
            watcher.on_wake(now_ms);
        }
    }

    fn bot_liveness(&self, bot: &BotListItemView) -> SessionLiveness {
        let scope = BotWorkloadScope::classify(&bot.role, false);
        let watcher = self.quiet_watchers.get(&bot.bot_id);
        let recovery = self.recovery_policies.get(&bot.bot_id);
        project_bot_liveness(scope, &bot.state, self.estop_active, watcher, recovery)
    }

    fn sync_liveness_watchers(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms();
        for bot in &self.bots {
            let runs = self
                .runs_by_bot
                .get(&bot.bot_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let approvals = self.approval_cards_for_bot(&bot.bot_id);
            let active = !self.estop_active
                && !is_bot_paused(bot)
                && (self.chat_passes_by_bot.contains_key(&bot.bot_id)
                    || roster_status_badge(bot, runs, approvals).tone == StatusTone::Running);
            if active {
                let watcher = self.quiet_watchers.entry(bot.bot_id.clone()).or_default();
                if !watcher.is_active() {
                    watcher.start(now);
                }
                self.working_turns_by_bot
                    .entry(bot.bot_id.clone())
                    .and_modify(|turn| {
                        if turn.outcome.is_some() {
                            turn.started_at_ms = now;
                            turn.last_activity_ms = now;
                            turn.final_elapsed_ms = None;
                            turn.outcome = None;
                            turn.details_expanded = false;
                            turn.error_detail = None;
                            turn.phase_label = None;
                        }
                    })
                    .or_insert_with(|| BotWorkingTurnState {
                        started_at_ms: now,
                        last_activity_ms: now,
                        final_elapsed_ms: None,
                        outcome: None,
                        details_expanded: false,
                        last_prompt: runs.first().map(|r| r.prompt.clone()),
                        attachment_only: false,
                        streaming_message_id: None,
                        error_detail: None,
                        phase_label: None,
                    });
            } else {
                if let Some(watcher) = self.quiet_watchers.get_mut(&bot.bot_id) {
                    watcher.stop();
                    if let Some(policy) = self.recovery_policies.get_mut(&bot.bot_id)
                        && !matches!(
                            bot.state.trim().to_ascii_lowercase().as_str(),
                            "waiting" | "needs_you" | "waiting_approval" | "waiting_human_wall"
                        )
                    {
                        policy.reset();
                    }
                }
                if let Some(turn) = self.working_turns_by_bot.get_mut(&bot.bot_id)
                    && turn.outcome.is_none()
                {
                    turn.final_elapsed_ms = Some(now.saturating_sub(turn.started_at_ms));
                    let next_outcome = if self.estop_active || is_bot_paused(bot) {
                        WorkingVisualState::Stopped
                    } else if runs.first().is_some_and(|r| {
                        matches!(
                            r.state.trim().to_ascii_uppercase().as_str(),
                            "FAILED" | "ERROR" | "BLOCKED"
                        )
                    }) {
                        WorkingVisualState::Failed
                    } else {
                        WorkingVisualState::Done
                    };
                    turn.outcome = Some(next_outcome);
                    turn.streaming_message_id = None;
                    turn.phase_label = None;
                }
            }
        }
        self.sync_liveness_poll_timer(cx);
    }

    fn has_active_room_speakers(&self) -> bool {
        self.room_progress_by_room
            .values()
            .any(|speakers| speakers.values().any(|s| !s.finished))
    }

    fn sync_liveness_poll_timer(&mut self, cx: &mut Context<Self>) {
        let any_active = self.quiet_watchers.values().any(QuietRunWatcher::is_active)
            || self.has_active_room_speakers();
        if !any_active {
            if self.liveness_poll_task.is_some() {
                self.liveness_poll_gen = self.liveness_poll_gen.wrapping_add(1);
                self.liveness_poll_task = None;
            }
            return;
        }
        if self.liveness_poll_task.is_some() {
            return;
        }
        self.last_liveness_tick_ms = self.now_ms();
        self.liveness_poll_gen = self.liveness_poll_gen.wrapping_add(1);
        let poll_gen = self.liveness_poll_gen;
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_going = this
                    .update(cx, |pane, cx| pane.on_liveness_poll_tick(poll_gen, cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
        self.liveness_poll_task = Some(task);
    }

    fn on_liveness_poll_tick(&mut self, poll_gen: u64, cx: &mut Context<Self>) -> bool {
        if self.liveness_poll_gen != poll_gen {
            return false;
        }
        let now = self.now_ms();
        if now.saturating_sub(self.last_liveness_tick_ms) > 30_000 {
            self.notify_wake_at(now);
            cx.notify();
            return self.quiet_watchers.values().any(QuietRunWatcher::is_active);
        }
        self.last_liveness_tick_ms = now;

        let mut resync_ids = Vec::new();
        let bots_snapshot: Vec<(String, BotWorkloadScope)> = self
            .bots
            .iter()
            .map(|b| (b.bot_id.clone(), BotWorkloadScope::classify(&b.role, false)))
            .collect();

        for (bot_id, scope) in bots_snapshot {
            let Some(watcher) = self.quiet_watchers.get_mut(&bot_id) else {
                continue;
            };
            if !watcher.is_active() {
                continue;
            }
            let was_timed_out = watcher.is_timed_out();
            match watcher.tick(now) {
                QuietRunAction::Probe { .. } => {
                    resync_ids.push(bot_id);
                }
                QuietRunAction::TimedOutNeedsResync { .. } if !was_timed_out => {
                    if scope == BotWorkloadScope::NonCodingBot {
                        let _ = self
                            .recovery_policies
                            .entry(bot_id.clone())
                            .or_default()
                            .record_failure(scope, RecoveryFailureKind::QuietRunUnresponsive);
                    }
                    resync_ids.push(bot_id);
                }
                QuietRunAction::Inactive
                | QuietRunAction::Healthy { .. }
                | QuietRunAction::AwaitingProbe { .. }
                | QuietRunAction::TimedOutNeedsResync { .. } => {}
            }
        }

        for bot_id in resync_ids {
            (self.callbacks.on_resync_bot)(bot_id);
        }
        let still_active = self.quiet_watchers.values().any(QuietRunWatcher::is_active)
            || self.has_active_room_speakers();
        if !still_active {
            self.liveness_poll_task = None;
        }
        cx.notify();
        still_active
    }

    fn resync_active_bot(&mut self, bot_id: String, cx: &mut Context<Self>) {
        let now = self.now_ms();
        if let Some(watcher) = self.quiet_watchers.get_mut(&bot_id) {
            watcher.on_wake(now);
        }
        self.error_message = None;
        (self.callbacks.on_resync_bot)(bot_id);
        cx.notify();
    }

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub fn handle_paste(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if self.search_open && self.search_focused {
            if let Some(text) = item.text() {
                self.search_composer
                    .replace_text_in_range(None, &text.replace('\n', " "));
                CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
                cx.notify();
            }
            return;
        }
        if self.is_input_disabled() {
            return;
        }
        let images = clipboard_item_images(&item);
        if !images.is_empty() {
            let (added, errors) =
                add_composer_clipboard_images(&mut self.pending_attachments, &images);
            if !errors.is_empty() {
                self.error_message = Some(errors.join(" · "));
            } else if added > 0 {
                self.error_message = None;
            }
            cx.notify();
            return;
        }
        if let Some(text) = item.text() {
            let active_id = self.selected_bot_id.clone();
            self.auto_fill.mark_manual_edit(active_id.as_deref());
            self.composer.replace_text_in_range(None, &text);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn active_composer(&self) -> &ComposerBuffer {
        if self.search_open && self.search_focused {
            &self.search_composer
        } else {
            &self.composer
        }
    }

    fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        if self.search_open && self.search_focused {
            &mut self.search_composer
        } else {
            &mut self.composer
        }
    }

    fn copy_text_with_feedback(&mut self, item_id: String, text: String, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copy_feedback_gen = self.copy_feedback_gen.wrapping_add(1);
        let feedback_gen = self.copy_feedback_gen;
        self.copied_item_id = Some(item_id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |pane, cx| {
                if pane.copy_feedback_gen == feedback_gen {
                    pane.copied_item_id = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn format_transcript(&self) -> String {
        let bot_title = self
            .active_bot()
            .map(|b| display_bot_title(b).to_string())
            .unwrap_or_else(|| "봇".to_string());
        let messages = self.active_messages();
        if !messages.is_empty() {
            return messages
                .iter()
                .filter_map(|m| {
                    let is_user = m.role.trim().eq_ignore_ascii_case("user");
                    let body = if is_user {
                        m.content.trim().to_string()
                    } else {
                        clean_bot_response(&m.content)
                    };
                    if body.is_empty() {
                        return None;
                    }
                    let speaker = if is_user { "나" } else { bot_title.as_str() };
                    Some(format!("[{speaker}]\n{body}"))
                })
                .collect::<Vec<_>>()
                .join("\n\n");
        }
        self.active_runs()
            .iter()
            .map(|r| {
                let mut part = format!("[나]\n{}", r.prompt.trim());
                if let Some(raw_summary) = r.summary.as_deref() {
                    let clean = humanize_bot_summary(raw_summary);
                    if !clean.is_empty() {
                        part.push_str(&format!("\n\n[{bot_title}]\n{clean}"));
                    }
                }
                part
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.search_open = true;
        self.search_focused = true;
        CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search_open = false;
        self.search_focused = false;
        self.search_composer.clear();
        self.search_cursor_blink.stop();
        cx.notify();
    }

    fn insert_followup_quote(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let excerpt = excerpt_for_followup(text, 120);
        if excerpt.is_empty() {
            return;
        }
        self.context_menu = None;
        self.search_focused = false;
        let active_id = self.selected_bot_id.clone();
        self.auto_fill.mark_manual_edit(active_id.as_deref());
        self.composer.replace_text_in_range(None, &excerpt);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn handoff_to_bot(
        &mut self,
        target_bot_id: String,
        source_bot_title: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.active_room_id.is_some()
            || self.selected_bot_id.as_deref() != Some(target_bot_id.as_str());
        self.context_menu = None;
        self.search_focused = false;
        self.selected_bot_id = Some(target_bot_id.clone());
        self.change_composer_room(None);
        self.selected_run_id = None;
        self.pending_scroll_to_bottom = false;
        self.follow_submitted_scroll_bot_id = None;
        self.text_selection.borrow_mut().clear();
        self.transcript_lru
            .touch(TranscriptCacheKey::Bot(target_bot_id.clone()));
        self.enforce_transcript_lru_caps();
        if changed {
            let request_generation = self.bump_bot_request_generation(&target_bot_id);
            self.reset_bot_list_state();
            if !self.messages_by_bot.contains_key(&target_bot_id)
                && let Some(handler) = self.on_load_bot_messages_page.clone()
            {
                let active_conv = self
                    .active_conversation_id(&target_bot_id)
                    .map(str::to_string);
                handler(BotMessagesPageRequest {
                    bot_id: target_bot_id.clone(),
                    conversation_id: active_conv,
                    before_seq: None,
                    limit: DEFAULT_TRANSCRIPT_PAGE_LIMIT,
                    request_generation: Some(request_generation),
                });
            }
        }
        let excerpt = excerpt_for_followup(text, 220);
        let prefill = format!("[{source_bot_title} 전달]\n{excerpt}");
        self.auto_fill.mark_manual_edit(Some(&target_bot_id));
        self.composer.clear();
        self.composer.replace_text_in_range(None, &prefill);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn handle_copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(selected) = self.text_selection.borrow().selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
            return;
        }
        if let Some(selected) = self.active_composer().selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
        }
    }

    fn handle_cut_selection(&mut self, cx: &mut Context<Self>) {
        if self.text_selection.borrow().has_selection() {
            return;
        }
        let in_search = self.search_open && self.search_focused;
        if !in_search && self.is_input_disabled() {
            return;
        }
        let active_id = self.selected_bot_id.clone();
        let in_room = self.active_room_id.is_some();
        if let Some(cut) = self.active_composer_mut().cut_selected() {
            cx.write_to_clipboard(ClipboardItem::new_string(cut));
            if !in_search {
                if !in_room {
                    self.auto_fill.mark_manual_edit(active_id.as_deref());
                }
                self.reset_mention_nav();
                self.reset_slash_skill_nav();
            }
            self.touch_active_cursor_blink(cx);
            cx.notify();
        }
    }

    fn composer_text_origin(&self) -> Option<Point<Pixels>> {
        let bounds = self.composer_bounds?;
        Some(gpui::point(
            bounds.left() + px(COMPOSER_PAD_X_PX),
            bounds.top() + px(COMPOSER_PAD_Y_PX) - self.composer_scroll_y,
        ))
    }

    fn composer_hit_test_utf8(&self, position: Point<Pixels>) -> usize {
        let Some(origin) = self.composer_text_origin() else {
            return self.composer.text().len();
        };
        hit_test_wrapped_lines(
            self.composer.text(),
            &self.composer_lines,
            origin.x,
            origin.y,
            px(COMPOSER_LINE_HEIGHT_PX),
            position,
        )
    }

    fn move_composer_vertical(&mut self, delta_rows: i32, select: bool) {
        if let Some(origin) = self.composer_text_origin()
            && let Some(target) = visual_vertical_move_utf8(
                self.composer.text(),
                self.composer.cursor_utf8(),
                &self.composer_lines,
                origin.x,
                origin.y,
                px(COMPOSER_LINE_HEIGHT_PX),
                delta_rows,
            )
        {
            if select {
                self.composer.extend_selection_utf8(target);
            } else {
                self.composer.set_cursor_utf8(target);
            }
            return;
        }
        if delta_rows < 0 {
            self.composer.move_up_with_select(select);
        } else {
            self.composer.move_down_with_select(select);
        }
    }

    fn handle_select_all(&mut self, cx: &mut Context<Self>) {
        self.active_composer_mut().select_all();
        self.touch_active_cursor_blink(cx);
        cx.notify();
    }

    fn touch_active_cursor_blink(&mut self, cx: &mut Context<Self>) {
        if self.search_open && self.search_focused {
            CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
        } else {
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        }
    }

    fn active_bot(&self) -> Option<&BotListItemView> {
        let id = self.selected_bot_id.as_deref()?;
        self.bots.iter().find(|b| b.bot_id == id)
    }

    fn active_runs(&self) -> &[BotRunItemView] {
        self.selected_bot_id
            .as_deref()
            .and_then(|id| self.runs_by_bot.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn active_messages(&self) -> &[BotChatMessageView] {
        self.selected_bot_id
            .as_deref()
            .and_then(|id| self.messages_by_bot.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn active_genui_blocks(&self) -> &[GenUiBlock] {
        self.selected_bot_id
            .as_deref()
            .and_then(|id| self.genui_blocks_by_bot.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn is_input_disabled(&self) -> bool {
        if let Some((room, _)) = self.active_room_and_messages() {
            return self.host_mode != HostMode::Normal
                || self.estop_active
                || self.busy
                || self
                    .room_deliveries
                    .get(&room.room_id)
                    .is_none_or(|delivery| {
                        delivery.sending
                            || delivery.suspended
                            || delivery.pending.is_some()
                            || delivery.session.is_none()
                    })
                || room_is_terminal(&room);
        }
        let Some(bot) = self.active_bot() else {
            return true;
        };
        !self.connected
            || self.host_mode != HostMode::Normal
            || self.estop_active
            || self.busy
            || is_bot_paused(bot)
    }

    fn sync_auto_fill(&mut self) {
        let active_bot = self.active_bot().cloned();
        let history_len = self.active_runs().len() + self.active_messages().len();
        self.auto_fill.sync(
            &mut self.composer,
            active_bot.as_ref(),
            history_len,
            self.estop_active,
        );
    }

    fn add_attachment_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if self.is_input_disabled() || paths.is_empty() {
            return;
        }
        let (added, errors) = add_composer_attachments(&mut self.pending_attachments, paths);
        if !errors.is_empty() {
            self.error_message = Some(errors.join(" · "));
        } else if added > 0 {
            self.error_message = None;
        }
        cx.notify();
    }

    fn remove_attachment(&mut self, path: &Path, cx: &mut Context<Self>) {
        if remove_composer_attachment(&mut self.pending_attachments, path) {
            cx.notify();
        }
    }

    fn open_attachment_picker(&mut self, cx: &mut Context<Self>) {
        if self.is_input_disabled() {
            return;
        }
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("첨부할 파일 또는 사진 선택".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let _ = this.update(cx, |pane, cx| {
                pane.add_attachment_paths(&paths, cx);
            });
        })
        .detach();
    }

    fn scroll_composer_by(&mut self, delta_y: Pixels, cx: &mut Context<Self>) {
        let max_scroll =
            (self.composer_content_height - self.composer_viewport_height).max(px(0.0));
        if max_scroll <= px(0.0) {
            return;
        }
        let next = (self.composer_scroll_y - delta_y).clamp(px(0.0), max_scroll);
        if next != self.composer_scroll_y {
            self.composer_scroll_y = next;
            cx.notify();
        }
    }

    fn clear_prompt(&mut self, cx: &mut Context<Self>) {
        if self.is_input_disabled() {
            return;
        }
        self.composer_drag.end_drag();
        let active_id = self.selected_bot_id.clone();
        self.auto_fill
            .clear_prompt(&mut self.composer, active_id.as_deref());
        let removed_pending = std::mem::take(&mut self.pending_attachments);
        cleanup_unreferenced_clipboard_attachments(
            &removed_pending,
            &self.pending_attachments,
            &self.last_working_attachments_by_bot,
        );
        self.composer_scroll_y = px(0.0);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn pick_starter(&mut self, starter: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_input_disabled() {
            return;
        }
        let active_id = self.selected_bot_id.clone();
        self.auto_fill
            .pick_starter(&mut self.composer, active_id.as_deref(), starter);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn trigger_submit(&mut self, cx: &mut Context<Self>) {
        if self.is_input_disabled() || self.composer.is_composing() {
            return;
        }
        if let Some((room, _)) = self.active_room_and_messages() {
            let is_running = room_state_is_running(&room.state)
                || self
                    .room_progress_by_room
                    .get(&room.room_id)
                    .is_some_and(|m| m.values().any(|s| !s.finished));
            let room_id = room.room_id.clone();
            let raw = self.composer.take_for_send().unwrap_or_default();
            let attachments = std::mem::take(&mut self.pending_attachments);
            if raw.trim().is_empty() && attachments.is_empty() {
                return;
            }
            let outgoing = raw.trim().to_string();
            let send_attachments = attachments.clone();
            let (send_mode, turn_seq) =
                take_room_send_request_params(&mut self.room_send_mode_by_room, &room, is_running);
            let was_sending = self
                .room_deliveries
                .get(&room_id)
                .is_some_and(|delivery| delivery.sending);
            self.composer_scroll_y = px(0.0);
            self.error_message = None;
            self.pending_scroll_to_bottom = true;
            self.scroll_chat_to_bottom();
            let room_deep_drill = self.room_deep_drill_enabled(&room_id);
            let reply_target = self.effective_room_reply_target(&room);
            self.room_reply_picker_open = false;
            self.submit_room_action(
                room_id.clone(),
                crate::room_outbox::Action::Send(
                    SendRoomMessageRequest {
                        content: outgoing,
                        sender_bot_id: None,
                        turn_seq,
                        send_mode,
                        resume: None,
                        deep_drill: room_deep_drill.then_some(true),
                        reply_target,
                        attachments: Vec::new(),
                    },
                    send_attachments,
                ),
            );
            if let Some(delivery) = self.room_deliveries.get_mut(&room_id) {
                if !was_sending && delivery.sending {
                    delivery.submitted = Some((raw, attachments));
                } else {
                    delivery.draft = Some((raw, attachments));
                }
            }
            cx.notify();
            return;
        }
        let Some(bot_id) = self.selected_bot_id.clone() else {
            return;
        };
        let raw = self.composer.take_for_send().unwrap_or_default();
        let attachments = std::mem::take(&mut self.pending_attachments);
        if raw.trim().is_empty() && attachments.is_empty() {
            return;
        }
        let outgoing = raw.trim().to_string();
        let send_attachments = attachments.clone();
        let is_attachment_only = outgoing.is_empty() && !attachments.is_empty();
        if let Some(prev_bot_atts) = self
            .last_working_attachments_by_bot
            .insert(bot_id.clone(), attachments.clone())
        {
            cleanup_unreferenced_clipboard_attachments(
                &prev_bot_atts,
                &self.pending_attachments,
                &self.last_working_attachments_by_bot,
            );
        }
        if let Some((_, prev_attachments)) = self.last_submitted_draft.replace((raw, attachments)) {
            cleanup_unreferenced_clipboard_attachments(
                &prev_attachments,
                &self.pending_attachments,
                &self.last_working_attachments_by_bot,
            );
        }
        self.composer_scroll_y = px(0.0);
        self.auto_fill.mark_manual_edit(Some(&bot_id));
        self.error_message = None;
        let now = self.now_ms();
        self.quiet_watchers
            .entry(bot_id.clone())
            .or_default()
            .on_activity(now);
        self.working_turns_by_bot.insert(
            bot_id.clone(),
            BotWorkingTurnState {
                started_at_ms: now,
                last_activity_ms: now,
                final_elapsed_ms: None,
                outcome: None,
                details_expanded: false,
                last_prompt: (!outgoing.is_empty()).then(|| outgoing.clone()),
                attachment_only: is_attachment_only,
                streaming_message_id: None,
                error_detail: None,
                phase_label: None,
            },
        );
        if let Some(policy) = self.recovery_policies.get_mut(&bot_id) {
            policy.reset();
        }
        self.sync_liveness_poll_timer(cx);
        self.pending_scroll_to_bottom = true;
        self.follow_submitted_scroll_bot_id = Some(bot_id.clone());
        self.scroll_chat_to_bottom();
        let bot_deep_drill = self
            .bots
            .iter()
            .find(|b| b.bot_id == bot_id)
            .map(|b| self.bot_deep_drill_enabled(b));
        self.dispatch_bot_prompt_with_attachments(
            bot_id,
            outgoing,
            bot_deep_drill,
            send_attachments,
        );
        cx.notify();
    }

    fn stop_bot_working_turn(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        if self.follow_submitted_scroll_bot_id.as_deref() == Some(bot_id) {
            self.follow_submitted_scroll_bot_id = None;
        }
        if let Some(passes) = self.chat_passes_by_bot.remove(bot_id) {
            self.finished_chat_messages_by_bot
                .entry(bot_id.to_string())
                .or_default()
                .extend(passes);
        }
        let now = self.now_ms();
        if let Some(turn) = self.working_turns_by_bot.get_mut(bot_id) {
            turn.final_elapsed_ms = Some(now.saturating_sub(turn.started_at_ms));
            turn.outcome = Some(WorkingVisualState::Stopped);
            turn.streaming_message_id = None;
            turn.phase_label = None;
        }
        if let Some(watcher) = self.quiet_watchers.get_mut(bot_id) {
            watcher.stop();
        }
        self.sync_liveness_poll_timer(cx);
        let conv_id = self.active_conversation_id(bot_id).map(str::to_string);
        if let Some(handler) = self.on_stop_bot_conversation.as_ref() {
            handler(bot_id.to_string(), conv_id);
        } else {
            (self.callbacks.on_toggle_state)(bot_id.to_string(), "paused".to_string());
        }
        cx.notify();
    }

    fn retry_bot_working_turn(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        let retry_attachments_slice = self
            .last_working_attachments_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let messages = self
            .messages_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let runs = self
            .runs_by_bot
            .get(bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let Some((send_text, is_attachment_only, retry_attachments)) = resolve_bot_retry_payload(
            self.working_turns_by_bot.get(bot_id),
            retry_attachments_slice,
            messages,
            runs,
        ) else {
            return;
        };
        let now = self.now_ms();
        self.quiet_watchers
            .entry(bot_id.to_string())
            .or_default()
            .on_activity(now);
        self.working_turns_by_bot.insert(
            bot_id.to_string(),
            BotWorkingTurnState {
                started_at_ms: now,
                last_activity_ms: now,
                final_elapsed_ms: None,
                outcome: None,
                details_expanded: false,
                last_prompt: (!send_text.trim().is_empty()).then(|| send_text.clone()),
                attachment_only: is_attachment_only,
                streaming_message_id: None,
                error_detail: None,
                phase_label: None,
            },
        );
        if let Some(policy) = self.recovery_policies.get_mut(bot_id) {
            policy.reset();
        }
        self.sync_liveness_poll_timer(cx);
        let bot_deep_drill = self
            .bots
            .iter()
            .find(|b| b.bot_id == bot_id)
            .map(|b| self.bot_deep_drill_enabled(b));
        self.dispatch_bot_prompt_with_attachments(
            bot_id.to_string(),
            send_text,
            bot_deep_drill,
            retry_attachments,
        );
        cx.notify();
    }

    fn toggle_bot_working_details(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        if let Some(turn) = self.working_turns_by_bot.get_mut(bot_id) {
            turn.details_expanded = !turn.details_expanded;
            cx.notify();
        }
    }

    fn is_active_bot_working_turn(&self, bot: &BotListItemView) -> bool {
        if self.estop_active || is_bot_paused(bot) {
            return false;
        }
        let runs = self
            .runs_by_bot
            .get(&bot.bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let messages = self
            .messages_by_bot
            .get(&bot.bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let liveness = self.bot_liveness(bot);
        let turn = self.working_turns_by_bot.get(&bot.bot_id);
        is_bot_working_active(runs, messages, liveness, turn)
    }

    fn build_working_card_for_bot(
        &self,
        bot: &BotListItemView,
        runs: &[BotRunItemView],
        messages: &[BotChatMessageView],
        liveness: SessionLiveness,
        palette: &'static ThemePalette,
    ) -> Option<WorkingCardData> {
        let now_ms = self.now_ms();
        let turn = self.working_turns_by_bot.get(&bot.bot_id);
        let browser_steps = self
            .browser_state_by_bot
            .get(&bot.bot_id)
            .map(|st| st.steps.as_slice())
            .unwrap_or(&[]);
        build_bot_working_card_data(
            bot,
            runs,
            messages,
            browser_steps,
            liveness,
            turn,
            now_ms,
            palette,
        )
    }

    pub(crate) fn build_bot_working_card_callbacks(
        bot_id: &str,
        pane_entity: Entity<Self>,
    ) -> WorkingCardCallbacks {
        let pane_retry = pane_entity.clone();
        let pane_toggle = pane_entity;
        let bid_retry = bot_id.to_string();
        let bid_toggle = bot_id.to_string();
        WorkingCardCallbacks {
            on_stop: None,
            on_retry: Some(Arc::new(move |cx| {
                let id = bid_retry.clone();
                pane_retry.update(cx, |this, cx| {
                    this.retry_bot_working_turn(&id, cx);
                });
            })),
            on_toggle_details: Some(Arc::new(move |cx| {
                let id = bid_toggle.clone();
                pane_toggle.update(cx, |this, cx| {
                    this.toggle_bot_working_details(&id, cx);
                });
            })),
            on_copy_command: Some(Arc::new(move |cmd, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(cmd));
            })),
        }
    }

    pub(crate) fn build_concurrent_working_room(
        &self,
        selected_bot: &BotListItemView,
        room_name: &str,
        palette: &'static ThemePalette,
        pane_entity: Entity<Self>,
    ) -> Option<WorkingRoomData> {
        let mut entries = Vec::new();
        let mut active_bot_ids = Vec::new();
        for bot in &self.bots {
            let runs = self
                .runs_by_bot
                .get(&bot.bot_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let messages = self
                .messages_by_bot
                .get(&bot.bot_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let liveness = self.bot_liveness(bot);
            if let Some(card) =
                self.build_working_card_for_bot(bot, runs, messages, liveness, palette)
            {
                if card.visual_state.is_active_turn() {
                    active_bot_ids.push(bot.bot_id.clone());
                }
                entries.push(WorkingRoomEntry {
                    card,
                    callbacks: Self::build_bot_working_card_callbacks(
                        &bot.bot_id,
                        pane_entity.clone(),
                    ),
                });
            }
        }
        if active_bot_ids.len() < 2 {
            return None;
        }
        let on_stop_all = (!self.is_active_bot_working_turn(selected_bot)).then(|| {
            let pane_stop_all = pane_entity;
            Arc::new(move |cx: &mut gpui::App| {
                let ids = active_bot_ids.clone();
                pane_stop_all.update(cx, |this, cx| {
                    for id in &ids {
                        this.stop_bot_working_turn(id, cx);
                    }
                });
            }) as crate::working_card::WorkingActionHandler
        });
        Some(WorkingRoomData {
            id: "bots-concurrent-room".to_string(),
            room_name: room_name.to_string(),
            entries,
            on_stop_all,
        })
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            let in_search = self.search_open && self.search_focused;
            if !in_search
                && !ks.modifiers.shift
                && !ks.modifiers.alt
                && ks.key.eq_ignore_ascii_case("u")
            {
                self.open_attachment_picker(cx);
                cx.stop_propagation();
            } else if !in_search
                && !ks.modifiers.alt
                && !self.is_input_disabled()
                && !self.composer.is_composing()
            {
                match ks.key.as_str() {
                    "left" => {
                        self.composer
                            .move_line_start_with_select(ks.modifiers.shift);
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "right" => {
                        self.composer.move_line_end_with_select(ks.modifiers.shift);
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "up" => {
                        self.composer.move_home_with_select(ks.modifiers.shift);
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "down" => {
                        self.composer.move_end_with_select(ks.modifiers.shift);
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    _ => {}
                }
            }
            return;
        }
        if self.search_open && self.search_focused {
            match ks.key.as_str() {
                "escape" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    self.close_search(cx);
                    cx.stop_propagation();
                    return;
                }
                "enter" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    cx.stop_propagation();
                    return;
                }
                "backspace" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    if self.search_composer.backspace() {
                        CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }
                "delete" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    if self.search_composer.delete() {
                        CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }
                "left" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    self.search_composer.move_left();
                    CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "right" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    self.search_composer.move_right();
                    CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "home" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    self.search_composer.move_home();
                    CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "end" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    self.search_composer.move_end();
                    CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => return,
            }
        }
        if ks.key.as_str() == "escape" {
            if self.composer.is_composing() {
                return;
            }
            if self.room_reply_picker_open {
                self.close_room_reply_picker(cx);
                cx.stop_propagation();
                return;
            }
            if self.model_picker_open {
                self.close_model_picker(cx);
                cx.stop_propagation();
                return;
            }
            if self.context_menu.take().is_some() {
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if self.search_open {
                self.close_search(cx);
                cx.stop_propagation();
                return;
            }
            if self.text_selection.borrow().has_selection() {
                self.text_selection.borrow_mut().clear();
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if self.is_input_disabled() {
            return;
        }
        if !ks.modifiers.shift
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
            && let Some((range, filtered, active_ix)) = self.active_mention_popup()
        {
            let count = filtered.len();
            match ks.key.as_str() {
                "up" => {
                    self.mention_active_index = if active_ix == 0 {
                        count - 1
                    } else {
                        active_ix - 1
                    };
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "down" => {
                    self.mention_active_index = (active_ix + 1) % count;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" | "tab" => {
                    self.apply_mention_pick(range, filtered[active_ix].mention_name(), cx);
                    cx.stop_propagation();
                    return;
                }
                "escape" => {
                    self.mention_dismissed_start = Some(range.start);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        if !ks.modifiers.shift
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
            && let Some((range, filtered, active_ix)) = self.active_slash_skill_popup()
        {
            let count = filtered.len();
            match ks.key.as_str() {
                "up" => {
                    self.slash_skill_active_index = if active_ix == 0 {
                        count - 1
                    } else {
                        active_ix - 1
                    };
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "down" => {
                    self.slash_skill_active_index = (active_ix + 1) % count;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" | "tab" => {
                    self.apply_slash_skill_pick(range, &filtered[active_ix].skill_id, cx);
                    cx.stop_propagation();
                    return;
                }
                "escape" => {
                    self.slash_skill_dismissed_start = Some(range.start);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        let active_id = self.selected_bot_id.clone();
        match ks.key.as_str() {
            "enter" => {
                if self.composer.is_composing() {
                    return;
                }
                if ks.modifiers.shift {
                    self.auto_fill.mark_manual_edit(active_id.as_deref());
                    self.composer.insert_newline();
                    self.reset_mention_nav();
                    self.reset_slash_skill_nav();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                } else {
                    self.trigger_submit(cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.composer.is_composing() {
                    return;
                }
                if self.composer.backspace() {
                    self.auto_fill.mark_manual_edit(active_id.as_deref());
                    self.reset_mention_nav();
                    self.reset_slash_skill_nav();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.composer.is_composing() {
                    return;
                }
                if self.composer.delete() {
                    self.auto_fill.mark_manual_edit(active_id.as_deref());
                    self.reset_mention_nav();
                    self.reset_slash_skill_nav();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if self.composer.is_composing() {
                    return;
                }
                self.composer.move_left_with_select(ks.modifiers.shift);
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if self.composer.is_composing() {
                    return;
                }
                self.composer.move_right_with_select(ks.modifiers.shift);
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "up" => {
                if self.composer.is_composing() {
                    return;
                }
                self.move_composer_vertical(-1, ks.modifiers.shift);
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "down" => {
                if self.composer.is_composing() {
                    return;
                }
                self.move_composer_vertical(1, ks.modifiers.shift);
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if self.composer.is_composing() {
                    return;
                }
                self.composer.move_home_with_select(ks.modifiers.shift);
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if self.composer.is_composing() {
                    return;
                }
                self.composer.move_end_with_select(ks.modifiers.shift);
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.search_focused = false;
        self.text_selection.borrow_mut().clear();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for BotsPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for BotsPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.active_composer()
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let comp = self.active_composer();
        Some(UTF16Selection {
            range: comp.selected_text_range_utf16(),
            reversed: comp.is_selection_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.active_composer().marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.active_composer_mut().unmark_text();
        self.touch_active_cursor_blink(cx);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search_open && self.search_focused {
            self.search_composer
                .replace_text_in_range(range_utf16, &text.replace('\n', " "));
            CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
            cx.notify();
            return;
        }
        if self.is_input_disabled() {
            return;
        }
        let active_id = self.selected_bot_id.clone();
        self.auto_fill.mark_manual_edit(active_id.as_deref());
        self.composer.replace_text_in_range(range_utf16, text);
        self.reset_mention_nav();
        self.reset_slash_skill_nav();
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
        if self.search_open && self.search_focused {
            self.search_composer.replace_and_mark_text_in_range(
                range_utf16,
                &new_text.replace('\n', " "),
                new_selected_range,
            );
            CursorBlink::touch(self, |v| &mut v.search_cursor_blink, cx);
            cx.notify();
            return;
        }
        if self.is_input_disabled() {
            return;
        }
        let active_id = self.selected_bot_id.clone();
        self.auto_fill.mark_manual_edit(active_id.as_deref());
        self.composer
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        self.reset_mention_nav();
        self.reset_slash_skill_nav();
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
        if self.search_open && self.search_focused {
            let base = self.search_bounds.unwrap_or(element_bounds);
            let x = self.search_caret_x.unwrap_or_else(|| base.left());
            return Some(Bounds::new(
                gpui::point(x, base.top()),
                size(px(space::S3U), px(space::legacy::PX18)),
            ));
        }
        let base = self.composer_bounds.unwrap_or(element_bounds);
        let pos = self.composer_caret_pos.unwrap_or_else(|| {
            gpui::point(
                base.left() + px(COMPOSER_PAD_X_PX),
                base.top() + px(COMPOSER_PAD_Y_PX),
            )
        });
        Some(Bounds::new(
            pos,
            size(px(space::S3U), px(COMPOSER_LINE_HEIGHT_PX)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.search_open && self.search_focused {
            return None;
        }
        let utf8 = self.composer_hit_test_utf8(point);
        Some(self.composer.utf8_to_utf16_offset(utf8))
    }
}

struct BotsComposerPrepaint {
    lines: Rc<Vec<WrappedLine>>,
    hitbox: Hitbox,
    wrap_width: Pixels,
    caret_pos: Point<Pixels>,
    scroll_y: Pixels,
}

struct BotsComposerInputHook {
    pane: Entity<BotsPane>,
    palette: &'static ThemePalette,
    text: String,
    placeholder: SharedString,
    selected: Range<usize>,
    cursor_utf8: usize,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
    disabled: bool,
    scroll_y: Pixels,
}

impl IntoElement for BotsComposerInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for BotsComposerInputHook {
    type RequestLayoutState = ();
    type PrepaintState = BotsComposerPrepaint;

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
        _cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        let is_placeholder = self.text.is_empty();
        let display: SharedString = if is_placeholder {
            self.placeholder.clone()
        } else {
            self.text.clone().into()
        };
        let text_for_fallback = self.text.clone();
        let runs = build_composer_text_runs(
            display.len(),
            is_placeholder,
            self.marked.as_ref(),
            self.palette,
            self.disabled,
        );
        let line_height = px(COMPOSER_LINE_HEIGHT_PX);
        let min_height = px(COMPOSER_LINE_HEIGHT_PX + COMPOSER_PAD_Y_PX * space::S0_5U);
        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, _cx| {
                let width = known_dimensions
                    .width
                    .or(match available_space.width {
                        gpui::AvailableSpace::Definite(w) => Some(w),
                        _ => None,
                    })
                    .unwrap_or(px(THREAD_READING_MAX_WIDTH_PX - space::S7U));
                let wrap_width =
                    (width - px(COMPOSER_PAD_X_PX * space::S0_5U)).max(px(dim::legacy::D80));
                let shaped_height = if is_placeholder {
                    line_height
                } else {
                    match window.text_system().shape_text(
                        display.clone(),
                        px(COMPOSER_FONT_SIZE_PX),
                        &runs,
                        Some(wrap_width),
                        None,
                    ) {
                        Ok(lines) => lines
                            .iter()
                            .fold(px(0.0), |acc, line| acc + line.size(line_height).height)
                            .max(line_height),
                        Err(_) => line_height * (estimate_composer_rows(&text_for_fallback) as f32),
                    }
                };
                let height = (shaped_height + px(COMPOSER_PAD_Y_PX * space::S0_5U))
                    .max(min_height)
                    .min(px(COMPOSER_MAX_HEIGHT_PX));
                size(width, height)
            },
        );
        (layout_id, ())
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
        let is_placeholder = self.text.is_empty();
        let display: SharedString = if is_placeholder {
            self.placeholder.clone()
        } else {
            self.text.clone().into()
        };
        let wrap_width =
            (bounds.size.width - px(COMPOSER_PAD_X_PX * space::S0_5U)).max(px(dim::legacy::D80));
        let line_height = px(COMPOSER_LINE_HEIGHT_PX);
        let runs = build_composer_text_runs(
            display.len(),
            is_placeholder,
            self.marked.as_ref(),
            self.palette,
            self.disabled,
        );
        let lines: Vec<WrappedLine> = window
            .text_system()
            .shape_text(
                display,
                px(COMPOSER_FONT_SIZE_PX),
                &runs,
                Some(wrap_width),
                None,
            )
            .map(|small| small.into_iter().collect())
            .unwrap_or_default();

        let content_height = lines
            .iter()
            .fold(px(0.0), |acc, line| acc + line.size(line_height).height)
            .max(line_height);
        let viewport_top = bounds.top() + px(COMPOSER_PAD_Y_PX);
        let viewport_bottom = bounds.bottom() - px(COMPOSER_PAD_Y_PX);
        let viewport_height = (viewport_bottom - viewport_top).max(line_height);
        let origin = gpui::point(bounds.left() + px(COMPOSER_PAD_X_PX), viewport_top);
        let raw_caret =
            compute_wrapped_caret(&self.text, self.cursor_utf8, &lines, origin, line_height);
        let scroll_y = clamp_composer_scroll(
            raw_caret.y,
            content_height,
            viewport_top,
            viewport_bottom,
            line_height,
            self.scroll_y,
        );
        let caret_pos = gpui::point(raw_caret.x, raw_caret.y - scroll_y);
        let shared_lines = Rc::new(lines);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);

        self.pane.update(cx, |pane, _| {
            pane.composer_bounds = Some(bounds);
            pane.composer_caret_pos = Some(caret_pos);
            pane.composer_lines = Rc::clone(&shared_lines);
            pane.composer_scroll_y = scroll_y;
            pane.composer_content_height = content_height;
            pane.composer_viewport_height = viewport_height;
        });

        BotsComposerPrepaint {
            lines: shared_lines,
            hitbox,
            wrap_width,
            caret_pos,
            scroll_y,
        }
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
        if !self.disabled && !self.pane.read(cx).search_focused {
            let focus_handle = self.pane.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
                cx,
            );
        }
        if !self.disabled {
            window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);
        }

        let pane_down = self.pane.clone();
        let hitbox_down = prepaint.hitbox.clone();
        let disabled_down = self.disabled;
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !hitbox_down.is_hovered(window)
            {
                return;
            }
            pane_down.update(cx, |pane, cx| {
                pane.context_menu = None;
                pane.model_picker_open = false;
                pane.room_reply_picker_open = false;
                pane.search_focused = false;
                pane.text_selection.borrow_mut().clear();
                if !disabled_down {
                    let offset = pane.composer_hit_test_utf8(event.position);
                    pane.composer_drag.begin_click(
                        &mut pane.composer,
                        offset,
                        event.click_count,
                        event.modifiers.shift,
                    );
                    CursorBlink::touch(pane, |v| &mut v.cursor_blink, cx);
                }
                pane.focus_handle.focus(window);
                cx.notify();
            });
            cx.stop_propagation();
        });

        let pane_move = self.pane.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || !pane_move.read(cx).composer_drag.active {
                return;
            }
            pane_move.update(cx, |pane, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    if pane.composer_drag.end_drag() {
                        cx.notify();
                    }
                    return;
                }
                let offset = pane.composer_hit_test_utf8(event.position);
                if pane.composer_drag.update_drag(&mut pane.composer, offset) {
                    cx.notify();
                }
            });
        });

        let pane_up = self.pane.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !pane_up.read(cx).composer_drag.active
            {
                return;
            }
            pane_up.update(cx, |pane, cx| {
                if pane.composer_drag.end_drag() {
                    cx.notify();
                }
            });
        });

        let line_height = px(COMPOSER_LINE_HEIGHT_PX);
        let content_bounds = Bounds::new(
            gpui::point(bounds.left(), bounds.top() + px(space::S1U)),
            size(
                bounds.size.width,
                (bounds.size.height - px(space::S2U)).max(px(0.0)),
            ),
        );
        let show_selection = (self.focused || self.pane.read(cx).composer_drag.active)
            && !self.text.is_empty()
            && self.selected.start < self.selected.end;
        window.with_content_mask(
            Some(gpui::ContentMask {
                bounds: content_bounds,
            }),
            |window| {
                let start_y = bounds.top() + px(COMPOSER_PAD_Y_PX) - prepaint.scroll_y;
                let origin_x = bounds.left() + px(COMPOSER_PAD_X_PX);
                if show_selection {
                    paint_wrapped_selection(
                        &self.text,
                        &self.selected,
                        &prepaint.lines,
                        origin_x,
                        start_y,
                        prepaint.wrap_width,
                        line_height,
                        selection_highlight_color(self.palette.mode),
                        window,
                    );
                }
                let mut y = start_y;
                for line in prepaint.lines.iter() {
                    let line_origin = gpui::point(origin_x, y);
                    let _ = line.paint_background(
                        line_origin,
                        line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                    let _ = line.paint(line_origin, line_height, TextAlign::Left, None, window, cx);
                    y += line.size(line_height).height;
                }
                if self.caret_visible && !self.disabled && self.selected.is_empty() {
                    let caret_width = px(space::S0_5U);
                    let caret_x = prepaint
                        .caret_pos
                        .x
                        .min((bounds.right() - caret_width).max(bounds.left()));
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(
                                caret_x,
                                prepaint.caret_pos.y + px(crate::theme::border::HAIRLINE),
                            ),
                            size(caret_width, line_height - caret_width),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            },
        );
    }
}

struct BotsSearchInputHook {
    pane: Entity<BotsPane>,
    palette: &'static ThemePalette,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
}

impl IntoElement for BotsSearchInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for BotsSearchInputHook {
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
        style.size.height = px(space::S5U).into();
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
        let is_placeholder = self.text.is_empty();
        let display: SharedString = if is_placeholder {
            "대화에서 찾기… (Esc 닫기)".into()
        } else {
            self.text.clone().into()
        };
        let runs = build_composer_text_runs(
            display.len(),
            is_placeholder,
            self.marked.as_ref(),
            self.palette,
            false,
        );
        let shaped =
            window
                .text_system()
                .shape_line(display, px(space::legacy::PX12_5), &runs, None);
        let cursor_utf8 = if is_placeholder {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + shaped.x_for_index(cursor_utf8);
        self.pane.update(cx, |pane, _| {
            pane.search_bounds = Some(bounds);
            pane.search_caret_x = Some(caret_x);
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
        if self.focused {
            let focus_handle = self.pane.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            let origin = gpui::point(bounds.left(), bounds.top() + px(space::S0_5U));
            let _ = line.paint(origin, px(space::S4U), window, cx);
            if self.caret_visible {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(self.text.len())
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        gpui::point(cx_pos, origin.y),
                        size(px(space::legacy::PX1_5), px(space::legacy::PX15)),
                    ),
                    rgb(self.palette.term_cursor),
                ));
            }
        }
    }
}

#[cfg(test)]
fn map_newline_offset(raw: &str, raw_offset: usize) -> usize {
    let clamped = raw.floor_char_boundary(raw_offset.min(raw.len()));
    raw[..clamped].replace('\n', " ↵ ").len()
}

impl Render for BotsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.text_selection.borrow_mut().begin_frame();
        let is_focused = self.focus_handle.is_focused(window);
        let composer_focused = is_focused && !self.search_focused;
        let search_focused = is_focused && self.search_open && self.search_focused;
        let window_active = window.is_window_active();
        if window_active && !self.was_window_active {
            self.notify_wake_at(self.now_ms());
        }
        self.was_window_active = window_active;
        if self.pending_scroll_to_bottom {
            self.pending_scroll_to_bottom = false;
            let runs_scroll = self.runs_scroll.clone();
            let bot_list = self.bot_list_state.clone();
            let room_list = self.room_list_state.clone();
            let in_room = self.active_room_id.is_some();
            window.on_next_frame(move |_, _| {
                let max_y = runs_scroll.max_offset().height;
                runs_scroll.set_offset(gpui::point(px(0.0), -max_y));
                let target_list = if in_room { &room_list } else { &bot_list };
                let count = target_list.item_count();
                if count > 0 {
                    target_list.scroll_to_reveal_item(count - 1);
                }
            });
        }
        let composer_disabled = self.is_input_disabled();
        let composer_caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            composer_focused && !composer_disabled && window_active,
            cx,
        );
        let search_caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.search_cursor_blink,
            search_focused && window_active,
            cx,
        );
        let palette = ThemePalette::for_mode(self.theme_mode);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let active_bot = self.active_bot().cloned();
        let active_runs = self.active_runs().to_vec();
        let active_genui_blocks = self.active_genui_blocks().to_vec();

        let mut root = div()
            .id("bots-pane")
            .key_context("BotsPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &BotsComposerPaste, _window, cx| {
                this.handle_paste(cx);
            }))
            .on_action(cx.listener(|this, _: &BotsCopySelection, _window, cx| {
                this.handle_copy_selection(cx);
            }))
            .on_action(cx.listener(|this, _: &BotsCutSelection, _window, cx| {
                this.handle_cut_selection(cx);
            }))
            .on_action(cx.listener(|this, _: &BotsSelectAll, _window, cx| {
                this.handle_select_all(cx);
            }))
            .on_action(cx.listener(|this, _: &BotsFindInChat, window, cx| {
                this.open_search(window, cx);
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_attachment_paths(paths.paths(), cx);
            }))
            .flex()
            .flex_col()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(rgb(palette.bg));

        if self.remote_destination.is_some() || self.host_mode != HostMode::Normal {
            let dest = self.remote_destination.as_deref().unwrap_or("헤드리스 VM");
            root = root.child(crate::banners::render_vm_runtime_notice(
                "봇",
                dest,
                self.host_mode,
                palette,
            ));
        }

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S4U))
                    .py(px(space::S2U))
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        let mut body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("bots-body-first", b);
                        }
                        if let Some(b) = children.get(1).copied() {
                            map.insert("bots-body-second", b);
                        }
                    }
                })
            });

        if let Some((room, room_msgs)) = self.active_room_and_messages_ref() {
            body = body.child(self.render_room_workspace(
                room,
                room_msgs,
                composer_focused,
                composer_caret_visible,
                palette,
                cx,
            ));
        } else {
            let active_messages = self.active_messages();
            let center_data = BotCenterData {
                runs: &active_runs,
                messages: active_messages,
                genui_blocks: &active_genui_blocks,
            };
            body = body.child(self.render_center_column(
                active_bot.as_ref(),
                center_data,
                composer_focused,
                composer_caret_visible,
                search_focused,
                search_caret_visible,
                palette,
                cx,
            ));

            if self.inspector_open
                && let Some(bot) = active_bot.as_ref()
            {
                let viewport_width: f32 = window.viewport_size().width.into();
                let inspector_w = inspector_width_px(viewport_width);
                body = body.child(self.render_inspector_column(
                    bot,
                    &active_runs,
                    inspector_w,
                    palette,
                    cx,
                ));
            }
        }

        root = root.child(body);

        if let Some(menu) = self.context_menu.clone() {
            let has_selection = self.text_selection.borrow().has_selection();
            let pane_entity = cx.entity().clone();
            let msg_text = menu.message_text.clone();
            let item_id = menu.item_id.clone();
            let inspector_open = self.inspector_open;
            let active_bot_id = self.selected_bot_id.clone();
            let source_bot_title = active_bot
                .as_ref()
                .map(|b| display_bot_title(b).to_string())
                .unwrap_or_else(|| "봇".to_string());
            let other_bots: Vec<(String, String)> = self
                .bots
                .iter()
                .filter(|b| Some(b.bot_id.as_str()) != active_bot_id.as_deref())
                .take(4)
                .map(|b| (b.bot_id.clone(), display_bot_title(b).to_string()))
                .collect();

            let mut popover =
                crate::selectable_text::context_menu_container("bots-context-menu", palette)
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        cx.notify();
                    }))
                    .child(crate::selectable_text::context_menu_header(
                        source_bot_title.clone(),
                        Some(item_id.clone()),
                        palette,
                    ))
                    .child(context_menu_section_label("복사", palette));

            if has_selection {
                let p = pane_entity.clone();
                popover = popover.child(context_menu_item(
                    "bots-ctx-copy-selection",
                    "선택 영역 복사",
                    Some(crate::theme::SHORTCUT_COPY_HINT),
                    palette,
                    move |_, cx| {
                        p.update(cx, |this, cx| {
                            if let Some(selected) = this.text_selection.borrow().selected_text() {
                                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                            }
                            this.context_menu = None;
                            cx.notify();
                        });
                    },
                ));
            }

            {
                let p = pane_entity.clone();
                let text = msg_text.clone();
                let cid = item_id.clone();
                popover = popover.child(context_menu_item(
                    "bots-ctx-copy-message",
                    "메시지 복사",
                    None,
                    palette,
                    move |_, cx| {
                        let t = text.clone();
                        let id = cid.clone();
                        p.update(cx, |this, cx| {
                            this.context_menu = None;
                            this.copy_text_with_feedback(id, t, cx);
                        });
                    },
                ));
            }

            {
                let p = pane_entity.clone();
                popover = popover.child(context_menu_item(
                    "bots-ctx-copy-context",
                    "대화 맥락 복사",
                    None,
                    palette,
                    move |_, cx| {
                        p.update(cx, |this, cx| {
                            let transcript = this.format_transcript();
                            this.context_menu = None;
                            if !transcript.is_empty() {
                                cx.write_to_clipboard(ClipboardItem::new_string(transcript));
                            }
                            cx.notify();
                        });
                    },
                ));
            }

            popover = popover
                .child(context_menu_divider(palette))
                .child(context_menu_section_label("대화 · 작업", palette));

            {
                let p = pane_entity.clone();
                popover = popover.child(context_menu_item(
                    "bots-ctx-find",
                    "대화에서 찾기",
                    Some(crate::theme::SHORTCUT_FIND_HINT),
                    palette,
                    move |window, cx| {
                        p.update(cx, |this, cx| {
                            this.open_search(window, cx);
                        });
                    },
                ));
            }

            {
                let p = pane_entity.clone();
                let text = msg_text.clone();
                popover = popover.child(context_menu_item(
                    "bots-ctx-followup",
                    "이 내용으로 이어 묻기",
                    None,
                    palette,
                    move |window, cx| {
                        let t = text.clone();
                        p.update(cx, |this, cx| {
                            this.insert_followup_quote(&t, window, cx);
                        });
                    },
                ));
            }

            if !other_bots.is_empty() {
                popover = popover.child(context_menu_section_label("다른 봇에게 넘기기", palette));
                for (b_ix, (target_id, target_title)) in other_bots.into_iter().enumerate() {
                    let p = pane_entity.clone();
                    let text = msg_text.clone();
                    let src_title = source_bot_title.clone();
                    let label = format!("↳ {target_title}");
                    popover = popover.child(context_menu_item(
                        ("bots-ctx-handoff", b_ix),
                        label,
                        None,
                        palette,
                        move |window, cx| {
                            let tid = target_id.clone();
                            let t = text.clone();
                            let src = src_title.clone();
                            p.update(cx, |this, cx| {
                                this.handoff_to_bot(tid, &src, &t, window, cx);
                            });
                        },
                    ));
                }
            }

            {
                let p = pane_entity.clone();
                popover = popover.child(context_menu_item(
                    "bots-ctx-new-task",
                    "새 작업으로 맡기기",
                    None,
                    palette,
                    move |_, cx| {
                        p.update(cx, |this, cx| {
                            this.context_menu = None;
                            (this.callbacks.on_open_new_session)();
                            cx.notify();
                        });
                    },
                ));
            }

            popover = popover
                .child(context_menu_divider(palette))
                .child(context_menu_section_label("보기 · 유틸리티", palette));

            {
                let p = pane_entity.clone();
                let label = if inspector_open {
                    "봇 설정 닫기"
                } else {
                    "봇 설정 열기"
                };
                popover = popover.child(context_menu_item(
                    "bots-ctx-toggle-inspector",
                    label,
                    None,
                    palette,
                    move |_, cx| {
                        p.update(cx, |this, cx| {
                            this.context_menu = None;
                            this.inspector_open = !this.inspector_open;
                            cx.notify();
                        });
                    },
                ));
            }

            {
                let p = pane_entity.clone();
                let copy_id = item_id.clone();
                popover = popover.child(context_menu_item(
                    "bots-ctx-copy-id",
                    "대화 ID 복사",
                    None,
                    palette,
                    move |_, cx| {
                        let id = copy_id.clone();
                        p.update(cx, |this, cx| {
                            this.context_menu = None;
                            cx.write_to_clipboard(ClipboardItem::new_string(id));
                            cx.notify();
                        });
                    },
                ));
            }

            root = root.child(
                deferred(
                    anchored()
                        .position(menu.position)
                        .snap_to_window_with_margin(px(space::S2U))
                        .child(popover),
                )
                .with_priority(1),
            );
        }

        if self.model_picker_open
            && (!self.picker_providers.is_empty() || self.on_connect_provider.is_some())
            && let Some(bounds) = self
                .model_picker_trigger_bounds
                .lock()
                .ok()
                .and_then(|g| *g)
        {
            let target_bot_id = if let Some((room, _)) = self.active_room_and_messages_ref() {
                self.room_model_picker_bot_id(room)
            } else {
                active_bot.as_ref().map(|b| b.bot_id.clone())
            };
            if let Some(bot_id) = target_bot_id {
                let popover = self.build_model_picker_popover(&bot_id, palette, cx);
                root = root.child(render_model_picker_anchored_overlay(bounds, popover));
            }
        }

        if self.room_reply_picker_open
            && let Some((room, _)) = self.active_room_and_messages_ref()
            && let Some(bounds) = self
                .room_reply_picker_trigger_bounds
                .lock()
                .ok()
                .and_then(|g| *g)
        {
            let popover = self.build_room_reply_picker_popover(room, palette, cx);
            root = root.child(
                deferred(
                    anchored()
                        .anchor(Corner::BottomLeft)
                        .position(gpui::point(bounds.left(), bounds.top() - px(space::S1_5U)))
                        .snap_to_window_with_margin(px(space::S2U))
                        .child(popover),
                )
                .with_priority(2),
            );
        }

        if let Some((replace_range, filtered, active_ix)) = self.active_mention_popup() {
            let refs: Vec<&BotMentionCandidate> = filtered.iter().collect();
            let pane_for_hover = cx.entity().clone();
            let pane_for_pick = cx.entity().clone();
            root = root.child(render_bot_mention_popup(
                "bots-mention-popup",
                &refs,
                active_ix,
                self.composer_bounds,
                palette,
                Arc::new(move |ix, app| {
                    pane_for_hover.update(app, |this, cx| {
                        if this.mention_active_index != ix {
                            this.mention_active_index = ix;
                            cx.notify();
                        }
                    });
                }),
                Arc::new(move |picked, window, app| {
                    let range = replace_range.clone();
                    pane_for_pick.update(app, |this, cx| {
                        this.apply_mention_pick(range, picked.mention_name(), cx);
                        this.focus_handle.focus(window);
                    });
                }),
            ));
        } else if let Some((replace_range, filtered, active_ix)) = self.active_slash_skill_popup() {
            let refs: Vec<&BotSkillItem> = filtered.iter().collect();
            let pane_for_hover = cx.entity().clone();
            let pane_for_pick = cx.entity().clone();
            root = root.child(crate::bot_genui_skills_view::render_bot_slash_skill_popup(
                "bots-slash-skill-popup",
                &refs,
                active_ix,
                self.composer_bounds,
                palette,
                Arc::new(move |ix, app| {
                    pane_for_hover.update(app, |this, cx| {
                        if this.slash_skill_active_index != ix {
                            this.slash_skill_active_index = ix;
                            cx.notify();
                        }
                    });
                }),
                Arc::new(move |picked, window, app| {
                    let range = replace_range.clone();
                    pane_for_pick.update(app, |this, cx| {
                        this.apply_slash_skill_pick(range, &picked.skill_id, cx);
                        this.focus_handle.focus(window);
                    });
                }),
            ));
        }

        root
    }
}

#[cfg(test)]
fn merge_chat_snapshot(
    messages: &mut Vec<BotChatMessageView>,
    live_messages: impl Iterator<Item = BotChatMessageView>,
) {
    for live in live_messages {
        if let Some(persisted) = messages
            .iter_mut()
            .find(|message| message.message_id == live.message_id)
        {
            if should_replace_bot_view_message(persisted, &live) {
                let prev = persisted.clone();
                let mut next = live;
                next.local_stream_active = if is_final_bot_view_message(&next) {
                    false
                } else {
                    prev.local_stream_active || next.local_stream_active
                };
                merge_authoritative_bot_view_metadata(&mut next, &prev);
                *persisted = next;
            } else {
                merge_authoritative_bot_view_metadata(persisted, &live);
            }
        } else {
            messages.push(live);
        }
    }
}

struct BotCenterData<'a> {
    runs: &'a [BotRunItemView],
    messages: &'a [BotChatMessageView],
    genui_blocks: &'a [GenUiBlock],
}

impl BotsPane {
    #[allow(clippy::too_many_arguments)]
    fn render_center_column(
        &self,
        active_bot: Option<&BotListItemView>,
        data: BotCenterData<'_>,
        is_focused: bool,
        composer_caret_visible: bool,
        search_focused: bool,
        search_caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let runs = data.runs;
        let messages = data.messages;
        let genui_blocks = data.genui_blocks;
        let Some(bot) = active_bot else {
            let on_open_web = self.callbacks.on_open_web_bots.clone();
            let on_refresh = self.callbacks.on_refresh.clone();
            let outdated_count = outdated_template_bots(&self.bots).len();
            let upgrading_templates = !self.upgrading_template_bot_ids.is_empty();
            return div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(space::S2U))
                .px(px(space::S6U))
                .bg(rgb(palette.bg))
                .child(
                    div()
                        .text_size(px(type_scale::BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child("대화할 봇을 선택하세요"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg4))
                        .child("좌측 사이드바의 봇 목록에서 봇을 누르면 바로 대화가 열립니다."),
                )
                .child(
                    div()
                        .mt(px(space::S2U))
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .id("bots-empty-refresh-btn")
                                .px(px(space::S2_5U))
                                .py(px(space::legacy::PX5))
                                .rounded(px(radius::legacy::R8))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .on_click(move |_, _, _| on_refresh())
                                .child("새로고침"),
                        )
                        .child(
                            div()
                                .id("bots-empty-open-web-btn")
                                .px(px(space::S2_5U))
                                .py(px(space::legacy::PX5))
                                .rounded(px(radius::legacy::R8))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(move |_, _, _| on_open_web())
                                .child("새 봇 추가"),
                        )
                        .when(outdated_count > 0, |row| {
                            row.child(
                                div()
                                    .id("bots-empty-upgrade-template-instructions-btn")
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX5))
                                    .rounded(px(radius::legacy::R8))
                                    .bg(palette.tint_bg(palette.ember))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(palette.tint_border(palette.ember))
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.ember))
                                    .whitespace_nowrap()
                                    .when(!upgrading_templates, |btn| {
                                        btn.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.trigger_upgrade_outdated_template_bots(cx);
                                            },
                                        ))
                                    })
                                    .child(if upgrading_templates {
                                        "지침 최신화 중…".to_string()
                                    } else {
                                        format!("기존 봇 지침 최신화 ({outdated_count})")
                                    }),
                            )
                        }),
                );
        };

        let pack_copy = resolve_builtin_pack_copy(bot);
        let liveness = self.bot_liveness(bot);
        let history_len = runs.len() + messages.len();
        let mut col = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(palette.bg))
            .overflow_hidden()
            .child(self.render_bot_hero_header(bot, runs, liveness, palette, cx));

        if let Some(session) = self.active_computer_session(&bot.bot_id).cloned()
            && let Some(model) = build_computer_control_banner(&session)
        {
            col = col.child(self.render_computer_control_banner(&bot.bot_id, &model, palette, cx));
        }

        if liveness.calm_notice_ko().is_some() {
            col = col.child(self.render_liveness_banner(bot, liveness, palette, cx));
        }

        if shows_safety_banner(bot) {
            col = col.child(self.render_safety_banner(palette, cx));
        }

        col.child(self.render_runs_section(
            bot,
            runs,
            messages,
            genui_blocks,
            search_focused,
            search_caret_visible,
            palette,
            cx,
        ))
        .child(self.render_composer_section(
            bot,
            history_len,
            pack_copy,
            is_focused,
            composer_caret_visible,
            palette,
            cx,
        ))
    }

    fn render_bot_hero_header(
        &self,
        bot: &BotListItemView,
        runs: &[BotRunItemView],
        liveness: SessionLiveness,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let display_title = display_bot_title(bot).to_string();
        let pending_approvals = self.approval_cards_for_bot(&bot.bot_id);
        let badge_spec = roster_status_badge(bot, runs, pending_approvals);
        let status_text = match liveness {
            SessionLiveness::QuietProbing
            | SessionLiveness::Stalled
            | SessionLiveness::NeedsYou => liveness.label_ko(),
            SessionLiveness::Active | SessionLiveness::Idle | SessionLiveness::Stopped => {
                badge_spec.label
            }
        };
        let subtitle = format!("{} · {}", bot_role_subtitle(bot), status_text);
        let paused = is_bot_paused(bot);
        let next_state = if paused { "active" } else { "paused" }.to_string();
        let toggle_label = if paused {
            "다시 켜기"
        } else {
            "이 봇 멈추기"
        };
        let bot_id = bot.bot_id.clone();
        let on_toggle_state = self.callbacks.on_toggle_state.clone();
        let busy = self.busy;
        let inspector_open = self.inspector_open;
        let state_tone = badge_spec.tone;

        let bot_id_for_avatar = bot_id.clone();
        let avatar_picker_trigger = div()
            .id("bots-edit-avatar-btn")
            .relative()
            .flex_shrink_0()
            .rounded_full()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_bot_avatar_picker(bot_id_for_avatar.clone(), cx);
            }))
            .child(render_bot_avatar(
                bot, state_tone, 36.0, palette.s1, palette,
            ))
            .child(
                div()
                    .absolute()
                    .left(px(-space::legacy::PX3))
                    .bottom(px(-space::legacy::PX3))
                    .size(px(space::legacy::PX15))
                    .rounded_full()
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_svg(
                        IconName::Pencil,
                        8.5,
                        Hsla::from(rgb(palette.fg2)),
                    )),
            );

        let identity = div()
            .flex()
            .items_center()
            .gap(px(space::S3U))
            .min_w(px(dim::legacy::D180))
            .max_w_full()
            .flex_grow()
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock()
                        && let Some(b) = children.get(1).copied()
                    {
                        map.insert("bots-hero-text", b);
                    }
                })
            })
            .child(avatar_picker_trigger)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .min_w(px(space::legacy::PX60))
                                    .max_w_full()
                                    .truncate()
                                    .text_size(px(type_scale::legacy::T15))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(display_title),
                            )
                            .when(bot.is_primary, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(space::legacy::PX7))
                                        .py(px(space::legacy::PX1))
                                        .rounded_full()
                                        .bg(palette.tint_bg(palette.ember))
                                        .border_1()
                                        .border_color(palette.tint_border(palette.ember))
                                        .text_size(px(type_scale::XS3))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.ember))
                                        .whitespace_nowrap()
                                        .child("기본"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg3))
                            .child(subtitle),
                    ),
            );

        let approval_mode =
            BotApprovalMode::from_bot(bot.approval_mode.as_deref(), bot.autonomy_level);
        let on_toggle_estop = self.callbacks.on_toggle_estop.clone();
        let estop_active = self.estop_active;
        let next_estop = !estop_active;

        let subagent_badge = self
            .subagent_configs_by_bot
            .get(&bot.bot_id)
            .and_then(format_bot_subagent_badge);
        let subagent_bot_id = bot.bot_id.clone();
        let outdated_template_count = outdated_template_bots(&self.bots).len();
        let upgrading_templates = !self.upgrading_template_bot_ids.is_empty();

        let actions_bar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .min_w_0()
            .max_w_full()
            .gap(px(space::S2U))
            .flex_shrink_0()
            .when(outdated_template_count > 0, |bar| {
                bar.child(
                    div()
                        .id("bots-upgrade-template-instructions-btn")
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::legacy::R8))
                        .bg(palette.tint_bg(palette.ember))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(palette.tint_border(palette.ember))
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if busy || upgrading_templates {
                            rgb(palette.fg4)
                        } else {
                            rgb(palette.ember)
                        })
                        .whitespace_nowrap()
                        .when(!busy && !upgrading_templates, |btn| {
                            btn.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_upgrade_outdated_template_bots(cx);
                            }))
                        })
                        .child(if upgrading_templates {
                            "지침 최신화 중…".to_string()
                        } else {
                            format!("기존 봇 지침 최신화 ({outdated_template_count})")
                        }),
                )
            })
            .when_some(subagent_badge, |bar, (label, tone)| {
                let bid = subagent_bot_id.clone();
                bar.child(
                    div()
                        .id("bots-hero-subagent-badge")
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_subagent_config_inspector(&bid, cx);
                        }))
                        .child(status_pill(palette, "◈", label, tone)),
                )
            })
            .child(status_pill(
                palette,
                "◈",
                approval_mode.label(),
                approval_mode.tone(),
            ))
            .child(
                div()
                    .id("bots-toggle-state-btn")
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::legacy::R8))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if busy {
                        rgb(palette.fg4)
                    } else {
                        rgb(palette.fg)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        if !busy {
                            on_toggle_state(bot_id.clone(), next_state.clone());
                        }
                    })
                    .child(toggle_label),
            )
            .when(estop_active, |d| {
                let toggle_estop = on_toggle_estop.clone();
                d.child(
                    div()
                        .id("bots-estop-btn")
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX5))
                        .rounded_full()
                        .bg(rgb(palette.failed))
                        .border_1()
                        .border_color(rgb(palette.failed))
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.bg))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(move |_, _, _| {
                            toggle_estop(next_estop);
                        })
                        .child("⊘ 전체 정지 해제"),
                )
            })
            .child(
                div()
                    .id("bots-inspector-toggle-btn")
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::legacy::R8))
                    .bg(if inspector_open {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inspector_open = !this.inspector_open;
                        cx.notify();
                    }))
                    .child(if inspector_open {
                        "설정 닫기"
                    } else {
                        "설정"
                    }),
            );

        div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .px(px(space::S6U))
            .py(px(space::S3U))
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("bots-hero-identity", b);
                        }
                        if let Some(b) = children.get(1).copied() {
                            map.insert("bots-hero-actions", b);
                        }
                    }
                })
            })
            .child(identity)
            .child(actions_bar)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_runs_section(
        &self,
        bot: &BotListItemView,
        runs: &[BotRunItemView],
        messages: &[BotChatMessageView],
        genui_blocks: &[GenUiBlock],
        search_focused: bool,
        search_caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let count = runs.len();
        let msg_count = messages.len();
        let visible_genui = visible_genui_blocks(genui_blocks);
        let selected_run_id = self.selected_run_id.as_deref();
        let bot_title = display_bot_title(bot);

        let total_entries = if msg_count > 0 { msg_count } else { count };
        let count_text = if visible_genui.is_empty() {
            format!("{total_entries}건")
        } else {
            format!("UI {}개 · 대화 {total_entries}건", visible_genui.len())
        };

        let header = div()
            .flex_shrink_0()
            .w_full()
            .px(px(space::S6U))
            .pt(px(space::S3U))
            .pb(px(space::S1_5U))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child("대화"),
                    )
                    .child(
                        div()
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg4))
                            .child(count_text),
                    ),
            );

        let search_query = if self.search_open {
            self.search_composer.text().trim().to_string()
        } else {
            String::new()
        };
        let is_filtering = self.search_open && !search_query.is_empty();
        let filtered_message_indices: Option<Vec<usize>> = if msg_count > 0 && is_filtering {
            Some(
                messages
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| {
                        if m.role.trim().eq_ignore_ascii_case("user") {
                            matches_chat_search(&search_query, &m.content)
                        } else {
                            let cleaned = clean_bot_response(&m.content);
                            matches_chat_search(&search_query, &cleaned)
                        }
                    })
                    .map(|(ix, _)| ix)
                    .collect(),
            )
        } else {
            None
        };
        let filtered_runs: Vec<(usize, &BotRunItemView)> = if msg_count == 0 {
            runs.iter()
                .enumerate()
                .filter(|(_, r)| {
                    if !is_filtering {
                        return true;
                    }
                    let clean_summary = r
                        .summary
                        .as_deref()
                        .map(humanize_bot_summary)
                        .unwrap_or_default();
                    matches_chat_search(&search_query, &r.prompt)
                        || matches_chat_search(&search_query, &clean_summary)
                })
                .collect()
        } else {
            Vec::new()
        };
        let match_count = if msg_count > 0 {
            filtered_message_indices
                .as_ref()
                .map_or(msg_count, Vec::len)
        } else {
            filtered_runs.len()
        };

        let pane_entity = cx.entity().clone();
        let paging = self
            .bot_paging_by_bot
            .get(&bot.bot_id)
            .cloned()
            .unwrap_or_default();
        let has_load_older = paging.has_more || paging.loading_older;
        let has_browser_cards = self.browser_state_by_bot.get(&bot.bot_id).is_some_and(|s| {
            !s.steps.is_empty() || s.latest_screenshot.is_some() || s.active_wall.is_some()
        });
        let has_preamble_cards = !visible_genui.is_empty() || has_browser_cards;

        let feed: AnyElement = if msg_count > 0 {
            let preamble_count = usize::from(has_load_older) + usize::from(has_preamble_cards);
            let body_count = match_count;
            let tail_row_ix = preamble_count + body_count;
            let total_rows = tail_row_ix + 1;
            sync_virtual_list_structure(
                &self.bot_list_state,
                &self.bot_list_preamble_count,
                preamble_count,
                total_rows,
            );

            let bot_id_for_list = bot.bot_id.clone();
            let bot_id_for_wheel = bot.bot_id.clone();
            let filtered_indices_arc = filtered_message_indices.map(Arc::new);
            let pane_for_list = pane_entity.clone();
            let pane_for_anchor = pane_entity.clone();
            div()
                .on_children_prepainted(move |_, _, cx| {
                    let adjust = {
                        let pane = pane_for_anchor.read(cx);
                        let pending = pane.bot_pending_anchor.borrow_mut().take();
                        pending.and_then(|(target_ix, desired_y)| {
                            let bounds = pane.bot_list_state.bounds_for_item(target_ix)?;
                            let viewport_top = pane.bot_list_state.viewport_bounds().origin.y;
                            let actual_y = bounds.origin.y - viewport_top;
                            let delta = actual_y - desired_y;
                            if delta.abs() > px(space::legacy::PX0_5) {
                                pane.bot_list_state.scroll_by(delta);
                                Some(())
                            } else {
                                None
                            }
                        })
                    };
                    if adjust.is_some() {
                        let pane_refresh = pane_for_anchor.clone();
                        cx.defer(move |cx| {
                            pane_refresh.update(cx, |_, cx| cx.notify());
                        });
                    }
                })
                .id("bots-runs-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .on_scroll_wheel(cx.listener(move |this, event: &ScrollWheelEvent, _, cx| {
                    let delta_y = event.delta.pixel_delta(px(space::S6U)).y;
                    if delta_y > px(0.0) && this.bot_list_state.logical_scroll_top().item_ix <= 2 {
                        this.request_load_older_bot_messages(&bot_id_for_wheel, cx);
                    }
                }))
                .child(
                    list(self.bot_list_state.clone(), move |row_ix, _window, cx| {
                        let pane = pane_for_list.read(cx);
                        let row_palette = ThemePalette::for_mode(pane.theme_mode);
                        if has_load_older && row_ix == 0 {
                            let loading = pane
                                .bot_paging_by_bot
                                .get(&bot_id_for_list)
                                .is_some_and(|p| p.loading_older);
                            let pane_click = pane_for_list.clone();
                            let bid_click = bot_id_for_list.clone();
                            return centered_bots_feed_row(
                                render_load_older_messages_row(
                                    "bots-load-older-btn",
                                    loading,
                                    row_palette,
                                    move |cx| {
                                        let bid = bid_click.clone();
                                        pane_click.update(cx, |this, cx| {
                                            this.request_load_older_bot_messages(&bid, cx);
                                        });
                                    },
                                )
                                .into_any_element(),
                            )
                            .pt(px(space::S3U))
                            .pb(px(space::S1_5U))
                            .into_any_element();
                        }
                        if has_preamble_cards && row_ix == usize::from(has_load_older) {
                            if let Some(active_bot) =
                                pane.bots.iter().find(|b| b.bot_id == bot_id_for_list)
                            {
                                return centered_bots_feed_row(
                                    pane.render_bot_preamble_section(
                                        active_bot,
                                        row_palette,
                                        pane_for_list.clone(),
                                    )
                                    .into_any_element(),
                                )
                                .py(px(space::S1_5U))
                                .into_any_element();
                            }
                            return div().into_any_element();
                        }
                        if row_ix >= preamble_count && row_ix < tail_row_ix {
                            let slot = row_ix - preamble_count;
                            let msg_ix = match filtered_indices_arc.as_ref() {
                                Some(indices) => match indices.get(slot).copied() {
                                    Some(ix) => ix,
                                    None => return div().into_any_element(),
                                },
                                None => slot,
                            };
                            if let Some(active_bot) =
                                pane.bots.iter().find(|b| b.bot_id == bot_id_for_list)
                                && let Some(all_msgs) = pane.messages_by_bot.get(&bot_id_for_list)
                                && let Some(msg) = all_msgs.get(msg_ix)
                            {
                                let active_runs = pane
                                    .runs_by_bot
                                    .get(&bot_id_for_list)
                                    .map(Vec::as_slice)
                                    .unwrap_or(&[]);
                                let liveness = pane.bot_liveness(active_bot);
                                let working_active = pane
                                    .build_working_card_for_bot(
                                        active_bot,
                                        active_runs,
                                        all_msgs,
                                        liveness,
                                        row_palette,
                                    )
                                    .is_some_and(|card| card.visual_state.is_active_turn());
                                let streaming_msg_id = pane
                                    .working_turns_by_bot
                                    .get(&bot_id_for_list)
                                    .and_then(|t| t.streaming_message_id.as_deref())
                                    .filter(|_| working_active);
                                if streaming_msg_id == Some(msg.message_id.as_str()) {
                                    return div().into_any_element();
                                }
                                let has_later_user_message =
                                    all_msgs.get(msg_ix + 1..).is_some_and(|rest| {
                                        rest.iter().any(|later| {
                                            later.role.trim().eq_ignore_ascii_case("user")
                                        })
                                    });
                                let can_submit_a2ui = !pane.is_input_disabled();
                                let title = display_bot_title(active_bot);
                                let is_last_body_slot = slot + 1 == body_count;
                                let bubble = render_chat_message_bubble(
                                    msg_ix,
                                    active_bot,
                                    title,
                                    msg,
                                    has_later_user_message,
                                    can_submit_a2ui,
                                    row_palette,
                                    &pane.registry,
                                    pane.text_selection.clone(),
                                    pane.focus_handle.clone(),
                                    &pane.mention_candidates,
                                    &pane.expanded_bot_calls,
                                    &pane.submitted_inline_a2ui_labels,
                                    &pane.inline_a2ui_toggle_overrides,
                                    &pane.inline_a2ui_tx,
                                    &pane.callbacks.on_open_image_preview,
                                    &pane.callbacks.on_open_loopback_url,
                                    pane.workspace_root.as_deref(),
                                    &pane.streaming_md_cache,
                                    pane.layout_probe.as_ref(),
                                    pane.genui_layout_probe.clone(),
                                    &pane.tool_output_blobs,
                                    pane_for_list.clone(),
                                );
                                let row_content = div()
                                    .w_full()
                                    .when_some(
                                        is_last_body_slot
                                            .then(|| pane.layout_probe.clone())
                                            .flatten(),
                                        |el, probe| {
                                            el.on_children_prepainted(move |children, _, _| {
                                                if let Ok(mut map) = probe.lock()
                                                    && let Some(b) = children.first().copied()
                                                {
                                                    map.insert("bots-stream-msg-card", b);
                                                }
                                            })
                                        },
                                    )
                                    .child(bubble);
                                return centered_bots_feed_row(row_content.into_any_element())
                                    .py(px(space::S1_5U))
                                    .into_any_element();
                            }
                            return div().into_any_element();
                        }
                        if let Some(active_bot) =
                            pane.bots.iter().find(|b| b.bot_id == bot_id_for_list)
                        {
                            let all_msgs = pane
                                .messages_by_bot
                                .get(&bot_id_for_list)
                                .map(Vec::as_slice)
                                .unwrap_or(&[]);
                            let active_runs = pane
                                .runs_by_bot
                                .get(&bot_id_for_list)
                                .map(Vec::as_slice)
                                .unwrap_or(&[]);
                            return centered_bots_feed_row(
                                pane.render_bot_tail_section(
                                    active_bot,
                                    active_runs,
                                    all_msgs,
                                    is_filtering && match_count == 0,
                                    row_palette,
                                    pane_for_list.clone(),
                                )
                                .into_any_element(),
                            )
                            .pt(px(space::S1_5U))
                            .pb(px(spacing::CHAT_TAIL_BREATHING_PX))
                            .into_any_element();
                        }
                        div().into_any_element()
                    })
                    .size_full(),
                )
                .into_any_element()
        } else {
            let mut feed_inner = div()
                .w_full()
                .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(space::S3U));
            if has_preamble_cards {
                feed_inner = feed_inner.child(self.render_bot_preamble_section(
                    bot,
                    palette,
                    pane_entity.clone(),
                ));
            }
            if total_entries == 0 && visible_genui.is_empty() {
                let bot_approval_cards = self.approval_cards_for_bot(&bot.bot_id);
                let state_tone = roster_status_badge(bot, runs, bot_approval_cards).tone;
                feed_inner = feed_inner.child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .mt(px(space::S3U))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(space::S2_5U))
                        .px(px(space::S6U))
                        .py(px(space::legacy::PX28))
                        .rounded(px(radius::XL))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .shadow(palette.lift_1())
                        .text_center()
                        .child(render_bot_avatar(bot, state_tone, 44.0, palette.s1, palette))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T13_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(format!("{bot_title}과 바로 대화할 수 있습니다")),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child(
                                    "프로젝트 범위를 따로 고르지 않아도 필요한 저장소를 확인하고 바로 답합니다.",
                                ),
                        ),
                );
            } else if !is_filtering || match_count > 0 {
                for (ix, run) in filtered_runs {
                    let is_selected = selected_run_id == Some(run.run_id.as_str());
                    let copied = self.copied_item_id.as_deref() == Some(run.run_id.as_str());
                    feed_inner = feed_inner.child(render_run_card(
                        ix,
                        bot,
                        bot_title,
                        run,
                        is_selected,
                        copied,
                        palette,
                        self.text_selection.clone(),
                        self.focus_handle.clone(),
                        &self.callbacks.on_open_image_preview,
                        &self.callbacks.on_open_loopback_url,
                        pane_entity.clone(),
                    ));
                }
            }
            feed_inner = feed_inner.child(self.render_bot_tail_section(
                bot,
                runs,
                messages,
                is_filtering && match_count == 0,
                palette,
                pane_entity.clone(),
            ));
            crate::ui_components::render_centered_block_scroll_viewport(
                "bots-runs-scroll",
                &self.runs_scroll,
                24.0,
                spacing::CHAT_TAIL_BREATHING_PX,
                spacing::CHAT_TAIL_BREATHING_PX,
                feed_inner,
            )
            .into_any_element()
        };

        let mut section = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header);

        if self.search_open {
            let raw_query = self.search_composer.text().to_string();
            let has_query = !raw_query.trim().is_empty();
            let match_label = if has_query {
                format!("{match_count}건 일치")
            } else {
                format!("전체 {total_entries}건")
            };
            section = section.child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .px(px(space::S6U))
                    .pb(px(space::S2U))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("bots-search-bar")
                            .w_full()
                            .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                            .px(px(space::S2_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(palette.field_border(self.search_focused))
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.search_focused = true;
                                    CursorBlink::touch(this, |v| &mut v.search_cursor_blink, cx);
                                    this.focus_handle.focus(window);
                                    cx.notify();
                                }),
                            )
                            .child(icon_svg(
                                IconName::Search,
                                13.0,
                                Hsla::from(rgb(palette.fg3)),
                            ))
                            .child(div().flex_1().min_w_0().overflow_hidden().child(
                                BotsSearchInputHook {
                                    pane: cx.entity().clone(),
                                    palette,
                                    text: raw_query,
                                    selected: self.search_composer.selected_range(),
                                    marked: self.search_composer.marked_range(),
                                    focused: search_focused,
                                    caret_visible: search_caret_visible,
                                },
                            ))
                            .child(
                                div()
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .text_color(rgb(palette.fg4))
                                    .whitespace_nowrap()
                                    .child(match_label),
                            )
                            .when(has_query, |d| {
                                d.child(
                                    div()
                                        .id("bots-search-clear")
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s1))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .text_size(px(type_scale::legacy::T10_5))
                                        .text_color(rgb(palette.fg3))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.search_composer.clear();
                                            CursorBlink::touch(
                                                this,
                                                |v| &mut v.search_cursor_blink,
                                                cx,
                                            );
                                            cx.notify();
                                        }))
                                        .child("지우기"),
                                )
                            })
                            .child(
                                div()
                                    .id("bots-search-close")
                                    .size(px(component_size::ICON_LG))
                                    .rounded(px(radius::SM))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_search(cx);
                                    }))
                                    .child(icon_svg(
                                        IconName::Close,
                                        11.0,
                                        Hsla::from(rgb(palette.fg3)),
                                    )),
                            ),
                    ),
            );
        }

        section.child(feed)
    }

    fn render_bot_qa_card(
        &self,
        id: (&'static str, usize),
        req: &QaRequest,
        gate_blocked: bool,
        room_hops: Option<(u32, u32)>,
        palette: &'static ThemePalette,
    ) -> gpui::Stateful<gpui::Div> {
        let verdict = compute_qa_overall_verdict(&req.required_platforms, &req.attempts);
        let verdict_badge = match verdict {
            OverallQaVerdict::Pass => status_pill(palette, "✓", verdict.label(), StatusTone::Done),
            OverallQaVerdict::Fail => {
                status_pill(palette, "✕", verdict.label(), StatusTone::Failed)
            }
            OverallQaVerdict::Blocked => {
                status_pill(palette, "⚠", verdict.label(), StatusTone::Refusal)
            }
            OverallQaVerdict::Unknown => dashed_unfilled_pill(palette, "?", verdict.label()),
            OverallQaVerdict::Queued => {
                status_pill(palette, "◐", verdict.label(), StatusTone::Running)
            }
        };

        let (_, chip_bg, chip_border) = palette.badge_colors(StatusTone::Needs);
        let (done_fg, done_bg, done_border) = palette.badge_colors(StatusTone::Done);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let (action_bg, action_fg) = primary_action_style(palette, !gate_blocked);

        let short_sha = crate::ui_components::truncate_utf8_chars(&req.commit_sha, 8);
        let mut header_badges = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX5))
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3))
                    .rounded(px(radius::PILL))
                    .bg(chip_bg)
                    .border_1()
                    .border_color(chip_border)
                    .child(icon_svg(IconName::Shield, 11.0, rgb(palette.ember).into()))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child("AgentFlow가 만든 카드"),
                    ),
            );

        if req.participants.len() > 1 {
            let group_label = format_qa_card_group_badge(req.participants.len(), room_hops);
            header_badges =
                header_badges.child(status_pill(palette, "◎", group_label, StatusTone::Idle));
        }

        if !req.node_online {
            header_badges = header_badges.child(status_pill(
                palette,
                "⊘",
                "QA 노드 오프라인",
                StatusTone::Refusal,
            ));
        }

        let mut card = amber_rimmed_card(palette)
            .id(id)
            .flex_shrink_0()
            .w_full()
            .px(px(space::S4U))
            .py(px(space::S3_5U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .flex_wrap()
                    .child(header_badges)
                    .child(verdict_badge),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(format!("모바일 QA · {}", req.suite_id))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(palette.fg3))
                            .child(format!("{} · 커밋 {}", req.af_run, short_sha)),
                    ),
            );

        if let Some(note) = req
            .bot_note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            card = card.child(
                div()
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX7))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child("봇 메모 (판정 입력 아님)"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .child(note.to_string()),
                    ),
            );
        }

        if req.state != QaRequestState::Draft {
            let mut platform_row = div()
                .w_full()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(space::S1_5U));
            for &platform in &req.required_platforms {
                let latest = latest_attempt_for_platform(&req.attempts, platform);
                let pill = match latest {
                    Some(att) if att.state == QaJobState::Reported => {
                        match att.result.as_ref().map(|r| r.status) {
                            Some(QaVerdict::Pass) => status_pill(
                                palette,
                                "✓",
                                format!("{} 통과", platform.display_label()),
                                StatusTone::Done,
                            ),
                            Some(QaVerdict::Fail) => status_pill(
                                palette,
                                "✕",
                                format!("{} 실패", platform.display_label()),
                                StatusTone::Failed,
                            ),
                            Some(QaVerdict::Blocked) => {
                                let label = attempt_reason_code(att)
                                    .map(|c| blocked_reason_info(c).label)
                                    .unwrap_or("판정 못 함");
                                status_pill(
                                    palette,
                                    "⚠",
                                    format!("{} {label}", platform.display_label()),
                                    StatusTone::Refusal,
                                )
                            }
                            Some(QaVerdict::Unknown) | None => dashed_unfilled_pill(
                                palette,
                                "?",
                                format!("{} 실행 미확인", platform.display_label()),
                            ),
                        }
                    }
                    Some(att) if att.state == QaJobState::Cancelled => status_pill(
                        palette,
                        "⊘",
                        format!("{} 취소됨", platform.display_label()),
                        StatusTone::Refusal,
                    ),
                    Some(_) => status_pill(
                        palette,
                        "◐",
                        format!("{} 진행 중", platform.display_label()),
                        StatusTone::Running,
                    ),
                    None => dashed_unfilled_pill(
                        palette,
                        "?",
                        format!("{} 대기", platform.display_label()),
                    ),
                };
                platform_row = platform_row.child(pill);
            }
            card = card.child(platform_row);
        }

        let mut actions_row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(space::S2U));

        let mut buttons = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(space::S1_5U));
        if can_approve_qa_request(QaSessionCapability::Owner, req, self.connected) {
            let on_approve = self.callbacks.on_approve_qa_request.clone();
            let req_id = req.request_id.clone();
            let sha = req.commit_sha.clone();
            buttons = buttons.child(
                div()
                    .id(("bots-qa-approve", id.1))
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(action_bg)
                    .text_color(action_fg)
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        if !gate_blocked {
                            on_approve(req_id.clone(), sha.clone());
                        }
                    })
                    .child("승인하고 실행"),
            );
        }
        if can_discard_qa(QaSessionCapability::Owner, req, self.connected) {
            let on_discard = self.callbacks.on_discard_qa_request.clone();
            let req_id = req.request_id.clone();
            buttons = buttons.child(
                div()
                    .id(("bots-qa-discard", id.1))
                    .px(px(space::legacy::PX11))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_color(danger_fg)
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        if !gate_blocked {
                            on_discard(req_id.clone());
                        }
                    })
                    .child("초안 버리기"),
            );
        }

        let needs_followup = req.state != QaRequestState::Draft
            && matches!(
                verdict,
                OverallQaVerdict::Fail | OverallQaVerdict::Blocked | OverallQaVerdict::Unknown
            );
        if needs_followup {
            let on_open_session = self.callbacks.on_open_new_session.clone();
            buttons = buttons.child(
                div()
                    .id(("bots-qa-coding", id.1))
                    .px(px(space::legacy::PX11))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(done_bg)
                    .border_1()
                    .border_color(done_border)
                    .text_color(done_fg)
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        on_open_session();
                    })
                    .child("코딩 세션 열기"),
            );
            for (plat_ix, &platform) in req.required_platforms.iter().enumerate() {
                let latest = latest_attempt_for_platform(&req.attempts, platform);
                let should_rerun = latest.is_some_and(|att| {
                    att.state == QaJobState::Reported
                        && !matches!(att.result.as_ref().map(|r| r.status), Some(QaVerdict::Pass))
                });
                if should_rerun {
                    let on_rerun = self.callbacks.on_rerun_qa_job.clone();
                    let req_id = req.request_id.clone();
                    let label = format!("{}만 다시 돌리기", platform.display_label());
                    buttons = buttons.child(
                        div()
                            .id(("bots-qa-rerun", id.1 * 10 + plat_ix))
                            .px(px(space::S2_5U))
                            .py(px(space::legacy::PX5_5))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_color(rgb(palette.fg2))
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                if !gate_blocked {
                                    on_rerun(req_id.clone(), platform);
                                }
                            })
                            .child(label),
                    );
                }
            }
        }

        let on_open_qa = self.callbacks.on_open_task_qa.clone();
        let af_run = req.af_run.clone();
        buttons = buttons.child(
            div()
                .id(("bots-qa-open-tab", id.1))
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX5_5))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s1))
                .hover(|s| s.bg(rgb(palette.s2)))
                .border_1()
                .border_color(rgba(palette.line2))
                .text_color(rgb(palette.fg2))
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .on_click(move |_, _, _| {
                    on_open_qa(af_run.clone());
                })
                .child("QA 탭에서 열기"),
        );

        actions_row = actions_row.child(buttons).child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child("통과해도 병합·완료는 승인되지 않습니다"),
        );

        card.child(actions_row)
    }

    pub(crate) fn build_active_room_working_card(
        &self,
        room: &RoomSummary,
        palette: &'static ThemePalette,
    ) -> Option<WorkingRoomData> {
        let now = self.now_ms();
        let speakers = self.room_progress_by_room.get(&room.room_id);
        let has_live_speaker =
            speakers.is_some_and(|map| map.values().any(|speaker| !speaker.finished));
        let room_running = room_state_is_running(&room.state);
        if !has_live_speaker && !room_running {
            return None;
        }

        let member_ids = room.member_bot_ids();
        let mut entries = Vec::new();
        for bot_id in &member_ids {
            let speaker = speakers.and_then(|m| m.get(bot_id));
            let is_turn_owner = room.turn_owner.as_deref() == Some(bot_id.as_str());
            let should_include = speaker.is_some() || is_turn_owner;
            if !should_include {
                continue;
            }
            let bot_view = self.bots.iter().find(|b| &b.bot_id == bot_id);
            let avatar = resolve_bot_avatar(
                bot_view.and_then(|b| b.avatar_seed.as_deref()),
                bot_id,
                palette.agents.len(),
            );
            let base_name = bot_view
                .map(|b| display_bot_title(b).to_string())
                .or_else(|| {
                    speaker
                        .and_then(|s| s.display_name.clone())
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or_else(|| bot_id.clone());
            let badge = speaker
                .and_then(|s| {
                    format_bot_model_badge(
                        &self.registry,
                        s.provider.as_deref(),
                        s.model.as_deref(),
                    )
                })
                .or_else(|| self.bot_model_badge(bot_id));
            let display_name = match badge {
                Some(b) => format!("{base_name} · {b}"),
                None => base_name,
            };

            let (visual_state, stage, elapsed_ms, phase_label, waiting_in_room, note) =
                if let Some(s) = speaker {
                    if s.failed {
                        (
                            WorkingVisualState::Failed,
                            WorkingStage::Waiting,
                            s.last_activity_ms.saturating_sub(s.started_at_ms),
                            Some(s.label.clone()),
                            false,
                            Some(default_failed_note(None)),
                        )
                    } else if s.finished {
                        (
                            WorkingVisualState::Done,
                            WorkingStage::Done,
                            s.last_activity_ms.saturating_sub(s.started_at_ms),
                            Some(s.label.clone()),
                            true,
                            None,
                        )
                    } else {
                        let elapsed = now.saturating_sub(s.started_at_ms);
                        let silent_ms = now.saturating_sub(s.last_activity_ms);
                        let is_late = silent_ms >= WORKING_LATE_THRESHOLD_MS;
                        (
                            if is_late {
                                WorkingVisualState::Late
                            } else {
                                WorkingVisualState::Active
                            },
                            WorkingStage::Writing,
                            elapsed,
                            (!s.label.trim().is_empty()).then(|| s.label.clone()),
                            false,
                            is_late.then(|| default_late_note(silent_ms / 1000)),
                        )
                    }
                } else {
                    (
                        WorkingVisualState::Active,
                        WorkingStage::Thinking,
                        0,
                        Some("응답 순서 진행 중…".to_string()),
                        false,
                        None,
                    )
                };

            entries.push(WorkingRoomEntry {
                card: WorkingCardData {
                    id: format!("room-{}-{}", room.room_id, bot_id),
                    header: WorkingHeaderKind::Bot(WorkingBotIdentity {
                        name: display_name,
                        avatar,
                    }),
                    stage,
                    visual_state,
                    elapsed_ms,
                    phase_label,
                    done_summary: None,
                    steps: Vec::new(),
                    streaming_prose: None,
                    note,
                    details: WorkingDetails::default(),
                    details_expanded: false,
                    waiting_in_room,
                },
                callbacks: WorkingCardCallbacks {
                    on_stop: None,
                    ..WorkingCardCallbacks::default()
                },
            });
        }

        if entries.is_empty() {
            return None;
        }
        Some(WorkingRoomData {
            id: room.room_id.clone(),
            room_name: format!("그룹 대화 · {}", room.name),
            entries,
            on_stop_all: None,
        })
    }

    fn render_bot_preamble_section(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
        pane_entity: Entity<Self>,
    ) -> gpui::Div {
        let mut col = div().w_full().flex().flex_col().gap(px(space::S3U));
        let bot_title = display_bot_title(bot);
        let visible_genui: Vec<&GenUiBlock> = self
            .genui_blocks_by_bot
            .get(&bot.bot_id)
            .map(|blocks| visible_genui_blocks(blocks))
            .unwrap_or_default();
        if !visible_genui.is_empty() {
            let accent_hex = palette.agents[bot_avatar_palette_index(bot, palette.agents.len())];
            let submit_enabled = !self.estop_active && !self.busy && !is_bot_paused(bot);
            let on_submit_form = if submit_enabled {
                let on_submit_genui = self.callbacks.on_submit_genui.clone();
                let bot_id_owned = bot.bot_id.clone();
                Some(
                    Arc::new(move |block_id: String, values: HashMap<String, String>| {
                        on_submit_genui(
                            bot_id_owned.clone(),
                            block_id,
                            genui_form_values_to_json(values),
                        );
                    }) as crate::genui_view::GenUiFormSubmitHandler,
                )
            } else {
                None
            };
            let on_submit_typed = if submit_enabled {
                let on_submit_genui = self.callbacks.on_submit_genui.clone();
                let bot_id_owned = bot.bot_id.clone();
                Some(
                    Arc::new(move |block_id: String, values: serde_json::Value| {
                        on_submit_genui(bot_id_owned.clone(), block_id, values);
                    }) as crate::genui_view::GenUiTypedSubmitHandler,
                )
            } else {
                None
            };
            let genui_callbacks = GenUiCallbacks {
                on_submit_form,
                on_select_choice: None,
                on_toggle: None,
            };
            let mut genui_ctx = GenUiRenderContext::new(bot_title, palette, &genui_callbacks);
            genui_ctx.scope_key = Some(&bot.bot_id);
            genui_ctx.on_submit_typed = on_submit_typed;
            genui_ctx.accent_hex = accent_hex;
            genui_ctx.provenance = BlockProvenance::HostStored;
            genui_ctx.layout_probe = self.genui_layout_probe.clone();

            for block in &visible_genui {
                let block_el = render_genui_block(block, &genui_ctx);
                col = col.child(div().w_full().flex_shrink_0().child(block_el));
            }
        }
        if let Some(browser_state) = self.browser_state_by_bot.get(&bot.bot_id) {
            if !browser_state.steps.is_empty() || browser_state.latest_screenshot.is_some() {
                col = col.child(render_browser_activity_card(browser_state, palette));
            }
            if let Some(wall) = &browser_state.active_wall {
                col = col.child(self.render_browser_wall_card(
                    &bot.bot_id,
                    wall,
                    palette,
                    pane_entity,
                ));
            }
        }
        col
    }

    fn render_bot_tail_section(
        &self,
        bot: &BotListItemView,
        runs: &[BotRunItemView],
        messages: &[BotChatMessageView],
        show_no_search_match: bool,
        palette: &'static ThemePalette,
        pane_entity: Entity<Self>,
    ) -> gpui::Div {
        let mut col = div().w_full().flex().flex_col().gap(px(space::S3U));
        if show_no_search_match {
            col = col.child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .px(px(space::S5U))
                    .py(px(space::S6U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_center()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child("일치하는 대화가 없습니다. 다른 검색어를 입력하거나 Esc로 닫아 보세요."),
            );
        }

        let bot_approval_cards = self.approval_cards_for_bot(&bot.bot_id);
        let inline_confirm_cards =
            filter_inline_confirm_cards(bot_approval_cards, &self.dismissed_confirm_card_ids);
        let bot_liveness = self.bot_liveness(bot);
        let working_card =
            self.build_working_card_for_bot(bot, runs, messages, bot_liveness, palette);

        if let Some(room_data) = self.build_concurrent_working_room(
            bot,
            "동시 응답 중인 봇",
            palette,
            pane_entity.clone(),
        ) {
            col = col.child(render_working_room(&room_data, palette));
        } else if let Some(card_data) = working_card {
            let callbacks =
                Self::build_bot_working_card_callbacks(&bot.bot_id, pane_entity.clone());
            col = col.child(render_working_card(&card_data, &callbacks, palette, false));
        }

        let gate_blocked = self.estop_active || self.host_mode != HostMode::Normal || self.busy;
        for (ix, req) in qa_requests_for_bot(&self.qa_requests, &bot.bot_id)
            .into_iter()
            .take(3)
            .enumerate()
        {
            col = col.child(self.render_bot_qa_card(
                ("bots-inline-qa", ix),
                req,
                gate_blocked,
                None,
                palette,
            ));
        }
        for (ix, card) in inline_confirm_cards.iter().take(3).enumerate() {
            let on_decide_approve = self.callbacks.on_decide_bot_approval.clone();
            let on_decide_deny = self.callbacks.on_decide_bot_approval.clone();
            let on_open_confirm = self.callbacks.on_open_confirm.clone();
            let approve_card = card.clone();
            let deny_card = card.clone();
            let dismiss_card_id = card.card_id.clone();
            let pane_defer = pane_entity.clone();
            let (action_bg, action_fg) = primary_action_style(palette, !gate_blocked);
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            let question = format_bot_approval_prompt(card, runs);
            col = col.child(
                amber_rimmed_card(palette)
                    .id(("bots-inline-confirm", ix))
                    .flex_shrink_0()
                    .w_full()
                    .px(px(space::S4U))
                    .pt(px(space::S3_5U))
                    .pb(px(space::S4U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S3U))
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .items_start()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T13))
                                    .text_color(rgb(palette.needs))
                                    .flex_shrink_0()
                                    .child("◉"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(dim::legacy::D120))
                                    .text_size(px(type_scale::UI))
                                    .line_height(px(type_scale::legacy::LH_19))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(SelectableText::new(
                                        make_block_id(ix, 4, 0),
                                        StyledText::new(question),
                                        self.text_selection.clone(),
                                        self.focus_handle.clone(),
                                        palette.mode,
                                    )),
                            ),
                    )
                    .child(render_approval_reason_callout(
                        palette,
                        explain_bot_approval_reason_ko(card),
                    ))
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .id(("bots-inline-confirm-approve", ix))
                                    .h(px(component_size::AVATAR_MD))
                                    .flex_shrink_0()
                                    .px(px(space::S3U))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .hover(|s| {
                                        if gate_blocked {
                                            s
                                        } else {
                                            s.shadow(palette.lift_2())
                                        }
                                    })
                                    .active(|s| {
                                        if gate_blocked {
                                            s
                                        } else {
                                            s.shadow(palette.lift_1())
                                        }
                                    })
                                    .shadow(palette.lift_1())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        if !gate_blocked {
                                            on_decide_approve(approve_card.clone(), true);
                                        }
                                    })
                                    .child("승인"),
                            )
                            .child(
                                div()
                                    .id(("bots-inline-confirm-deny", ix))
                                    .h(px(component_size::AVATAR_MD))
                                    .flex_shrink_0()
                                    .px(px(space::S3U))
                                    .rounded(px(radius::MD))
                                    .bg(danger_bg)
                                    .hover(|s| {
                                        if gate_blocked {
                                            s
                                        } else {
                                            s.shadow(palette.lift_2())
                                        }
                                    })
                                    .border_1()
                                    .border_color(danger_border)
                                    .shadow(palette.lift_1())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(danger_fg)
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        if !gate_blocked {
                                            on_decide_deny(deny_card.clone(), false);
                                        }
                                    })
                                    .child("거절"),
                            )
                            .child(
                                div()
                                    .id(("bots-inline-confirm-open", ix))
                                    .h(px(component_size::AVATAR_MD))
                                    .flex_shrink_0()
                                    .px(px(space::S3U))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                                    .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .shadow(palette.lift_1())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| on_open_confirm())
                                    .child("확인에서 보기"),
                            )
                            .child(
                                div()
                                    .id(("bots-inline-confirm-defer", ix))
                                    .h(px(component_size::AVATAR_MD))
                                    .flex_shrink_0()
                                    .px(px(space::S3U))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                                    .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .shadow(palette.lift_1())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| {
                                        let id = dismiss_card_id.clone();
                                        pane_defer.update(cx, |this, cx| {
                                            if !this
                                                .dismissed_confirm_card_ids
                                                .iter()
                                                .any(|existing| existing == &id)
                                            {
                                                this.dismissed_confirm_card_ids.push(id);
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .child("나중에"),
                            ),
                    ),
            );
        }

        let send_preview_cards: Vec<BotApprovalCard> = self
            .approval_cards_by_bot
            .get(&bot.bot_id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.send_preview.is_some())
            .collect();
        let send_gate_blocked =
            self.estop_active || self.host_mode != HostMode::Normal || self.busy;
        for (ix, card) in send_preview_cards.into_iter().enumerate() {
            if let Some(preview) = card.send_preview.clone() {
                let on_approve = self.callbacks.on_approve_send_preview.clone();
                let on_deny = self.callbacks.on_deny_bot_approval.clone();
                let approve_card = card.clone();
                let deny_card = card.clone();
                let (action_bg, action_fg) = primary_action_style(palette, !send_gate_blocked);
                let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
                let sha_short =
                    crate::ui_components::truncate_utf8_chars(&preview.payload_sha256, 12)
                        .to_string();
                let mut auth_card = div()
                    .id(("bots-send-preview-card", ix))
                    .relative()
                    .flex_shrink_0()
                    .w_full()
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(palette.authority_border())
                    .shadow(palette.lift_2())
                    .px(px(space::S4U))
                    .py(px(space::S3_5U))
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
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .min_w(px(dim::legacy::D140))
                                    .max_w_full()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .child(div().flex_shrink_0().child(icon_svg(
                                        IconName::Shield,
                                        13.0,
                                        Hsla::from(rgb(palette.fg2)),
                                    )))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(dim::legacy::D100))
                                            .truncate()
                                            .text_size(px(type_scale::XS2))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child("외부 전송 미리보기 (내용 보고 승인하기)"),
                                    ),
                            )
                            .child(div().flex_shrink_0().child(status_pill(
                                palette,
                                "#",
                                SharedString::from(sha_short),
                                StatusTone::Refusal,
                            ))),
                    )
                    .child(render_approval_reason_callout(
                        palette,
                        explain_bot_approval_reason_ko(&card),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .text_size(px(type_scale::legacy::T11_5))
                            .child(div().text_color(rgb(palette.fg2)).child(format!(
                                "전송 대상: [{}] {}",
                                connector_kind_label(preview.kind),
                                preview.recipients_or_target.join(", ")
                            )))
                            .child(div().text_color(rgb(palette.fg3)).child(format!(
                                "계정: {} · 첨부 {}건",
                                preview.account_label, preview.attachment_count
                            )))
                            .when_some(preview.subject.clone(), |d, subj| {
                                d.child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(format!("제목: {subj}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .px(px(space::S3U))
                            .py(px(space::S2_5U))
                            .text_size(px(type_scale::legacy::T12))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.fg))
                            .child(preview.body_preview.clone()),
                    );

                if send_gate_blocked {
                    auth_card =
                        auth_card.child(div().text_size(px(type_scale::XS2)).text_color(danger_fg).child(
                            "재개 대기 또는 전체 정지 상태에서는 외부 발송을 승인할 수 없습니다.",
                        ));
                }

                auth_card = auth_card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .id(("bots-send-approve-btn", ix))
                                .h(px(component_size::AVATAR_MD))
                                .px(px(space::S3U))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .flex()
                                .items_center()
                                .when(!send_gate_blocked, |d| {
                                    d.cursor_pointer()
                                        .on_click(move |_, _, _| on_approve(approve_card.clone()))
                                })
                                .when(send_gate_blocked, |d| d.opacity(opacity::MUTED))
                                .child("승인 후 발송"),
                        )
                        .child(
                            div()
                                .id(("bots-send-deny-btn", ix))
                                .h(px(component_size::AVATAR_MD))
                                .px(px(space::S3U))
                                .rounded(px(radius::MD))
                                .bg(danger_bg)
                                .border_1()
                                .border_color(danger_border)
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(danger_fg)
                                .flex()
                                .items_center()
                                .when(!send_gate_blocked, |d| {
                                    d.cursor_pointer()
                                        .on_click(move |_, _, _| on_deny(deny_card.clone()))
                                })
                                .when(send_gate_blocked, |d| d.opacity(opacity::MUTED))
                                .child("거절"),
                        ),
                );
                col = col.child(auth_card);
            }
        }
        col
    }

    fn render_room_message_card_item(
        &self,
        room: &RoomSummary,
        messages: &[RoomMessage],
        ix: usize,
        msg: &RoomMessage,
        palette: &'static ThemePalette,
        pane_entity: Entity<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let terminal = room_is_terminal(room);
        let gate_blocked = self.estop_active || self.host_mode != HostMode::Normal || self.busy;
        let disabled = !self.connected || gate_blocked || terminal;
        let scoped_mentions =
            scope_mention_candidates_for_room(&self.mention_candidates, Some(room));
        let scoped_mention_names: Vec<&str> =
            scoped_mentions.iter().map(|c| c.mention_name()).collect();
        let link_open_loopback = Some(self.callbacks.on_open_loopback_url.clone());
        let link_workspace_root = self.workspace_root.clone();
        let room_link_handler: SelectableLinkClickHandler = Arc::new(move |target, _window, cx| {
            open_safe_markdown_link(
                target,
                link_workspace_root.as_deref(),
                link_open_loopback.as_ref(),
                cx,
            );
        });

        let is_user = msg.is_user_sender();
        let sender_bot = msg
            .sender_bot_id
            .as_deref()
            .and_then(|bot_id| self.bots.iter().find(|b| b.bot_id == bot_id));
        let sender_label = if is_user {
            "나".to_string()
        } else if let Some(bot_id) = msg.sender_bot_id.as_deref() {
            sender_bot
                .map(|b| display_bot_title(b).to_string())
                .unwrap_or_else(|| bot_id.to_string())
        } else {
            "봇".to_string()
        };

        if msg.is_pass() && !self.expanded_pass_messages.contains(&msg.message_id) {
            let trimmed_content = msg.content.trim();
            let reason = trimmed_content
                .strip_prefix("(pass)")
                .map(|rest| {
                    rest.trim_start_matches(|c: char| c == ':' || c == '-' || c.is_whitespace())
                })
                .filter(|s| !s.is_empty())
                .or_else(|| (!trimmed_content.is_empty()).then_some(trimmed_content))
                .unwrap_or("추가 발언 없음");
            let msg_id = msg.message_id.clone();
            let pane_for_pass = pane_entity;
            return div()
                .id(("room-msg", ix))
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S1_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette.s2)))
                .on_click(move |_, _, cx| {
                    let id = msg_id.clone();
                    pane_for_pass.update(cx, |this, cx| {
                        this.expanded_pass_messages.insert(id);
                        cx.notify();
                    });
                })
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(rgb(palette.fg3))
                        .child(format!("발언 생략 · {sender_label} · {reason}")),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg4))
                        .child("보기"),
                );
        }

        let card_bg = if is_user { palette.s2 } else { palette.s1 };
        let mut meta_left = div()
            .flex_1()
            .min_w(px(dim::legacy::D120))
            .max_w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(space::S1_5U));
        if !is_user {
            let bot_key = msg.sender_bot_id.as_deref().unwrap_or("bot");
            let avatar = resolve_bot_avatar(
                sender_bot.and_then(|b| b.avatar_seed.as_deref()),
                bot_key,
                palette.agents.len(),
            );
            meta_left = meta_left.child(render_resolved_bot_avatar(
                &avatar, palette, None, 18.0, card_bg,
            ));
        }
        meta_left = meta_left.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if is_user {
                    rgb(palette.ember)
                } else {
                    rgb(palette.fg)
                })
                .child(sender_label.clone()),
        );
        if !is_user {
            let model_badge = format_bot_model_badge(
                &self.registry,
                msg.provider.as_deref(),
                msg.model.as_deref(),
            )
            .or_else(|| {
                msg.sender_bot_id
                    .as_deref()
                    .and_then(|id| self.bot_model_badge(id))
            });
            if let Some(badge) = model_badge {
                meta_left = meta_left.child(render_bot_model_badge(&badge, palette));
            }
        }
        let handoff_chip = msg.handoff_to.as_deref().map(|handoff_id| {
            let target_title = self
                .bots
                .iter()
                .find(|b| b.bot_id == handoff_id)
                .map(|b| display_bot_title(b).to_string())
                .unwrap_or_else(|| handoff_id.to_string());
            format_room_handoff_chip_label(
                &sender_label,
                &target_title,
                msg.handoff_summary.as_deref(),
                msg.hop,
                room.effective_max_hops(),
            )
        });
        if let Some(chip_label) = handoff_chip.as_ref() {
            meta_left = meta_left.child(status_pill(
                palette,
                "⇄",
                chip_label.clone(),
                StatusTone::Running,
            ));
        } else if let Some(hop) = msg.hop {
            meta_left = meta_left.child(status_pill(
                palette,
                "#",
                format!("단계 {hop}/{}", room.effective_max_hops()),
                StatusTone::Idle,
            ));
        }
        let (duration, outcome) = room_message_meta(msg);
        if let Some(duration_label) = duration {
            meta_left = meta_left.child(
                div()
                    .flex_shrink_0()
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock()
                                && let Some(b) = children.first().copied()
                            {
                                map.insert("bots-room-msg-duration", b);
                            }
                        })
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::legacy::PX7))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg3))
                            .child(duration_label),
                    ),
            );
        }
        if let Some(badge) = outcome {
            meta_left = meta_left.child(
                div()
                    .flex_shrink_0()
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock()
                                && let Some(b) = children.first().copied()
                            {
                                map.insert("bots-room-msg-outcome", b);
                            }
                        })
                    })
                    .child(status_badge(palette, badge)),
            );
        }

        let quick_reply_bot_id = (!is_user)
            .then_some(msg.sender_bot_id.as_deref())
            .flatten()
            .filter(|bid| room.member_bot_ids().iter().any(|m| m == bid))
            .map(str::to_string);

        let mut meta_row = div()
            .w_full()
            .min_w(px(dim::legacy::D120))
            .flex()
            .items_start()
            .justify_between()
            .gap(px(space::S2U))
            .child(meta_left);

        if let Some(reply_bot_id) = quick_reply_bot_id {
            let reply_room_id = room.room_id.clone();
            let pane_for_reply = pane_entity.clone();
            meta_row = meta_row.child(
                div()
                    .flex_shrink_0()
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock()
                                && let Some(b) = children.first().copied()
                            {
                                map.insert("bots-room-msg-reply", b);
                            }
                        })
                    })
                    .child(
                        div()
                            .id(("room-msg-reply-btn", ix))
                            .flex_shrink_0()
                            .px(px(space::legacy::PX7))
                            .py(px(space::legacy::PX2_5))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .tooltip(build_room_hint_tooltip("이 봇에게 답장", palette))
                            .on_click(move |_, window, cx| {
                                let rid = reply_room_id.clone();
                                let bid = reply_bot_id.clone();
                                pane_for_reply.update(cx, |this, cx| {
                                    this.set_room_reply_target(
                                        &rid,
                                        Some(RoomReplyTarget::Bot { bot_id: bid }),
                                        cx,
                                    );
                                    this.focus_handle.focus(window);
                                });
                            })
                            .child("↩"),
                    ),
            );
        }

        let has_later_user_message = messages
            .get(ix + 1..)
            .is_some_and(|rest| rest.iter().any(RoomMessage::is_user_sender));
        let has_mentions = is_user
            && parse_mention_segments(&msg.content, &scoped_mention_names)
                .iter()
                .any(|seg| matches!(seg, MentionSegment::Mention(_)));
        let body_elem = if has_mentions {
            render_user_message_with_mentions(&msg.content, &scoped_mentions, palette)
                .into_any_element()
        } else if is_user {
            render_selectable_markdown_blocks(&SelectableMarkdownParams {
                card_ix: ix,
                section: 2,
                content: &msg.content,
                palette,
                base_color: rgb(palette.fg),
                code_bg: rgb(palette.s3),
                selection: self.text_selection.clone(),
                focus_handle: self.focus_handle.clone(),
                on_click_link: Some(room_link_handler.clone()),
            })
            .into_any_element()
        } else {
            let room_md_params = RoomAssistantMarkdownParams {
                card_ix: ix,
                section: 2,
                room_id: Some(room.room_id.as_str()),
                room_turn_seq: Some(room.turn_seq),
                bot_id: msg.sender_bot_id.as_deref().unwrap_or(&room.room_id),
                bot_title: &sender_label,
                message_id: &msg.message_id,
                is_streaming_msg: false,
                has_later_user_message,
                can_submit_a2ui: !disabled,
                content: &msg.content,
                palette,
                base_color: rgb(palette.fg),
                code_bg: rgb(palette.s2),
                selection: self.text_selection.clone(),
                focus_handle: self.focus_handle.clone(),
                submitted_a2ui_labels: &self.submitted_inline_a2ui_labels,
                toggle_overrides: &self.inline_a2ui_toggle_overrides,
                a2ui_tx: &self.inline_a2ui_tx,
                streaming_md_cache: &self.streaming_md_cache,
                on_click_link: Some(room_link_handler),
                genui_probe: self.genui_layout_probe.clone(),
            };
            render_assistant_markdown_blocks_with_params(&room_md_params).into_any_element()
        };

        let room_media = extract_chat_media_references(&msg.content);
        let mut room_card = div()
            .flex_shrink_0()
            .w_full()
            .max_w_full()
            .px(px(space::S4U))
            .py(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(card_bg))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .when_some(
                (!is_user).then(|| self.layout_probe.clone()).flatten(),
                |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock()
                            && let Some(b) = children.first().copied()
                        {
                            map.insert("bots-room-msg-meta", b);
                        }
                    })
                },
            )
            .id(("room-msg", ix))
            .child(meta_row);

        if handoff_chip.is_none()
            && let Some(summary) = msg
                .handoff_summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            room_card = room_card.child(
                div()
                    .w_full()
                    .min_w(px(dim::legacy::D120))
                    .px(px(space::legacy::PX9))
                    .py(px(space::legacy::PX4_5))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg2))
                    .when_some(
                        (!is_user).then(|| self.layout_probe.clone()).flatten(),
                        |el, probe| {
                            el.on_children_prepainted(move |children, _, _| {
                                if let Ok(mut map) = probe.lock()
                                    && let Some(b) = children.first().copied()
                                {
                                    map.insert("bots-room-msg-summary", b);
                                }
                            })
                        },
                    )
                    .child(format!("요약 · {summary}")),
            );
        }

        room_card = room_card.child(
            div()
                .w_full()
                .min_w(px(dim::legacy::D120))
                .max_w_full()
                .flex()
                .flex_col()
                .text_size(px(type_scale::legacy::T13))
                .line_height(px(type_scale::legacy::LH_19))
                .text_color(rgb(palette.fg))
                .when_some(
                    (!is_user).then(|| self.layout_probe.clone()).flatten(),
                    |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock()
                                && let Some(b) = children.first().copied()
                            {
                                map.insert("bots-room-msg-text", b);
                            }
                        })
                    },
                )
                .child(body_elem),
        );
        if !room_media.images.is_empty() {
            room_card = room_card.child(render_chat_image_gallery(
                "bots-room-img-card",
                ix,
                &room_media.images,
                palette,
                Some(self.callbacks.on_open_image_preview.clone()),
            ));
        }
        if !room_media.loopback_urls.is_empty() {
            room_card = room_card.child(render_chat_loopback_links(
                "bots-room-loopback-link",
                ix,
                &room_media.loopback_urls,
                palette,
                Some(self.callbacks.on_open_loopback_url.clone()),
            ));
        }
        let room_subagent_items: Vec<BotSubagentActivityItem> = msg
            .tool_events
            .iter()
            .filter_map(|val| parse_subagent_tool_event_value(&self.registry, val))
            .collect();
        if let Some(sub_strip) =
            render_bot_subagent_event_strip(&self.registry, &room_subagent_items, palette)
        {
            room_card = room_card.child(sub_strip);
        }
        let room_tool_payloads: Vec<BotChatToolEventPayload> = msg
            .tool_events
            .iter()
            .filter(|val| parse_subagent_tool_event_value(&self.registry, val).is_none())
            .filter_map(|val| serde_json::from_value::<BotChatToolEventPayload>(val.clone()).ok())
            .collect();
        let room_activity_items =
            collect_bot_activity_pill_items(&self.registry, &room_tool_payloads);
        if let Some(strip) = render_bot_activity_pill_strip(&room_activity_items, palette) {
            room_card = room_card.child(strip);
        }
        if let Some((blob_id, preview_text)) = extract_tool_output_blob_ref(
            msg.tool_output_blob_id.as_deref(),
            msg.truncated,
            &msg.tool_events,
        ) {
            let blob_id_owned = blob_id.clone();
            let pane_for_blob = pane_entity;
            room_card = room_card.child(render_tool_output_blob_card(
                ("room-tool-blob", ix),
                &preview_text,
                self.tool_output_blobs.get(&blob_id),
                palette,
                move |cx| {
                    let id = blob_id_owned.clone();
                    pane_for_blob.update(cx, |this, cx| {
                        this.request_or_toggle_tool_output_blob(id, cx);
                    });
                },
            ));
        }
        room_card
    }

    fn render_room_tail_section(
        &self,
        room: &RoomSummary,
        messages: &[RoomMessage],
        palette: &'static ThemePalette,
        pane_entity: Entity<Self>,
    ) -> gpui::Div {
        let gate_blocked = self.estop_active || self.host_mode != HostMode::Normal || self.busy;
        let can_interact_cards = self.connected && !gate_blocked;
        let (_, _, danger_border) = danger_pill_colors(palette);
        let room_qas = qa_requests_for_room(&self.qa_requests, room);
        let link_open_loopback = Some(self.callbacks.on_open_loopback_url.clone());
        let link_workspace_root = self.workspace_root.clone();
        let room_link_handler: SelectableLinkClickHandler = Arc::new(move |target, _window, cx| {
            open_safe_markdown_link(
                target,
                link_workspace_root.as_deref(),
                link_open_loopback.as_ref(),
                cx,
            );
        });

        let mut col = div().w_full().flex().flex_col().gap(px(space::S3U));
        if messages.is_empty() && room_qas.is_empty() && room.owner_cards.is_empty() {
            let can_start = can_interact_cards && !room_is_terminal(room);
            let starters = [
                (
                    "설계 리뷰",
                    "현재 설계의 장단점과 리스크를 각 역할 관점에서 리뷰해 주세요.",
                ),
                (
                    "역할 분담",
                    "목표 달성을 위한 단계별 계획과 담당 역할을 정리해 주세요.",
                ),
                (
                    "리스크 점검",
                    "잠재 장애 포인트와 확인이 필요한 엣지 케이스를 짚어 주세요.",
                ),
            ];
            let mut starter_row = div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(space::S1_5U))
                .pt(px(space::S2_5U));
            for (s_ix, (title, prompt_text)) in starters.iter().enumerate() {
                let pane = pane_entity.clone();
                let rid = room.room_id.clone();
                let prompt_s = (*prompt_text).to_string();
                starter_row = starter_row.child(
                    div()
                        .id(("room-empty-starter", s_ix))
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::PILL))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            if can_start {
                                pane.update(cx, |this, cx| {
                                    if !this.is_input_disabled() {
                                        this.dispatch_room_message(
                                            rid.clone(),
                                            SendRoomMessageRequest {
                                                content: prompt_s.clone(),
                                                ..Default::default()
                                            },
                                        );
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .child(*title),
                );
            }
            col = col.child(
                div()
                    .w_full()
                    .p(px(space::S5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T13))
                    .text_color(rgb(palette.fg3))
                    .child("그룹 대화가 시작되었습니다. 아래에 지시나 안건을 보내 첫 턴을 시작해 보세요."),
            );
            col = col.child(starter_row);
        }

        if !room.queued_messages.is_empty() {
            let mut queue_list = div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child(format!("대기 중인 지시 ({}건)", room.queued_messages.len())),
                );
            for (q_ix, item) in room.queued_messages.iter().enumerate() {
                let on_del = self.on_delete_room_queue_item.clone();
                let rid = room.room_id.clone();
                let qid = item.id.clone();
                let preview: String = item
                    .content
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                queue_list = queue_list.child(
                    div()
                        .id(("room-queue-item", q_ix))
                        .w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg2))
                                .child(preview),
                        )
                        .when_some(on_del, |el, cb| {
                            el.child(
                                div()
                                    .id(("room-queue-cancel", q_ix))
                                    .flex_shrink_0()
                                    .px(px(space::S2U))
                                    .py(px(space::legacy::PX3))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s1))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        if can_interact_cards {
                                            cb(rid.clone(), qid.clone());
                                        }
                                    })
                                    .child("취소"),
                            )
                        }),
                );
            }
            col = col.child(queue_list);
        }

        if let Some(working_room) = self.build_active_room_working_card(room, palette) {
            col = col.child(crate::working_card::render_working_room_observed(
                &working_room,
                palette,
                self.layout_probe.clone(),
            ));
        }

        let now_epoch_ms = chrono::Utc::now().timestamp_millis();
        let has_halted_card = room
            .owner_cards
            .iter()
            .any(|c| matches!(c.kind.as_str(), "halted_loop" | "halted_budget"));

        for (card_ix, owner_card) in room.owner_cards.iter().enumerate() {
            let bot_title = owner_card
                .bot_id
                .as_deref()
                .and_then(|bid| self.bots.iter().find(|b| b.bot_id == bid))
                .map(|b| display_bot_title(b).to_string())
                .or_else(|| owner_card.bot_id.clone())
                .unwrap_or_else(|| room.name.clone());

            match owner_card.kind.as_str() {
                "ask_owner" => {
                    let question = owner_card
                        .prompt
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            let r = owner_card.reason.trim();
                            (!r.is_empty()).then_some(r)
                        })
                        .unwrap_or("확인이 필요한 질문이 있습니다. 아래 입력창에 답변해 주세요.");
                    let card_el = amber_rimmed_card(palette)
                        .id(("room-owner-ask", card_ix))
                        .w_full()
                        .px(px(space::S4U))
                        .py(px(space::S3U))
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(space::S2U))
                                .child(status_pill(palette, "?", "확인 필요", StatusTone::Needs))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(dim::legacy::D120))
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(format!("{bot_title}의 확인 요청")),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w(px(dim::legacy::D120))
                                .text_size(px(type_scale::legacy::T13))
                                .line_height(px(type_scale::legacy::LH_19))
                                .text_color(rgb(palette.fg))
                                .child(render_selectable_markdown_blocks(
                                    &SelectableMarkdownParams {
                                        card_ix: messages.len() + card_ix,
                                        section: 3,
                                        content: question,
                                        palette,
                                        base_color: rgb(palette.fg),
                                        code_bg: rgb(palette.s2),
                                        selection: self.text_selection.clone(),
                                        focus_handle: self.focus_handle.clone(),
                                        on_click_link: Some(room_link_handler.clone()),
                                    },
                                )),
                        );
                    col = col.child(card_el);
                }
                "halted_loop" | "halted_budget" => {
                    let is_budget = owner_card.kind == "halted_budget";
                    let badge_label = room_terminal_state_label(if is_budget {
                        "HALTED_BUDGET"
                    } else {
                        "HALTED_LOOP"
                    });
                    let detail = owner_card
                        .prompt
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            let r = owner_card.reason.trim();
                            (!r.is_empty()).then_some(r)
                        })
                        .unwrap_or(if is_budget {
                            "토큰 한도에 도달해 일시 멈췄습니다."
                        } else {
                            "반복 흐름 보호를 위해 일시 멈췄습니다."
                        });
                    let (resume_bg, resume_fg) = primary_action_style(palette, can_interact_cards);
                    let room_for_resume = room.clone();
                    let pane_resume = pane_entity.clone();
                    let halt_card = div()
                        .id(("room-owner-halted", card_ix))
                        .flex_shrink_0()
                        .w_full()
                        .px(px(space::S4U))
                        .py(px(space::S3U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(danger_border)
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(space::S2U))
                                .child(status_pill(palette, "⊘", badge_label, StatusTone::Failed))
                                .child(
                                    div()
                                        .id(("room-owner-resume-btn", card_ix))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S3U))
                                        .py(px(space::legacy::PX5_5))
                                        .rounded(px(radius::MD))
                                        .bg(resume_bg)
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(resume_fg)
                                        .when(can_interact_cards, |d| {
                                            d.cursor_pointer().on_click(move |_, _, cx| {
                                                let target_room = room_for_resume.clone();
                                                pane_resume.update(cx, |this, cx| {
                                                    this.resume_halted_room(&target_room, cx);
                                                });
                                            })
                                        })
                                        .child("다시 이어서 실행"),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w(px(dim::legacy::D120))
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::legacy::LH_18_5))
                                .text_color(rgb(palette.fg2))
                                .child(detail.to_string()),
                        );
                    col = col.child(halt_card);
                }
                "action_proposal" => {
                    let tx = self.inline_a2ui_tx.clone();
                    let on_select: RoomActionProposalClickHandler = Arc::new(move |click| {
                        let _ = tx.try_send(BotInlineA2UiAction::CommitRoomActionCard(click));
                    });
                    let proposal_ctx = RoomActionProposalRenderCtx {
                        card_ix,
                        bot_name: &bot_title,
                        now_ms: now_epoch_ms,
                        in_flight: self.committing_room_card_ids.contains(&owner_card.card_id),
                        enabled: can_interact_cards,
                        palette,
                        on_select: Some(on_select),
                    };
                    col = col.child(render_room_action_proposal_card(owner_card, &proposal_ctx));
                }
                _ => {}
            }
        }

        if room.is_halted_resumable() && !has_halted_card {
            let badge_label = room_terminal_state_label(&room.state);
            let (resume_bg, resume_fg) = primary_action_style(palette, can_interact_cards);
            let room_for_resume = room.clone();
            let pane_resume = pane_entity;
            col = col.child(
                div()
                    .id("room-halted-fallback-resume")
                    .flex_shrink_0()
                    .w_full()
                    .px(px(space::S4U))
                    .py(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(danger_border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D160))
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(space::S2U))
                            .child(status_pill(palette, "⊘", badge_label, StatusTone::Failed))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(dim::legacy::D120))
                                    .text_size(px(type_scale::UI))
                                    .text_color(rgb(palette.fg2))
                                    .child(
                                        room.halt_reason
                                            .as_deref()
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                            .unwrap_or("대화가 일시 멈췄습니다. 원하면 이어서 실행할 수 있습니다.")
                                            .to_string(),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("room-halted-fallback-resume-btn")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S3U))
                            .py(px(space::legacy::PX5_5))
                            .rounded(px(radius::MD))
                            .bg(resume_bg)
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(resume_fg)
                            .when(can_interact_cards, |d| {
                                d.cursor_pointer().on_click(move |_, _, cx| {
                                    let target_room = room_for_resume.clone();
                                    pane_resume.update(cx, |this, cx| {
                                        this.resume_halted_room(&target_room, cx);
                                    });
                                })
                            })
                            .child("다시 이어서 실행"),
                    ),
            );
        }

        for (ix, req) in room_qas.iter().enumerate() {
            col = col.child(self.render_bot_qa_card(
                ("room-inline-qa", ix),
                req,
                gate_blocked,
                Some((room.hop_count, room.effective_max_hops())),
                palette,
            ));
        }

        col
    }

    fn render_room_workspace(
        &self,
        room: &RoomSummary,
        messages: &[RoomMessage],
        is_focused: bool,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let terminal = room_is_terminal(room);
        let state_upper = room.state.trim().to_ascii_uppercase();
        let is_completed = state_upper == "COMPLETED";
        let is_running = room_state_is_running(&room.state)
            || self
                .room_progress_by_room
                .get(&room.room_id)
                .is_some_and(|m| m.values().any(|s| !s.finished));
        let gate_blocked = self.estop_active || self.host_mode != HostMode::Normal || self.busy;
        let disabled = self.is_input_disabled();
        let member_ids = room.member_bot_ids();
        let progress_label = room_progress_label(room);
        let mode_label = room.mode_kind().display_label();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let room_qas = qa_requests_for_room(&self.qa_requests, room);

        let room_member_avatars: Vec<ResolvedBotAvatar> = member_ids
            .iter()
            .take(3)
            .map(|bot_id| {
                let seed = self
                    .bots
                    .iter()
                    .find(|b| &b.bot_id == bot_id)
                    .and_then(|b| b.avatar_seed.as_deref());
                resolve_bot_avatar(seed, bot_id, palette.agents.len())
            })
            .collect();
        let is_room_stopped = matches!(
            state_upper.as_str(),
            "HALTED_LOOP" | "HALTED" | "HALTED_BUDGET" | "STOPPED" | "PAUSED" | "ESTOPPED"
        );
        let is_awaiting_owner = room.is_awaiting_owner()
            || room
                .owner_cards
                .iter()
                .any(|c| c.kind == "ask_owner" && c.is_pending());
        let is_archived = state_upper == "ARCHIVED";
        let room_status_tone = if is_room_stopped {
            StatusTone::Failed
        } else if is_awaiting_owner {
            StatusTone::Needs
        } else if is_archived {
            StatusTone::Idle
        } else {
            StatusTone::Done
        };
        let header_pip_hex = if is_archived {
            None
        } else {
            Some(palette.tone_hex(room_status_tone))
        };

        let mut header_badges = div()
            .min_w(px(dim::legacy::D180))
            .max_w_full()
            .flex_grow()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(space::S2U))
            .child(render_composite_group_avatar(
                &room_member_avatars,
                palette,
                header_pip_hex,
                26.0,
                palette.s1,
            ))
            .child(
                div()
                    .min_w(px(dim::legacy::D120))
                    .max_w_full()
                    .truncate()
                    .text_size(px(type_scale::legacy::T15))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(format!("그룹 대화 · {}", room.name)),
            )
            .child(status_pill(palette, "⇄", mode_label, StatusTone::Idle))
            .child(status_pill(palette, "•", progress_label, room_status_tone));

        if room.is_halted_loop() || room.is_halted_budget() {
            header_badges = header_badges.child(status_pill(
                palette,
                "⊘",
                room_terminal_state_label(&room.state),
                StatusTone::Failed,
            ));
        } else if is_awaiting_owner {
            header_badges =
                header_badges.child(status_pill(palette, "?", "확인 대기", StatusTone::Needs));
        } else if is_completed {
            header_badges = header_badges.child(status_pill(
                palette,
                "✓",
                "완료 · 후속 질문 가능",
                StatusTone::Done,
            ));
        } else if terminal {
            header_badges = header_badges.child(status_pill(
                palette,
                "▣",
                room_terminal_state_label(&room.state),
                room_status_tone,
            ));
        }

        if let Some((budget_label, budget_tone)) = format_room_token_budget_pill(
            room.active_chain_tokens_used,
            room.active_chain_token_budget,
        ) {
            header_badges =
                header_badges.child(status_pill(palette, "◎", budget_label, budget_tone));
        }

        if let Some(first_qa) = room_qas.first() {
            let participants = first_qa.participants.len().max(member_ids.len());
            header_badges = header_badges.child(status_pill(
                palette,
                "◎",
                format_room_qa_header_badge(
                    room_qas.len(),
                    participants,
                    room.hop_count,
                    room.effective_max_hops(),
                ),
                StatusTone::Needs,
            ));
        }

        if room.queued_count > 0 || !room.queued_messages.is_empty() {
            header_badges = header_badges.child(status_pill(
                palette,
                "⏳",
                format!(
                    "대기 {}건",
                    room.queued_count.max(room.queued_messages.len())
                ),
                StatusTone::Needs,
            ));
        }

        let editor_open = self.room_members_editor_open
            && self.room_members_editor_room_id.as_deref() == Some(room.room_id.as_str());
        let mut controls = div()
            .flex_shrink_0()
            .max_w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(space::S1_5U));
        if !terminal && !is_completed && !is_running {
            let on_advance = self.callbacks.on_advance_room.clone();
            let room_id = room.room_id.clone();
            let turn_seq = Some(room.turn_seq);
            let can_advance = self.connected && !gate_blocked;
            let (adv_bg, adv_fg) = primary_action_style(palette, can_advance);
            controls = controls.child(
                div()
                    .id("room-advance-btn")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::legacy::PX11))
                    .py(px(space::legacy::PX5_5))
                    .rounded(px(radius::MD))
                    .bg(adv_bg)
                    .text_color(adv_fg)
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        if can_advance {
                            on_advance(room_id.clone(), turn_seq);
                        }
                    })
                    .child("다음 턴 진행"),
            );
        }
        if !messages.is_empty()
            && state_upper != "ARCHIVED"
            && let Some(on_sum) = self.on_summarize_room_chain.clone()
        {
            let room_id = room.room_id.clone();
            let can_sum = self.connected && !gate_blocked;
            let stop_running = is_running;
            controls = controls.child(
                div()
                    .id("room-summarize-chain-btn")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        if can_sum {
                            on_sum(room_id.clone(), stop_running);
                        }
                    })
                    .child("요약 후 새 체인"),
            );
        }
        if state_upper != "ARCHIVED" {
            let room_for_toggle = room.clone();
            controls = controls.child(
                div()
                    .id("room-edit-members-btn")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5_5))
                    .rounded(px(radius::MD))
                    .bg(if editor_open {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(if editor_open {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .text_color(rgb(palette.fg2))
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_room_members_editor(&room_for_toggle, cx);
                    }))
                    .child(format!("멤버 ({})", member_ids.len())),
            );
        }
        let on_archive = self.callbacks.on_archive_room.clone();
        let archive_room_id = room.room_id.clone();
        let can_archive = self.connected;
        controls = controls.child(
            div()
                .id("room-archive-btn")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX5_5))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(rgba(palette.line2))
                .text_color(rgb(palette.fg2))
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .on_click(move |_, _, _| {
                    if can_archive {
                        on_archive(archive_room_id.clone());
                    }
                })
                .child("보관"),
        );

        let mut member_pills = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(space::S1_5U));
        for (idx, bot_id) in member_ids.iter().enumerate() {
            let is_speaking = self
                .room_progress_by_room
                .get(&room.room_id)
                .and_then(|m| m.get(bot_id))
                .is_some_and(|s| !s.finished);
            let is_turn_owner = is_speaking || room.turn_owner.as_deref() == Some(bot_id.as_str());
            let bot_view = self.bots.iter().find(|b| &b.bot_id == bot_id);
            let title = bot_view.map(display_bot_title).unwrap_or(bot_id.as_str());
            let avatar = resolve_bot_avatar(
                bot_view.and_then(|b| b.avatar_seed.as_deref()),
                bot_id,
                palette.agents.len(),
            );
            let model_badge = self.bot_model_badge(bot_id);
            let pill_ground = palette.s1;
            let mut pill = div()
                .flex_shrink_0()
                .max_w_full()
                .flex()
                .items_center()
                .gap(px(space::legacy::PX5))
                .px(px(space::legacy::PX9))
                .py(px(space::S1U))
                .rounded(px(radius::PILL))
                .bg(if is_turn_owner {
                    palette.tint_bg(palette.ember)
                } else {
                    rgb(palette.s1)
                })
                .border_1()
                .border_color(if is_turn_owner {
                    palette.active_border()
                } else {
                    rgba(palette.line2)
                })
                .child(render_resolved_bot_avatar(
                    &avatar,
                    palette,
                    Some(if is_speaking {
                        palette.running
                    } else if bot_view.is_some_and(is_bot_paused) {
                        palette.failed
                    } else {
                        palette.done
                    }),
                    16.0,
                    pill_ground,
                ))
                .child(
                    div()
                        .min_w(px(space::S8U))
                        .max_w_full()
                        .truncate()
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(if is_turn_owner {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_turn_owner {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .child(format!("{}. {}", idx + 1, title)),
                );
            if let Some(badge) = model_badge {
                pill = pill.child(render_bot_model_badge(&badge, palette));
            }
            if is_turn_owner {
                pill = pill.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(if is_speaking {
                            palette.running
                        } else {
                            palette.ember
                        }))
                        .child(if is_speaking { "응답 중" } else { "차례" }),
                );
            }
            member_pills = member_pills.child(pill);
        }

        let mut header = div()
            .flex_shrink_0()
            .w_full()
            .px(px(space::S5U))
            .py(px(space::S3_5U))
            .border_b_1()
            .border_color(rgba(palette.line))
            .bg(rgb(palette.s1))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(space::S2_5U))
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock() {
                                if let Some(b) = children.first().copied() {
                                    map.insert("bots-room-badges", b);
                                }
                                if let Some(b) = children.get(1).copied() {
                                    map.insert("bots-room-controls", b);
                                }
                            }
                        })
                    })
                    .child(header_badges)
                    .child(controls),
            )
            .child(member_pills);

        if editor_open {
            let mut draft_chips = div()
                .w_full()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(space::S1_5U));
            for (ix, bot) in self
                .bots
                .iter()
                .filter(|b| is_room_eligible_bot(b))
                .enumerate()
            {
                let bot_id = bot.bot_id.clone();
                let pos = self
                    .room_members_draft_ids
                    .iter()
                    .position(|id| id == &bot_id);
                let selected = pos.is_some();
                let chip_bg = if selected { palette.s3 } else { palette.s2 };
                let avatar = resolve_bot_avatar(
                    bot.avatar_seed.as_deref(),
                    &bot.bot_id,
                    palette.agents.len(),
                );
                let label = match pos {
                    Some(p) => format!("{}. {}", p + 1, display_bot_title(bot)),
                    None => format!("+ {}", display_bot_title(bot)),
                };
                let mut chip = div()
                    .id(("room-member-edit-toggle", ix))
                    .flex_shrink_0()
                    .max_w_full()
                    .px(px(space::legacy::PX9))
                    .py(px(space::legacy::PX4_5))
                    .rounded(px(radius::PILL))
                    .bg(rgb(chip_bg))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX5))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        toggle_room_member_id(&mut this.room_members_draft_ids, &bot_id);
                        cx.notify();
                    }))
                    .child(render_resolved_bot_avatar(
                        &avatar, palette, None, 15.0, chip_bg,
                    ))
                    .child(
                        div()
                            .min_w(px(space::S8U))
                            .max_w_full()
                            .truncate()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if selected {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg3)
                            })
                            .child(label),
                    );
                if let Some(badge) = self.bot_model_badge(&bot.bot_id) {
                    chip = chip.child(render_bot_model_badge(&badge, palette));
                }
                draft_chips = draft_chips.child(chip);
            }

            let can_save_members = self.connected
                && !gate_blocked
                && !is_running
                && !self.room_members_draft_ids.is_empty();
            let (save_bg, save_fg) = primary_action_style(palette, can_save_members);
            let save_room_id = room.room_id.clone();

            header = header.child(
                div()
                    .id("room-members-editor")
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("참여 봇 편집 (누른 순서대로 발언)"),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(if is_running {
                                        palette.needs
                                    } else {
                                        palette.fg3
                                    }))
                                    .child(if is_running {
                                        "진행 중인 턴이 끝난 뒤 저장할 수 있습니다"
                                    } else {
                                        "최소 1개 이상 선택"
                                    }),
                            ),
                    )
                    .child(draft_chips)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .id("room-member-edit-cancel")
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX4_5))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.room_members_editor_open = false;
                                        this.room_members_editor_room_id = None;
                                        this.room_members_draft_ids.clear();
                                        cx.notify();
                                    }))
                                    .child("취소"),
                            )
                            .child(
                                div()
                                    .id("room-member-edit-save")
                                    .px(px(space::legacy::PX11))
                                    .py(px(space::legacy::PX4_5))
                                    .rounded(px(radius::SM))
                                    .bg(save_bg)
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(save_fg)
                                    .when(can_save_members, |d| {
                                        d.cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(req) = build_update_room_members_request(
                                                &this.room_members_draft_ids,
                                            ) {
                                                (this.callbacks.on_update_room)(
                                                    save_room_id.clone(),
                                                    req,
                                                );
                                                this.room_members_editor_open = false;
                                                this.room_members_editor_room_id = None;
                                                this.room_members_draft_ids.clear();
                                                cx.notify();
                                            }
                                        }))
                                    })
                                    .child("멤버 저장"),
                            ),
                    ),
            );
        }

        header = header.when_some(
            room.halt_reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            |d, reason| {
                d.child(
                    div()
                        .px(px(space::S2_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(danger_bg)
                        .border_1()
                        .border_color(danger_border)
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(danger_fg)
                        .child(format!("중단 사유: {reason}")),
                )
            },
        );

        let paging = self
            .room_paging_by_room
            .get(&room.room_id)
            .cloned()
            .unwrap_or_default();
        let has_load_older = paging.has_more || paging.loading_older;
        let preamble_count = usize::from(has_load_older);
        let msg_count = messages.len();
        let tail_row_ix = preamble_count + msg_count;
        let total_rows = tail_row_ix + 1;
        sync_virtual_list_structure(
            &self.room_list_state,
            &self.room_list_preamble_count,
            preamble_count,
            total_rows,
        );

        let room_id_for_list = room.room_id.clone();
        let room_id_for_wheel = room.room_id.clone();
        let pane_for_list = cx.entity().clone();
        let pane_for_anchor = cx.entity().clone();
        let feed = div()
            .on_children_prepainted(move |_, _, cx| {
                let adjust = {
                    let pane = pane_for_anchor.read(cx);
                    let pending = pane.room_pending_anchor.borrow_mut().take();
                    pending.and_then(|(target_ix, desired_y)| {
                        let bounds = pane.room_list_state.bounds_for_item(target_ix)?;
                        let viewport_top = pane.room_list_state.viewport_bounds().origin.y;
                        let actual_y = bounds.origin.y - viewport_top;
                        let delta = actual_y - desired_y;
                        if delta.abs() > px(space::legacy::PX0_5) {
                            pane.room_list_state.scroll_by(delta);
                            Some(())
                        } else {
                            None
                        }
                    })
                };
                if adjust.is_some() {
                    let pane_refresh = pane_for_anchor.clone();
                    cx.defer(move |cx| {
                        pane_refresh.update(cx, |_, cx| cx.notify());
                    });
                }
            })
            .id("room-feed-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .on_scroll_wheel(cx.listener(move |this, event: &ScrollWheelEvent, _, cx| {
                let delta_y = event.delta.pixel_delta(px(space::S6U)).y;
                if delta_y > px(0.0) && this.room_list_state.logical_scroll_top().item_ix <= 2 {
                    this.request_load_older_room_messages(&room_id_for_wheel, cx);
                }
            }))
            .child(
                list(self.room_list_state.clone(), move |row_ix, _window, cx| {
                    let pane = pane_for_list.read(cx);
                    let row_palette = ThemePalette::for_mode(pane.theme_mode);
                    if has_load_older && row_ix == 0 {
                        let loading = pane
                            .room_paging_by_room
                            .get(&room_id_for_list)
                            .is_some_and(|p| p.loading_older);
                        let pane_click = pane_for_list.clone();
                        let rid_click = room_id_for_list.clone();
                        return centered_bots_feed_row(
                            render_load_older_messages_row(
                                "room-load-older-btn",
                                loading,
                                row_palette,
                                move |cx| {
                                    let rid = rid_click.clone();
                                    pane_click.update(cx, |this, cx| {
                                        this.request_load_older_room_messages(&rid, cx);
                                    });
                                },
                            )
                            .into_any_element(),
                        )
                        .pt(px(space::S3U))
                        .pb(px(space::S1_5U))
                        .into_any_element();
                    }
                    if row_ix >= preamble_count && row_ix < tail_row_ix {
                        let msg_ix = row_ix - preamble_count;
                        if let Some((active_room, active_msgs)) =
                            pane.active_room_and_messages_ref()
                            && active_room.room_id == room_id_for_list
                            && let Some(msg) = active_msgs.get(msg_ix)
                        {
                            let room_card = pane.render_room_message_card_item(
                                active_room,
                                active_msgs,
                                msg_ix,
                                msg,
                                row_palette,
                                pane_for_list.clone(),
                            );
                            let probe_key = if msg_ix == 0 {
                                Some("bots-room-msg-first")
                            } else if msg_ix == 1
                                || (msg_ix + 1 == active_msgs.len() && !msg.is_user_sender())
                            {
                                Some("bots-room-msg-card")
                            } else {
                                None
                            };
                            let row_content = div()
                                .w_full()
                                .when_some(
                                    probe_key.and_then(|key| {
                                        pane.layout_probe.clone().map(|probe| (key, probe))
                                    }),
                                    |el, (key, probe)| {
                                        el.on_children_prepainted(move |children, _, _| {
                                            if let Ok(mut map) = probe.lock()
                                                && let Some(b) = children.first().copied()
                                            {
                                                map.insert(key, b);
                                            }
                                        })
                                    },
                                )
                                .child(room_card);
                            return centered_bots_feed_row(row_content.into_any_element())
                                .py(px(space::S1_5U))
                                .into_any_element();
                        }
                        return div().into_any_element();
                    }
                    if let Some((active_room, active_msgs)) = pane.active_room_and_messages_ref()
                        && active_room.room_id == room_id_for_list
                    {
                        return centered_bots_feed_row(
                            pane.render_room_tail_section(
                                active_room,
                                active_msgs,
                                row_palette,
                                pane_for_list.clone(),
                            )
                            .into_any_element(),
                        )
                        .pt(px(space::S1_5U))
                        .pb(px(spacing::CHAT_TAIL_BREATHING_PX))
                        .into_any_element();
                    }
                    div().into_any_element()
                })
                .size_full(),
            );

        let current_text = self.composer.text().to_string();
        let can_submit = !disabled
            && (!self.composer.text().trim().is_empty() || !self.pending_attachments.is_empty())
            && !self.composer.is_composing();
        let active_send_mode = self.room_send_mode_for(room);
        let steer_active = active_send_mode == RoomSendMode::Steer;
        let queue_active = active_send_mode == RoomSendMode::Queue;
        let stop_send_active = active_send_mode == RoomSendMode::StopAndSend;
        let submit_style =
            room_submit_button_style(palette, can_submit, is_running, active_send_mode);
        let submit_tooltip = room_submit_button_tooltip(is_running, active_send_mode);
        let placeholder: SharedString =
            room_composer_placeholder(self.connected, self.host_mode, self.estop_active, room)
                .into();

        let drop_border = palette.active_border();
        let drop_bg = palette.tint_bg(palette.ember);
        let pane_for_room_remove = cx.entity().clone();
        let mut composer_card = render_composer_card(palette, is_focused && !disabled)
            .id("bots-room-composer-card")
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                if disabled {
                    style
                } else {
                    style.border_color(drop_border).bg(drop_bg)
                }
            })
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_attachment_paths(paths.paths(), cx);
            }));

        if let Some(chips) = render_attachment_chips(
            "bots-room-attach",
            &self.pending_attachments,
            palette,
            disabled,
            move |path, _, cx| {
                pane_for_room_remove.update(cx, |this, cx| {
                    this.remove_attachment(&path, cx);
                });
            },
        ) {
            composer_card = composer_card.child(chips);
        }

        let reply_target_active = self.effective_room_reply_target(room).is_some();
        let reply_pill_label = truncate_room_pill_label(&self.room_reply_target_label(room), 18);
        let pane_for_room_attach = cx.entity().clone();
        let reply_bounds_slot = self.room_reply_picker_trigger_bounds.clone();
        let reply_probe = self.layout_probe.clone();
        let room_model_bot_id = self.room_model_picker_bot_id(room);

        let reply_pill = div()
            .relative()
            .flex_shrink_0()
            .max_w(px(dim::legacy::D184))
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first().copied() {
                    if let Ok(mut guard) = reply_bounds_slot.lock() {
                        *guard = Some(first);
                    }
                    if let Some(probe) = reply_probe.as_ref()
                        && let Ok(mut map) = probe.lock()
                    {
                        map.insert("bots-room-reply-picker", first);
                    }
                }
            })
            .child(
                div()
                    .id("room-reply-target-btn")
                    .flex_shrink_0()
                    .max_w(px(space::S9U + space::S9U + space::S8U - space::S2U))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .px(px(space::S3U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if reply_target_active || self.room_reply_picker_open {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(if reply_target_active || self.room_reply_picker_open {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(if reply_target_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if disabled {
                        rgb(palette.fg4)
                    } else if reply_target_active || self.room_reply_picker_open {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .tooltip(build_room_hint_tooltip(
                        "답장 대상 선택 (자동 · 모든 봇 · 특정 봇)",
                        palette,
                    ))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !disabled {
                            this.toggle_room_reply_picker(cx);
                        }
                    }))
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(reply_pill_label),
                    )
                    .child(icon_svg(
                        IconName::ChevronDown,
                        space::S3U,
                        Hsla::from(rgb(if disabled { palette.fg4 } else { palette.fg3 })),
                    )),
            )
            .when(
                self.room_reply_picker_open
                    && self
                        .room_reply_picker_trigger_bounds
                        .lock()
                        .ok()
                        .and_then(|g| *g)
                        .is_none(),
                |wrap| {
                    let popover = self.build_room_reply_picker_popover(room, palette, cx);
                    wrap.child(
                        deferred(
                            div()
                                .absolute()
                                .bottom(px(space::legacy::PX34))
                                .left_0()
                                .child(popover),
                        )
                        .with_priority(2),
                    )
                },
            );

        let attach_probe = self.layout_probe.clone();
        let attach_btn = div()
            .flex_shrink_0()
            .when_some(attach_probe, |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock()
                        && let Some(b) = children.first().copied()
                    {
                        map.insert("bots-room-attach-btn", b);
                    }
                })
            })
            .child(render_attach_button(
                "room-attach-btn",
                palette,
                disabled,
                move |_, cx| {
                    pane_for_room_attach.update(cx, |this, cx| {
                        this.open_attachment_picker(cx);
                    });
                },
            ));

        let mut right_actions = div()
            .flex_shrink_0()
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2_5U));

        if !self.picker_providers.is_empty()
            && let Some(target_bot_id) = room_model_bot_id
        {
            let current_sel = self.effective_bot_model_selection(&target_bot_id);
            let label =
                format_picker_trigger_label(&self.picker_providers, current_sel.as_ref(), false);
            let pane_for_toggle = cx.entity().clone();
            let bid_toggle = target_bot_id.clone();
            let trigger_bounds = self.model_picker_trigger_bounds.clone();
            let model_probe = self.layout_probe.clone();
            right_actions = right_actions.child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .max_w(px(dim::legacy::D210))
                    .when_some(model_probe, |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock()
                                && let Some(b) = children.first().copied()
                            {
                                map.insert("bots-room-model-picker", b);
                            }
                        })
                    })
                    .child(render_model_picker_trigger(
                        "room-model-picker-btn",
                        label,
                        self.model_picker_open,
                        disabled,
                        palette,
                        trigger_bounds,
                        move |_, _, cx| {
                            let bid = bid_toggle.clone();
                            pane_for_toggle.update(cx, |this, cx| {
                                this.toggle_model_picker(&bid, cx);
                            });
                        },
                    ))
                    .when(
                        self.model_picker_open
                            && self
                                .model_picker_trigger_bounds
                                .lock()
                                .ok()
                                .and_then(|g| *g)
                                .is_none(),
                        |wrap| {
                            let popover =
                                self.build_model_picker_popover(&target_bot_id, palette, cx);
                            wrap.child(render_model_picker_fallback_overlay(popover))
                        },
                    ),
            );
        }

        let show_room_stop = should_render_room_composer_stop(
            is_running,
            &current_text,
            !self.pending_attachments.is_empty(),
            self.connected,
        );
        let send_probe = self.layout_probe.clone();
        let submit_variant_probe_key = if show_room_stop {
            "bots-room-stop-btn"
        } else {
            "bots-room-send-arrow-btn"
        };
        right_actions = right_actions.child(
            div()
                .flex_shrink_0()
                .when_some(send_probe, |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock()
                            && let Some(b) = children.first().copied()
                        {
                            map.insert("bots-room-send-btn", b);
                            map.insert(submit_variant_probe_key, b);
                        }
                    })
                })
                .child(if show_room_stop {
                    let halt_room_id = room.room_id.clone();
                    render_composer_stop_button(
                        "room-submit-btn",
                        palette,
                        cx.listener(move |this, _, _, _| {
                            this.dispatch_halt_room(halt_room_id.clone(), None);
                        }),
                    )
                    .flex_shrink_0()
                    .tooltip(build_room_hint_tooltip("대화 멈추기", palette))
                } else {
                    div()
                        .id("room-submit-btn")
                        .size(px(component_size::AVATAR_MD))
                        .flex_shrink_0()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(submit_style.bg)
                        .when_some(submit_style.border, |el, border_color| {
                            el.border_1().border_color(border_color)
                        })
                        .shadow(palette.lift_1())
                        .cursor_pointer()
                        .tooltip(build_room_hint_tooltip(submit_tooltip, palette))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_submit(cx);
                        }))
                        .child(icon_svg(
                            IconName::ArrowUp,
                            15.0,
                            Hsla::from(submit_style.fg),
                        ))
                }),
        );

        if let Some(delivery) = self.room_deliveries.get(&room.room_id) {
            let mut row = div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(space::S2U))
                .px(px(space::S3_5U))
                .pt(px(space::S1U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2));
            if delivery.sending {
                row = row.child("그룹 요청 처리 중…");
            } else if let Some(pending) = &delivery.pending {
                row = row
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock()
                                && let [_, retry, discard] = children.as_slice()
                            {
                                map.insert("room-send-retry", *retry);
                                map.insert("room-send-discard", *discard);
                            }
                        })
                    })
                    .child(format!("결과 미확인 · {}", pending.label));
                if self.connected
                    && !self.estop_active
                    && !self.busy
                    && self.host_mode == HostMode::Normal
                {
                    for (index, label) in ["같은 요청 다시 보내기", "기록 지우기"]
                        .into_iter()
                        .enumerate()
                    {
                        if index == 0 && pending.id.starts_with("damaged:") {
                            continue;
                        }
                        let id = pending.id.clone();
                        let rid = room.room_id.clone();
                        row = row.child(
                            div()
                                .id(("room-outbox", index))
                                .cursor_pointer()
                                .rounded(px(radius::PILL))
                                .px(px(space::S2U))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .text_color(rgb(palette.fg))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let action = if index == 0 {
                                        crate::room_outbox::Action::Retry(id.clone())
                                    } else {
                                        crate::room_outbox::Action::Discard(id.clone())
                                    };
                                    this.submit_room_action(rid.clone(), action);
                                    cx.notify();
                                }))
                                .child(label),
                        );
                    }
                }
            } else if let Some(error) = &delivery.error {
                row = row.child(error.clone());
            }
            if delivery.sending || delivery.pending.is_some() || delivery.error.is_some() {
                composer_card = composer_card.child(row);
            }
        }
        let composer_card = composer_card
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .border_0()
                    .px(px(space::S3_5U))
                    .pt(px(space::S3U))
                    .pb(px(space::S1U))
                    .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                        let delta_y = event.delta.pixel_delta(px(COMPOSER_LINE_HEIGHT_PX)).y;
                        this.scroll_composer_by(delta_y, cx);
                    }))
                    .child(BotsComposerInputHook {
                        pane: cx.entity().clone(),
                        palette,
                        text: current_text,
                        placeholder,
                        selected: self.composer.selected_range(),
                        cursor_utf8: self.composer.cursor_utf8(),
                        marked: self.composer.marked_range(),
                        focused: is_focused,
                        caret_visible,
                        disabled,
                        scroll_y: self.composer_scroll_y,
                    }),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .px(px(space::S3_5U))
                    .pt(px(space::S1_5U))
                    .pb(px(space::S3U))
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock() {
                                if let Some(b) = children.first().copied() {
                                    map.insert("bots-room-hint", b);
                                }
                                if let Some(b) = children.get(1).copied() {
                                    map.insert("bots-room-submit", b);
                                }
                            }
                        })
                    })
                    .child({
                        let mut hint_col = div()
                            .flex_1()
                            .min_w(px(dim::legacy::D160))
                            .max_w_full()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(space::S1_5U))
                            .when_some(self.layout_probe.clone(), |el, probe| {
                                el.on_children_prepainted(move |children, _, _| {
                                    if let Ok(mut map) = probe.lock()
                                        && children.len() >= 6
                                    {
                                        for (name, bounds) in
                                            ["room-steer", "room-queue", "room-stop-and-send"]
                                                .into_iter()
                                                .zip(&children[3..])
                                        {
                                            map.insert(name, *bounds);
                                        }
                                    }
                                })
                            })
                            .child(attach_btn)
                            .child(reply_pill);
                        let room_dd_id = room.room_id.clone();
                        let room_dd_active = self.room_deep_drill_enabled(&room_dd_id);
                        hint_col = hint_col.child(
                            div()
                                .id("room-deep-drill-toggle")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::legacy::PX9))
                                .py(px(space::S1U))
                                .rounded(px(radius::PILL))
                                .bg(if room_dd_active {
                                    rgb(palette.s3)
                                } else {
                                    rgb(palette.s2)
                                })
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(if room_dd_active {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line2)
                                })
                                .flex()
                                .items_center()
                                .gap(px(space::legacy::PX5))
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .font_weight(if room_dd_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if room_dd_active {
                                    rgb(palette.fg)
                                } else {
                                    rgb(palette.fg3)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_room_deep_drill(&room_dd_id, cx);
                                }))
                                .when(room_dd_active, |d| {
                                    d.child(
                                        div()
                                            .size(px(space::S1_5U))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(rgb(palette.ember)),
                                    )
                                })
                                .child(if room_dd_active {
                                    "딥 드릴 ON"
                                } else {
                                    "딥 드릴"
                                }),
                        );
                        if is_running {
                            let steer_room = room.clone();
                            let queue_room = room.clone();
                            let stop_send_room = room.clone();
                            hint_col = hint_col
                                .child(
                                    div()
                                        .id("room-send-mode-steer")
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::legacy::PX9))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::PILL))
                                        .bg(if steer_active {
                                            palette.tint_bg(palette.running)
                                        } else {
                                            rgb(palette.s2)
                                        })
                                        .border_1()
                                        .border_color(if steer_active {
                                            palette.tint_border(palette.running)
                                        } else {
                                            rgba(palette.line2)
                                        })
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .font_weight(if steer_active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if steer_active {
                                            rgb(palette.fg)
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .cursor_pointer()
                                        .tooltip(build_room_hint_tooltip(
                                            room_send_mode_tooltip_text(RoomSendMode::Steer),
                                            palette,
                                        ))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_room_send_mode(
                                                &steer_room,
                                                RoomSendMode::Steer,
                                            );
                                            cx.notify();
                                        }))
                                        .child("현재 턴 뒤 반영"),
                                )
                                .child(
                                    div()
                                        .id("room-send-mode-queue")
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::legacy::PX9))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::PILL))
                                        .bg(if queue_active {
                                            palette.tint_bg(palette.running)
                                        } else {
                                            rgb(palette.s2)
                                        })
                                        .border_1()
                                        .border_color(if queue_active {
                                            palette.tint_border(palette.running)
                                        } else {
                                            rgba(palette.line2)
                                        })
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .font_weight(if queue_active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if queue_active {
                                            rgb(palette.fg)
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .cursor_pointer()
                                        .tooltip(build_room_hint_tooltip(
                                            room_send_mode_tooltip_text(RoomSendMode::Queue),
                                            palette,
                                        ))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_room_send_mode(
                                                &queue_room,
                                                RoomSendMode::Queue,
                                            );
                                            cx.notify();
                                        }))
                                        .child("완료 후 대기"),
                                )
                                .child(
                                    div()
                                        .id("room-send-mode-stop-and-send")
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::legacy::PX9))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::PILL))
                                        .bg(if stop_send_active {
                                            danger_bg
                                        } else {
                                            rgb(palette.s2)
                                        })
                                        .border_1()
                                        .border_color(if stop_send_active {
                                            danger_border
                                        } else {
                                            rgba(palette.line2)
                                        })
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .font_weight(if stop_send_active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if stop_send_active {
                                            danger_fg
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .cursor_pointer()
                                        .tooltip(build_room_hint_tooltip(
                                            room_send_mode_tooltip_text(RoomSendMode::StopAndSend),
                                            palette,
                                        ))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_room_send_mode(
                                                &stop_send_room,
                                                RoomSendMode::StopAndSend,
                                            );
                                            cx.notify();
                                        }))
                                        .child("멈추고 새 지시"),
                                );
                        }
                        hint_col
                    })
                    .child(right_actions),
            );

        let mut composer_stack = div()
            .w_full()
            .max_w(px(THREAD_READING_MAX_WIDTH_PX))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .when_some(self.layout_probe.clone(), |el, probe| {
                let id = crate::composer::composer_probe_id(&composer_card);
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let (Some(key), Some(b)) = (id, children.first().copied()) {
                            map.insert(key, b);
                        }
                        if let Some(b) = children.get(1).copied() {
                            map.insert("bots-room-workspace-footer", b);
                        }
                    }
                })
            })
            .child(composer_card);

        if let Some(ws_label) = room.effective_workspace_label() {
            let ws_path_opt = room
                .workspace_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let shown_label = truncate_room_pill_label(&ws_label, 32);
            let tooltip_text = ws_path_opt
                .as_deref()
                .map(|p| format!("Finder에서 폴더 열기 · {p}"))
                .unwrap_or_else(|| format!("룸 작업 폴더 · {ws_label}"));
            let has_path = ws_path_opt.is_some();
            composer_stack = composer_stack.child(
                div()
                    .id("room-workspace-footer")
                    .w_full()
                    .px(px(space::S1_5U))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("room-workspace-footer-btn")
                            .max_w_full()
                            .overflow_hidden()
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX3))
                            .rounded(px(radius::SM))
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg3))
                            .when(has_path, |d| d.cursor_pointer())
                            .tooltip(build_room_hint_tooltip(tooltip_text, palette))
                            .when_some(ws_path_opt, |d, ws_path| {
                                d.on_click(cx.listener(move |this, _, _, _| {
                                    this.open_room_workspace_folder(&ws_path);
                                }))
                            })
                            .child(icon_svg(
                                IconName::Folder,
                                13.0,
                                Hsla::from(rgb(palette.fg3)),
                            ))
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(shown_label),
                            ),
                    ),
            );
        }

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(feed)
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .px(px(space::S6U))
                    .pt(px(spacing::COMPOSER_TOP_GAP_PX))
                    .pb(px(spacing::COMPOSER_BOTTOM_PAD_PX))
                    .flex()
                    .justify_center()
                    .child(composer_stack),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_composer_section(
        &self,
        bot: &BotListItemView,
        runs_len: usize,
        pack_copy: Option<&'static BuiltinPackCopy>,
        is_focused: bool,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let disabled = self.is_input_disabled();
        let has_text = !self.composer.text().is_empty() || !self.pending_attachments.is_empty();
        let can_submit = !disabled
            && (!self.composer.text().trim().is_empty() || !self.pending_attachments.is_empty())
            && !self.composer.is_composing();
        let (submit_bg, submit_fg) = primary_action_style(palette, can_submit);
        let current_text = self.composer.text().to_string();

        let placeholder: SharedString = if !self.connected {
            "원격 연결이 끊겨 새 봇 요청이 잠겨 있습니다.".into()
        } else if self.host_mode == HostMode::BootHold {
            "재개 대기 중이라 새 봇 실행이 잠겨 있습니다. 상단에서 먼저 재개해 주세요.".into()
        } else if matches!(self.host_mode, HostMode::Quarantine | HostMode::Adopting) {
            "격리 모드(읽기 전용)에서는 봇을 실행할 수 없습니다.".into()
        } else if self.estop_active || is_bot_estopped(bot) {
            "전체 정지가 켜져 있어 요청이 잠겨 있습니다.".into()
        } else if is_bot_archived(bot) {
            "숨김 상태의 봇입니다. 상단에서 다시 켠 뒤 말씀해 주세요.".into()
        } else if is_bot_paused(bot) {
            "멈춤 상태의 봇입니다. 상단에서 다시 켠 뒤 말씀해 주세요.".into()
        } else {
            format!("{}에게 바로 말해보세요…", display_bot_title(bot)).into()
        };

        let mut wrapper = div()
            .w_full()
            .max_w(px(THREAD_READING_MAX_WIDTH_PX))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U));

        if runs_len == 0
            && let Some(copy) = pack_copy
        {
            let mut chips = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .gap(px(space::S1_5U));
            for (idx, starter) in copy.starters.iter().enumerate() {
                let is_active_chip = current_text == *starter;
                let starter_text = *starter;
                chips = chips.child(
                    div()
                        .id(("bots-starter-chip", idx))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX5_5))
                        .rounded(px(radius::legacy::R10))
                        .bg(if is_active_chip {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s1)
                        })
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .border_1()
                        .border_color(if is_active_chip {
                            palette.active_border()
                        } else {
                            rgba(palette.line2)
                        })
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(if is_active_chip {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if disabled {
                            rgb(palette.fg4)
                        } else {
                            rgb(palette.fg2)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pick_starter(starter_text, window, cx);
                        }))
                        .when(is_active_chip, |d| {
                            d.child(
                                div()
                                    .size(px(space::S1_5U))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(rgb(palette.ember)),
                            )
                        })
                        .child(starter_text),
                );
            }

            wrapper = wrapper.child(chips);
        }

        let pane_for_attach = cx.entity().clone();
        let mut left_hints = div()
            .flex_1()
            .min_w(px(dim::legacy::D160))
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(render_attach_button(
                "bots-attach-btn",
                palette,
                disabled,
                move |_, cx| {
                    pane_for_attach.update(cx, |this, cx| {
                        this.open_attachment_picker(cx);
                    });
                },
            ))
            .child({
                let bot_for_dd = bot.clone();
                let dd_active = self.bot_deep_drill_enabled(bot);
                div()
                    .id("bots-deep-drill-toggle")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3))
                    .rounded(px(radius::PILL))
                    .bg(if dd_active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(if dd_active {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX5))
                    .text_size(px(type_scale::XS2))
                    .font_weight(if dd_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if disabled {
                        rgb(palette.fg4)
                    } else if dd_active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !disabled {
                            this.toggle_bot_deep_drill(&bot_for_dd, cx);
                        }
                    }))
                    .when(dd_active, |d| {
                        d.child(
                            div()
                                .size(px(space::S1_5U))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(rgb(palette.ember)),
                        )
                    })
                    .child(if dd_active {
                        "딥 드릴 ON"
                    } else {
                        "딥 드릴"
                    })
            })
            .child({
                let on_open_new_session = self.callbacks.on_open_new_session.clone();
                div()
                    .id("bots-open-coding-session-btn")
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if disabled {
                        rgb(palette.fg4)
                    } else {
                        rgb(palette.fg2)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        if !disabled {
                            on_open_new_session();
                        }
                    })
                    .child("코딩 세션으로")
            });

        if has_text {
            left_hints = left_hints.child(
                div()
                    .id("bots-clear-prompt-btn")
                    .px(px(space::legacy::PX7))
                    .py(px(space::legacy::PX3))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if disabled {
                        rgb(palette.fg4)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clear_prompt(cx);
                    }))
                    .child("비우기"),
            );
        }

        if self.estop_active || is_bot_estopped(bot) {
            left_hints =
                left_hints.child(status_pill(palette, "⊘", "전체 정지", StatusTone::Failed));
        } else if is_bot_archived(bot) {
            left_hints = left_hints.child(status_pill(palette, "▣", "숨김", StatusTone::Refusal));
        } else if is_bot_paused(bot) {
            left_hints = left_hints.child(status_pill(
                palette,
                "⏸",
                "일시 중지됨",
                StatusTone::Refusal,
            ));
        }

        let drop_border = palette.active_border();
        let drop_bg = palette.tint_bg(palette.ember);
        let pane_for_remove = cx.entity().clone();
        let mut card = render_composer_card(palette, is_focused && !disabled)
            .id("bots-composer-card")
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                if disabled {
                    style
                } else {
                    style.border_color(drop_border).bg(drop_bg)
                }
            })
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_attachment_paths(paths.paths(), cx);
            }));

        let mcp_servers = self
            .mcp_preview_by_bot
            .get(&bot.bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if let Some(mcp_tray) = render_mcp_preview_tray("bots-mcp-preview", mcp_servers, palette) {
            card = card.child(mcp_tray);
        }
        let integrations = self
            .integrations_by_bot
            .get(&bot.bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let browser_state = self.browser_state_by_bot.get(&bot.bot_id);
        let extra_tools = collect_extra_enabled_bot_tools(integrations, browser_state, mcp_servers);
        if let Some(extra_tray) = render_bot_enabled_tools_tray(&extra_tools, palette) {
            card = card.child(extra_tray);
        }

        if let Some(chips) = render_attachment_chips(
            "bots-attach",
            &self.pending_attachments,
            palette,
            disabled,
            move |path, _, cx| {
                pane_for_remove.update(cx, |this, cx| {
                    this.remove_attachment(&path, cx);
                });
            },
        ) {
            card = card.child(chips);
        }

        let card = card
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .border_0()
                    .px(px(space::S3_5U))
                    .pt(px(space::S3U))
                    .pb(px(space::S1U))
                    .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                        let delta_y = event.delta.pixel_delta(px(COMPOSER_LINE_HEIGHT_PX)).y;
                        this.scroll_composer_by(delta_y, cx);
                    }))
                    .child(BotsComposerInputHook {
                        pane: cx.entity().clone(),
                        palette,
                        text: current_text,
                        placeholder,
                        selected: self.composer.selected_range(),
                        cursor_utf8: self.composer.cursor_utf8(),
                        marked: self.composer.marked_range(),
                        focused: is_focused,
                        caret_visible,
                        disabled,
                        scroll_y: self.composer_scroll_y,
                    }),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .px(px(space::S3_5U))
                    .pt(px(space::S1_5U))
                    .pb(px(space::S3U))
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock() {
                                if let Some(b) = children.first().copied() {
                                    map.insert("bots-composer-hints", b);
                                }
                                if let Some(b) = children.get(1).copied() {
                                    map.insert("bots-composer-actions", b);
                                }
                            }
                        })
                    })
                    .child(left_hints)
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2_5U))
                            .when(!self.picker_providers.is_empty(), |d| {
                                let bot_id_for_sel = bot.bot_id.clone();
                                let current_sel =
                                    self.effective_bot_model_selection(&bot_id_for_sel);
                                let label = format_picker_trigger_label(
                                    &self.picker_providers,
                                    current_sel.as_ref(),
                                    false,
                                );
                                let pane_for_toggle = cx.entity().clone();
                                let bid_toggle = bot.bot_id.clone();
                                let trigger_bounds = self.model_picker_trigger_bounds.clone();
                                d.child(
                                    div()
                                        .relative()
                                        .child(render_model_picker_trigger(
                                            "bots-model-picker-btn",
                                            label,
                                            self.model_picker_open,
                                            disabled,
                                            palette,
                                            trigger_bounds,
                                            move |_, _, cx| {
                                                let bid = bid_toggle.clone();
                                                pane_for_toggle.update(cx, |this, cx| {
                                                    this.toggle_model_picker(&bid, cx);
                                                });
                                            },
                                        ))
                                        .when(
                                            self.model_picker_open
                                                && self
                                                    .model_picker_trigger_bounds
                                                    .lock()
                                                    .ok()
                                                    .and_then(|g| *g)
                                                    .is_none(),
                                            |wrap| {
                                                let popover = self.build_model_picker_popover(
                                                    &bot.bot_id,
                                                    palette,
                                                    cx,
                                                );
                                                wrap.child(render_model_picker_fallback_overlay(
                                                    popover,
                                                ))
                                            },
                                        ),
                                )
                            })
                            .child(
                                if should_render_bot_composer_stop(
                                    self.is_active_bot_working_turn(bot),
                                    self.composer.text(),
                                    !self.pending_attachments.is_empty(),
                                ) {
                                    let stop_bot_id = bot.bot_id.clone();
                                    render_composer_stop_button(
                                        "bots-run-submit-btn",
                                        palette,
                                        cx.listener(move |this, _, _, cx| {
                                            this.stop_bot_working_turn(&stop_bot_id, cx);
                                        }),
                                    )
                                    .flex_shrink_0()
                                } else {
                                    div()
                                        .id("bots-run-submit-btn")
                                        .size(px(space::S7U))
                                        .rounded(px(radius::MD))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(submit_bg)
                                        .hover(|s| s.shadow(palette.lift_2()))
                                        .active(|s| s.shadow(palette.lift_1()))
                                        .shadow(palette.lift_1())
                                        .flex_shrink_0()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trigger_submit(cx);
                                        }))
                                        .child(icon_svg(
                                            if self.busy {
                                                IconName::ArrowUp
                                            } else {
                                                IconName::ChevronRight
                                            },
                                            15.0,
                                            Hsla::from(submit_fg),
                                        ))
                                },
                            ),
                    ),
            );

        div()
            .flex_shrink_0()
            .w_full()
            .px(px(space::S6U))
            .pt(px(spacing::COMPOSER_TOP_GAP_PX))
            .pb(px(spacing::COMPOSER_BOTTOM_PAD_PX))
            .flex()
            .justify_center()
            .child(
                wrapper
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        let id = crate::composer::composer_probe_id(&card);
                        el.on_children_prepainted(move |children, _, _| {
                            if let (Some(key), Some(b)) = (id, children.last().copied())
                                && let Ok(mut map) = probe.lock()
                            {
                                map.insert(key, b);
                            }
                        })
                    })
                    .child(card),
            )
    }

    fn render_bot_instructions_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
        _cx: &mut Context<Self>,
    ) -> gpui::Div {
        let settings = self
            .settings_by_bot
            .get(&bot.bot_id)
            .map(|(_, settings)| settings);
        let instructions = settings
            .and_then(|settings| settings.instructions_md.as_deref())
            .filter(|text| !text.trim().is_empty());
        let preview = instructions.map_or_else(
            || {
                if settings.is_some() {
                    "등록된 지침 없음"
                } else {
                    "지침 불러오는 중…"
                }
                .to_string()
            },
            |text| {
                let prefix = truncate_utf8_chars(text, 180);
                let mut preview = prefix.split_whitespace().collect::<Vec<_>>().join(" ");
                if prefix.len() < text.len() {
                    preview.push('…');
                }
                preview
            },
        );
        let title = |label| {
            div()
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(label)
        };
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(title("상세 지침 · 프롬프트"))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .line_clamp(3)
                    .child(preview),
            );

        if settings.is_some() {
            let bot_id = bot.bot_id.clone();
            let on_edit = self.callbacks.on_edit_bot_instructions.clone();
            let draft = instructions.unwrap_or_default().to_string();
            let button = |id| {
                div()
                    .id(id)
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|style| style.bg(rgb(palette.s3)))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
            };
            let buttons = div()
                .flex()
                .flex_wrap()
                .gap(px(space::S1U))
                .when_some(instructions.map(str::to_string), |row, content| {
                    row.child(
                        button("copy-bot-instructions")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(content.clone()))
                            })
                            .child("복사"),
                    )
                })
                .when(
                    !self.updating_execution_modes.contains(&bot.bot_id),
                    |row| {
                        row.child(
                            button("edit-bot-instructions")
                                .on_click(move |_, _, _| on_edit(bot_id.clone(), draft.clone()))
                                .child("편집"),
                        )
                    },
                );
            card = card.child(buttons);
        }
        card
    }

    fn render_bot_tone_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let tone_entry = self.tone_files_by_bot.get(&bot.bot_id);
        let tone_file = tone_entry.and_then(|entry| entry.as_ref());
        let status_line = match tone_file {
            Some(tone) => {
                let preview = truncate_utf8_chars(tone.content.trim(), 120);
                let snippet = preview.split_whitespace().collect::<Vec<_>>().join(" ");
                format!("{} ({} B) · {}", tone.file_name, tone.bytes, snippet)
            }
            None if tone_entry.is_some() => "등록된 말투 파일 없음".to_string(),
            None => "말투 파일 불러오는 중…".to_string(),
        };
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("말투 파일 (Tone)"),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .line_clamp(2)
                    .child(status_line),
            );

        if tone_entry.is_some() {
            let bot_id_upload = bot.bot_id.clone();
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            let mut buttons = div().flex().flex_wrap().gap(px(space::S1U)).child(
                div()
                    .id("upload-bot-tone")
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|style| style.bg(rgb(palette.s3)))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_bot_tone_picker(bot_id_upload.clone(), cx);
                    }))
                    .child("파일 업로드 (.md/.txt)"),
            );
            if let (Some(_), Some(on_remove)) = (tone_file, self.on_remove_bot_tone.clone()) {
                let bot_id_remove = bot.bot_id.clone();
                buttons = buttons.child(
                    div()
                        .id("remove-bot-tone")
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(danger_bg)
                        .border_1()
                        .border_color(danger_border)
                        .text_size(px(type_scale::XS2))
                        .text_color(danger_fg)
                        .cursor_pointer()
                        .on_click(move |_, _, _| on_remove(bot_id_remove.clone()))
                        .child("제거"),
                );
            }
            card = card.child(buttons);
        }
        card
    }

    fn render_bot_skills_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let skills_entry = self.skills_by_bot.get(&bot.bot_id);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let bot_id_import = bot.bot_id.clone();
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child("스킬 패키지 (Skills)"),
                    )
                    .child(
                        div()
                            .id("import-bot-skill-zip")
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|style| style.bg(rgb(palette.s3)))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_bot_skill_zip_picker(bot_id_import.clone(), cx);
                            }))
                            .child("ZIP 가져오기"),
                    ),
            );

        match skills_entry {
            None => {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("스킬 목록 불러오는 중…"),
                );
            }
            Some(skills) if skills.is_empty() => {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("등록된 스킬 없음"),
                );
            }
            Some(skills) => {
                for (idx, skill) in skills.iter().enumerate() {
                    let bot_id_unpin = bot.bot_id.clone();
                    let skill_id_unpin = skill.skill_id.clone();
                    let on_unpin = self.on_unpin_bot_skill.clone();
                    let badge = if skill.origin.trim().is_empty() {
                        "pinned".to_string()
                    } else {
                        format!("{} · pinned", skill.origin)
                    };
                    let mut row = div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .p(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .child(format!("{} ({})", skill.name, badge)),
                                )
                                .when(!skill.description.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg3))
                                            .line_clamp(1)
                                            .child(skill.description.clone()),
                                    )
                                }),
                        );
                    if let Some(unpin_cb) = on_unpin {
                        row = row.child(
                            div()
                                .id(("unpin-bot-skill", idx))
                                .px(px(space::S2U))
                                .py(px(space::S1U))
                                .rounded(px(radius::SM))
                                .bg(danger_bg)
                                .border_1()
                                .border_color(danger_border)
                                .text_size(px(type_scale::XS2))
                                .text_color(danger_fg)
                                .cursor_pointer()
                                .on_click(move |_, _, _| {
                                    unpin_cb(bot_id_unpin.clone(), skill_id_unpin.clone())
                                })
                                .child("해제"),
                        );
                    }
                    card = card.child(row);
                }
            }
        }
        card
    }

    fn render_inspector_subagent_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let config = self.effective_subagent_config(
            &self
                .subagent_configs_by_bot
                .get(&bot.bot_id)
                .cloned()
                .unwrap_or_default(),
        );
        let editor_open = self.subagent_editor_open_by_bot.contains(&bot.bot_id);
        let providers = filter_subagent_providers_for_mode(
            &self.registry,
            &self.effective_subagent_providers(),
            &config.mode,
        );
        let mode_label = match config.mode.as_str() {
            "off" => "끄기",
            "manual" => "직접 지정",
            _ => "자동 (구독 2개 이상)",
        };
        let badge = format_bot_subagent_badge(&config);
        let bot_id_toggle = bot.bot_id.clone();

        let mut card = div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child("서브 에이전트 · 한도 전환"),
                    )
                    .child(
                        div()
                            .id("bots-subagent-edit-toggle")
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX3))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.subagent_editor_open_by_bot.remove(&bot_id_toggle) {
                                    this.subagent_editor_open_by_bot
                                        .insert(bot_id_toggle.clone());
                                    this.maybe_auto_refresh_subagent_slots_for_bot(
                                        &bot_id_toggle,
                                        cx,
                                    );
                                }
                                cx.notify();
                            }))
                            .child(if editor_open { "접기" } else { "편집" }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .when_some(badge, |row, (label, tone)| {
                        row.child(status_pill(palette, "◈", label, tone))
                    })
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(format!(
                                "{mode_label} · 최대 {}개{}",
                                config.max_concurrency,
                                if config.failover_on_limit {
                                    " · 한도 자동 전환"
                                } else {
                                    ""
                                }
                            )),
                    ),
            );

        if !config.sub_agents.is_empty() && !editor_open {
            let mut slots_preview = render_wrap_chip_row();
            for spec in &config.sub_agents {
                if let Some(label) = format_bot_model_badge(
                    &self.registry,
                    Some(&spec.harness),
                    spec.model.as_deref(),
                ) {
                    let full = match spec.effort.as_deref() {
                        Some(eff) => format!("{label} · {}", effort_label_ko(eff)),
                        None => label,
                    };
                    slots_preview = slots_preview.child(render_bot_model_badge(&full, palette));
                }
            }
            card = card.child(slots_preview);
        }

        if !editor_open {
            return card;
        }

        let mut mode_pills = render_wrap_chip_row();
        for (idx, (wire, label)) in [
            ("auto", "자동 (구독 2개 이상)"),
            ("manual", "직접 지정"),
            ("off", "끄기"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = config.mode == wire;
            let bid = bot.bot_id.clone();
            mode_pills = mode_pills.child(
                div()
                    .id(("bots-insp-subagent-mode", idx))
                    .flex_shrink_0()
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.mutate_bot_subagent_config(&bid, cx, |cfg, catalog| {
                            cfg.mode = wire.to_string();
                            if wire == "manual"
                                && cfg.sub_agents.is_empty()
                                && let Some(prov) = catalog.first()
                            {
                                cfg.sub_agents.push(BotSubagentSpec {
                                    harness: prov.id.clone(),
                                    model: prov.models.first().map(|m| m.id.clone()),
                                    ..Default::default()
                                });
                            }
                        });
                        this.maybe_auto_refresh_subagent_slots_for_bot(&bid, cx);
                    }))
                    .child(label),
            );
        }
        card = card.child(mode_pills);

        if config.mode == "off" {
            return card;
        }

        let bid_failover = bot.bot_id.clone();
        let failover_on = config.failover_on_limit;
        let mut conc_row = div().flex().items_center().gap(px(space::S1U));
        for count in 1u8..=3 {
            let active = config.max_concurrency == count;
            let bid_c = bot.bot_id.clone();
            conc_row = conc_row.child(
                div()
                    .id(("bots-insp-subagent-conc", count as usize))
                    .flex_shrink_0()
                    .px(px(space::legacy::PX7))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.mutate_bot_subagent_config(&bid_c, cx, |cfg, _| {
                            cfg.max_concurrency = count;
                        });
                    }))
                    .child(format!("{count}")),
            );
        }

        card = card.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .id("bots-insp-subagent-failover")
                        .flex_shrink_0()
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX3))
                        .rounded(px(radius::SM))
                        .bg(if failover_on {
                            rgb(palette.s2)
                        } else {
                            crate::theme::transparent()
                        })
                        .border_1()
                        .border_color(if failover_on {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(if failover_on {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg3)
                        })
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mutate_bot_subagent_config(&bid_failover, cx, |cfg, _| {
                                cfg.failover_on_limit = !cfg.failover_on_limit;
                            });
                        }))
                        .child(if failover_on {
                            "✓ 한도 자동 전환"
                        } else {
                            "한도 자동 전환"
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.fg3))
                                .whitespace_nowrap()
                                .child("동시 실행"),
                        )
                        .child(conc_row),
                ),
        );

        for (slot_ix, spec) in config.sub_agents.iter().enumerate() {
            let spec_norm = self
                .registry
                .normalize_or_raw(&spec.harness)
                .to_ascii_lowercase();
            let mut slot_prov = render_wrap_chip_row();
            for (p_ix, prov) in providers.iter().enumerate() {
                let active = self
                    .registry
                    .normalize_or_raw(&prov.id)
                    .eq_ignore_ascii_case(&spec_norm);
                let bid = bot.bot_id.clone();
                let pid = prov.id.clone();
                let first_model = prov.models.first().map(|m| m.id.clone());
                slot_prov = slot_prov.child(
                    div()
                        .id(("bots-insp-slot-prov", slot_ix * 32 + p_ix))
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .bg(if active {
                            rgb(palette.s2)
                        } else {
                            crate::theme::transparent()
                        })
                        .border_1()
                        .border_color(if active {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(if active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg3)
                        })
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next_h = pid.clone();
                            let refresh_h = pid.clone();
                            let next_m = first_model.clone();
                            this.mutate_bot_subagent_config(&bid, cx, |cfg, _| {
                                if let Some(slot) = cfg.sub_agents.get_mut(slot_ix) {
                                    switch_subagent_slot_harness(slot, next_h, next_m);
                                }
                            });
                            this.maybe_auto_refresh_subagent_models(&refresh_h, cx);
                        }))
                        .child(prov.display_name.clone()),
                );
            }

            let selected_provider =
                find_subagent_provider(&self.registry, &providers, &spec.harness);
            let models = selected_provider
                .map(|p| p.models.as_slice())
                .unwrap_or(&[]);
            let models_refreshing = self.is_subagent_provider_refreshing(&spec.harness);
            let models_notice = subagent_models_status_notice(selected_provider, models_refreshing);
            let refresh_pid = selected_provider
                .map(|p| p.id.clone())
                .unwrap_or_else(|| spec_norm.clone());
            let mut slot_models = render_wrap_chip_row();
            let default_model_active = spec.model.is_none();
            let bid_def = bot.bot_id.clone();
            slot_models = slot_models.child(
                div()
                    .id(("bots-insp-slot-model-default", slot_ix))
                    .flex_shrink_0()
                    .px(px(space::S1_5U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(if default_model_active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .border_1()
                    .border_color(if default_model_active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS3))
                    .text_color(if default_model_active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let registry = this.registry.clone();
                        this.mutate_bot_subagent_config(&bid_def, cx, |cfg, catalog| {
                            if let Some(slot) = cfg.sub_agents.get_mut(slot_ix) {
                                slot.model = None;
                                let prov =
                                    find_subagent_provider(&registry, catalog, &slot.harness);
                                let allowed = subagent_effort_choices_for_slot(
                                    &registry,
                                    prov,
                                    &slot.harness,
                                    None,
                                );
                                if slot.effort.as_deref().is_some_and(|eff| {
                                    !allowed.iter().any(|(wire, _)| wire.as_deref() == Some(eff))
                                }) {
                                    slot.effort = None;
                                }
                            }
                        });
                    }))
                    .child("기본"),
            );
            for (m_ix, model) in models.iter().enumerate() {
                let active = spec.model.as_deref() == Some(model.id.as_str());
                let bid = bot.bot_id.clone();
                let mid = model.id.clone();
                let model_efforts = model.efforts.clone();
                slot_models = slot_models.child(
                    div()
                        .id(("bots-insp-slot-model", slot_ix * 32 + m_ix))
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .bg(if active {
                            rgb(palette.s2)
                        } else {
                            crate::theme::transparent()
                        })
                        .border_1()
                        .border_color(if active {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS3))
                        .text_color(if active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg3)
                        })
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let m = mid.clone();
                            let allowed = model_efforts.clone();
                            this.mutate_bot_subagent_config(&bid, cx, |cfg, _| {
                                if let Some(slot) = cfg.sub_agents.get_mut(slot_ix) {
                                    slot.model = Some(m);
                                    if slot.effort.as_deref().is_some_and(|eff| {
                                        allowed.is_empty()
                                            || !allowed.iter().any(|candidate| candidate == eff)
                                    }) {
                                        slot.effort = None;
                                    }
                                }
                            });
                        }))
                        .child(model.label.clone()),
                );
            }

            let effort_choices = subagent_effort_choices_for_slot(
                &self.registry,
                selected_provider,
                &spec.harness,
                spec.model.as_deref(),
            );
            let show_effort_row = !effort_choices.is_empty();
            let mut slot_efforts = render_wrap_chip_row();
            for (e_ix, (wire, label)) in effort_choices.into_iter().enumerate() {
                let active = spec.effort.as_deref() == wire.as_deref();
                let bid = bot.bot_id.clone();
                slot_efforts = slot_efforts.child(
                    div()
                        .id(("bots-insp-slot-effort", slot_ix * 16 + e_ix))
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .bg(if active {
                            rgb(palette.s2)
                        } else {
                            crate::theme::transparent()
                        })
                        .border_1()
                        .border_color(if active {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS3))
                        .text_color(if active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg3)
                        })
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next_effort = wire.clone();
                            this.mutate_bot_subagent_config(&bid, cx, |cfg, _| {
                                if let Some(slot) = cfg.sub_agents.get_mut(slot_ix) {
                                    slot.effort = next_effort;
                                }
                            });
                        }))
                        .child(label),
                );
            }

            let bid_remove = bot.bot_id.clone();
            let slot_models_block = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg3))
                                .child("모델"),
                        )
                        .when(!refresh_pid.is_empty(), |row| {
                            let pid_refresh = refresh_pid.clone();
                            row.child(
                                div()
                                    .id(("bots-insp-slot-refresh-models", slot_ix))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S1_5U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::legacy::T9_5))
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.trigger_subagent_model_refresh(&pid_refresh, true, cx);
                                    }))
                                    .child(if models_refreshing {
                                        "불러오는 중..."
                                    } else {
                                        "모델 새로고침"
                                    }),
                            )
                        }),
                )
                .child(slot_models)
                .when_some(models_notice, |section, msg| {
                    section.child(
                        div()
                            .w_full()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(msg),
                    )
                });
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .p(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("슬롯 #{}", slot_ix + 1)),
                            )
                            .child(
                                div()
                                    .id(("bots-insp-slot-remove", slot_ix))
                                    .px(px(space::S1_5U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.mutate_bot_subagent_config(
                                            &bid_remove,
                                            cx,
                                            |cfg, _| {
                                                if slot_ix < cfg.sub_agents.len() {
                                                    cfg.sub_agents.remove(slot_ix);
                                                }
                                            },
                                        );
                                    }))
                                    .child("삭제"),
                            ),
                    )
                    .child(slot_prov)
                    .child(slot_models_block)
                    .when(show_effort_row, |slot_card| slot_card.child(slot_efforts)),
            );
        }

        if config.sub_agents.len() < 3 {
            let bid_add = bot.bot_id.clone();
            card = card.child(
                div()
                    .id("bots-insp-subagent-add")
                    .w_full()
                    .py(px(space::legacy::PX5))
                    .px(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s1))
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_center()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let registry = this.registry.clone();
                        let mut added_harness: Option<String> = None;
                        this.mutate_bot_subagent_config(&bid_add, cx, |cfg, catalog| {
                            if cfg.sub_agents.len() >= 3 {
                                return;
                            }
                            let eligible =
                                filter_subagent_providers_for_mode(&registry, catalog, &cfg.mode);
                            if eligible.is_empty() {
                                return;
                            }
                            let next_ix = cfg.sub_agents.len();
                            let Some(prov) = eligible.get(next_ix % eligible.len()) else {
                                return;
                            };
                            added_harness = Some(prov.id.clone());
                            cfg.sub_agents.push(BotSubagentSpec {
                                harness: prov.id.clone(),
                                model: prov.models.first().map(|m| m.id.clone()),
                                ..Default::default()
                            });
                        });
                        if let Some(harness) = added_harness {
                            this.maybe_auto_refresh_subagent_models(&harness, cx);
                        }
                    }))
                    .child("+ 서브 에이전트 추가"),
            );
        }

        card
    }

    fn render_inspector_column(
        &self,
        bot: &BotListItemView,
        runs: &[BotRunItemView],
        inspector_w: f32,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pack_copy = resolve_builtin_pack_copy(bot);

        let top_bar = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .px(px(space::S3_5U))
            .py(px(space::S2_5U))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child("봇 설정"),
            )
            .child(
                div()
                    .id("bots-inspector-close-btn")
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::legacy::R6))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inspector_open = false;
                        cx.notify();
                    }))
                    .child("닫기"),
            );

        let mut tab_bar = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .px(px(space::S3U))
            .py(px(space::S2U))
            .border_b_1()
            .border_color(rgba(palette.line));

        for (idx, tab) in BotsInspectorTab::ALL.iter().copied().enumerate() {
            let active = self.inspector_tab == tab;
            tab_bar = tab_bar.child(
                div()
                    .id(("bots-inspector-tab", idx))
                    .flex_1()
                    .min_w_0()
                    .py(px(space::legacy::PX5))
                    .px(px(space::S1U))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .border_1()
                    .border_color(if active {
                        rgba(palette.line2)
                    } else {
                        crate::theme::transparent()
                    })
                    .text_center()
                    .text_size(px(type_scale::XS2))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.inspector_tab = tab;
                        cx.notify();
                    }))
                    .child(tab.label()),
            );
        }

        let on_open_mcp = self.callbacks.on_open_mcp_settings.clone();
        let mcp_link_card = div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex_1()
                    .min_w(px(dim::legacy::D130))
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg2))
                            .child("도구 연결 (MCP)"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child("마켓플레이스에서 검증된 MCP 도구를 연결합니다."),
                    ),
            )
            .child(
                div()
                    .id("bots-open-mcp-marketplace")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::legacy::R8))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        on_open_mcp();
                    })
                    .child("연결 관리 →"),
            );

        let mut body_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .px(px(space::S3_5U))
            .py(px(space::S3_5U));

        body_col = match self.inspector_tab {
            BotsInspectorTab::Overview => body_col
                .child(self.render_bot_instructions_card(bot, palette, cx))
                .child(self.render_bot_tone_card(bot, palette, cx))
                .child(self.render_bot_skills_card(bot, palette, cx))
                .child(self.render_inspector_subagent_card(bot, palette, cx))
                .child(render_inspector_summary_card(
                    bot,
                    runs,
                    self.approval_cards_for_bot(&bot.bot_id),
                    palette,
                ))
                .child(mcp_link_card)
                .child(self.render_channel_bindings_card(bot, palette))
                .child(self.render_schedules_card(bot, palette))
                .child(self.render_workflows_card(bot, palette))
                .child(render_inspector_description_card(bot, pack_copy, palette))
                .child(self.render_diagnostics_card(bot, runs, palette, cx))
                .child(self.render_delete_bot_card(bot, palette)),
            BotsInspectorTab::Permissions => body_col
                .child(self.render_approval_mode_card(bot, palette))
                .child(self.render_write_mode_card(bot, palette))
                .child(self.render_browser_capability_card(bot, palette, cx))
                .child(render_inspector_permissions_summary_card(bot, palette)),
            BotsInspectorTab::History => {
                body_col.child(render_inspector_history_card(runs, palette))
            }
        };

        let scroll_body = crate::ui_components::render_block_scroll_viewport(
            "bots-inspector-scroll",
            &self.inspector_scroll,
            body_col,
        );

        div()
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(palette.s1))
            .border_l_1()
            .border_color(rgba(palette.line))
            .overflow_hidden()
            .child(top_bar)
            .child(tab_bar)
            .child(scroll_body)
            .with_animation(
                "bots-inspector-slide",
                Animation::new(motion::DUR_3).with_easing(motion::spring_ease_out),
                move |this, delta| {
                    this.w(px(inspector_w
                        * (motion::legacy::RATIO0_72
                            + motion::legacy::RATIO0_28 * delta)))
                        .opacity(opacity::legacy::O0_35 + opacity::legacy::O0_65 * delta)
                },
            )
    }

    fn render_delete_bot_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let busy = self.busy;
        let bot_id = bot.bot_id.clone();
        let on_delete_bot = self.callbacks.on_delete_bot.clone();

        div()
            .w_full()
            .flex_shrink_0()
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(danger_border)
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(danger_fg)
                    .child("위험 영역"),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::legacy::LH_17))
                    .text_color(rgb(palette.fg3))
                    .child("이 봇을 삭제하면 활성 봇 목록과 멘션 후보에서 제거됩니다."),
            )
            .child(
                div()
                    .id("bots-inspector-delete-btn")
                    .w_full()
                    .h(px(component_size::AVATAR_MD))
                    .px(px(space::S3U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .hover(|s| if busy { s } else { s.shadow(palette.lift_2()) })
                    .active(|s| if busy { s } else { s.shadow(palette.lift_1()) })
                    .shadow(palette.lift_1())
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(space::S1_5U))
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(danger_fg)
                    .when(busy, |d| d.opacity(opacity::MUTED))
                    .when(!busy, |d| {
                        d.cursor_pointer().on_click(move |_, _, _| {
                            on_delete_bot(bot_id.clone());
                        })
                    })
                    .child(icon_svg(IconName::Trash, 12.0, danger_fg.into()))
                    .child("봇 삭제"),
            )
    }

    pub(crate) fn render_write_mode_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let current = BotWriteMode::from_wire(bot.write_mode.as_deref());
        let busy = self.busy;

        let mut seg = div()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .p(px(space::S1U))
            .rounded(px(radius::legacy::R8))
            .bg(rgb(palette.bg))
            .border_1()
            .border_color(rgba(palette.line));

        for (idx, mode) in BotWriteMode::ALL.iter().copied().enumerate() {
            let active = mode == current;
            let on_set = self.on_set_write_mode.clone();
            let bot_id = bot.bot_id.clone();
            seg = seg.child(
                div()
                    .id(("bots-write-mode", idx))
                    .w_full()
                    .py(px(space::S1_5U))
                    .px(px(space::S2U))
                    .rounded(px(radius::legacy::R6))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .border_1()
                    .border_color(if active {
                        palette.tint_border(palette.tone_hex(mode.tone()))
                    } else {
                        crate::theme::transparent()
                    })
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        if !busy && let Some(cb) = on_set.as_ref() {
                            cb(bot_id.clone(), mode.wire_value().to_string());
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S1_5U))
                            .text_size(px(type_scale::legacy::T11_5))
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
                            .child(mode.label())
                            .when(active, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .size(px(space::S1_5U))
                                        .rounded_full()
                                        .bg(rgb(palette.tone_hex(mode.tone()))),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child(mode.description()),
                    ),
            );
        }

        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock()
                        && let Some(b) = children.get(1).copied()
                    {
                        map.insert("bots-write-mode-seg", b);
                    }
                })
            })
            .child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("파일 수정 권한"),
            )
            .child(seg)
            .children(render_effective_write_scope(
                BotWriteMode::from_wire(bot.write_mode.as_deref()),
                bot.effective_write_scope.as_ref(),
                write_scope_session_note(
                    BotWriteMode::from_wire(bot.write_mode.as_deref()),
                    is_default_deep_drill_bot(bot),
                    self.bot_deep_drill_enabled(bot),
                ),
                palette,
                self.layout_probe.clone(),
            ))
    }

    fn render_approval_mode_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let current = BotApprovalMode::from_bot(bot.approval_mode.as_deref(), bot.autonomy_level);
        let busy = self.busy;

        let mut seg = div()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .p(px(space::S1U))
            .rounded(px(radius::legacy::R8))
            .bg(rgb(palette.bg))
            .border_1()
            .border_color(rgba(palette.line));

        for (idx, mode) in BotApprovalMode::ALL.iter().copied().enumerate() {
            let active = mode == current;
            let on_set = self.callbacks.on_set_approval_mode.clone();
            let bot_id = bot.bot_id.clone();
            seg = seg.child(
                div()
                    .id(("bots-approval-mode", idx))
                    .w_full()
                    .py(px(space::S1_5U))
                    .px(px(space::S2U))
                    .rounded(px(radius::legacy::R6))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .border_1()
                    .border_color(if active {
                        palette.tint_border(palette.tone_hex(mode.tone()))
                    } else {
                        crate::theme::transparent()
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .text_size(px(type_scale::XS2))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        if !busy {
                            on_set(
                                bot_id.clone(),
                                mode.wire_value().to_string(),
                                mode.autonomy_level(),
                            );
                        }
                    })
                    .child(mode.label())
                    .when(active, |d| {
                        d.child(
                            div()
                                .size(px(space::S1_5U))
                                .rounded_full()
                                .bg(rgb(palette.tone_hex(mode.tone()))),
                        )
                    }),
            );
        }

        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg3))
                            .child("권한 기준"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg4))
                            .child("4단계"),
                    ),
            )
            .child(seg)
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(current.description()),
            )
    }

    fn render_channel_bindings_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let bindings = self
            .bindings_by_bot
            .get(&bot.bot_id)
            .cloned()
            .unwrap_or_default();
        let on_open_connections = self.callbacks.on_open_connections.clone();
        let on_upsert = self.callbacks.on_upsert_binding.clone();
        let on_delete = self.callbacks.on_delete_binding.clone();
        let gate_blocked = self.estop_active || self.host_mode != HostMode::Normal || self.busy;

        let mut card = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .max_w_full()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg3))
                            .child("연결된 채널"),
                    )
                    .child(
                        div()
                            .id("bots-open-connections-link")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::SM))
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .active(|s| s.bg(rgb(palette.s3)))
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_open_connections())
                            .child("채널 관리 →"),
                    ),
            );

        let integrations = self
            .integrations_by_bot
            .get(&bot.bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        if self.available_connectors.is_empty() && integrations.is_empty() {
            return card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg4))
                    .child("등록된 채널이나 연동 서버가 없습니다. 상단 '채널 관리 →'에서 먼저 연결하세요."),
            );
        }

        for (ix, conn) in self.available_connectors.iter().enumerate() {
            let bound = bindings.iter().find(|b| b.connector_id == conn.id);
            let mode_label = bound.map(|b| b.mode.label()).unwrap_or("미연결");
            let next_mode = match bound.map(|b| b.mode) {
                None => BotChannelBindingMode::ReadOnly,
                Some(BotChannelBindingMode::ReadOnly) => BotChannelBindingMode::DraftOnly,
                Some(BotChannelBindingMode::DraftOnly) => BotChannelBindingMode::OwnerChat,
                Some(BotChannelBindingMode::OwnerChat) => BotChannelBindingMode::SendWithApproval,
                Some(BotChannelBindingMode::SendWithApproval) => BotChannelBindingMode::ReadOnly,
            };
            let bot_id = bot.bot_id.clone();
            let conn_id = conn.id.clone();
            let owner_only = resolved_binding_owner_only_chat(bound);
            let on_toggle_mode = on_upsert.clone();
            let on_unlink = on_delete.clone();
            let unlink_bot = bot.bot_id.clone();
            let unlink_conn = conn.id.clone();

            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::legacy::R8))
                    .bg(rgb(palette.bg))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .child(format!(
                                "{} · {mode_label}",
                                connector_kind_label(conn.kind)
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .id(("bot-bind-toggle", ix))
                                    .px(px(space::legacy::PX7))
                                    .py(px(space::legacy::PX2_5))
                                    .rounded(px(radius::legacy::R6))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg))
                                    .when(!gate_blocked, |d| {
                                        d.cursor_pointer().on_click(move |_, _, _| {
                                            on_toggle_mode(
                                                bot_id.clone(),
                                                conn_id.clone(),
                                                next_mode,
                                                owner_only,
                                            );
                                        })
                                    })
                                    .child(if bound.is_some() {
                                        "전환"
                                    } else {
                                        "+ 연결"
                                    }),
                            )
                            .when(bound.is_some(), |row| {
                                row.child(
                                    div()
                                        .id(("bot-bind-unlink", ix))
                                        .px(px(space::S1_5U))
                                        .py(px(space::legacy::PX2_5))
                                        .rounded(px(radius::legacy::R6))
                                        .bg(rgb(palette.s2))
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg3))
                                        .when(!gate_blocked, |d| {
                                            d.cursor_pointer().on_click(move |_, _, _| {
                                                on_unlink(unlink_bot.clone(), unlink_conn.clone());
                                            })
                                        })
                                        .child("해제"),
                                )
                            }),
                    ),
            );
        }

        if !integrations.is_empty() {
            card = card.child(
                div()
                    .pt(px(space::S1U))
                    .text_size(px(type_scale::legacy::T10_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child(format!("연동 도구 · MCP / OAuth ({})", integrations.len())),
            );
            for (ix, item) in integrations.iter().enumerate() {
                let auth_badge = match item.auth_kind {
                    BotIntegrationAuthKind::HeaderOrKey => {
                        if item.has_vault_ref {
                            "헤더/키 · 저장됨"
                        } else {
                            "헤더/키 인증"
                        }
                    }
                    BotIntegrationAuthKind::Oauth => "OAuth",
                    BotIntegrationAuthKind::None => {
                        if item.verified_read_only {
                            "읽기 전용"
                        } else {
                            "기본"
                        }
                    }
                    BotIntegrationAuthKind::Unknown => "연동",
                };
                let tone = match item.auth_kind {
                    BotIntegrationAuthKind::HeaderOrKey => {
                        if item.has_vault_ref {
                            StatusTone::Done
                        } else {
                            StatusTone::Needs
                        }
                    }
                    BotIntegrationAuthKind::Oauth => StatusTone::Done,
                    _ => StatusTone::Idle,
                };
                let title = item
                    .display_name
                    .as_deref()
                    .or(item.name.as_deref())
                    .or(item.slot.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(item.id.as_str());
                card = card.child(
                    div()
                        .id(("bot-integration-row", ix))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S1_5U))
                        .px(px(space::S2U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::legacy::R8))
                        .bg(rgb(palette.bg))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .truncate()
                                .child(title.to_string()),
                        )
                        .child(status_pill(palette, "•", auth_badge, tone)),
                );
            }
        }

        card
    }

    fn render_diagnostics_card(
        &self,
        bot: &BotListItemView,
        runs: &[BotRunItemView],
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let open = self.diagnostics_open;
        let mut card = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .id("bots-diagnostics-toggle")
                    .px(px(space::S1_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .active(|s| s.bg(rgb(palette.s3)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diagnostics_open = !this.diagnostics_open;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg3))
                            .child("문제 해결 정보"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg4))
                            .child(if open { "접기 ▴" } else { "펼치기 ▾" }),
                    ),
            );

        if open {
            let soul_preview = bot
                .soul_sha256
                .as_deref()
                .map(|s| crate::ui_components::truncate_utf8_chars(s, 12).to_string())
                .unwrap_or_else(|| "-".to_string());
            let recent_run = runs
                .first()
                .map(|r| format!("{} ({})", short_run_id(&r.run_id), r.state))
                .unwrap_or_else(|| "없음".to_string());
            card = card.child(
                div()
                    .p(px(space::legacy::PX9))
                    .rounded(px(radius::legacy::R8))
                    .bg(rgb(palette.bg))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(format!("botId: {}", bot.bot_id))
                    .child(format!("policyEpoch: {}", bot.policy_epoch))
                    .child(format!(
                        "writeMode: {}",
                        BotWriteMode::from_wire(bot.write_mode.as_deref()).wire_value()
                    ))
                    .child(format!(
                        "effectiveWriteScope: {}",
                        effective_write_scope_raw(bot.effective_write_scope.as_ref())
                    ))
                    .child(format!("execTier: {}", format_exec_tier(bot.exec_tier)))
                    .child(format!("soulSha256: {soul_preview}"))
                    .child(format!("latestRun: {recent_run}")),
            );
        }

        card
    }

    fn render_browser_capability_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let state = self
            .browser_state_by_bot
            .get(&bot.bot_id)
            .cloned()
            .unwrap_or_default();
        let read_enabled = state.read_enabled;
        let interact_enabled = state.read_enabled && state.interact_enabled;
        let busy = self.busy;
        let on_set_read = self.callbacks.on_set_browser_capabilities.clone();
        let on_set_interact = self.callbacks.on_set_browser_capabilities.clone();
        let bot_id_read = bot.bot_id.clone();
        let bot_id_interact = bot.bot_id.clone();

        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg3))
                            .child("내장 브라우저"),
                    )
                    .child(
                        div()
                            .px(px(space::legacy::PX7))
                            .py(px(space::legacy::PX1_5))
                            .rounded_full()
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T9_5))
                            .text_color(rgb(palette.fg3))
                            .child("로컬 · 클라우드 지원"),
                    ),
            )
            .child(
                div()
                    .id("bots-inspector-browser-read")
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(space::legacy::PX9))
                    .py(px(space::legacy::PX7))
                    .rounded(px(radius::legacy::R8))
                    .bg(if read_enabled {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.bg)
                    })
                    .border_1()
                    .border_color(if read_enabled {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if busy {
                            return;
                        }
                        let next_read = !read_enabled;
                        let next_interact = if next_read { interact_enabled } else { false };
                        let entry = this
                            .browser_state_by_bot
                            .entry(bot_id_read.clone())
                            .or_default();
                        entry.read_enabled = next_read;
                        entry.interact_enabled = next_interact;
                        cx.notify();
                        on_set_read(bot_id_read.clone(), next_read, next_interact);
                    }))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if read_enabled {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg3)
                            })
                            .child("내장 브라우저"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(if read_enabled {
                                rgb(palette.fg2)
                            } else {
                                rgb(palette.fg4)
                            })
                            .child(if read_enabled { "켜짐" } else { "꺼짐" }),
                    ),
            )
            .child(
                div()
                    .id("bots-inspector-browser-interact")
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(space::legacy::PX9))
                    .py(px(space::legacy::PX7))
                    .rounded(px(radius::legacy::R8))
                    .bg(if interact_enabled {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.bg)
                    })
                    .border_1()
                    .border_color(if interact_enabled {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if busy || !read_enabled {
                            return;
                        }
                        let next_interact = !interact_enabled;
                        let entry = this
                            .browser_state_by_bot
                            .entry(bot_id_interact.clone())
                            .or_default();
                        entry.interact_enabled = next_interact;
                        cx.notify();
                        on_set_interact(bot_id_interact.clone(), true, next_interact);
                    }))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if !read_enabled {
                                rgb(palette.fg4)
                            } else if interact_enabled {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg3)
                            })
                            .child("페이지 조작 (매번 확인)"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(if interact_enabled {
                                rgb(palette.fg2)
                            } else {
                                rgb(palette.fg4)
                            })
                            .child(if interact_enabled { "켜짐" } else { "꺼짐" }),
                    ),
            )
    }

    fn render_browser_wall_card(
        &self,
        bot_id: &str,
        wall: &BotBrowserWallEvent,
        palette: &'static ThemePalette,
        pane_entity: Entity<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
        let wall_kind_ko = match wall.wall_kind.as_str() {
            "captcha" => "보안 확인 (CAPTCHA)",
            "two_factor" => "2단계 인증 필요",
            "sign_in" => "로그인 확인 필요",
            _ => "사람 확인 필요",
        };
        let on_finish = self.callbacks.on_resolve_browser_wall.clone();
        let on_abort = self.callbacks.on_resolve_browser_wall.clone();
        let bot_finish = bot_id.to_string();
        let bot_abort = bot_id.to_string();
        let run_finish = wall.run_id.clone();
        let run_abort = wall.run_id.clone();
        let busy = self.busy;

        amber_rimmed_card(palette)
            .id("bots-browser-wall-card")
            .flex_shrink_0()
            .w_full()
            .px(px(space::S4U))
            .pt(px(space::S3_5U))
            .pb(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T13))
                                    .text_color(rgb(palette.needs))
                                    .child("◉"),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("확인 필요 · {wall_kind_ko}")),
                            ),
                    )
                    .child(
                        div()
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child(wall.site_etld1.clone()),
                    ),
            )
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg2))
                    .child("보안 확인이나 로그인 화면에서는 봇이 자동으로 우회하거나 계속 진행하지 않습니다. 작업을 마치거나 나중에 다시 시작해 주세요."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("bots-browser-wall-finish")
                            .h(px(component_size::AVATAR_MD))
                            .px(px(space::S3U))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .shadow(palette.lift_1())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(action_fg)
                            .cursor_pointer()
                            .on_click({
                                let pane_finish = pane_entity.clone();
                                move |_, _, cx| {
                                    if busy {
                                        return;
                                    }
                                    let bid = bot_finish.clone();
                                    pane_finish.update(cx, |this, cx| {
                                        this.clear_browser_wall(&bid, cx);
                                    });
                                    on_finish(
                                        bot_finish.clone(),
                                        "finish".to_string(),
                                        run_finish.clone(),
                                    );
                                }
                            })
                            .child("작업 끝내기"),
                    )
                    .child(
                        div()
                            .id("bots-browser-wall-abort")
                            .h(px(component_size::AVATAR_MD))
                            .px(px(space::S3U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click({
                                let pane_abort = pane_entity;
                                move |_, _, cx| {
                                    if busy {
                                        return;
                                    }
                                    let bid = bot_abort.clone();
                                    pane_abort.update(cx, |this, cx| {
                                        this.clear_browser_wall(&bid, cx);
                                    });
                                    on_abort(
                                        bot_abort.clone(),
                                        "abort".to_string(),
                                        run_abort.clone(),
                                    );
                                }
                            })
                            .child("나중에"),
                    ),
            )
    }

    fn render_schedules_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let routines = self.routines_by_bot.get(&bot.bot_id);
        let routine_list = routines.map(Vec::as_slice).unwrap_or(&[]);
        let automations = self
            .automations_by_bot
            .get(&bot.bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let total_schedules = routine_list.len() + automations.len();
        let boot_hold = self.host_mode != HostMode::Normal;
        let blocked = boot_hold || self.estop_active;
        let on_open_create = self.callbacks.on_open_routine_modal.clone();
        let create_bot_id = bot.bot_id.clone();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut card = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .max_w_full()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg3))
                            .child(format!("예약 스케줄 ({total_schedules})")),
                    )
                    .child(
                        div()
                            .id("bots-routine-create")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX3))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_open_create(create_bot_id.clone(), None))
                            .child("+ 새 스케줄"),
                    ),
            );

        if blocked {
            let msg = if self.estop_active {
                "전체 정지 상태 — 예약 실행과 재개가 차단되었습니다."
            } else {
                "재개 대기 — 호스트 재개 전까지 예약 실행이 차단됩니다."
            };
            card = card.child(
                div()
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::SM))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.tint_border(palette.needs))
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.needs))
                    .child(msg),
            );
        }

        if let Some(notice) = &self.routine_dry_run_notice {
            card = card.child(
                div()
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.bg))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.done))
                    .child(format!("사전 점검 결과: {notice}")),
            );
        }

        if routine_list.is_empty() && automations.is_empty() {
            return card.child(
                div()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg4))
                    .child("등록된 스케줄이 없습니다. 위 버튼으로 주기를 추가하세요."),
            );
        }

        for (idx, rt) in routine_list.iter().enumerate() {
            let is_paused = rt
                .paused
                .unwrap_or(rt.watch_disabled || rt.state == "paused");
            let title = rt
                .title
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&rt.routine_id)
                .to_string();
            let cron = rt.cron.as_deref().unwrap_or("수동/첫 대화");
            let tz = rt.timezone.as_deref().unwrap_or("로컬");
            let policy_summary = format!(
                "{} · {} · {}{}",
                cron,
                tz,
                rt.missed_policy.as_deref().unwrap_or("skip"),
                if rt.quiet_hours.is_some() {
                    " · 무음"
                } else {
                    ""
                }
            );
            let on_edit = self.callbacks.on_open_routine_modal.clone();
            let on_toggle = self.callbacks.on_toggle_routine_paused.clone();
            let on_dry = self.callbacks.on_dry_run_routine.clone();
            let on_del = self.callbacks.on_delete_routine.clone();
            let rt_clone = rt.clone();
            let bot_id_e = bot.bot_id.clone();
            let bot_id_t = bot.bot_id.clone();
            let bot_id_r = bot.bot_id.clone();
            let bot_id_d = bot.bot_id.clone();
            let rt_id_t = rt.routine_id.clone();
            let rt_id_r = rt.routine_id.clone();
            let rt_id_d = rt.routine_id.clone();

            card = card.child(
                div()
                    .id(("bots-routine-card", idx))
                    .p(px(space::S2U))
                    .rounded(px(radius::legacy::R8))
                    .bg(rgb(palette.bg))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .truncate()
                                    .child(title),
                            )
                            .child(status_pill(
                                palette,
                                if is_paused { "⏸" } else { "●" },
                                if is_paused { "일시정지" } else { "활성" },
                                if is_paused {
                                    StatusTone::Failed
                                } else {
                                    StatusTone::Done
                                },
                            )),
                    )
                    .child(
                        div()
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T9_5))
                            .text_color(rgb(palette.fg3))
                            .truncate()
                            .child(policy_summary),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .id(("bots-routine-edit", idx))
                                    .px(px(space::S1_5U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::XS))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        on_edit(bot_id_e.clone(), Some(rt_clone.clone()));
                                    })
                                    .child("편집"),
                            )
                            .child(
                                div()
                                    .id(("bots-routine-toggle", idx))
                                    .px(px(space::S1_5U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::XS))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(if blocked && is_paused {
                                        rgb(palette.fg4)
                                    } else {
                                        rgb(palette.fg2)
                                    })
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        if !(blocked && is_paused) {
                                            on_toggle(
                                                bot_id_t.clone(),
                                                rt_id_t.clone(),
                                                !is_paused,
                                            );
                                        }
                                    })
                                    .child(if is_paused { "재개" } else { "일시정지" }),
                            )
                            .child(
                                div()
                                    .id(("bots-routine-dry", idx))
                                    .px(px(space::S1_5U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::XS))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(if blocked {
                                        rgb(palette.fg4)
                                    } else {
                                        rgb(palette.fg2)
                                    })
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        if !blocked {
                                            on_dry(bot_id_r.clone(), rt_id_r.clone());
                                        }
                                    })
                                    .child("사전 점검"),
                            )
                            .child(
                                div()
                                    .id(("bots-routine-del", idx))
                                    .px(px(space::S1_5U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::XS))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(danger_fg)
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        on_del(bot_id_d.clone(), rt_id_d.clone());
                                    })
                                    .child("삭제"),
                            ),
                    ),
            );
        }

        if !automations.is_empty() {
            card = card.child(
                div()
                    .pt(px(space::S1U))
                    .text_size(px(type_scale::legacy::T10_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child(format!("자동화 작업 ({})", automations.len())),
            );
            for (ix, item) in automations.iter().enumerate() {
                let title = item
                    .automation
                    .get("name")
                    .or_else(|| item.automation.get("title"))
                    .or_else(|| item.automation.get("id"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("자동화");
                let schedule = item
                    .automation
                    .get("rrule")
                    .or_else(|| item.automation.get("cron"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("수동");
                let status_text = item
                    .automation
                    .get("status")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("active");
                let badge = if item.read_only {
                    "읽기 전용".to_string()
                } else {
                    status_text.to_string()
                };
                card = card.child(
                    div()
                        .id(("bots-automation-item", ix))
                        .p(px(space::S2U))
                        .rounded(px(radius::legacy::R8))
                        .bg(rgb(palette.bg))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .truncate()
                                        .child(title.to_string()),
                                )
                                .child(
                                    div()
                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg4))
                                        .truncate()
                                        .child(schedule.to_string()),
                                ),
                        )
                        .child(status_pill(
                            palette,
                            "•",
                            badge,
                            if item.read_only {
                                StatusTone::Idle
                            } else {
                                StatusTone::Running
                            },
                        )),
                );
            }
        }

        card
    }

    fn render_workflows_card(
        &self,
        bot: &BotListItemView,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let defs = self
            .workflows_by_bot
            .get(&bot.bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let wf_runs = self
            .workflow_runs_by_bot
            .get(&bot.bot_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let boot_hold = self.host_mode != HostMode::Normal;
        let blocked = boot_hold || self.estop_active;
        let on_open_create = self.callbacks.on_open_workflow_modal.clone();
        let create_bot_id = bot.bot_id.clone();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut card = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .max_w_full()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg3))
                            .child(format!("다단계 워크플로우 ({})", defs.len())),
                    )
                    .child(
                        div()
                            .id("bots-workflow-create")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX3))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_open_create(create_bot_id.clone(), None))
                            .child("+ 새 워크플로우"),
                    ),
            );

        if let Some(dry) = &self.workflow_dry_run_notice {
            card = card.child(bot_workflows_view::render_workflow_dry_run_notice(
                dry, palette,
            ));
        }

        if defs.is_empty() {
            card = card.child(
                div()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg4))
                    .child("저장된 다단계 워크플로우가 없습니다."),
            );
        } else {
            for (idx, wf) in defs.iter().enumerate() {
                let title = if wf.name.is_empty() {
                    wf.workflow_id.clone()
                } else {
                    wf.name.clone()
                };
                let step_total = wf.definition.steps.len();
                let on_edit = self.callbacks.on_open_workflow_modal.clone();
                let on_dry = self.callbacks.on_dry_run_workflow.clone();
                let on_run = self.callbacks.on_run_workflow.clone();
                let on_del = self.callbacks.on_delete_workflow.clone();
                let wf_clone = wf.clone();
                let bot_e = bot.bot_id.clone();
                let bot_d = bot.bot_id.clone();
                let bot_r = bot.bot_id.clone();
                let bot_x = bot.bot_id.clone();
                let wf_id_d = wf.workflow_id.clone();
                let wf_id_r = wf.workflow_id.clone();
                let wf_id_x = wf.workflow_id.clone();

                card = card.child(
                    div()
                        .id(("bots-workflow-card", idx))
                        .p(px(space::S2U))
                        .rounded(px(radius::legacy::R8))
                        .bg(rgb(palette.bg))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX5))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .truncate()
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::legacy::T9_5))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("{step_total}단계")),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex_shrink_0()
                                .flex()
                                .flex_wrap()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .id(("bots-wf-edit", idx))
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::XS))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg2))
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            on_edit(bot_e.clone(), Some(wf_clone.clone()));
                                        })
                                        .child("편집"),
                                )
                                .child(
                                    div()
                                        .id(("bots-wf-dry", idx))
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::XS))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS3))
                                        .text_color(if blocked {
                                            rgb(palette.fg4)
                                        } else {
                                            rgb(palette.fg2)
                                        })
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            if !blocked {
                                                on_dry(bot_d.clone(), wf_id_d.clone());
                                            }
                                        })
                                        .child("사전 점검"),
                                )
                                .child(
                                    div()
                                        .id(("bots-wf-run", idx))
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::XS))
                                        .bg(rgb(palette.s3))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::XS3))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if blocked {
                                            rgb(palette.fg4)
                                        } else {
                                            rgb(palette.fg)
                                        })
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            if !blocked {
                                                on_run(bot_r.clone(), wf_id_r.clone());
                                            }
                                        })
                                        .child("실행"),
                                )
                                .child(
                                    div()
                                        .id(("bots-wf-del", idx))
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::XS))
                                        .bg(danger_bg)
                                        .border_1()
                                        .border_color(danger_border)
                                        .text_size(px(type_scale::XS3))
                                        .text_color(danger_fg)
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            on_del(bot_x.clone(), wf_id_x.clone());
                                        })
                                        .child("삭제"),
                                ),
                        ),
                );
            }
        }

        if !wf_runs.is_empty() {
            card = card.child(
                div()
                    .pt(px(space::S1U))
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg3))
                    .child("최근 워크플로우 실행"),
            );
            for (ridx, run) in wf_runs.iter().take(4).enumerate() {
                let on_inspect = self.callbacks.on_inspect_workflow_run.clone();
                let on_cancel = self.callbacks.on_cancel_workflow_run.clone();
                let run_id_i = run.workflow_run_id.clone();
                let run_id_c = run.workflow_run_id.clone();
                let bot_c = bot.bot_id.clone();
                let active_run = bot_workflows_view::is_workflow_run_active(&run.status);
                card = card.child(
                    div()
                        .id(("bots-wf-run-row", ridx))
                        .px(px(space::legacy::PX7))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::legacy::R6))
                        .bg(rgb(palette.bg))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(px(type_scale::legacy::T9_5))
                                .text_color(rgb(palette.fg2))
                                .truncate()
                                .child(format!(
                                    "{} · {} ({}/{})",
                                    short_run_id(&run.workflow_run_id),
                                    run.status,
                                    run.completed_steps,
                                    run.step_count
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .id(("bots-wf-run-inspect", ridx))
                                        .px(px(space::legacy::PX5))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::legacy::R4))
                                        .bg(rgb(palette.s2))
                                        .text_size(px(type_scale::legacy::T9_5))
                                        .text_color(rgb(palette.fg2))
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| on_inspect(run_id_i.clone()))
                                        .child("단계"),
                                )
                                .when(active_run, |d| {
                                    d.child(
                                        div()
                                            .id(("bots-wf-run-cancel", ridx))
                                            .px(px(space::legacy::PX5))
                                            .py(px(space::S0_5U))
                                            .rounded(px(radius::legacy::R4))
                                            .bg(danger_bg)
                                            .text_size(px(type_scale::legacy::T9_5))
                                            .text_color(danger_fg)
                                            .cursor_pointer()
                                            .on_click(move |_, _, _| {
                                                on_cancel(bot_c.clone(), run_id_c.clone());
                                            })
                                            .child("중단"),
                                    )
                                }),
                        ),
                );
            }
        }

        if let Some(trace_id) = &self.selected_workflow_run_id
            && let Some(trace) = self.workflow_trace_by_run.get(trace_id)
        {
            let trace_box = bot_workflows_view::render_workflow_trace_box(
                &bot.bot_id,
                &short_run_id(&trace.workflow_run.workflow_run_id),
                trace,
                blocked,
                palette,
                self.callbacks.on_complete_workflow_handoff.clone(),
            );
            card = card.child(trace_box);
        }

        card
    }

    fn render_computer_control_banner(
        &self,
        bot_id: &str,
        model: &ComputerControlBannerModel,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let accent_hex = if model.status_tone == StatusTone::Needs {
            palette.needs
        } else {
            palette.running
        };
        let (stop_fg, stop_bg, stop_border) = danger_pill_colors(palette);
        let takeover_bot_id = bot_id.to_string();
        let takeover_mode = model.toggle_mode.to_string();
        let stop_bot_id = bot_id.to_string();

        let info = div()
            .flex_1()
            .min_w(px(dim::legacy::D180))
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .overflow_hidden()
            .child(status_pill(
                palette,
                model.status_glyph,
                model.status_label,
                model.status_tone,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .truncate()
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg))
                    .child(model.detail_line.clone()),
            );

        let busy = self.computer_action_in_flight;
        let toggle_btn = div()
            .id("bots-computer-takeover-btn")
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX5))
            .rounded(px(radius::SM))
            .bg(rgb(palette.surface_elevated))
            .when(!busy, |el| {
                el.hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                    .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                    .cursor_pointer()
            })
            .when(busy, |el| {
                el.opacity(opacity::legacy::O0_6).cursor_default()
            })
            .border_1()
            .border_color(rgba(palette.border_strong))
            .shadow(palette.lift_1())
            .text_size(px(type_scale::legacy::T11_5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.text_primary))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.computer_action_in_flight {
                    return;
                }
                if let Some(cb) = &this.on_computer_takeover {
                    this.computer_action_in_flight = true;
                    cx.notify();
                    cb(takeover_bot_id.clone(), takeover_mode.clone());
                }
            }))
            .child(model.toggle_label);

        let stop_btn = div()
            .id("bots-computer-stop-btn")
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX5))
            .rounded(px(radius::SM))
            .bg(stop_bg)
            .when(!busy, |el| {
                el.hover(|s| s.shadow(palette.lift_2())).cursor_pointer()
            })
            .when(busy, |el| {
                el.opacity(opacity::legacy::O0_6).cursor_default()
            })
            .border_1()
            .border_color(stop_border)
            .shadow(palette.lift_1())
            .text_size(px(type_scale::legacy::T11_5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(stop_fg)
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.computer_action_in_flight {
                    return;
                }
                if let Some(cb) = &this.on_computer_stop {
                    this.computer_action_in_flight = true;
                    cx.notify();
                    cb(stop_bot_id.clone());
                }
            }))
            .child("즉시 중단");

        let actions = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U))
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("bots-computer-banner-toggle", b);
                        }
                        if let Some(b) = children.get(1).copied() {
                            map.insert("bots-computer-banner-stop", b);
                        }
                    }
                })
            })
            .child(toggle_btn)
            .child(stop_btn);

        let banner = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .px(px(space::S5U))
            .py(px(space::S2_5U))
            .bg(palette.tint_bg(accent_hex))
            .border_b_1()
            .border_color(palette.tint_border(accent_hex))
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("bots-computer-banner-info", b);
                        }
                        if let Some(b) = children.get(1).copied() {
                            map.insert("bots-computer-banner-actions", b);
                        }
                    }
                })
            })
            .child(info)
            .child(actions);

        div()
            .w_full()
            .flex_shrink_0()
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock()
                        && let Some(b) = children.first().copied()
                    {
                        map.insert("bots-computer-banner", b);
                    }
                })
            })
            .child(banner)
    }

    fn render_liveness_banner(
        &self,
        bot: &BotListItemView,
        liveness: SessionLiveness,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let notice = liveness
            .calm_notice_ko()
            .unwrap_or("상태를 확인하고 있습니다.");
        let accent = match liveness {
            SessionLiveness::QuietProbing => palette.running,
            SessionLiveness::Stalled | SessionLiveness::NeedsYou => palette.needs,
            SessionLiveness::Active | SessionLiveness::Idle | SessionLiveness::Stopped => {
                palette.fg3
            }
        };
        let bot_id = bot.bot_id.clone();

        div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .px(px(space::S5U))
            .py(px(space::S2U))
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(accent))
                            .flex_shrink_0()
                            .child(if liveness.needs_resync() {
                                "◉"
                            } else {
                                "◐"
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg2))
                            .truncate()
                            .child(notice),
                    ),
            )
            .child(
                div()
                    .id("bots-liveness-resync-btn")
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                    .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .shadow(palette.lift_1())
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg))
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.resync_active_bot(bot_id.clone(), cx);
                    }))
                    .child("다시 동기화"),
            )
    }

    fn render_safety_banner(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .px(px(space::S5U))
            .py(px(space::legacy::PX9))
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.needs))
                            .flex_shrink_0()
                            .child("◉"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg2))
                            .truncate()
                            .child("이 봇은 외부에 남기는 동작마다 실행 전에 확인을 요청합니다."),
                    ),
            )
            .child(
                div()
                    .id("bots-safety-change-perm-btn")
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                    .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .shadow(palette.lift_1())
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg))
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inspector_open = true;
                        this.inspector_tab = BotsInspectorTab::Permissions;
                        cx.notify();
                    }))
                    .child("권한 바꾸기"),
            )
    }
}

fn visible_genui_blocks(blocks: &[GenUiBlock]) -> Vec<&GenUiBlock> {
    blocks
        .iter()
        .filter(|block| {
            !matches!(
                block.status.trim().to_ascii_lowercase().as_str(),
                "dismissed" | "closed" | "expired" | "cancelled"
            )
        })
        .collect()
}

fn genui_form_values_to_json(values: HashMap<String, String>) -> serde_json::Value {
    let mut map = serde_json::Map::with_capacity(values.len());
    for (key, value) in values {
        map.insert(key, serde_json::Value::String(value));
    }
    serde_json::Value::Object(map)
}

fn render_bot_avatar(
    bot: &BotListItemView,
    state_tone: StatusTone,
    size_px: f32,
    ground_hex: u32,
    palette: &'static ThemePalette,
) -> gpui::Div {
    let fallback_key = format!("{}{}", bot.bot_id, bot.role);
    let resolved = resolve_bot_avatar(
        bot.avatar_seed.as_deref(),
        &fallback_key,
        palette.agents.len(),
    );
    let pip_hex = palette.tone_hex(state_tone);
    render_resolved_bot_avatar(&resolved, palette, Some(pip_hex), size_px, ground_hex)
}

struct RoomAssistantMarkdownParams<'a> {
    card_ix: usize,
    section: u8,
    room_id: Option<&'a str>,
    room_turn_seq: Option<i64>,
    bot_id: &'a str,
    bot_title: &'a str,
    message_id: &'a str,
    is_streaming_msg: bool,
    has_later_user_message: bool,
    can_submit_a2ui: bool,
    content: &'a str,
    palette: &'static ThemePalette,
    base_color: gpui::Rgba,
    code_bg: gpui::Rgba,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    submitted_a2ui_labels: &'a HashMap<String, String>,
    toggle_overrides: &'a HashMap<String, HashMap<String, bool>>,
    a2ui_tx: &'a async_channel::Sender<BotInlineA2UiAction>,
    streaming_md_cache: &'a Arc<Mutex<StreamingMarkdownCache>>,
    on_click_link: Option<SelectableLinkClickHandler>,
    genui_probe: Option<GenUiLayoutProbe>,
}

struct SelectableMarkdownParams<'a> {
    card_ix: usize,
    section: u8,
    content: &'a str,
    palette: &'static ThemePalette,
    base_color: gpui::Rgba,
    code_bg: gpui::Rgba,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    on_click_link: Option<SelectableLinkClickHandler>,
}

fn render_selectable_markdown_blocks(params: &SelectableMarkdownParams<'_>) -> gpui::Div {
    let blocks = parse_message_blocks(params.content);
    let palette = params.palette;
    let mut container = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2U));
    let md_style = MarkdownBlockStyle {
        palette,
        base_color: params.base_color,
        code_bg: params.code_bg,
        text_size_px: 13.0,
        line_height_px: 20.0,
    };
    let md_ctx = MarkdownBlockTextCtx {
        card_ix: params.card_ix,
        section: params.section,
        next_block_seq: MarkdownBlockTextCtx::new_counter(),
        selection: params.selection.clone(),
        focus_handle: params.focus_handle.clone(),
        on_click_link: params.on_click_link.clone(),
    };

    if blocks.is_empty() {
        let (styled, links) = render_inline_markdown_with_links(
            params.content,
            palette,
            params.base_color,
            params.code_bg,
        );
        return container.child(
            div().w_full().min_w_0().max_w_full().child(
                SelectableText::new(
                    md_ctx.next_block_id(),
                    styled,
                    params.selection.clone(),
                    params.focus_handle.clone(),
                    palette.mode,
                )
                .with_links(links, params.on_click_link.clone()),
            ),
        );
    }

    for (b_ix, block) in blocks.into_iter().enumerate() {
        match block {
            MessageBlock::Prose(prose) | MessageBlock::A2UiSentinel { raw: prose, .. } => {
                let (styled, links) = render_inline_markdown_with_links(
                    &prose,
                    palette,
                    params.base_color,
                    params.code_bg,
                );
                container = container.child(
                    div().w_full().min_w_0().max_w_full().child(
                        SelectableText::new(
                            md_ctx.next_block_id(),
                            styled,
                            params.selection.clone(),
                            params.focus_handle.clone(),
                            palette.mode,
                        )
                        .with_links(links, params.on_click_link.clone()),
                    ),
                );
            }
            MessageBlock::Heading { level, text } => {
                container = container.child(render_markdown_heading_block(
                    level,
                    &text,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::BulletList { ordered, items } => {
                container = container.child(render_markdown_list_block(
                    ordered,
                    &items,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Blockquote(quote) => {
                container = container.child(render_markdown_blockquote_block(
                    &quote,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Table { headers, rows } => {
                container = container.child(render_markdown_table_block(
                    ("bots-md-table", params.card_ix * 1000 + b_ix),
                    &headers,
                    &rows,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Code {
                lang,
                content: code,
                closed: _,
            } => {
                let mut code_box = div()
                    .w_full()
                    .min_w_0()
                    .max_w_full()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .overflow_hidden();

                if let Some(language) = lang {
                    code_box = code_box.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded_t(px(radius::MD - space::legacy::PX1))
                            .bg(rgb(palette.s1))
                            .border_b_1()
                            .border_color(rgba(palette.line))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg4))
                            .child(language),
                    );
                }

                let display_code = if code.is_empty() {
                    " ".to_string()
                } else {
                    code
                };
                code_box = code_box.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(space::S2_5U))
                        .py(px(space::S2U))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T11_5))
                        .line_height(px(type_scale::legacy::LH_18_5))
                        .text_color(rgb(palette.fg2))
                        .child(SelectableText::new(
                            md_ctx.next_block_id(),
                            StyledText::new(display_code),
                            params.selection.clone(),
                            params.focus_handle.clone(),
                            palette.mode,
                        )),
                );
                container = container.child(code_box);
            }
        }
    }

    container
}

fn render_assistant_markdown_blocks_with_params(
    params: &RoomAssistantMarkdownParams<'_>,
) -> gpui::Div {
    let blocks = if params.is_streaming_msg {
        params
            .streaming_md_cache
            .lock()
            .map(|mut cache| cache.parse_streaming_blocks(params.message_id, params.content))
            .unwrap_or_else(|_| parse_streaming_message_blocks(params.content))
    } else {
        parse_message_blocks(params.content)
    };
    let palette = params.palette;
    let mut container = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2U));
    let md_style = MarkdownBlockStyle {
        palette,
        base_color: params.base_color,
        code_bg: params.code_bg,
        text_size_px: 13.0,
        line_height_px: 20.0,
    };
    let md_ctx = MarkdownBlockTextCtx {
        card_ix: params.card_ix,
        section: params.section,
        next_block_seq: MarkdownBlockTextCtx::new_counter(),
        selection: params.selection.clone(),
        focus_handle: params.focus_handle.clone(),
        on_click_link: params.on_click_link.clone(),
    };

    if blocks.is_empty() {
        let (styled, links) = render_inline_markdown_with_links(
            params.content,
            palette,
            params.base_color,
            params.code_bg,
        );
        return container.child(
            div().w_full().min_w_0().max_w_full().child(
                SelectableText::new(
                    md_ctx.next_block_id(),
                    styled,
                    params.selection.clone(),
                    params.focus_handle.clone(),
                    palette.mode,
                )
                .with_links(links, params.on_click_link.clone()),
            ),
        );
    }

    for (b_ix, block) in blocks.into_iter().enumerate() {
        match block {
            MessageBlock::Prose(prose) | MessageBlock::A2UiSentinel { raw: prose, .. } => {
                let (styled, links) = render_inline_markdown_with_links(
                    &prose,
                    palette,
                    params.base_color,
                    params.code_bg,
                );
                container = container.child(
                    div().w_full().min_w_0().max_w_full().child(
                        SelectableText::new(
                            md_ctx.next_block_id(),
                            styled,
                            params.selection.clone(),
                            params.focus_handle.clone(),
                            palette.mode,
                        )
                        .with_links(links, params.on_click_link.clone()),
                    ),
                );
            }
            MessageBlock::Heading { level, text } => {
                container = container.child(render_markdown_heading_block(
                    level,
                    &text,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::BulletList { ordered, items } => {
                container = container.child(render_markdown_list_block(
                    ordered,
                    &items,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Blockquote(quote) => {
                container = container.child(render_markdown_blockquote_block(
                    &quote,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Table { headers, rows } => {
                container = container.child(render_markdown_table_block(
                    ("bots-assistant-md-table", params.card_ix * 1000 + b_ix),
                    &headers,
                    &rows,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Code {
                lang,
                content: code,
                closed,
            } => {
                let is_inline_fence = lang.as_deref().is_some_and(is_target_fence_info);
                if is_inline_fence {
                    let block_id = format!("{}:a2ui:{b_ix}", params.message_id);
                    if params.is_streaming_msg && !closed {
                        container = container.child(
                            div()
                                .w_full()
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("선택 카드 준비 중…"),
                        );
                        continue;
                    }
                    if let Some(label) = params.submitted_a2ui_labels.get(&block_id) {
                        container = container.child(
                            div()
                                .w_full()
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .flex()
                                .items_center()
                                .gap(px(space::S2U))
                                .text_size(px(type_scale::legacy::T12))
                                .child(
                                    div()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.done))
                                        .child("✓"),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(palette.fg2))
                                        .child(format!("선택 완료 · {label}")),
                                ),
                        );
                        continue;
                    }
                    if params.has_later_user_message {
                        container = container.child(
                            div()
                                .w_full()
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("응답 완료"),
                        );
                        continue;
                    }
                    if let Some(a2ui_block) = parse_inline_a2ui_block(&block_id, &code) {
                        let callbacks = if params.can_submit_a2ui {
                            let form_tx = params.a2ui_tx.clone();
                            let form_bot_id = params.bot_id.to_string();
                            let form_room_id = params.room_id.map(str::to_string);
                            let form_room_turn_seq = params.room_turn_seq;
                            let form_title = a2ui_block.title.clone();
                            let form_fields = a2ui_block.fields();
                            let on_submit_form: GenUiFormSubmitHandler =
                                Arc::new(move |bid: String, values: HashMap<String, String>| {
                                    let _ = form_tx.try_send(BotInlineA2UiAction::SubmitForm {
                                        bot_id: form_bot_id.clone(),
                                        room_id: form_room_id.clone(),
                                        room_turn_seq: form_room_turn_seq,
                                        block_id: bid,
                                        title: form_title.clone(),
                                        fields: form_fields.clone(),
                                        values,
                                    });
                                });
                            let choice_tx = params.a2ui_tx.clone();
                            let block_for_choice = a2ui_block.clone();
                            let bot_id_owned = params.bot_id.to_string();
                            let room_id_owned = params.room_id.map(str::to_string);
                            let room_turn_seq = params.room_turn_seq;
                            let on_select_choice: GenUiChoiceHandler =
                                Arc::new(move |bid: String, option_id: String| {
                                    let label = block_for_choice
                                        .options()
                                        .into_iter()
                                        .find(|opt| opt.id == option_id)
                                        .map(|opt| opt.title.trim().to_string())
                                        .filter(|t| !t.is_empty())
                                        .unwrap_or(option_id);
                                    if let Some(rid) = room_id_owned.clone() {
                                        let _ = choice_tx.try_send(
                                            BotInlineA2UiAction::RoomSelectChoice {
                                                room_id: rid,
                                                turn_seq: room_turn_seq,
                                                block_id: bid,
                                                label,
                                            },
                                        );
                                    } else {
                                        let _ =
                                            choice_tx.try_send(BotInlineA2UiAction::SelectChoice {
                                                bot_id: bot_id_owned.clone(),
                                                block_id: bid,
                                                label,
                                            });
                                    }
                                });
                            let toggle_tx = params.a2ui_tx.clone();
                            let on_toggle: GenUiToggleHandler =
                                Arc::new(move |bid: String, toggle_id: String, enabled: bool| {
                                    let _ = toggle_tx.try_send(BotInlineA2UiAction::Toggle {
                                        block_id: bid,
                                        toggle_id,
                                        enabled,
                                    });
                                });
                            GenUiCallbacks {
                                on_submit_form: Some(on_submit_form),
                                on_select_choice: Some(on_select_choice),
                                on_toggle: Some(on_toggle),
                            }
                        } else {
                            GenUiCallbacks::default()
                        };
                        let mut ctx =
                            GenUiRenderContext::new(params.bot_title, palette, &callbacks);
                        ctx.scope_key = Some(params.room_id.unwrap_or(params.bot_id));
                        ctx.banner_override =
                            Some("봇이 제안한 선택 카드 · 누르면 대화 메시지로 전송됩니다");
                        ctx.toggle_overrides = params.toggle_overrides.get(&block_id);
                        ctx.layout_probe = params.genui_probe.clone();
                        container = container.child(render_genui_block(&a2ui_block, &ctx));
                        continue;
                    }
                    if params.is_streaming_msg {
                        container = container.child(
                            div()
                                .w_full()
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("선택 카드 준비 중…"),
                        );
                        continue;
                    }
                }

                let mut code_box = div()
                    .w_full()
                    .min_w_0()
                    .max_w_full()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .overflow_hidden();

                if let Some(language) = lang {
                    code_box = code_box.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded_t(px(radius::MD - space::legacy::PX1))
                            .bg(rgb(palette.s1))
                            .border_b_1()
                            .border_color(rgba(palette.line))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg4))
                            .child(language),
                    );
                }

                let display_code = if code.is_empty() {
                    " ".to_string()
                } else {
                    code
                };
                code_box = code_box.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(space::S2_5U))
                        .py(px(space::S2U))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T11_5))
                        .line_height(px(type_scale::legacy::LH_18_5))
                        .text_color(rgb(palette.fg2))
                        .child(SelectableText::new(
                            md_ctx.next_block_id(),
                            StyledText::new(display_code),
                            params.selection.clone(),
                            params.focus_handle.clone(),
                            palette.mode,
                        )),
                );
                container = container.child(code_box);
            }
        }
    }

    container
}

fn render_bot_assistant_markdown_blocks(params: &RoomAssistantMarkdownParams<'_>) -> gpui::Div {
    render_assistant_markdown_blocks_with_params(params)
}

fn is_auto_poolable_subagent_harness(registry: &ProviderRegistry, harness: &str) -> bool {
    registry
        .resolve(harness)
        .is_some_and(|desc| desc.capabilities.auto_fallback)
}

fn normalize_subagent_config_for_mode(
    registry: &ProviderRegistry,
    config: &BotSubagentConfig,
) -> BotSubagentConfig {
    let mut normalized = config.normalized();
    if normalized.mode == "auto" {
        normalized
            .sub_agents
            .retain(|spec| is_auto_poolable_subagent_harness(registry, &spec.harness));
    }
    for spec in &mut normalized.sub_agents {
        if registry
            .resolve(&spec.harness)
            .is_some_and(|desc| !desc.capabilities.reasoning_effort)
        {
            spec.effort = None;
        }
    }
    normalized
}

fn find_subagent_provider<'a>(
    registry: &ProviderRegistry,
    providers: &'a [PickerProvider],
    harness: &str,
) -> Option<&'a PickerProvider> {
    let target = registry.normalize_or_raw(harness).to_ascii_lowercase();
    providers.iter().find(|p| {
        registry
            .normalize_or_raw(&p.id)
            .eq_ignore_ascii_case(&target)
    })
}

fn begin_subagent_model_refresh(
    registry: &ProviderRegistry,
    refreshing: &mut HashSet<String>,
    auto_refreshed: &mut HashSet<String>,
    provider_id: &str,
    force: bool,
) -> Option<String> {
    let canonical = registry.normalize_or_raw(provider_id).to_ascii_lowercase();
    if canonical.is_empty() {
        return None;
    }
    if refreshing.contains(&canonical) {
        return None;
    }
    if !force && auto_refreshed.contains(&canonical) {
        return None;
    }
    auto_refreshed.insert(canonical.clone());
    refreshing.insert(canonical.clone());
    Some(canonical)
}

fn retain_pending_subagent_refresh_providers(
    registry: &ProviderRegistry,
    providers: &[PickerProvider],
    refreshing: &mut HashSet<String>,
) -> bool {
    let before = refreshing.len();
    refreshing.retain(|pid| {
        find_subagent_provider(registry, providers, pid).is_some_and(|p| {
            p.models.is_empty() && !matches!(p.discovery_status.as_deref(), Some("live" | "failed"))
        })
    });
    refreshing.len() != before
}

fn pending_subagent_model_refresh_provider_id(
    registry: &ProviderRegistry,
    providers: &[PickerProvider],
    harness: &str,
) -> Option<String> {
    let prov = find_subagent_provider(registry, providers, harness)?;
    if !prov.models.is_empty() {
        return None;
    }
    if prov.discovery_status.as_deref() == Some("failed") {
        return None;
    }
    let is_manual_refresh = registry
        .resolve(&prov.id)
        .is_some_and(|desc| desc.model_refresh == desk_protocol::ModelRefreshDto::Manual);
    if prov.discovery_status.as_deref() == Some("pending") || is_manual_refresh {
        Some(prov.id.clone())
    } else {
        None
    }
}

fn subagent_models_status_notice(
    provider: Option<&PickerProvider>,
    refreshing: bool,
) -> Option<String> {
    if provider.is_some_and(|p| !p.models.is_empty()) {
        return None;
    }
    if refreshing {
        return Some("모델 목록을 불러오는 중...".to_string());
    }
    if let Some(prov) = provider {
        if prov.discovery_status.as_deref() == Some("failed") {
            return Some(prov.discovery_error.clone().unwrap_or_else(|| {
                "모델 목록을 불러오지 못했습니다. '모델 새로고침'을 눌러 주세요.".to_string()
            }));
        }
        if prov.discovery_status.as_deref() == Some("pending") {
            return Some(
                "모델 목록이 아직 로드되지 않았습니다. '모델 새로고침'을 눌러 주세요.".to_string(),
            );
        }
        if let Some(err) = &prov.discovery_error {
            return Some(err.clone());
        }
    }
    Some("사용 가능한 모델 목록이 없습니다. '모델 새로고침'을 눌러 주세요.".to_string())
}

fn subagent_effort_choices_for_slot(
    registry: &ProviderRegistry,
    provider: Option<&PickerProvider>,
    harness: &str,
    model: Option<&str>,
) -> Vec<(Option<String>, String)> {
    let supports_effort = provider
        .map(|p| p.supports_effort)
        .or_else(|| {
            registry
                .resolve(harness)
                .map(|d| d.capabilities.reasoning_effort)
        })
        .unwrap_or(true);
    if !supports_effort {
        return Vec::new();
    }
    if let Some(prov) = provider {
        if let Some(target) = model.map(str::trim).filter(|s| !s.is_empty())
            && let Some(matched) = prov
                .models
                .iter()
                .find(|m| m.id == target || m.resolved_id.as_deref() == Some(target))
        {
            if matched.efforts.is_empty() {
                return Vec::new();
            }
            let mut out = Vec::with_capacity(matched.efforts.len() + 1);
            out.push((None, "기본".to_string()));
            for effort in &matched.efforts {
                out.push((Some(effort.clone()), effort_label_ko(effort)));
            }
            return out;
        }
        if let Some(default_model) = prov
            .models
            .iter()
            .find(|m| m.is_default && !m.efforts.is_empty())
            .or_else(|| prov.models.iter().find(|m| !m.efforts.is_empty()))
        {
            let mut out = Vec::with_capacity(default_model.efforts.len() + 1);
            out.push((None, "기본".to_string()));
            for effort in &default_model.efforts {
                out.push((Some(effort.clone()), effort_label_ko(effort)));
            }
            return out;
        }
    }
    vec![
        (None, "기본".to_string()),
        (Some("low".to_string()), "낮음".to_string()),
        (Some("medium".to_string()), "중간".to_string()),
        (Some("high".to_string()), "높음".to_string()),
        (Some("xhigh".to_string()), "최고".to_string()),
    ]
}

fn filter_subagent_providers_for_mode(
    registry: &ProviderRegistry,
    providers: &[PickerProvider],
    mode: &str,
) -> Vec<PickerProvider> {
    if mode.trim().eq_ignore_ascii_case("manual") {
        return providers.to_vec();
    }
    providers
        .iter()
        .filter(|provider| is_auto_poolable_subagent_harness(registry, &provider.id))
        .cloned()
        .collect()
}

fn switch_subagent_slot_harness(
    slot: &mut BotSubagentSpec,
    harness: String,
    model: Option<String>,
) {
    if !slot.harness.eq_ignore_ascii_case(&harness) {
        slot.account_id = None;
    }
    slot.harness = harness;
    slot.model = model;
    slot.effort = None;
}

pub fn format_bot_subagent_badge(config: &BotSubagentConfig) -> Option<(String, StatusTone)> {
    let mode = config.mode.trim().to_ascii_lowercase();
    let count = config.sub_agents.len();
    match mode.as_str() {
        "off" => None,
        "manual" => {
            let label = match (count > 0, config.failover_on_limit) {
                (true, true) => format!("서브 {count}개 · 한도 자동 전환"),
                (true, false) => format!("서브 {count}개"),
                (false, true) => "서브 지정 · 한도 자동 전환".to_string(),
                (false, false) => "서브 에이전트 · 직접 지정".to_string(),
            };
            Some((
                label,
                if count > 0 {
                    StatusTone::Done
                } else {
                    StatusTone::Running
                },
            ))
        }
        _ => {
            let label = if count > 0 && config.failover_on_limit {
                format!("서브 {count}개 · 한도 자동 전환")
            } else if count > 0 {
                format!("서브 {count}개 · 자동")
            } else {
                "서브 에이전트 · 자동".to_string()
            };
            Some((
                label,
                if config.failover_on_limit {
                    StatusTone::Running
                } else {
                    StatusTone::Idle
                },
            ))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotSubagentActivityItem {
    pub is_failover: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub role: Option<String>,
    pub status: String,
    pub summary: String,
}

fn normalize_subagent_summary(raw: Option<&str>) -> String {
    let trimmed = raw.map(str::trim).unwrap_or("");
    if trimmed.is_empty()
        || trimmed == "0단계"
        || trimmed.eq_ignore_ascii_case("0 steps")
        || trimmed.eq_ignore_ascii_case("direct")
    {
        "직접 응답".to_string()
    } else {
        trimmed.to_string()
    }
}

fn extract_provider_model_from_pair(
    registry: &ProviderRegistry,
    text: &str,
) -> (Option<String>, Option<String>) {
    let clean = text.trim();
    if clean.is_empty() {
        return (None, None);
    }
    if let Some((left, right)) = clean.split_once('·') {
        let p = left.trim();
        let m = right.trim();
        if let Some(desc) = registry.resolve(p) {
            return (
                Some(desc.id.clone()),
                (!m.is_empty()).then(|| m.to_string()),
            );
        }
    }
    if let Some(desc) = registry.resolve(clean) {
        return (Some(desc.id.clone()), None);
    }
    (None, None)
}

pub fn parse_subagent_tool_event_value(
    registry: &ProviderRegistry,
    val: &serde_json::Value,
) -> Option<BotSubagentActivityItem> {
    let obj = val.as_object()?;
    let str_field = |keys: &[&str]| -> Option<String> {
        for key in keys {
            if let Some(s) = obj.get(*key).and_then(serde_json::Value::as_str) {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
        None
    };
    let kind = str_field(&["kind", "type", "actionClass", "tool"]);
    let status_raw = str_field(&["status"]).unwrap_or_else(|| "done".to_string());
    let is_failover = kind
        .as_deref()
        .is_some_and(|k| k.eq_ignore_ascii_case("failover"));
    let is_subagent = is_failover
        || kind
            .as_deref()
            .is_some_and(|k| matches!(k.to_ascii_lowercase().as_str(), "subagent" | "sub_agent"))
        || status_raw.eq_ignore_ascii_case("handed_back");
    if !is_subagent {
        return None;
    }

    let mut provider = str_field(&["provider", "harness"]);
    let mut model = str_field(&["model"]);
    let mut role = str_field(&["role"]);
    let mut summary = str_field(&["summary"]);

    if (provider.is_none() || model.is_none())
        && let Some(detail) = str_field(&["detail", "name"])
    {
        if detail.starts_with('{')
            && let Ok(nested) = serde_json::from_str::<serde_json::Value>(&detail)
        {
            if provider.is_none() {
                provider = nested
                    .get("provider")
                    .or_else(|| nested.get("harness"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
            if model.is_none() {
                model = nested
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
            if role.is_none() {
                role = nested
                    .get("role")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
            if summary.is_none() {
                summary = nested
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
        } else {
            let (p, m) = extract_provider_model_from_pair(registry, &detail);
            if provider.is_none() {
                provider = p;
            }
            if model.is_none() {
                model = m;
            }
        }
    }

    Some(BotSubagentActivityItem {
        is_failover,
        provider,
        model,
        role,
        status: status_raw.to_ascii_lowercase(),
        summary: normalize_subagent_summary(summary.as_deref()),
    })
}

pub fn parse_subagent_tool_event_payload(
    registry: &ProviderRegistry,
    ev: &BotChatToolEventPayload,
) -> Option<BotSubagentActivityItem> {
    let kind_or_tool = ev
        .kind
        .as_deref()
        .or(ev.action_class.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ev.tool.trim());
    let is_failover = kind_or_tool.eq_ignore_ascii_case("failover");
    let is_subagent = is_failover
        || matches!(
            kind_or_tool.to_ascii_lowercase().as_str(),
            "subagent" | "sub_agent"
        )
        || ev.status.trim().eq_ignore_ascii_case("handed_back");
    if !is_subagent {
        return None;
    }

    let mut provider: Option<String> = None;
    let mut model: Option<String> = None;
    let mut role: Option<String> = None;
    let mut summary_text: Option<String> = None;

    for raw in [ev.summary.as_deref(), ev.detail.as_deref()] {
        let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if trimmed.starts_with('{')
            && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(trimmed)
        {
            if provider.is_none() {
                provider = parsed
                    .get("provider")
                    .or_else(|| parsed.get("harness"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
            if model.is_none() {
                model = parsed
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
            if role.is_none() {
                role = parsed
                    .get("role")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
            if summary_text.is_none() {
                summary_text = parsed
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
        }
    }

    for candidate in [ev.detail.as_deref(), ev.name.as_deref()] {
        if provider.is_some() && model.is_some() {
            break;
        }
        let Some(text) = candidate.map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if text.starts_with('{') {
            continue;
        }
        let (p, m) = extract_provider_model_from_pair(registry, text);
        if provider.is_none() {
            provider = p;
        }
        if model.is_none() {
            model = m;
        }
    }

    if role.is_none()
        && let Some(name) = ev.name.as_deref().map(str::trim).filter(|s| !s.is_empty())
    {
        let (p, _) = extract_provider_model_from_pair(registry, name);
        if p.is_none() && !matches!(name.to_ascii_lowercase().as_str(), "subagent" | "sub_agent") {
            role = Some(name.to_string());
        }
    }

    if summary_text.is_none() {
        summary_text = ev
            .summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('{'))
            .map(ToOwned::to_owned);
    }

    let status = match ev.status.trim().to_ascii_lowercase().as_str() {
        "" => "done".to_string(),
        other => other.to_string(),
    };

    Some(BotSubagentActivityItem {
        is_failover,
        provider,
        model,
        role,
        status,
        summary: normalize_subagent_summary(summary_text.as_deref()),
    })
}

pub fn collect_subagent_activity_items(
    registry: &ProviderRegistry,
    events: &[BotChatToolEventPayload],
) -> Vec<BotSubagentActivityItem> {
    events
        .iter()
        .filter_map(|ev| parse_subagent_tool_event_payload(registry, ev))
        .collect()
}

pub fn render_bot_subagent_event_strip(
    registry: &ProviderRegistry,
    items: &[BotSubagentActivityItem],
    palette: &'static ThemePalette,
) -> Option<gpui::Div> {
    if items.is_empty() {
        return None;
    }
    let mut list = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U));
    for (idx, item) in items.iter().enumerate() {
        let (status_glyph, status_label, status_tone) = match item.status.as_str() {
            "done" | "completed" | "ok" => ("●", "완료".to_string(), StatusTone::Done),
            "handed_back" | "handoff" => ("↩", "확인 반환".to_string(), StatusTone::Needs),
            "error" | "failed" => ("✕", "오류".to_string(), StatusTone::Failed),
            other => ("○", other.to_string(), StatusTone::Idle),
        };
        let model_label =
            format_bot_model_badge(registry, item.provider.as_deref(), item.model.as_deref())
                .or_else(|| {
                    item.provider
                        .as_deref()
                        .map(|raw| format_provider_display_name(registry, raw))
                        .filter(|s| !s.is_empty())
                });
        let kind_label = if item.is_failover {
            "한도 자동 전환"
        } else {
            "서브 에이전트"
        };
        let mut row = div()
            .id(("bots-subagent-event-row", idx))
            .w_full()
            .min_w_0()
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX7))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line2))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::legacy::T10_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .whitespace_nowrap()
                    .child(kind_label),
            )
            .child(status_pill(
                palette,
                status_glyph,
                status_label,
                status_tone,
            ));

        if let Some(badge) = model_label {
            row = row.child(render_bot_model_badge(&badge, palette));
        }
        if let Some(role) = item
            .role
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::legacy::T10_5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .whitespace_nowrap()
                    .child(truncate_utf8_chars(role, 24).to_string()),
            );
        }
        row = row.child(
            div()
                .flex_1()
                .min_w(px(dim::legacy::D80))
                .truncate()
                .text_size(px(type_scale::legacy::T10_5))
                .text_color(rgb(palette.fg3))
                .child(truncate_utf8_chars(&item.summary, 64).to_string()),
        );
        list = list.child(row);
    }
    Some(list)
}

/// Normalizes tool, skill, and peer-bot activity events into pill-strip tuples.
pub fn collect_bot_activity_pill_items<'a>(
    registry: &ProviderRegistry,
    events: &'a [BotChatToolEventPayload],
) -> Vec<(&'a str, &'a str, Option<&'a str>)> {
    events
        .iter()
        .filter(|ev| {
            parse_bot_call_events(std::slice::from_ref(ev)).is_empty()
                && parse_subagent_tool_event_payload(registry, ev).is_none()
        })
        .filter_map(|ev| {
            let name = ev
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    let trimmed = ev.tool.trim();
                    (!trimmed.is_empty()).then_some(trimmed)
                })?;
            let kind = match ev
                .kind
                .as_deref()
                .or(ev.action_class.as_deref())
                .map(str::trim)
            {
                Some("skill") => "skill",
                Some("bot" | "collaboration") => "bot",
                _ if name.starts_with('@') => "bot",
                _ => "tool",
            };
            let detail = ev
                .detail
                .as_deref()
                .or(ev.summary.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            Some((kind, name, detail))
        })
        .collect()
}

pub fn collect_extra_enabled_bot_tools(
    integrations: &[BotIntegrationRecord],
    browser_state: Option<&BotBrowserViewState>,
    mcp_servers: &[McpPreviewServer],
) -> Vec<(String, StatusTone)> {
    let mcp_ids: HashSet<&str> = mcp_servers
        .iter()
        .flat_map(|s| [s.id.trim(), s.name.trim()])
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = Vec::new();
    if let Some(browser) = browser_state
        && browser.read_enabled
    {
        let label = if browser.interact_enabled {
            "내장 브라우저 · 조작 가능"
        } else {
            "내장 브라우저 · 읽기 전용"
        };
        out.push((label.to_string(), StatusTone::Done));
    }
    for item in integrations {
        let label = item.resolved_label().trim();
        if label.is_empty() || mcp_ids.contains(item.id.trim()) || mcp_ids.contains(label) {
            continue;
        }
        let tone = if item.connected || item.has_vault_ref {
            StatusTone::Done
        } else {
            StatusTone::Idle
        };
        out.push((label.to_string(), tone));
    }
    out
}

pub fn render_bot_enabled_tools_tray(
    tools: &[(String, StatusTone)],
    palette: &'static ThemePalette,
) -> Option<gpui::Div> {
    if tools.is_empty() {
        return None;
    }
    let mut row = div()
        .w_full()
        .px(px(space::S3_5U))
        .pt(px(space::S2U))
        .pb(px(space::S1U))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::S1_5U))
        .child(
            div()
                .text_size(px(type_scale::legacy::T10_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child("활성 도구"),
        );
    for (ix, (label, tone)) in tools.iter().take(6).enumerate() {
        let glyph = match tone {
            StatusTone::Done => "●",
            StatusTone::Needs => "◉",
            StatusTone::Failed => "✕",
            _ => "○",
        };
        row = row.child(div().id(("bots-enabled-tool", ix)).child(status_pill(
            palette,
            glyph,
            label.clone(),
            *tone,
        )));
    }
    Some(row)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummarizedBotActivityPill<'a> {
    pub kind: &'static str,
    pub name: &'a str,
    pub detail: Option<&'a str>,
    pub count: usize,
}

fn normalize_activity_pill_kind(raw: &str) -> &'static str {
    match raw.trim() {
        "skill" => "skill",
        "bot" => "bot",
        _ => "tool",
    }
}

fn activity_pill_group_key(kind: &'static str, name: &str) -> (&'static str, String) {
    let canonical = if kind == "bot" {
        name.trim_start_matches('@')
    } else {
        name
    };
    (kind, canonical.to_lowercase())
}

pub fn summarize_bot_activity_pill_items<'a>(
    items: &[(&'a str, &'a str, Option<&'a str>)],
) -> Vec<SummarizedBotActivityPill<'a>> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut keys_with_detail: HashSet<(&'static str, String)> = HashSet::new();
    for &(raw_kind, raw_name, raw_detail) in items {
        let name = raw_name.trim();
        if name.is_empty() {
            continue;
        }
        let has_detail = raw_detail
            .map(str::trim)
            .is_some_and(|detail| !detail.is_empty());
        if has_detail {
            let kind = normalize_activity_pill_kind(raw_kind);
            keys_with_detail.insert(activity_pill_group_key(kind, name));
        }
    }

    let mut summarized: Vec<SummarizedBotActivityPill<'a>> = Vec::new();
    let mut index_by_key: HashMap<(&'static str, String), usize> = HashMap::new();
    for &(raw_kind, raw_name, raw_detail) in items {
        let name = raw_name.trim();
        if name.is_empty() {
            continue;
        }
        let kind = normalize_activity_pill_kind(raw_kind);
        let detail = raw_detail.map(str::trim).filter(|d| !d.is_empty());
        let key = activity_pill_group_key(kind, name);
        if detail.is_none() && keys_with_detail.contains(&key) {
            continue;
        }
        if let Some(&idx) = index_by_key.get(&key) {
            summarized[idx].count += 1;
        } else {
            index_by_key.insert(key, summarized.len());
            summarized.push(SummarizedBotActivityPill {
                kind,
                name,
                detail,
                count: 1,
            });
        }
    }
    summarized
}

fn is_absolute_or_home_path(text: &str) -> bool {
    text.starts_with('/')
        || text == "~"
        || text.starts_with("~/")
        || text.starts_with("~\\")
        || (text.len() >= 3
            && text.as_bytes()[0].is_ascii_alphabetic()
            && text.as_bytes()[1] == b':'
            && matches!(text.as_bytes()[2], b'/' | b'\\'))
}

fn extract_path_tail(path: &str) -> Option<&str> {
    path.split(['/', '\\']).rev().find(|seg| {
        !(seg.is_empty()
            || matches!(*seg, "~" | "." | "..")
            || seg.len() == 2 && seg.ends_with(':') && seg.as_bytes()[0].is_ascii_alphabetic())
    })
}

fn strip_shell_wrapper_prefix(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    for prefix in [
        "/bin/zsh -lc ",
        "/bin/zsh -c ",
        "/bin/bash -lc ",
        "/bin/bash -c ",
        "/bin/sh -c ",
        "zsh -lc ",
        "zsh -c ",
        "bash -lc ",
        "bash -c ",
        "sh -c ",
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let unquoted = rest.trim();
            let inner = unquoted
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .or_else(|| unquoted.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
                .unwrap_or(unquoted)
                .trim();
            return Some(inner);
        }
    }
    None
}

/// Converts a shell-wrapped command string (such as `/bin/zsh -lc '...'`) into a concise Korean label.
pub fn humanize_shell_command_pill(raw: &str) -> Option<String> {
    let inner = strip_shell_wrapper_prefix(raw)?;
    if inner.is_empty() {
        return Some("명령 실행".to_string());
    }
    let mut tokens = inner.split_whitespace();
    let first = tokens.next().unwrap_or_default();
    let second = tokens.next().unwrap_or_default();
    let base_cmd = first.rsplit('/').next().unwrap_or(first);
    let label = match (base_cmd, second) {
        ("rg" | "grep" | "ag", _) => "코드 검색",
        ("git", "status") => "Git 상태 확인",
        ("git", "diff") => "Git 변경 확인",
        ("git", "log" | "show") => "Git 기록 확인",
        ("git", _) => "Git 조회",
        ("cargo", "test") | ("pytest", _) | ("vitest", _) => "테스트 실행",
        ("cargo", "check" | "build") | ("tsc", _) => "빌드 확인",
        ("npm" | "pnpm" | "yarn", "test") => "테스트 실행",
        ("npm" | "pnpm" | "yarn", "build" | "check") => "빌드 확인",
        ("cat" | "head" | "tail" | "sed" | "nl", _) => "파일 읽기",
        ("ls" | "find" | "tree" | "fd", _) => "파일 목록 확인",
        ("sqlite3", _) => "DB 조회",
        ("gh", _) => "GitHub 조회",
        ("curl" | "wget", _) => "웹 조회",
        _ => "명령 실행",
    };
    Some(label.to_string())
}

fn humanize_activity_tool_name(name: &str) -> Option<String> {
    if let Some(shell_label) = humanize_shell_command_pill(name) {
        return Some(shell_label);
    }
    match name.trim() {
        "github_read_repo_activity" => Some("GitHub 활동 조회".to_string()),
        "web_fetch_readonly" => Some("웹 문서 조회".to_string()),
        "propose_next_actions" => Some("다음 단계 제안".to_string()),
        _ => None,
    }
}

pub fn format_activity_pill_detail(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(shell_label) = humanize_shell_command_pill(trimmed) {
        return Some(shell_label);
    }
    if trimmed.contains("://") {
        return Some(truncate_utf8_chars(trimmed, 32).to_string());
    }
    if is_absolute_or_home_path(trimmed) {
        let tail = extract_path_tail(trimmed)?;
        return Some(truncate_utf8_chars(tail, 32).to_string());
    }
    if !trimmed.chars().any(char::is_whitespace)
        && (trimmed.contains('/') || trimmed.contains('\\'))
    {
        let segments: Vec<&str> = trimmed
            .split(['/', '\\'])
            .filter(|seg| !seg.is_empty() && *seg != ".")
            .collect();
        if segments.len() <= 2
            && trimmed.chars().count() <= 32
            && !trimmed.starts_with("./")
            && !trimmed.starts_with("../")
        {
            return Some(trimmed.to_string());
        }
        let tail = extract_path_tail(trimmed)?;
        return Some(truncate_utf8_chars(tail, 32).to_string());
    }
    if trimmed.split_whitespace().any(is_absolute_or_home_path) {
        let shortened = trimmed
            .split_whitespace()
            .filter_map(|token| {
                if is_absolute_or_home_path(token) {
                    extract_path_tail(token)
                } else {
                    Some(token)
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        if shortened.is_empty() {
            return None;
        }
        return Some(truncate_utf8_chars(&shortened, 32).to_string());
    }
    Some(truncate_utf8_chars(trimmed, 32).to_string())
}

/// Formats a tool, skill, or peer-bot activity pill with human-readable labels instead of raw shell commands.
#[cfg(test)]
pub fn format_activity_pill_label(kind: &str, name: &str, detail: Option<&str>) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = normalize_activity_pill_kind(kind);
    let entry = SummarizedBotActivityPill {
        kind: normalized,
        name: trimmed,
        detail,
        count: 1,
    };
    Some(format_summarized_activity_pill_label(&entry))
}

pub fn format_summarized_activity_pill_label(entry: &SummarizedBotActivityPill<'_>) -> String {
    let trimmed = entry.name.trim();
    let humanized_name = if entry.kind == "tool" {
        humanize_activity_tool_name(trimmed)
    } else {
        None
    };
    let effective_name = humanized_name.as_deref().unwrap_or(trimmed);
    let base = match entry.kind {
        "skill" => format!("스킬 · {effective_name}"),
        "bot" => {
            if effective_name.starts_with('@') {
                format!("협업 · {effective_name}")
            } else {
                format!("협업 · @{effective_name}")
            }
        }
        _ => format!("도구 · {effective_name}"),
    };
    if entry.count > 1 {
        return format!("{base} ×{}", entry.count);
    }
    let comparable_name = if entry.kind == "bot" {
        effective_name.trim_start_matches('@')
    } else {
        effective_name
    };
    let Some(raw_detail) = entry.detail.map(str::trim).filter(|d| !d.is_empty()) else {
        return base;
    };
    if raw_detail.eq_ignore_ascii_case(effective_name)
        || raw_detail.eq_ignore_ascii_case(comparable_name)
    {
        return base;
    }
    match format_activity_pill_detail(raw_detail) {
        Some(formatted) if !formatted.eq_ignore_ascii_case(comparable_name) => {
            format!("{base} · {formatted}")
        }
        _ => base,
    }
}

pub fn render_bot_activity_pill_strip(
    items: &[(&str, &str, Option<&str>)],
    palette: &'static ThemePalette,
) -> Option<gpui::Div> {
    let summarized = summarize_bot_activity_pill_items(items);
    if summarized.is_empty() {
        return None;
    }
    let mut strip = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U));
    for entry in &summarized {
        let label = format_summarized_activity_pill_label(entry);
        strip = strip.child(
            div()
                .flex_shrink_0()
                .max_w_full()
                .px(px(space::S2U))
                .py(px(space::legacy::PX2_5))
                .rounded_full()
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line2))
                .text_size(px(type_scale::legacy::T10_5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .child(div().w_full().whitespace_nowrap().truncate().child(label)),
        );
    }
    Some(strip)
}

fn centered_bots_feed_row(child: AnyElement) -> gpui::Div {
    div()
        .w_full()
        .px(px(space::S6U))
        .flex()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                .child(child),
        )
}

/// Renders the clickable top pagination row (`이전 대화 불러오기`) for virtualized bot and room feeds.
pub fn render_load_older_messages_row<F>(
    id: impl Into<ElementId>,
    loading: bool,
    palette: &'static ThemePalette,
    on_click: F,
) -> gpui::Div
where
    F: Fn(&mut App) + 'static,
{
    let label = if loading {
        "이전 대화 불러오는 중…"
    } else {
        "이전 대화 불러오기"
    };
    div().w_full().flex().justify_center().child(
        div()
            .id(id)
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S3_5U))
            .py(px(space::S1_5U))
            .rounded_full()
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line2))
            .text_size(px(type_scale::legacy::T11_5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if loading {
                rgb(palette.fg3)
            } else {
                rgb(palette.fg)
            })
            .when(!loading, |d| {
                d.hover(|s| s.bg(rgb(palette.s3)))
                    .cursor_pointer()
                    .on_click(move |_, _, cx| on_click(cx))
            })
            .child(label),
    )
}

fn extract_tool_output_blob_ref(
    message_blob_id: Option<&str>,
    message_truncated: bool,
    tool_events: &[serde_json::Value],
) -> Option<(String, String)> {
    if message_truncated && let Some(id) = message_blob_id.map(str::trim).filter(|s| !s.is_empty())
    {
        return Some((id.to_string(), String::new()));
    }
    for ev in tool_events {
        let Some(obj) = ev.as_object() else {
            continue;
        };
        let blob_id = obj
            .get("toolOutputBlobId")
            .or_else(|| obj.get("tool_output_blob_id"))
            .or_else(|| obj.get("blobRef"))
            .or_else(|| obj.get("blob_ref"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(id) = blob_id {
            let preview = obj
                .get("output")
                .or_else(|| obj.get("preview"))
                .or_else(|| obj.get("summary"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            return Some((id.to_string(), preview.to_string()));
        }
    }
    None
}

/// Renders an inline `<= 16 KiB` tool output preview card with on-demand `"전체 출력 보기"` expansion.
pub fn render_tool_output_blob_card<F>(
    id: impl Into<ElementId>,
    preview_raw: &str,
    state: Option<&ToolOutputBlobViewState>,
    palette: &'static ThemePalette,
    on_toggle_or_load: F,
) -> gpui::Stateful<gpui::Div>
where
    F: Fn(&mut App) + 'static,
{
    let (action_label, loading, display_text, size_note, error_note) = match state {
        Some(ToolOutputBlobViewState::Loading) => {
            let (preview, _) =
                truncate_tool_output_preview(preview_raw, TOOL_OUTPUT_PREVIEW_MAX_BYTES);
            ("불러오는 중…", true, preview, None, None)
        }
        Some(ToolOutputBlobViewState::Loaded {
            content,
            byte_len,
            truncated,
            expanded,
        }) => {
            let size_label = if *truncated {
                format!("{:.1} KiB (서버 상한)", (*byte_len as f64) / 1024.0)
            } else {
                format!("{:.1} KiB", (*byte_len as f64) / 1024.0)
            };
            if *expanded {
                ("출력 접기", false, content.clone(), Some(size_label), None)
            } else {
                let (preview, _) =
                    truncate_tool_output_preview(preview_raw, TOOL_OUTPUT_PREVIEW_MAX_BYTES);
                ("전체 출력 보기", false, preview, Some(size_label), None)
            }
        }
        Some(ToolOutputBlobViewState::Error(err)) => {
            let (preview, _) =
                truncate_tool_output_preview(preview_raw, TOOL_OUTPUT_PREVIEW_MAX_BYTES);
            ("다시 불러오기", false, preview, None, Some(err.clone()))
        }
        None => {
            let (preview, _) =
                truncate_tool_output_preview(preview_raw, TOOL_OUTPUT_PREVIEW_MAX_BYTES);
            ("전체 출력 보기", false, preview, None, None)
        }
    };

    let mut header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_1()
                .min_w(px(dim::legacy::D120))
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(space::S1_5U))
                .child(status_pill(palette, "▤", "도구 출력", StatusTone::Idle))
                .when_some(size_note, |d, note| {
                    d.child(
                        div()
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .child(note),
                    )
                }),
        );

    let action_btn = div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line2))
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if loading {
            rgb(palette.fg3)
        } else {
            rgb(palette.fg)
        })
        .when(!loading, |d| {
            d.hover(|s| s.bg(rgb(palette.s3)))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    on_toggle_or_load(cx);
                })
        })
        .child(action_label);
    header = header.child(action_btn);

    let mut card = div()
        .id(id)
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(header);

    if let Some(err) = error_note {
        card = card.child(
            div()
                .w_full()
                .min_w(px(dim::legacy::D120))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.failed))
                .child(err),
        );
    }

    if !display_text.trim().is_empty() {
        card = card.child(
            div()
                .w_full()
                .min_w(px(dim::legacy::D120))
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::legacy::LH_16_5))
                .text_color(rgb(palette.fg2))
                .child(display_text),
        );
    }

    card
}

#[allow(clippy::too_many_arguments)]
fn render_chat_message_bubble(
    ix: usize,
    bot: &BotListItemView,
    bot_title: &str,
    msg: &BotChatMessageView,
    has_later_user_message: bool,
    can_submit_a2ui: bool,
    palette: &'static ThemePalette,
    registry: &ProviderRegistry,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    mention_candidates: &[BotMentionCandidate],
    expanded_bot_calls: &HashSet<String>,
    submitted_inline_a2ui_labels: &HashMap<String, String>,
    inline_a2ui_toggle_overrides: &HashMap<String, HashMap<String, bool>>,
    inline_a2ui_tx: &async_channel::Sender<BotInlineA2UiAction>,
    on_open_image_preview: &OpenImagePreviewHandler,
    on_open_loopback_url: &OpenLoopbackUrlHandler,
    workspace_root: Option<&Path>,
    streaming_md_cache: &Arc<Mutex<StreamingMarkdownCache>>,
    layout_probe: Option<&LayoutProbe>,
    genui_probe: Option<GenUiLayoutProbe>,
    tool_output_blobs: &HashMap<String, ToolOutputBlobViewState>,
    pane_entity: Entity<BotsPane>,
) -> gpui::Stateful<gpui::Div> {
    let is_user = msg.role.trim().eq_ignore_ascii_case("user");

    if is_user {
        let user_content = read_firing(&msg.content).unwrap_or(msg.content.as_str());
        let mention_names: Vec<&str> = mention_candidates
            .iter()
            .flat_map(|c| {
                [c.display_name.as_str(), c.slug.as_str()]
                    .into_iter()
                    .filter(|s| !s.trim().is_empty())
            })
            .collect();
        let has_mentions = parse_mention_segments(user_content, &mention_names)
            .iter()
            .any(|seg| matches!(seg, MentionSegment::Mention(_)));
        let ctx_id = msg.message_id.clone();
        let ctx_content = user_content.to_string();
        let pane_for_ctx = pane_entity.clone();

        let user_link_open = Some(on_open_loopback_url.clone());
        let user_workspace_root = workspace_root.map(Path::to_path_buf);
        let user_link_handler: SelectableLinkClickHandler = Arc::new(move |target, _window, cx| {
            open_safe_markdown_link(
                target,
                user_workspace_root.as_deref(),
                user_link_open.as_ref(),
                cx,
            );
        });
        let user_bubble_body = if has_mentions {
            render_user_message_with_mentions(user_content, mention_candidates, palette)
        } else {
            render_selectable_markdown_blocks(&SelectableMarkdownParams {
                card_ix: ix,
                section: 0,
                content: user_content,
                palette,
                base_color: rgb(palette.fg),
                code_bg: rgb(palette.s1),
                selection,
                focus_handle,
                on_click_link: Some(user_link_handler),
            })
            .into_any_element()
        };

        let user_media = extract_chat_media_references(user_content);
        let mut user_row = div()
            .id(("bots-chat-msg", ix))
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(space::S1_5U))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                let id = ctx_id.clone();
                let body = ctx_content.clone();
                let pos = event.position;
                pane_for_ctx.update(cx, |this, cx| {
                    this.focus_handle.focus(window);
                    this.context_menu = Some(ContextMenuTarget {
                        position: pos,
                        message_text: body,
                        item_id: id,
                    });
                    cx.notify();
                });
            })
            .child(div().w_full().min_w_0().flex().justify_end().child(
                render_user_message_bubble(UserMessageBubbleStyle::BOTS, palette, user_bubble_body),
            ));
        if !user_media.images.is_empty() {
            user_row = user_row.child(render_chat_image_gallery(
                "bots-user-img-card",
                ix,
                &user_media.images,
                palette,
                Some(on_open_image_preview.clone()),
            ));
        }
        if !user_media.loopback_urls.is_empty() {
            user_row = user_row.child(render_chat_loopback_links(
                "bots-user-loopback-link",
                ix,
                &user_media.loopback_urls,
                palette,
                Some(on_open_loopback_url.clone()),
            ));
        }
        if let Some(ts) = msg.created_label.clone() {
            user_row = user_row.child(
                div()
                    .flex_shrink_0()
                    .mt(px(space::S1U))
                    .pr(px(space::S1U))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg4))
                    .child(ts),
            );
        }
        return user_row;
    }

    let cleaned_assistant_content = clean_bot_response(&msg.content);
    let (prose_only_content, untrusted_snippets) =
        extract_untrusted_web_snippets(&cleaned_assistant_content);
    let effective_prose = if prose_only_content.is_empty() && untrusted_snippets.is_empty() {
        cleaned_assistant_content.clone()
    } else {
        prose_only_content
    };
    let ctx_id = msg.message_id.clone();
    let ctx_content = effective_prose.clone();
    let pane_for_ctx = pane_entity.clone();

    let is_streaming_msg = is_streaming_bot_view_message(msg);
    let mut body = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .when_some(layout_probe.cloned(), |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock()
                            && let Some(b) = children.first().copied()
                        {
                            map.insert("bots-stream-msg-header", b);
                        }
                    })
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(render_resolved_bot_avatar(
                            &resolve_bot_avatar(
                                bot.avatar_seed.as_deref(),
                                &format!("{}{}", bot.bot_id, bot.role),
                                palette.agents.len(),
                            ),
                            palette,
                            None,
                            20.0,
                            palette.s1,
                        ))
                        .child(
                            div()
                                .min_w(px(space::legacy::PX60))
                                .max_w_full()
                                .truncate()
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(bot_title.to_string()),
                        ),
                )
                .when(is_streaming_msg, |d| {
                    d.child(status_pill(palette, "◐", "응답 중", StatusTone::Running))
                }),
        )
        .when(!effective_prose.is_empty(), |d| {
            let link_open = Some(on_open_loopback_url.clone());
            let assistant_workspace_root = workspace_root.map(Path::to_path_buf);
            let link_handler: SelectableLinkClickHandler = Arc::new(move |target, _window, cx| {
                open_safe_markdown_link(
                    target,
                    assistant_workspace_root.as_deref(),
                    link_open.as_ref(),
                    cx,
                );
            });
            let rendered_blocks =
                render_bot_assistant_markdown_blocks(&RoomAssistantMarkdownParams {
                    card_ix: ix,
                    section: 1,
                    room_id: None,
                    room_turn_seq: None,
                    bot_id: &bot.bot_id,
                    bot_title,
                    message_id: &msg.message_id,
                    is_streaming_msg,
                    has_later_user_message,
                    can_submit_a2ui,
                    content: &effective_prose,
                    palette,
                    base_color: rgb(palette.fg),
                    code_bg: rgb(palette.s2),
                    selection: selection.clone(),
                    focus_handle: focus_handle.clone(),
                    submitted_a2ui_labels: submitted_inline_a2ui_labels,
                    toggle_overrides: inline_a2ui_toggle_overrides,
                    a2ui_tx: inline_a2ui_tx,
                    streaming_md_cache,
                    on_click_link: Some(link_handler),
                    genui_probe,
                });
            d.child(
                div()
                    .w_full()
                    .min_w_0()
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .text_size(px(type_scale::legacy::T13_5))
                    .line_height(px(type_scale::LH_BODY))
                    .text_color(rgb(palette.fg))
                    .when_some(layout_probe.cloned(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock()
                                && let Some(b) = children.first().copied()
                            {
                                map.insert("bots-stream-msg-body", b);
                            }
                        })
                    })
                    .child(rendered_blocks),
            )
        });

    let assistant_media = extract_chat_media_references(&effective_prose);
    if !assistant_media.images.is_empty() {
        body = body.child(render_chat_image_gallery(
            "bots-assistant-img-card",
            ix,
            &assistant_media.images,
            palette,
            Some(on_open_image_preview.clone()),
        ));
    }
    if !assistant_media.loopback_urls.is_empty() {
        body = body.child(render_chat_loopback_links(
            "bots-assistant-loopback-link",
            ix,
            &assistant_media.loopback_urls,
            palette,
            Some(on_open_loopback_url.clone()),
        ));
    }

    for snippet in &untrusted_snippets {
        body = body.child(render_untrusted_web_snippet_card(snippet, palette));
    }

    let bot_calls = parse_bot_call_events(&msg.tool_events);
    if !bot_calls.is_empty() {
        let mut call_list = div().w_full().flex().flex_col().gap(px(space::S1_5U));
        for (call_ix, call) in bot_calls.iter().enumerate() {
            let call_key = format!("{}:{call_ix}", msg.message_id);
            let expanded = expanded_bot_calls.contains(&call_key);
            let on_toggle: Option<BotCallToggleHandler> = match call {
                BotCallDisplayKind::Outgoing { .. } => None,
                BotCallDisplayKind::Incoming { .. } | BotCallDisplayKind::Reply { .. } => {
                    let pane_for_toggle = pane_entity.clone();
                    let toggle_key = call_key.clone();
                    Some(Arc::new(move |_, app| {
                        let k = toggle_key.clone();
                        pane_for_toggle.update(app, |this, cx| {
                            this.toggle_bot_call_expanded(k, cx);
                        });
                    }))
                }
            };
            call_list = call_list.child(render_bot_call_row(
                ("bots-call-row", ix * 64 + call_ix),
                call,
                expanded,
                palette,
                on_toggle,
            ));
        }
        body = body.child(call_list);
    }

    let subagent_items = collect_subagent_activity_items(registry, &msg.tool_events);
    if let Some(sub_strip) = render_bot_subagent_event_strip(registry, &subagent_items, palette) {
        body = body.child(sub_strip);
    }

    let activity_items = collect_bot_activity_pill_items(registry, &msg.tool_events);
    if let Some(strip) = render_bot_activity_pill_strip(&activity_items, palette) {
        body = body.child(strip);
    }

    for title in &msg.work_titles {
        body = body.child(
            div()
                .flex_shrink_0()
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .child(format!("연결 작업 · {title}")),
        );
    }

    if msg.truncated
        && let Some(blob_id) = msg
            .tool_output_blob_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let blob_id_owned = blob_id.to_string();
        let pane_for_blob = pane_entity.clone();
        body = body.child(render_tool_output_blob_card(
            ("bots-tool-blob", ix),
            "",
            tool_output_blobs.get(blob_id),
            palette,
            move |cx| {
                let id = blob_id_owned.clone();
                pane_for_blob.update(cx, |this, cx| {
                    this.request_or_toggle_tool_output_blob(id, cx);
                });
            },
        ));
    }

    if let Some(ts) = msg.created_label.clone() {
        body = body.child(
            div()
                .flex_shrink_0()
                .pt(px(space::S0_5U))
                .flex()
                .items_center()
                .justify_end()
                .child(
                    div()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg4))
                        .child(ts),
                ),
        );
    }

    div()
        .id(("bots-chat-msg", ix))
        .relative()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .max_w_full()
        .px(px(space::S4U))
        .py(px(space::legacy::PX13))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            let id = ctx_id.clone();
            let body = ctx_content.clone();
            let pos = event.position;
            pane_for_ctx.update(cx, |this, cx| {
                this.focus_handle.focus(window);
                this.context_menu = Some(ContextMenuTarget {
                    position: pos,
                    message_text: body,
                    item_id: id,
                });
                cx.notify();
            });
        })
        .child(body)
}

#[allow(clippy::too_many_arguments)]
fn render_run_card(
    ix: usize,
    bot: &BotListItemView,
    bot_title: &str,
    run: &BotRunItemView,
    is_selected: bool,
    copied: bool,
    palette: &'static ThemePalette,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    on_open_image_preview: &OpenImagePreviewHandler,
    on_open_loopback_url: &OpenLoopbackUrlHandler,
    pane_entity: Entity<BotsPane>,
) -> gpui::Stateful<gpui::Div> {
    let spec = badge_for_run_state(&run.state);
    let run_id_for_click = run.run_id.clone();
    let summary_opt = run
        .summary
        .as_deref()
        .map(humanize_bot_summary)
        .filter(|s| !s.is_empty());
    let clean_prompt = {
        let humanized = humanize_bot_summary(&run.prompt);
        if humanized.is_empty() {
            run.prompt.clone()
        } else {
            humanized
        }
    };
    let full_copy_text = match &summary_opt {
        Some(summary) => summary.clone(),
        None => clean_prompt.clone(),
    };
    let card_bg = if is_selected { palette.s2 } else { palette.s1 };
    let border = if is_selected {
        palette.active_border()
    } else {
        rgba(palette.line)
    };
    let ctx_id = run.run_id.clone();
    let ctx_text = full_copy_text.clone();
    let pane_for_ctx = pane_entity.clone();
    let copy_id = run.run_id.clone();
    let copy_text = full_copy_text.clone();
    let pane_for_copy = pane_entity.clone();
    let pane_for_select = pane_entity;

    let mut card = div()
        .id(("bots-run-card", ix))
        .relative()
        .flex_shrink_0()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .px(px(space::legacy::PX15))
        .py(px(space::legacy::PX13))
        .rounded(px(radius::LG))
        .bg(rgb(card_bg))
        .hover(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_2()))
        .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
        .border_1()
        .border_color(border)
        .shadow(palette.lift_1())
        .cursor_pointer()
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            let id = ctx_id.clone();
            let body = ctx_text.clone();
            let pos = event.position;
            pane_for_ctx.update(cx, |this, cx| {
                this.focus_handle.focus(window);
                this.context_menu = Some(ContextMenuTarget {
                    position: pos,
                    message_text: body,
                    item_id: id,
                });
                cx.notify();
            });
        })
        .on_click(move |_, _, cx| {
            let rid = run_id_for_click.clone();
            pane_for_select.update(cx, |this, cx| {
                this.selected_run_id = if this.selected_run_id.as_deref() == Some(rid.as_str()) {
                    None
                } else {
                    Some(rid)
                };
                cx.notify();
            });
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(status_badge(palette, spec))
                .child(
                    div()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.fg4))
                        .whitespace_nowrap()
                        .child(format_run_timestamp(run.created_at)),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap(px(space::legacy::PX9))
                .child(
                    div()
                        .size(px(component_size::ICON_LG))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(palette.s3))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg2))
                        .child("나"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(type_scale::legacy::T13))
                        .line_height(px(type_scale::legacy::LH_21))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(render_selectable_markdown_blocks(
                            &SelectableMarkdownParams {
                                card_ix: ix,
                                section: 2,
                                content: &clean_prompt,
                                palette,
                                base_color: rgb(palette.fg),
                                code_bg: rgb(palette.s2),
                                selection: selection.clone(),
                                focus_handle: focus_handle.clone(),
                                on_click_link: None,
                            },
                        )),
                ),
        );

    if let Some(summary) = summary_opt {
        card = card.child(
            div()
                .w_full()
                .min_w_0()
                .pt(px(space::S2U))
                .border_t_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_start()
                .gap(px(space::legacy::PX9))
                .child(render_resolved_bot_avatar(
                    &resolve_bot_avatar(
                        bot.avatar_seed.as_deref(),
                        &format!("{}{}", bot.bot_id, bot.role),
                        palette.agents.len(),
                    ),
                    palette,
                    None,
                    20.0,
                    card_bg,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg3))
                                .child(bot_title.to_string()),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::legacy::LH_21))
                                .text_color(rgb(palette.fg2))
                                .child(render_selectable_markdown_blocks(
                                    &SelectableMarkdownParams {
                                        card_ix: ix,
                                        section: 3,
                                        content: &summary,
                                        palette,
                                        base_color: rgb(palette.fg2),
                                        code_bg: rgb(palette.s2),
                                        selection,
                                        focus_handle,
                                        on_click_link: None,
                                    },
                                )),
                        )
                        .when_some(
                            {
                                let media = extract_chat_media_references(&summary);
                                (!media.images.is_empty() || !media.loopback_urls.is_empty())
                                    .then_some(media)
                            },
                            |col, media| {
                                let mut col = col;
                                if !media.images.is_empty() {
                                    col = col.child(render_chat_image_gallery(
                                        "bots-run-img-card",
                                        ix,
                                        &media.images,
                                        palette,
                                        Some(on_open_image_preview.clone()),
                                    ));
                                }
                                if !media.loopback_urls.is_empty() {
                                    col = col.child(render_chat_loopback_links(
                                        "bots-run-loopback-link",
                                        ix,
                                        &media.loopback_urls,
                                        palette,
                                        Some(on_open_loopback_url.clone()),
                                    ));
                                }
                                col
                            },
                        ),
                ),
        );
    }

    card.child(
        div()
            .pt(px(space::S0_5U))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(render_copy_chip(
                ("bots-run-copy", ix),
                copied,
                palette,
                move |_, cx| {
                    let id = copy_id.clone();
                    let body = copy_text.clone();
                    pane_for_copy.update(cx, |this, cx| {
                        this.copy_text_with_feedback(id, body, cx);
                    });
                },
            ))
            .child(
                div()
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg4))
                    .whitespace_nowrap()
                    .child(short_run_id(&run.run_id)),
            ),
    )
}

fn render_inspector_summary_card(
    bot: &BotListItemView,
    runs: &[BotRunItemView],
    pending_approvals: &[BotApprovalCard],
    palette: &'static ThemePalette,
) -> gpui::Div {
    let state_spec = roster_status_badge(bot, runs, pending_approvals);
    let approval_mode = BotApprovalMode::from_bot(bot.approval_mode.as_deref(), bot.autonomy_level);

    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg3))
                .child("요약"),
        )
        .child(render_inspector_kv_row(
            "상태",
            status_badge(palette, state_spec).into_any_element(),
            palette,
            false,
        ))
        .child(render_inspector_kv_row(
            "확인 기준",
            div()
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(approval_mode.label())
                .into_any_element(),
            palette,
            true,
        ))
        .child(render_inspector_kv_row(
            "적용 범위",
            div()
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg2))
                .child("모든 등록 프로젝트 재사용")
                .into_any_element(),
            palette,
            true,
        ))
        .child(render_inspector_kv_row(
            "대화 기록",
            div()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg2))
                .child(format!("{}건", runs.len()))
                .into_any_element(),
            palette,
            true,
        ))
}

fn render_inspector_permissions_summary_card(
    bot: &BotListItemView,
    palette: &'static ThemePalette,
) -> gpui::Div {
    let current = BotApprovalMode::from_bot(bot.approval_mode.as_deref(), bot.autonomy_level);
    let can_draft_without_ask = current.autonomy_level() >= 1;
    let can_allowlisted_write = current.autonomy_level() >= 2;
    let can_delegate = current.autonomy_level() >= 3;

    let items: [(&str, &str, StatusTone); 6] = [
        ("자료 읽기·검색", "바로 실행", StatusTone::Done),
        (
            "파일 초안 작성",
            if can_draft_without_ask {
                "바로 실행"
            } else {
                "먼저 물어봄"
            },
            if can_draft_without_ask {
                StatusTone::Done
            } else {
                StatusTone::Needs
            },
        ),
        (
            "허용된 외부 기록",
            if can_allowlisted_write {
                "바로 실행"
            } else {
                "먼저 물어봄"
            },
            if can_allowlisted_write {
                StatusTone::Done
            } else {
                StatusTone::Needs
            },
        ),
        (
            "코딩 세션 위임",
            if can_delegate {
                "바로 실행"
            } else {
                "먼저 물어봄"
            },
            if can_delegate {
                StatusTone::Done
            } else {
                StatusTone::Needs
            },
        ),
        ("결제·삭제 실행", "항상 물어봄", StatusTone::Needs),
        ("자격 증명 평문 접근", "차단", StatusTone::Refusal),
    ];

    let mut card = div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg3))
                        .child("허용·묻기 목록"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg4))
                        .child("6개 항목"),
                ),
        );

    for (idx, (label, status, tone)) in items.into_iter().enumerate() {
        card = card.child(render_inspector_kv_row(
            label,
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.tone_hex(tone)))
                .child(status)
                .into_any_element(),
            palette,
            idx > 0,
        ));
    }

    card
}

fn render_inspector_history_card(
    runs: &[BotRunItemView],
    palette: &'static ThemePalette,
) -> gpui::Div {
    let mut card = div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg3))
                        .child("최근 기록"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg4))
                        .child(format!("{}건", runs.len())),
                ),
        );

    if runs.is_empty() {
        return card.child(
            div()
                .py(px(space::S2U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg4))
                .child("아직 실행 기록이 없습니다."),
        );
    }

    for (idx, run) in runs.iter().take(12).enumerate() {
        let badge = badge_for_run_state(&run.state);
        card = card.child(
            div()
                .when(idx > 0, |d| {
                    d.pt(px(space::S2U))
                        .border_t_1()
                        .border_color(rgba(palette.line))
                })
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(run.prompt.clone()),
                        )
                        .child(status_badge(palette, badge)),
                )
                .when_some(run.summary.as_ref(), |d, summary| {
                    d.child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child(humanize_bot_summary(summary)),
                    )
                }),
        );
    }

    card
}

fn render_inspector_kv_row(
    label: &'static str,
    value: gpui::AnyElement,
    palette: &'static ThemePalette,
    top_border: bool,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .when(top_border, |d| {
            d.pt(px(space::legacy::PX7))
                .border_t_1()
                .border_color(rgba(palette.line))
        })
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg4))
                .whitespace_nowrap()
                .child(label),
        )
        .child(value)
}

fn render_inspector_description_card(
    bot: &BotListItemView,
    pack_copy: Option<&'static BuiltinPackCopy>,
    palette: &'static ThemePalette,
) -> gpui::Div {
    let description = humanize_bot_summary(
        &pack_copy
            .map(|copy| copy.summary.to_string())
            .unwrap_or_else(|| {
                format!(
                    "{} 역할을 수행하는 커스텀 봇입니다.",
                    bot_role_subtitle(bot)
                )
            }),
    );

    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg3))
                .child("설명"),
        )
        .child(
            div()
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg2))
                .child(description),
        )
}

fn browser_step_kind_ko(kind: &str) -> &'static str {
    match kind {
        "open" => "열기",
        "snapshot" => "구조 읽기",
        "screenshot" => "화면 저장",
        "extract" => "내용 추출",
        "click" => "클릭",
        "type" => "입력",
        "close" => "닫기",
        _ => "탐색",
    }
}

fn render_browser_activity_card(
    state: &BotBrowserViewState,
    palette: &'static ThemePalette,
) -> gpui::Div {
    let latest_step = state.steps.last();
    let origin = state
        .latest_screenshot
        .as_ref()
        .map(|(s, _)| s.origin.as_str())
        .or_else(|| latest_step.map(|s| s.origin.as_str()))
        .unwrap_or("브라우저");
    let title = latest_step
        .and_then(|s| s.title.as_deref())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or("열린 페이지");

    let mut step_trail = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .gap(px(space::legacy::PX5));
    for (idx, step) in state.steps.iter().enumerate() {
        step_trail = step_trail.child(
            div()
                .id(("bots-browser-step-chip", idx))
                .px(px(space::legacy::PX7))
                .py(px(space::legacy::PX2_5))
                .rounded_full()
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg2))
                .child(browser_step_kind_ko(&step.kind)),
        );
    }

    let mut card = div()
        .relative()
        .flex_shrink_0()
        .w_full()
        .p(px(space::S3_5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(format!("내장 브라우저 · {title}")),
                )
                .child(
                    div()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(origin.to_string()),
                ),
        )
        .child(step_trail);

    if let Some((shot, maybe_img)) = &state.latest_screenshot {
        let mut shot_box = div()
            .w_full()
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .overflow_hidden()
            .flex()
            .flex_col();
        if let Some(img_arc) = maybe_img {
            shot_box = shot_box.child(
                gpui::img(img_arc.clone())
                    .w_full()
                    .max_h(px(dim::legacy::D220))
                    .object_fit(gpui::ObjectFit::Contain),
            );
        }
        shot_box = shot_box.child(
            div()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX5))
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg3))
                .child(format!("{} × {} px", shot.width, shot.height))
                .child(if shot.redacted {
                    "비밀 입력 가림"
                } else {
                    "화면 캡처"
                }),
        );
        card = card.child(shot_box);
    }

    card
}

fn render_untrusted_web_snippet_card(
    snippet: &UntrustedWebSnippet,
    palette: &'static ThemePalette,
) -> gpui::Div {
    let preview = crate::ui_components::truncate_utf8_preview(&snippet.content, 420, "…");
    div()
        .flex_shrink_0()
        .w_full()
        .p(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .text_size(px(type_scale::legacy::T10_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(format!("웹에서 읽은 내용 · {}", snippet.origin)),
        )
        .child(
            div()
                .text_size(px(type_scale::legacy::T11_5))
                .line_height(px(type_scale::legacy::LH_17))
                .text_color(rgb(palette.fg2))
                .child(preview),
        )
}

fn is_bot_working_active(
    runs: &[BotRunItemView],
    messages: &[BotChatMessageView],
    liveness: SessionLiveness,
    turn: Option<&BotWorkingTurnState>,
) -> bool {
    let streaming_msg = messages
        .iter()
        .rev()
        .find(|m| is_streaming_bot_view_message(m));
    let running_run = runs.iter().find(|r| {
        matches!(
            r.state.trim().to_ascii_uppercase().as_str(),
            "RUNNING" | "WORKING" | "ACTIVE" | "PRECHECK" | "VERIFYING" | "QUEUED"
        )
    });
    let is_liveness_active = matches!(
        liveness,
        SessionLiveness::Active | SessionLiveness::QuietProbing | SessionLiveness::Stalled
    );
    let turn_outcome = turn.and_then(|t| t.outcome);
    turn_outcome.is_none()
        && (streaming_msg.is_some()
            || running_run.is_some()
            || is_liveness_active
            || turn.is_some())
}

#[allow(clippy::too_many_arguments)]
fn build_bot_working_card_data(
    bot: &BotListItemView,
    runs: &[BotRunItemView],
    messages: &[BotChatMessageView],
    browser_steps: &[BotBrowserStepEvent],
    liveness: SessionLiveness,
    turn: Option<&BotWorkingTurnState>,
    now_ms: u64,
    palette: &'static ThemePalette,
) -> Option<WorkingCardData> {
    let streaming_msg = messages
        .iter()
        .rev()
        .find(|m| is_streaming_bot_view_message(m));
    let running_run = runs.iter().find(|r| {
        matches!(
            r.state.trim().to_ascii_uppercase().as_str(),
            "RUNNING" | "WORKING" | "ACTIVE" | "PRECHECK" | "VERIFYING" | "QUEUED"
        )
    });
    let turn_outcome = turn.and_then(|t| t.outcome);
    let is_active = is_bot_working_active(runs, messages, liveness, turn);

    if !is_active && turn_outcome.is_none() {
        return None;
    }

    let elapsed_ms = if is_active {
        turn.map(|t| now_ms.saturating_sub(t.started_at_ms))
            .unwrap_or(0)
    } else {
        turn.and_then(|t| t.final_elapsed_ms)
            .or_else(|| turn.map(|t| now_ms.saturating_sub(t.started_at_ms)))
            .unwrap_or(0)
    };

    let silent_ms = if is_active {
        turn.map(|t| now_ms.saturating_sub(t.last_activity_ms))
            .unwrap_or(0)
    } else {
        0
    };

    let has_streaming_reply = streaming_msg
        .map(|m| clean_bot_response(&m.content))
        .is_some_and(|s| !s.trim().is_empty());

    let mut steps = Vec::new();
    let mut commands = Vec::new();

    for bstep in browser_steps.iter().rev().take(4).rev() {
        let label = format!("브라우저 {}", browser_step_kind_ko(&bstep.kind));
        let detail = bstep
            .summary
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| (!bstep.url.trim().is_empty()).then_some(bstep.url.as_str()))
            .map(|s| s.trim().to_string());
        if let Some(ref d) = detail {
            commands.push(format!("{label}: {d}"));
        }
        let status_lower = bstep.status.trim().to_ascii_lowercase();
        let step = if matches!(status_lower.as_str(), "failed" | "error") {
            WorkingStep::failed(WorkingStepKind::RunCommand, label, detail)
        } else if matches!(status_lower.as_str(), "running" | "pending" | "in_progress") {
            WorkingStep::running(WorkingStepKind::RunCommand, label, detail)
        } else {
            WorkingStep::done(WorkingStepKind::RunCommand, label, detail)
        };
        steps.push(step);
    }

    if steps.is_empty()
        && let Some(run) = running_run
        && let Some(summary) = run
            .summary
            .as_deref()
            .map(humanize_bot_summary)
            .filter(|s| !s.is_empty())
    {
        commands.push(summary.clone());
        steps.push(WorkingStep::running(
            WorkingStepKind::RunCommand,
            "명령 1개 실행 중",
            Some(summary),
        ));
    }

    let is_late = is_active
        && (silent_ms >= WORKING_LATE_THRESHOLD_MS
            || matches!(
                liveness,
                SessionLiveness::QuietProbing | SessionLiveness::Stalled
            ));

    let visual_state = if is_late {
        WorkingVisualState::Late
    } else if is_active {
        WorkingVisualState::Active
    } else {
        turn_outcome.unwrap_or(WorkingVisualState::Done)
    };

    let has_real_work = !browser_steps.is_empty() || !commands.is_empty();
    if (is_active
        && has_streaming_reply
        && !has_real_work
        && !is_late
        && liveness != SessionLiveness::NeedsYou
        && turn.and_then(|t| t.error_detail.as_ref()).is_none())
        || (visual_state == WorkingVisualState::Done && !has_real_work)
    {
        return None;
    }

    if visual_state == WorkingVisualState::Stopped
        && let Some(last) = steps.last_mut()
    {
        last.status = crate::working_card::WorkingStepStatus::Skipped;
    }

    let stage = if visual_state == WorkingVisualState::Done {
        WorkingStage::Done
    } else if liveness == SessionLiveness::NeedsYou
        || running_run.is_some_and(|r| r.state.trim().eq_ignore_ascii_case("QUEUED"))
    {
        WorkingStage::Waiting
    } else if has_streaming_reply {
        WorkingStage::Writing
    } else if !browser_steps.is_empty() || running_run.is_some() {
        WorkingStage::UsingTools
    } else {
        WorkingStage::Thinking
    };

    let note = match visual_state {
        WorkingVisualState::Late => Some(default_late_note((silent_ms / 1000).max(20))),
        WorkingVisualState::Stopped => Some(default_stopped_note()),
        WorkingVisualState::Failed => Some(default_failed_note(
            turn.and_then(|t| t.error_detail.as_deref()),
        )),
        WorkingVisualState::Active | WorkingVisualState::Done => None,
    };

    let done_summary = if visual_state == WorkingVisualState::Done {
        format_done_summary(commands.len(), 0)
    } else {
        None
    };

    let avatar = resolve_bot_avatar(
        bot.avatar_seed.as_deref(),
        &format!("{}{}", bot.bot_id, bot.role),
        palette.agents.len(),
    );

    Some(WorkingCardData {
        id: format!("bot-{}", bot.bot_id),
        header: WorkingHeaderKind::Bot(WorkingBotIdentity {
            name: display_bot_title(bot).to_string(),
            avatar,
        }),
        stage,
        visual_state,
        elapsed_ms,
        phase_label: (visual_state == WorkingVisualState::Active)
            .then(|| turn.and_then(|t| t.phase_label.clone()))
            .flatten(),
        done_summary,
        steps,
        streaming_prose: None,
        note,
        details: WorkingDetails {
            commands,
            files: Vec::new(),
            time_breakdown: None,
        },
        details_expanded: turn.is_some_and(|t| t.details_expanded),
        waiting_in_room: false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BotChatProgressOutcome {
    Ignored,
    Updated,
    Finished(WorkingVisualState),
}

struct BotChatProgressInput<'a> {
    bot_id: &'a str,
    active_conversation_id: Option<&'a str>,
    event_conversation_id: Option<&'a str>,
    progress: &'a BotChatProgress,
    now_ms: u64,
    messages: &'a [BotChatMessageView],
}

fn should_accept_room_progress_event(
    room_state: Option<&str>,
    active_chain_id: Option<&str>,
    event_chain_id: Option<&str>,
) -> bool {
    if room_state.is_some_and(room_state_is_settled) {
        return false;
    }
    if let (Some(active), Some(incoming)) = (
        active_chain_id.map(str::trim).filter(|s| !s.is_empty()),
        event_chain_id.map(str::trim).filter(|s| !s.is_empty()),
    ) && active != incoming
    {
        return false;
    }
    true
}

fn apply_bot_chat_progress_state(
    input: BotChatProgressInput<'_>,
    chat_passes_by_bot: &mut HashMap<String, HashSet<String>>,
    finished_chat_messages_by_bot: &mut HashMap<String, HashSet<String>>,
    quiet_watchers: &mut HashMap<String, QuietRunWatcher>,
    working_turns_by_bot: &mut HashMap<String, BotWorkingTurnState>,
) -> BotChatProgressOutcome {
    if !ws_event_matches_active_conversation(
        input.active_conversation_id,
        input.event_conversation_id,
    ) {
        return BotChatProgressOutcome::Ignored;
    }
    let Some(active_conv) = normalized_non_empty_id(input.active_conversation_id) else {
        return BotChatProgressOutcome::Ignored;
    };
    let bot_id = input.bot_id;
    let progress = input.progress;
    let now_ms = input.now_ms;
    let messages = input.messages;
    match progress.phase {
        BotChatPhase::Unknown => BotChatProgressOutcome::Ignored,
        BotChatPhase::Pending
        | BotChatPhase::Pass1
        | BotChatPhase::Pass2
        | BotChatPhase::Single => {
            let already_finished = finished_chat_messages_by_bot
                .get(bot_id)
                .is_some_and(|set| set.contains(&progress.message_id))
                || should_release_bot_stream(
                    BotStreamDescriptor {
                        message_id: &progress.message_id,
                        conversation_id: active_conv,
                    },
                    messages,
                    None,
                );
            if already_finished {
                return BotChatProgressOutcome::Ignored;
            }
            chat_passes_by_bot
                .entry(bot_id.to_string())
                .or_default()
                .insert(progress.message_id.clone());
            if !progress.heartbeat {
                quiet_watchers
                    .entry(bot_id.to_string())
                    .or_default()
                    .on_activity(now_ms);
            }
            let next_label = progress
                .label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            working_turns_by_bot
                .entry(bot_id.to_string())
                .and_modify(|turn| {
                    if !progress.heartbeat {
                        turn.last_activity_ms = now_ms;
                    }
                    if turn.outcome.is_some() {
                        turn.started_at_ms = now_ms;
                        turn.last_activity_ms = now_ms;
                        turn.final_elapsed_ms = None;
                        turn.outcome = None;
                        turn.error_detail = None;
                    }
                    if turn.streaming_message_id.is_none() {
                        turn.streaming_message_id = Some(progress.message_id.clone());
                    }
                    if let Some(label) = next_label.clone() {
                        turn.phase_label = Some(label);
                    }
                })
                .or_insert_with(|| BotWorkingTurnState {
                    started_at_ms: now_ms,
                    last_activity_ms: now_ms,
                    final_elapsed_ms: None,
                    outcome: None,
                    details_expanded: false,
                    last_prompt: None,
                    attachment_only: false,
                    streaming_message_id: Some(progress.message_id.clone()),
                    error_detail: None,
                    phase_label: next_label,
                });
            BotChatProgressOutcome::Updated
        }
        BotChatPhase::Done | BotChatPhase::Failed => {
            finished_chat_messages_by_bot
                .entry(bot_id.to_string())
                .or_default()
                .insert(progress.message_id.clone());
            let mut matched_tracked_pass = false;
            if let Some(passes) = chat_passes_by_bot.get_mut(bot_id) {
                matched_tracked_pass = passes.remove(&progress.message_id);
                if !passes.is_empty() {
                    return BotChatProgressOutcome::Updated;
                }
                chat_passes_by_bot.remove(bot_id);
            }
            let active_stream_id = working_turns_by_bot
                .get(bot_id)
                .filter(|t| t.outcome.is_none())
                .and_then(|t| t.streaming_message_id.as_deref());
            let matches_active_stream = match active_stream_id {
                Some(stream_id) => should_release_bot_stream(
                    BotStreamDescriptor {
                        message_id: stream_id,
                        conversation_id: active_conv,
                    },
                    messages,
                    Some(BotTerminalStreamEvent {
                        message_id: &progress.message_id,
                        conversation_id: active_conv,
                        phase: progress.phase.to_message_phase(),
                        is_final: progress.is_final,
                    }),
                ),
                None => matched_tracked_pass,
            };
            if !matches_active_stream {
                return BotChatProgressOutcome::Ignored;
            }
            BotChatProgressOutcome::Finished(if progress.phase == BotChatPhase::Done {
                WorkingVisualState::Done
            } else {
                WorkingVisualState::Failed
            })
        }
    }
}

struct BotMessageReconcileInput<'a> {
    bot_id: &'a str,
    active_conversation_id: &'a str,
    messages: &'a [BotChatMessageView],
    runs: &'a [BotRunItemView],
}

fn reconcile_bot_messages_progress_state(
    input: BotMessageReconcileInput<'_>,
    chat_passes_by_bot: &mut HashMap<String, HashSet<String>>,
    finished_chat_messages_by_bot: &mut HashMap<String, HashSet<String>>,
    working_turns_by_bot: &HashMap<String, BotWorkingTurnState>,
    quiet_watchers: &HashMap<String, QuietRunWatcher>,
) -> Option<WorkingVisualState> {
    let active_conv = normalized_non_empty_id(Some(input.active_conversation_id))?;
    let bot_id = input.bot_id;
    let mut removed_tracked_outcome: Option<WorkingVisualState> = None;
    for msg in input.messages {
        if normalized_non_empty_id(msg.conversation_id.as_deref()) != Some(active_conv) {
            continue;
        }
        if msg.role.trim().eq_ignore_ascii_case("assistant") && is_final_bot_view_message(msg) {
            finished_chat_messages_by_bot
                .entry(bot_id.to_string())
                .or_default()
                .insert(msg.message_id.clone());
            if let Some(passes) = chat_passes_by_bot.get_mut(bot_id)
                && passes.remove(&msg.message_id)
            {
                removed_tracked_outcome = Some(if msg.phase == BotMessagePhase::Failed {
                    WorkingVisualState::Failed
                } else {
                    WorkingVisualState::Done
                });
            }
        }
    }
    if let Some(passes) = chat_passes_by_bot.get(bot_id)
        && passes.is_empty()
    {
        chat_passes_by_bot.remove(bot_id);
    }

    if chat_passes_by_bot.contains_key(bot_id) {
        return None;
    }
    if let Some(outcome) = removed_tracked_outcome {
        return Some(outcome);
    }

    let has_running_run = input.runs.iter().any(|r| {
        matches!(
            r.state.trim().to_ascii_uppercase().as_str(),
            "RUNNING" | "WORKING" | "ACTIVE" | "PRECHECK" | "VERIFYING" | "QUEUED"
        )
    });
    if has_running_run {
        return None;
    }
    let active_turn = working_turns_by_bot
        .get(bot_id)
        .filter(|t| t.outcome.is_none());
    let has_active_turn_or_watcher = active_turn.is_some()
        || quiet_watchers
            .get(bot_id)
            .is_some_and(QuietRunWatcher::is_active);
    if !has_active_turn_or_watcher {
        return None;
    }

    let stream_msg_id = active_turn.and_then(|t| t.streaming_message_id.as_deref())?;
    if !should_release_bot_stream(
        BotStreamDescriptor {
            message_id: stream_msg_id,
            conversation_id: active_conv,
        },
        input.messages,
        None,
    ) {
        return None;
    }
    let phase = input
        .messages
        .iter()
        .find(|m| {
            m.message_id == stream_msg_id
                && normalized_non_empty_id(m.conversation_id.as_deref()) == Some(active_conv)
        })
        .map(|m| m.phase)
        .unwrap_or(BotMessagePhase::Done);
    Some(if phase == BotMessagePhase::Failed {
        WorkingVisualState::Failed
    } else {
        WorkingVisualState::Done
    })
}

/// Filters active (non-discarded) QA requests associated with a single bot or its grouped room.
pub fn qa_requests_for_bot<'a>(requests: &'a [QaRequest], bot_id: &str) -> Vec<&'a QaRequest> {
    requests
        .iter()
        .filter(|req| {
            req.discarded_at.is_none()
                && (req.requested_by_bot_id.as_deref() == Some(bot_id)
                    || req.participants.iter().any(|p| p == bot_id))
        })
        .collect()
}

/// Filters active (non-discarded) QA requests scoped to a multi-bot group room.
pub fn qa_requests_for_room<'a>(
    pane_requests: &'a [QaRequest],
    room: &'a RoomSummary,
) -> Vec<&'a QaRequest> {
    if !room.qa_requests.is_empty() {
        return room
            .qa_requests
            .iter()
            .filter(|req| req.discarded_at.is_none())
            .collect();
    }
    let member_ids = room.member_bot_ids();
    pane_requests
        .iter()
        .filter(|req| {
            req.discarded_at.is_none()
                && req.participants.len() > 1
                && req
                    .participants
                    .iter()
                    .any(|p| member_ids.iter().any(|m| m == p))
        })
        .collect()
}

fn room_state_is_running(state: &str) -> bool {
    matches!(
        state.trim().to_ascii_uppercase().as_str(),
        "ROUTING" | "TURN_ACTIVE" | "ACTIVE"
    )
}

fn room_state_is_settled(state: &str) -> bool {
    matches!(
        state.trim().to_ascii_uppercase().as_str(),
        "IDLE"
            | "COMPLETED"
            | "HALTED"
            | "HALTED_LOOP"
            | "HALTED_BUDGET"
            | "ESTOPPED"
            | "ARCHIVED"
            | "AWAITING_OWNER"
    )
}

fn upsert_room_message(messages: &mut Vec<RoomMessage>, next: RoomMessage) {
    if !next.message_id.trim().is_empty()
        && let Some(slot) = messages
            .iter_mut()
            .find(|existing| existing.message_id == next.message_id)
    {
        *slot = next;
        return;
    }
    messages.push(next);
}

pub fn scope_mention_candidates_for_room(
    all_candidates: &[BotMentionCandidate],
    active_room: Option<&RoomSummary>,
) -> Vec<BotMentionCandidate> {
    let Some(room) = active_room else {
        return all_candidates.to_vec();
    };
    let member_ids = room.member_bot_ids();
    let mut scoped = Vec::new();
    for member_id in &member_ids {
        if let Some(cand) = all_candidates.iter().find(|c| &c.bot_id == member_id) {
            scoped.push(cand.clone());
        }
    }
    scoped
}

pub fn toggle_room_member_id(member_ids: &mut Vec<String>, bot_id: &str) {
    if let Some(pos) = member_ids.iter().position(|id| id == bot_id) {
        member_ids.remove(pos);
    } else {
        member_ids.push(bot_id.to_string());
    }
}

pub fn build_update_room_members_request(member_ids: &[String]) -> Option<UpdateRoomRequest> {
    let cleaned: Vec<String> = member_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    Some(UpdateRoomRequest {
        member_bot_ids: Some(cleaned),
        ..Default::default()
    })
}

/// Returns `true` when a group room is halted or archived and locks the composer permanently.
pub fn room_is_terminal(room: &RoomSummary) -> bool {
    let state = room.state.trim().to_ascii_uppercase();
    matches!(
        state.as_str(),
        "HALTED_LOOP" | "HALTED" | "HALTED_BUDGET" | "ESTOPPED" | "ARCHIVED"
    )
}

pub fn room_terminal_state_label(state: &str) -> &'static str {
    match state.trim().to_ascii_uppercase().as_str() {
        "HALTED_LOOP" => "반복 중단",
        "HALTED_BUDGET" => "한도 도달로 중단",
        "ESTOPPED" => "전체 정지",
        "ARCHIVED" => "보관됨",
        "PAUSED" => "일시정지",
        "HALTED" | "STOPPED" => "중단됨",
        _ => "중단됨",
    }
}

fn format_qa_card_group_badge(participant_count: usize, room_hops: Option<(u32, u32)>) -> String {
    if let Some((hop_count, max_hops)) = room_hops {
        format!("QA 요청 · 봇 {participant_count} · 단계 {hop_count}/{max_hops}")
    } else {
        format!("QA 요청 · 봇 {participant_count}")
    }
}

fn format_room_qa_header_badge(
    qa_count: usize,
    participants: usize,
    hop_count: u32,
    max_hops: u32,
) -> String {
    format!("QA 요청 {qa_count}건 · 봇 {participants} · 단계 {hop_count}/{max_hops}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RoomSendModeArm {
    mode: RoomSendMode,
    turn_seq: i64,
    active_chain_id: Option<String>,
}

impl RoomSendModeArm {
    fn for_room(room: &RoomSummary, mode: RoomSendMode) -> Self {
        Self {
            mode,
            turn_seq: room.turn_seq,
            active_chain_id: normalized_chain_id(room.active_chain_id.as_deref()),
        }
    }

    fn matches_room(&self, room: &RoomSummary) -> bool {
        self.turn_seq == room.turn_seq
            && self.active_chain_id == normalized_chain_id(room.active_chain_id.as_deref())
    }
}

fn normalized_chain_id(chain_id: Option<&str>) -> Option<String> {
    chain_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn room_send_mode_in_map(
    modes: &HashMap<String, RoomSendModeArm>,
    room: &RoomSummary,
) -> RoomSendMode {
    modes
        .get(&room.room_id)
        .filter(|arm| arm.matches_room(room))
        .map(|arm| arm.mode)
        .unwrap_or(RoomSendMode::Steer)
}

fn set_room_send_mode_in_map(
    modes: &mut HashMap<String, RoomSendModeArm>,
    room: &RoomSummary,
    mode: RoomSendMode,
) {
    if mode == RoomSendMode::Steer {
        modes.remove(&room.room_id);
    } else {
        modes.insert(room.room_id.clone(), RoomSendModeArm::for_room(room, mode));
    }
}

fn take_room_send_request_params(
    modes: &mut HashMap<String, RoomSendModeArm>,
    room: &RoomSummary,
    is_running: bool,
) -> (Option<RoomSendMode>, Option<i64>) {
    let armed = modes.remove(&room.room_id);
    if !is_running {
        return (None, Some(room.turn_seq));
    }
    match armed {
        Some(arm) if arm.mode == RoomSendMode::StopAndSend && arm.matches_room(room) => {
            (Some(RoomSendMode::StopAndSend), Some(arm.turn_seq))
        }
        Some(arm) if arm.mode == RoomSendMode::Queue && arm.matches_room(room) => {
            (Some(RoomSendMode::Queue), Some(arm.turn_seq))
        }
        _ => (Some(RoomSendMode::Steer), None),
    }
}

fn disarm_stale_room_send_mode(modes: &mut HashMap<String, RoomSendModeArm>, room: &RoomSummary) {
    if room_state_is_settled(&room.state)
        || modes
            .get(&room.room_id)
            .is_some_and(|arm| !arm.matches_room(room))
    {
        modes.remove(&room.room_id);
    }
}

fn disarm_room_send_mode_on_turn_change(
    modes: &mut HashMap<String, RoomSendModeArm>,
    room_id: &str,
    turn_seq: Option<i64>,
    active_chain_id: Option<&str>,
    state: Option<&str>,
) {
    if state.is_some_and(room_state_is_settled) {
        modes.remove(room_id);
        return;
    }
    let Some(arm) = modes.get(room_id) else {
        return;
    };
    let turn_changed = turn_seq.is_some_and(|ts| ts != arm.turn_seq);
    let chain_changed = normalized_chain_id(active_chain_id)
        .is_some_and(|cid| arm.active_chain_id.as_deref() != Some(cid.as_str()));
    if turn_changed || chain_changed {
        modes.remove(room_id);
    }
}

fn prune_room_send_modes(modes: &mut HashMap<String, RoomSendModeArm>, rooms: &[RoomSummary]) {
    modes.retain(|rid, arm| {
        rooms
            .iter()
            .find(|r| &r.room_id == rid)
            .is_some_and(|room| !room_state_is_settled(&room.state) && arm.matches_room(room))
    });
}

fn prune_room_reply_targets(targets: &mut HashMap<String, RoomReplyTarget>, rooms: &[RoomSummary]) {
    targets.retain(|rid, target| {
        let Some(room) = rooms.iter().find(|r| &r.room_id == rid) else {
            return false;
        };
        match target {
            RoomReplyTarget::All => true,
            RoomReplyTarget::Bot { bot_id } => room.member_bot_ids().iter().any(|m| m == bot_id),
        }
    });
}

pub(crate) fn room_message_meta(msg: &RoomMessage) -> (Option<String>, Option<StatusBadgeSpec>) {
    let duration = msg
        .duration_ms
        .filter(|_| !msg.is_user_sender())
        .map(format_room_duration_label);
    let outcome = match msg.status.as_deref() {
        Some("failed") => Some(StatusBadgeSpec {
            glyph: "!",
            label: "실행 실패",
            tone: StatusTone::Failed,
        }),
        Some("cancelled" | "canceled" | "aborted") => Some(badge_for_run_state("cancelled")),
        _ => None,
    };
    (duration, outcome)
}

pub fn format_room_duration_label(duration_ms: u64) -> String {
    let total_secs = duration_ms.saturating_add(500).div_euclid(1000).max(1);
    if total_secs >= 60 {
        let mins = total_secs / 60;
        let rem = total_secs % 60;
        if rem == 0 {
            format!("{mins}분 소요")
        } else {
            format!("{mins}분 {rem}초 소요")
        }
    } else {
        format!("{total_secs}초 소요")
    }
}

fn truncate_room_pill_label(raw: &str, max_chars: usize) -> String {
    let mut chars = raw.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

#[cfg(test)]
fn room_send_mode_hint_text(mode: RoomSendMode) -> &'static str {
    match mode {
        RoomSendMode::Steer => "진행 중인 응답이 끝나면 반영합니다",
        RoomSendMode::StopAndSend => "진행 중인 봇 응답을 즉시 멈추고 새 지시를 시작합니다",
        RoomSendMode::Queue => "현재 체인이 끝나면 대기열에서 다음 지시를 자동으로 시작합니다",
    }
}

fn room_send_mode_tooltip_text(mode: RoomSendMode) -> &'static str {
    match mode {
        RoomSendMode::Steer => "진행 중인 봇 응답이 끝난 뒤 새 메시지를 반영합니다.",
        RoomSendMode::StopAndSend => {
            "진행 중인 봇 응답을 즉시 멈추고 새 지시를 시작합니다. 전송 후 기본 모드로 돌아갑니다."
        }
        RoomSendMode::Queue => {
            "현재 체인이 끝날 때까지 대기열에 보관한 뒤 순서대로 새 체인을 시작합니다."
        }
    }
}

pub(crate) fn should_render_bot_composer_stop(
    is_active_turn: bool,
    draft_text: &str,
    has_attachments: bool,
) -> bool {
    is_active_turn && draft_text.trim().is_empty() && !has_attachments
}

pub(crate) fn should_render_room_composer_stop(
    is_running: bool,
    draft_text: &str,
    has_attachments: bool,
    connected: bool,
) -> bool {
    is_running && draft_text.trim().is_empty() && !has_attachments && connected
}

fn room_submit_button_tooltip(is_running: bool, mode: RoomSendMode) -> &'static str {
    if is_running && mode == RoomSendMode::StopAndSend {
        "멈추고 새 지시 보내기 (진행 중인 응답 즉시 중단)"
    } else if is_running {
        "현재 턴 뒤 반영으로 보내기"
    } else {
        "메시지 보내기"
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RoomSubmitButtonStyle {
    bg: gpui::Rgba,
    fg: gpui::Rgba,
    border: Option<gpui::Rgba>,
    is_danger: bool,
}

fn room_submit_button_style(
    palette: &ThemePalette,
    can_submit: bool,
    is_running: bool,
    send_mode: RoomSendMode,
) -> RoomSubmitButtonStyle {
    let stop_send_active = is_running && send_mode == RoomSendMode::StopAndSend;
    if stop_send_active {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        if can_submit {
            let (solid_fg, solid_bg) = palette.danger_solid_colors();
            return RoomSubmitButtonStyle {
                bg: solid_bg,
                fg: solid_fg,
                border: Some(danger_border),
                is_danger: true,
            };
        }
        return RoomSubmitButtonStyle {
            bg: danger_bg,
            fg: danger_fg,
            border: Some(danger_border),
            is_danger: true,
        };
    }
    let (bg, fg) = primary_action_style(palette, can_submit);
    RoomSubmitButtonStyle {
        bg,
        fg,
        border: None,
        is_danger: false,
    }
}

struct RoomHintTooltip {
    text: SharedString,
    palette: &'static ThemePalette,
}

impl gpui::Render for RoomHintTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(space::legacy::PX9))
            .py(px(space::legacy::PX5))
            .rounded(px(radius::SM))
            .bg(rgb(self.palette.surface_popover))
            .border_1()
            .border_color(rgba(self.palette.border_strong))
            .shadow(self.palette.lift_2())
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .text_color(rgb(self.palette.fg))
            .child(self.text.clone())
    }
}

pub(crate) fn build_room_hint_tooltip(
    text: impl Into<SharedString>,
    palette: &'static ThemePalette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| {
        cx.new(|_| RoomHintTooltip {
            text: text.clone(),
            palette,
        })
        .into()
    }
}

/// Formats bounded progress text for a group room (`pipeline` hops vs `standup` member turns).
pub fn room_progress_label(room: &RoomSummary) -> String {
    match room.mode_kind() {
        RoomMode::Pipeline => format!("{}/{}", room.hop_count, room.effective_max_hops()),
        RoomMode::Standup => {
            let total = room.members.len();
            let done = (room.standup_next_index as usize).min(total);
            format!("{done}/{total}명 차례")
        }
        RoomMode::Coordinator | RoomMode::Unknown(_) => {
            format!("{}턴", room.turn_seq.max(0))
        }
    }
}

/// Formats a compact single-line room handoff header chip (`From → To · 요약 · 단계 k/N`).
pub fn format_room_handoff_chip_label(
    from_title: &str,
    to_title: &str,
    summary: Option<&str>,
    hop: Option<u32>,
    max_hops: u32,
) -> String {
    let mut parts = vec![format!("{} → {}", from_title.trim(), to_title.trim())];
    if let Some(clean_summary) = summary.map(str::trim).filter(|s| !s.is_empty()) {
        let compact: String = clean_summary
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let truncated = truncate_utf8_chars(&compact, 28);
        if truncated.len() < compact.len() {
            parts.push(format!("{truncated}…"));
        } else {
            parts.push(compact);
        }
    }
    if let Some(k) = hop {
        let cap = if max_hops == 0 { 6 } else { max_hops };
        parts.push(format!("단계 {k}/{cap}"));
    }
    parts.join(" · ")
}

fn format_compact_token_count(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}K", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

/// Formats an active-chain token budget pill label and tone when budget telemetry is available.
pub fn format_room_token_budget_pill(
    used: Option<u64>,
    budget: Option<u64>,
) -> Option<(String, StatusTone)> {
    match (used, budget) {
        (Some(u), Some(b)) if b > 0 => {
            let tone = if u >= b {
                StatusTone::Failed
            } else if u.saturating_mul(100) >= b.saturating_mul(80) {
                StatusTone::Needs
            } else {
                StatusTone::Idle
            };
            Some((
                format!(
                    "토큰 {} / {}",
                    format_compact_token_count(u),
                    format_compact_token_count(b)
                ),
                tone,
            ))
        }
        (Some(u), None) if u > 0 => Some((
            format!("토큰 {}", format_compact_token_count(u)),
            StatusTone::Idle,
        )),
        (None, Some(b)) if b > 0 => Some((
            format!("토큰 한도 {}", format_compact_token_count(b)),
            StatusTone::Idle,
        )),
        _ => None,
    }
}

fn room_composer_placeholder(
    connected: bool,
    host_mode: HostMode,
    estop_active: bool,
    room: &RoomSummary,
) -> String {
    if !connected {
        return "연결이 끊겨 전송할 수 없어요. 입력한 요청은 기기에 보관합니다.".to_string();
    }
    if host_mode == HostMode::BootHold {
        return "재개 대기 중이라 그룹 대화가 잠겨 있습니다.".to_string();
    }
    if matches!(host_mode, HostMode::Quarantine | HostMode::Adopting) {
        return "격리 모드(읽기 전용)에서는 그룹 대화에 입력할 수 없습니다.".to_string();
    }
    if estop_active {
        return "전체 정지가 켜져 있어 입력이 잠겨 있습니다.".to_string();
    }
    if room.is_halted_loop() {
        return "반복 중단 상태입니다. 위의 '다시 이어서 실행'으로 이어갈 수 있습니다.".to_string();
    }
    if room.is_halted_budget() {
        return "한도 도달로 중단된 상태입니다. 위의 '다시 이어서 실행'으로 이어갈 수 있습니다."
            .to_string();
    }
    if room_is_terminal(room) {
        return "중단되거나 보관된 그룹 대화입니다.".to_string();
    }
    if room.is_awaiting_owner()
        || room
            .owner_cards
            .iter()
            .any(|c| c.kind == "ask_owner" && c.is_pending())
    {
        return "확인이 필요한 질문에 답변하세요…".to_string();
    }
    if room.state.trim().eq_ignore_ascii_case("COMPLETED") {
        return format!(
            "{}에 후속 메시지 보내기… (@봇이름으로 1명 지정 가능)",
            room.name
        );
    }
    format!("{}에 메시지 보내기… (@봇이름으로 1명 지정 가능)", room.name)
}

fn resolved_binding_owner_only_chat(bound: Option<&BotChannelBinding>) -> bool {
    bound.is_none_or(|b| b.owner_only_chat)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bot(
        bot_id: &str,
        name: &str,
        role: &str,
        origin_template_id: Option<&str>,
        state: &str,
    ) -> BotListItemView {
        BotListItemView {
            bot_id: bot_id.to_string(),
            slug: bot_id.to_string(),
            execution_mode: None,
            name: name.to_string(),
            role: role.to_string(),
            origin_template_id: origin_template_id.map(str::to_string),
            conversation_id: Some(format!("conv-{bot_id}")),
            avatar_seed: None,
            exec_host_id: None,
            state: state.to_string(),
            autonomy_level: 1,
            approval_mode: None,
            write_mode: None,
            effective_write_scope: None,
            exec_tier: 1,
            policy_epoch: 1,
            soul_sha256: None,
            instructions_md: None,
            is_primary: false,
        }
    }

    #[test]
    fn home_mention_candidates_omit_ambiguous_slugs_across_active_bots() {
        let a = sample_bot("qa-review", "품질", "reviewer", None, "active");
        for name in [
            "QA-REVIEW",
            "QA- REVIEW",
            "Q A-\tReview",
            "qa-\u{3000}review",
        ] {
            let mut b = sample_bot("beta", name, "worker", None, "active");
            for bots in [[a.clone(), b.clone()], [b.clone(), a.clone()]] {
                let choices = crate::home_mention_candidates(&bots);
                assert_eq!(choices, vec![crate::bot_mention_candidate(&b)]);
                assert!(
                    crate::ui_components::filter_mention_candidates(&choices, "품질").is_empty()
                );
            }
            b.state = "paused".into();
            assert_eq!(
                crate::home_mention_candidates(&[a.clone(), b]),
                vec![crate::bot_mention_candidate(&a)]
            );
        }
    }

    #[test]
    fn home_mention_candidates_allow_own_alias_and_hide_missing_or_duplicate_slugs() {
        let a = sample_bot("qa-review", "QA- REVIEW", "reviewer", None, "active");
        let mut b = sample_bot("beta", "품질", "worker", None, "active");
        b.slug.clear();
        assert_eq!(
            crate::home_mention_candidates(&[a.clone(), b.clone()]),
            vec![crate::bot_mention_candidate(&a)]
        );
        b.slug = "QA-review".into();
        assert!(crate::home_mention_candidates(&[a, b]).is_empty());
    }

    #[test]
    fn persisted_chat_refresh_keeps_live_content_and_adds_new_messages() {
        let reply = |id: &str, content: &str| BotChatMessageView {
            message_id: id.to_string(),
            role: "assistant".to_string(),
            content: content.to_string(),
            created_label: None,
            work_titles: Vec::new(),
            tool_events: Vec::new(),
            ..Default::default()
        };
        let mut snapshot = vec![reply("first", "1단계"), reply("second", "")];
        merge_chat_snapshot(
            &mut snapshot,
            [
                reply("second", "2단계 진행 중"),
                reply("third", "후속 응답"),
            ]
            .into_iter(),
        );
        assert_eq!(
            snapshot,
            vec![
                reply("first", "1단계"),
                reply("second", "2단계 진행 중"),
                reply("third", "후속 응답")
            ]
        );
    }

    #[test]
    fn resolve_builtin_pack_copy_covers_all_8_packs_by_origin_template_id() {
        let cases = [
            ("research_watch", "자료 조사·모니터링 봇"),
            ("content_studio", "콘텐츠 스튜디오 봇"),
            ("inbox_triage", "받은편지함·일정 초안 봇"),
            ("ops_incident", "운영·장애 분류 봇"),
            ("data_analyst", "데이터 분석 봇"),
            ("coding_coordinator", "코딩"),
            ("tinkerbot", "도구 명세 도우미 봇"),
            ("eggbot", "루틴·사용량 자동 점검 봇"),
        ];
        for (template_id, expected_title) in cases {
            let bot = sample_bot("b1", "Custom Name", "any_role", Some(template_id), "active");
            let copy = resolve_builtin_pack_copy(&bot).expect("builtin pack should resolve");
            assert_eq!(copy.pack_id, template_id);
            assert_eq!(copy.title, expected_title);
            assert!(!copy.summary.is_empty());
            assert!(!copy.starters[0].is_empty());
            assert!(!copy.starters[1].is_empty());
        }

        let hyphenated = sample_bot(
            "b2",
            "My Research",
            "custom",
            Some("RESEARCH-WATCH"),
            "active",
        );
        assert_eq!(
            resolve_builtin_pack_copy(&hyphenated).map(|c| c.pack_id),
            Some("research_watch")
        );
    }

    #[test]
    fn resolve_builtin_pack_copy_legacy_role_plus_alias_and_collision_isolation() {
        let legacy_en = sample_bot(
            "legacy-1",
            "Data Analyst Bot",
            "data_analysis",
            None,
            "active",
        );
        assert_eq!(
            resolve_builtin_pack_copy(&legacy_en).map(|c| c.pack_id),
            Some("data_analyst")
        );

        let legacy_ko = sample_bot(
            "legacy-2",
            "받은함·일정 초안 봇",
            "inbox-calendar-draft",
            Some("   "),
            "active",
        );
        assert_eq!(
            resolve_builtin_pack_copy(&legacy_ko).map(|c| c.pack_id),
            Some("inbox_triage")
        );

        let colliding_custom = sample_bot(
            "custom-1",
            "Data Analyst Bot",
            "custom_marketing",
            None,
            "active",
        );
        assert_eq!(resolve_builtin_pack_copy(&colliding_custom), None);

        let missing_role_custom = sample_bot("custom-2", "코딩", "", None, "active");
        assert_eq!(resolve_builtin_pack_copy(&missing_role_custom), None);

        let explicit_custom_template = sample_bot(
            "custom-3",
            "Data Analyst Bot",
            "data_analysis",
            Some("my_custom_tpl"),
            "active",
        );
        assert_eq!(resolve_builtin_pack_copy(&explicit_custom_template), None);
    }

    #[test]
    fn starter_autofill_state_machine_respects_edits_clear_pause_estop_and_runs() {
        let mut composer = ComposerBuffer::new();
        let mut state = StarterAutoFillState::default();

        let research_bot = sample_bot(
            "bot-research",
            "Research",
            "research_watch",
            Some("research_watch"),
            "active",
        );
        let data_bot = sample_bot(
            "bot-data",
            "Data",
            "data_analysis",
            Some("data_analyst"),
            "active",
        );
        let custom_bot = sample_bot("bot-custom", "My Custom", "custom", None, "active");

        let research_starter = resolve_builtin_pack_copy(&research_bot).unwrap().starters[0];
        let data_starter = resolve_builtin_pack_copy(&data_bot).unwrap().starters[0];

        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);

        state.sync(&mut composer, Some(&data_bot), 0, false);
        assert_eq!(composer.text(), data_starter);

        state.sync(&mut composer, Some(&data_bot), 1, false);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&data_bot), 0, false);
        assert_eq!(composer.text(), data_starter);

        state.clear_prompt(&mut composer, Some(&data_bot.bot_id));
        assert_eq!(composer.text(), "");
        state.sync(&mut composer, Some(&data_bot), 0, false);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);

        state.mark_manual_edit(Some(&research_bot.bot_id));
        composer.replace_text_in_range(None, " 추가 조건");
        let manual_text = composer.text().to_string();
        state.sync(&mut composer, Some(&research_bot), 2, false);
        assert_eq!(composer.text(), manual_text);
        state.sync(&mut composer, Some(&research_bot), 0, true);
        assert_eq!(composer.text(), manual_text);

        composer.clear();
        state = StarterAutoFillState::default();
        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);

        state.sync(&mut composer, Some(&research_bot), 0, true);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);

        let paused_bot = sample_bot(
            "bot-research",
            "Research",
            "research_watch",
            Some("research_watch"),
            "paused",
        );
        state.sync(&mut composer, Some(&paused_bot), 0, false);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);
        state.sync(&mut composer, Some(&custom_bot), 0, false);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&research_bot), 0, false);
        let second_starter = resolve_builtin_pack_copy(&research_bot).unwrap().starters[1];
        state.pick_starter(&mut composer, Some(&research_bot.bot_id), second_starter);
        assert_eq!(composer.text(), second_starter);
        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), second_starter);
        state.sync(&mut composer, Some(&research_bot), 1, false);
        assert_eq!(composer.text(), second_starter);
    }

    #[test]
    fn composer_ime_and_newline_offset_guard_multibyte_korean() {
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "첫째줄\n둘째");
        composer.replace_and_mark_text_in_range(None, "한", Some(1..1));
        assert!(composer.is_composing());
        let marked = composer.marked_range().expect("marked range");
        let start = map_newline_offset(composer.text(), marked.start);
        let end = map_newline_offset(composer.text(), marked.end);
        assert!(end > start);
        assert_eq!(&composer.text().replace('\n', " ↵ ")[start..end], "한");
    }

    #[test]
    fn maps_server_bot_states_and_run_fsm_states() {
        let active_bot = sample_bot(
            "b1",
            "Bot",
            "research_watch",
            Some("research_watch"),
            "active",
        );
        let paused_bot = sample_bot(
            "b1",
            "Bot",
            "research_watch",
            Some("research_watch"),
            "paused",
        );
        let estopped_bot = sample_bot(
            "b1",
            "Bot",
            "research_watch",
            Some("research_watch"),
            "estopped",
        );
        let archived_bot = sample_bot(
            "b1",
            "Bot",
            "research_watch",
            Some("research_watch"),
            "archived",
        );

        assert!(!is_bot_paused(&active_bot));
        assert!(is_bot_paused(&paused_bot));
        assert!(is_bot_paused(&estopped_bot));
        assert!(is_bot_paused(&archived_bot));

        assert_eq!(badge_for_bot_state("active").tone, StatusTone::Done);
        assert_eq!(badge_for_bot_state("paused").label, "멈춤");
        assert_eq!(badge_for_bot_state("estopped").label, "전체 정지");
        assert_eq!(badge_for_bot_state("estopped").tone, StatusTone::Failed);
        assert_eq!(badge_for_bot_state("archived").label, "숨김");
        assert_eq!(badge_for_bot_state("archived").tone, StatusTone::Idle);

        let mut composer = ComposerBuffer::new();
        let mut auto_fill = StarterAutoFillState::default();
        auto_fill.sync(&mut composer, Some(&active_bot), 0, false);
        assert!(!composer.text().is_empty());
        auto_fill.sync(&mut composer, Some(&estopped_bot), 0, false);
        assert_eq!(composer.text(), "");
        auto_fill.sync(&mut composer, Some(&active_bot), 0, false);
        assert!(!composer.text().is_empty());
        auto_fill.sync(&mut composer, Some(&archived_bot), 0, false);
        assert_eq!(composer.text(), "");

        for waiting_state in [
            "QUEUED",
            "WAITING_APPROVAL",
            "WAITING_HUMAN_WALL",
            "WAITING_DELEGATION",
            "AWAITING_SIGNOFF",
            "NEEDS_YOU",
        ] {
            let spec = badge_for_run_state(waiting_state);
            assert_eq!(spec.label, "대기 중", "state {waiting_state}");
            assert_eq!(spec.tone, StatusTone::Needs, "state {waiting_state}");
        }

        for running_state in ["PRECHECK", "RUNNING", "VERIFYING"] {
            let spec = badge_for_run_state(running_state);
            assert_eq!(spec.label, "실행 중", "state {running_state}");
            assert_eq!(spec.tone, StatusTone::Running, "state {running_state}");
        }

        let quiet = badge_for_run_state("QUIET_SKIP");
        assert_eq!(quiet.label, "변경 없음");
        assert_eq!(quiet.tone, StatusTone::Idle);

        let estopped_run = badge_for_run_state("ESTOPPED");
        assert_eq!(estopped_run.label, "전체 정지");
        assert_eq!(estopped_run.tone, StatusTone::Failed);

        let done_run = badge_for_run_state("DONE");
        assert_eq!(done_run.label, "완료");
        assert_eq!(done_run.tone, StatusTone::Done);

        let failed_run = badge_for_run_state("FAILED");
        assert_eq!(failed_run.label, "실패");
        assert_eq!(failed_run.tone, StatusTone::Failed);

        let cancelled_run = badge_for_run_state("CANCELLED");
        assert_eq!(cancelled_run.label, "취소됨");
        assert_eq!(cancelled_run.tone, StatusTone::Refusal);
    }

    #[test]
    fn inspector_autonomy_labels_tier_and_safety_banner_match_spec() {
        assert_eq!(autonomy_mode_label(0), "할 때마다 물어봄");
        assert_eq!(autonomy_mode_label(1), "초안만 만들고 멈춤");
        assert_eq!(autonomy_mode_label(2), "정해 둔 것만 알아서");
        assert_eq!(autonomy_mode_label(3), "맡김 — 위험한 것만 물어봄");
        assert_eq!(autonomy_mode_label(9), "맡김 — 위험한 것만 물어봄");

        assert_eq!(autonomy_tone(0), StatusTone::Needs);
        assert_eq!(autonomy_tone(1), StatusTone::Running);
        assert_eq!(autonomy_tone(2), StatusTone::Done);
        assert_eq!(autonomy_tone(3), StatusTone::Done);

        assert_eq!(
            BotApprovalMode::from_bot(Some("auto_review"), 0),
            BotApprovalMode::DraftOnly
        );
        assert_eq!(
            BotApprovalMode::from_bot(Some("do_not_ask"), 0),
            BotApprovalMode::AllowListed
        );
        assert_eq!(
            BotApprovalMode::from_bot(Some("do_not_ask"), 3),
            BotApprovalMode::AskDangerousOnly
        );
        assert_eq!(
            BotApprovalMode::AskDangerousOnly.wire_value(),
            "ask_dangerous_only"
        );
        assert_eq!(
            BotApprovalMode::from_bot(Some("ask_every_time"), 2),
            BotApprovalMode::AskEveryTime
        );
        assert_eq!(
            BotsInspectorTab::ALL.map(|t| t.label()),
            ["개요", "권한", "기록"]
        );

        assert_eq!(format_exec_tier(0), "tier-0");
        assert_eq!(format_exec_tier(2), "tier-2");

        let mut bot = sample_bot(
            "b-safe",
            "Content",
            "content",
            Some("content_studio"),
            "active",
        );
        bot.autonomy_level = 0;
        assert!(shows_safety_banner(&bot));
        bot.autonomy_level = 1;
        assert!(!shows_safety_banner(&bot));
        assert_eq!(BotApprovalMode::AskEveryTime.short_label(), "물어봄");
        assert_eq!(BotApprovalMode::DraftOnly.short_label(), "초안까지");
        assert_eq!(BotApprovalMode::AllowListed.short_label(), "정해 둔 것만");
        assert_eq!(BotApprovalMode::AskDangerousOnly.short_label(), "맡김");
    }

    #[test]
    fn primary_bot_copy_enforces_adr0005_jargon_firewall() {
        let forbidden = [
            "Orchestrator",
            "run.done",
            "no_git_sha",
            "CodeDen",
            "SOUL",
            "L0",
            "L1",
            "L2",
            "L3",
            "af에",
            "af 위임",
        ];

        for pack in &BUILTIN_PACKS {
            for text in [pack.title, pack.summary, pack.starters[0], pack.starters[1]] {
                for term in forbidden {
                    assert!(
                        !text.contains(term),
                        "forbidden term `{term}` leaked in pack `{}`: {text}",
                        pack.pack_id
                    );
                }
            }
        }

        for mode in BotApprovalMode::ALL {
            for term in forbidden {
                assert!(!mode.label().contains(term));
                assert!(!mode.description().contains(term));
            }
        }
    }

    #[test]
    fn roster_status_badge_reflects_runs_approvals_and_paused_states() {
        let mut bot = sample_bot("b1", "Bot", "coding", Some("coding_coordinator"), "active");
        assert_eq!(roster_status_badge(&bot, &[], &[]).label, "대기");
        assert_eq!(roster_status_badge(&bot, &[], &[]).tone, StatusTone::Done);

        bot.autonomy_level = 0;
        let stale_waiting = vec![BotRunItemView {
            run_id: "run-stale".into(),
            state: "NEEDS_YOU".into(),
            prompt: "저장소 점검".into(),
            summary: None,
            created_at: 1_700_000_000,
        }];
        assert_eq!(roster_status_badge(&bot, &stale_waiting, &[]).label, "대기");
        assert_eq!(
            roster_status_badge(&bot, &stale_waiting, &[]).tone,
            StatusTone::Done
        );
        assert!(filter_inline_confirm_cards(&[], &[]).is_empty());

        let active_approval = vec![
            serde_json::from_value::<BotApprovalCard>(serde_json::json!({
                "cardId": "needs_you:run-2",
                "approvalId": "needs_you:run-2",
                "kind": "question",
                "botId": "b1",
                "botName": "Bot",
                "runId": "run-2",
                "payloadSha256": "a".repeat(64),
                "policyEpoch": 1,
                "source": "needs_you_run"
            }))
            .unwrap(),
        ];
        assert_eq!(
            roster_status_badge(&bot, &stale_waiting, &active_approval).label,
            "확인 필요"
        );
        assert_eq!(
            roster_status_badge(&bot, &stale_waiting, &active_approval).tone,
            StatusTone::Needs
        );
        assert_eq!(filter_inline_confirm_cards(&active_approval, &[]).len(), 1);
        assert!(
            filter_inline_confirm_cards(&active_approval, &["needs_you:run-2".to_string()])
                .is_empty()
        );

        bot.autonomy_level = 1;
        let running = vec![BotRunItemView {
            run_id: "run-1".into(),
            state: "RUNNING".into(),
            prompt: "check".into(),
            summary: None,
            created_at: 1_700_000_000,
        }];
        assert_eq!(roster_status_badge(&bot, &running, &[]).label, "실행 중");
        assert_eq!(
            roster_status_badge(&bot, &running, &[]).tone,
            StatusTone::Running
        );

        bot.state = "paused".into();
        assert_eq!(roster_status_badge(&bot, &running, &[]).label, "멈춤");
        assert_eq!(
            roster_status_badge(&bot, &running, &[]).tone,
            StatusTone::Failed
        );
    }

    #[test]
    fn composer_rows_and_avatar_index() {
        assert_eq!(estimate_composer_rows(""), 3);
        assert_eq!(estimate_composer_rows("한 줄"), 3);
        assert_eq!(estimate_composer_rows("1\n2\n3\n4\n5"), 5);
        assert_eq!(estimate_composer_rows("1\n2\n3\n4\n5\n6\n7\n8"), 6);

        let bot = sample_bot(
            "b-avatar",
            "Bot",
            "content",
            Some("content_studio"),
            "active",
        );
        let idx = bot_avatar_palette_index(&bot, 7);
        assert!(idx < 7);
        assert_eq!(idx, bot_avatar_palette_index(&bot, 7));
    }

    #[test]
    fn genui_helpers_filter_closed_blocks_and_serialize_form_values() {
        let open_block: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "b-open",
            "status": "open",
            "kind": "form",
            "title": "입력"
        }))
        .unwrap();
        let submitted_block: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "b-sub",
            "status": "submitted",
            "kind": "form",
            "title": "제출됨"
        }))
        .unwrap();
        let closed_block: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "b-closed",
            "status": "dismissed",
            "kind": "form",
            "title": "닫힘"
        }))
        .unwrap();

        let blocks = vec![open_block, submitted_block, closed_block];
        let visible = visible_genui_blocks(&blocks);
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].block_id, "b-open");
        assert_eq!(visible[1].block_id, "b-sub");

        let mut values = HashMap::new();
        values.insert("shop".to_string(), "써니 베이커리".to_string());
        let json = genui_form_values_to_json(values);
        assert_eq!(json, serde_json::json!({ "shop": "써니 베이커리" }));
    }

    #[test]
    fn humanize_bot_summary_strips_legacy_confirmation_tags_and_project_ids() {
        assert_eq!(
            humanize_bot_summary(
                r#"Owner confirmation required (L0): "등록된 저장소 점검" [project: 299774561c21]"#
            ),
            "실행 전 확인이 필요합니다 · 등록된 저장소 점검"
        );
        assert_eq!(
            humanize_bot_summary("Owner confirmation required (L1): '메일 초안 발송'"),
            "실행 전 확인이 필요합니다 · 메일 초안 발송"
        );
        assert_eq!(
            humanize_bot_summary("Owner confirmation required: 배포 승인 [project: abc123]"),
            "실행 전 확인이 필요합니다 · 배포 승인"
        );
        assert_eq!(
            humanize_bot_summary("Owner confirmation required (L0):"),
            "실행 전 확인이 필요합니다"
        );
        assert_eq!(
            humanize_bot_summary("작업 완료 (L2) [project: deadbeef01]"),
            "작업 완료"
        );
        assert_eq!(
            humanize_bot_summary("정상적으로 보고서를 작성했습니다."),
            "정상적으로 보고서를 작성했습니다."
        );
        assert_eq!(
            humanize_bot_summary(
                r#"Owner confirmation required (L0): "저장소를 읽기 전용으로 점검하고 af에 위임할 작업 요약과 수락 기준을 작성해 주세요." [project: 299774561c21]"#
            ),
            "실행 전 확인이 필요합니다 · 저장소를 읽기 전용으로 점검하고 프로젝트에 맡길 작업 요약과 수락 기준을 작성해 주세요."
        );
        let exact_out = humanize_bot_summary(
            r#"Owner confirmation required (L0): "저장소를 읽기 전용으로 점검하고 af에 위임할 작업 요약과 수락 기준을 작성해 주세요." [project: 299774561c21]"#,
        );
        assert!(!exact_out.contains("L0"));
        assert!(!exact_out.to_ascii_lowercase().contains("af"));
        assert!(!exact_out.contains("299774561c21"));
        assert_eq!(
            humanize_bot_summary("safe after craft L1 af_delegate run.done 확인"),
            "safe after craft 확인"
        );
        assert_eq!(
            humanize_bot_summary(
                "실제 코딩은 `af`로 위임하고, `run.done` 영수증으로 완료를 확인합니다"
            ),
            "실제 코딩은 로 위임하고, 영수증으로 완료를 확인합니다"
        );
        assert_eq!(
            humanize_bot_summary(
                "실제 코딩은 ` `로 위임하고, `cargo test`와 ```\ncode\n```는 유지합니다"
            ),
            "실제 코딩은 로 위임하고, `cargo test`와 ```\ncode\n```는 유지합니다"
        );
        let framed_routine = desk_protocol::frame_firing("매일 오전 9시에 PR 현황 요약해 주세요.");
        assert_eq!(
            humanize_bot_summary(&framed_routine),
            "매일 오전 9시에 PR 현황 요약해 주세요."
        );
        assert_eq!(humanize_bot_summary("   "), "");
    }

    #[test]
    fn rendered_bot_copy_summaries_and_cleaned_replies_have_zero_artifact_leakage() {
        use desk_protocol::detect_artifact_leakage;

        for pack in &BUILTIN_PACKS {
            for text in [pack.title, pack.summary, pack.starters[0], pack.starters[1]] {
                let findings = detect_artifact_leakage(text);
                assert!(
                    findings.is_empty(),
                    "pack `{}` leaked internal artifacts: {findings:?} in `{text}`",
                    pack.pack_id
                );
            }
            let humanized_summary = humanize_bot_summary(pack.summary);
            assert!(
                detect_artifact_leakage(&humanized_summary).is_empty(),
                "humanized pack `{}` summary leaked: `{humanized_summary}`",
                pack.pack_id
            );
        }

        for mode in BotApprovalMode::ALL {
            assert!(detect_artifact_leakage(mode.label()).is_empty());
            assert!(detect_artifact_leakage(mode.description()).is_empty());
        }

        for role in [
            "research_watch",
            "content",
            "inbox_calendar_draft",
            "ops_incident",
            "data_analysis",
            "coding",
            "tool_builder",
            "ops_doctor",
            "",
        ] {
            let bot = sample_bot("b-role", "Bot", role, None, "active");
            let subtitle = bot_role_subtitle(&bot);
            assert!(
                detect_artifact_leakage(subtitle).is_empty(),
                "role subtitle `{subtitle}` leaked internal artifacts"
            );
        }

        let dirty_summaries = [
            r#"<|channel>thought\n내부 생각<channel|>Owner confirmation required (L0): "등록된 저장소 점검" [project: 299774561c21]<turn|>"#,
            "<think>검토 중</think>Owner confirmation required (L1): '메일 초안 발송'<|im_end|>",
            "```tool_call\n{\"tool\":\"af_run\"}\n```\n작업 완료 (L2) af_delegate af_run run.done [project: deadbeef01]",
            "<|turn>model\nsafe after craft L3 확인<turn|>",
        ];
        for raw in dirty_summaries {
            let out = humanize_bot_summary(raw);
            let findings = detect_artifact_leakage(&out);
            assert!(
                findings.is_empty(),
                "humanize_bot_summary leaked {findings:?} for raw `{raw}` -> `{out}`"
            );
        }

        let mut cleaner = BotResponseStreamCleaner::new();
        let mut streamed = String::new();
        for chunk in [
            "<|turn>model\n<|chan",
            "nel>thought\n비공개 추론<chan",
            "nel|>\n<thi",
            "nk>추가 추론</thi",
            "nk>검토가 완료되었습니다. ```tool_call\n{\"name\":\"x\"}\n```<turn|><|im_end|>",
        ] {
            streamed.push_str(&cleaner.push(chunk));
        }
        streamed.push_str(&cleaner.finish());
        let cleaned = clean_bot_response(&streamed);
        assert_eq!(cleaned, "검토가 완료되었습니다.");
        assert!(detect_artifact_leakage(&cleaned).is_empty());
    }

    #[test]
    fn liveness_projection_uses_calm_korean_copy_and_respects_af_boundary() {
        use desk_protocol::detect_artifact_leakage;

        let mut watcher = QuietRunWatcher::started_at(0);
        assert_eq!(
            project_bot_liveness(
                BotWorkloadScope::NonCodingBot,
                "running",
                false,
                Some(&watcher),
                None,
            ),
            SessionLiveness::Active
        );

        watcher.tick(45_000);
        let probing = project_bot_liveness(
            BotWorkloadScope::NonCodingBot,
            "running",
            false,
            Some(&watcher),
            None,
        );
        assert_eq!(probing, SessionLiveness::QuietProbing);

        watcher.tick(55_000);
        watcher.tick(65_000);
        watcher.tick(75_000);
        let stalled = project_bot_liveness(
            BotWorkloadScope::NonCodingBot,
            "running",
            false,
            Some(&watcher),
            None,
        );
        assert_eq!(stalled, SessionLiveness::Stalled);
        assert!(stalled.needs_resync());

        watcher.on_wake(80_000);
        assert_eq!(
            project_bot_liveness(
                BotWorkloadScope::NonCodingBot,
                "running",
                false,
                Some(&watcher),
                None,
            ),
            SessionLiveness::Active
        );

        let mut policy = RecoveryPolicy::new();
        assert_eq!(
            policy.record_failure(
                BotWorkloadScope::AfCodingRun,
                RecoveryFailureKind::BrokenStream,
            ),
            RecoveryDecision::DelegateToAfCore
        );

        for state in [
            SessionLiveness::Active,
            SessionLiveness::QuietProbing,
            SessionLiveness::Stalled,
            SessionLiveness::NeedsYou,
            SessionLiveness::Idle,
            SessionLiveness::Stopped,
        ] {
            let label = state.label_ko();
            assert!(detect_artifact_leakage(label).is_empty());
            if let Some(notice) = state.calm_notice_ko() {
                assert!(detect_artifact_leakage(notice).is_empty());
                assert!(!notice.contains("당신"));
            }
        }
    }

    #[test]
    fn browser_activity_helpers_format_korean_labels_and_separate_web_snippets() {
        assert_eq!(browser_step_kind_ko("open"), "열기");
        assert_eq!(browser_step_kind_ko("snapshot"), "구조 읽기");
        assert_eq!(browser_step_kind_ko("click"), "클릭");
        assert_eq!(browser_step_kind_ko("type"), "입력");
        assert_eq!(browser_step_kind_ko("close"), "닫기");

        let msg = "핵심 요약입니다.\n<<<AF_UNTRUSTED_WEB nonce=1122334455667788 origin=https://docs.example.com taint=1>>>\n외부 본문\n<<<END_AF_UNTRUSTED_WEB nonce=1122334455667788>>>";
        let (prose, snippets) = extract_untrusted_web_snippets(msg);
        assert_eq!(prose, "핵심 요약입니다.");
        assert_eq!(snippets.len(), 1);
        assert_eq!(snippets[0].origin, "https://docs.example.com");
    }

    #[test]
    fn bot_working_card_tracks_streaming_late_stopped_failed_and_done_states() {
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let bot = sample_bot(
            "bot-1",
            "Content Studio",
            "content",
            Some("content_studio"),
            "running",
        );

        let streaming_msgs = vec![BotChatMessageView {
            message_id: "m-1".to_string(),
            conversation_id: Some("conv-bot-1".to_string()),
            role: "assistant".to_string(),
            content: "초안을 정리하고 있습니다".to_string(),
            phase: BotMessagePhase::Pass1,
            local_stream_active: true,
            work_titles: Vec::new(),
            tool_events: Vec::new(),
            ..Default::default()
        }];
        let active_turn = BotWorkingTurnState {
            started_at_ms: 1_000,
            last_activity_ms: 4_000,
            final_elapsed_ms: None,
            outcome: None,
            details_expanded: false,
            last_prompt: Some("릴리스 노트 작성".to_string()),
            attachment_only: false,
            streaming_message_id: Some("m-1".to_string()),
            error_detail: None,
            phase_label: None,
        };

        assert!(
            build_bot_working_card_data(
                &bot,
                &[],
                &streaming_msgs,
                &[],
                SessionLiveness::Active,
                Some(&active_turn),
                9_000,
                palette,
            )
            .is_none()
        );

        let running_run = vec![BotRunItemView {
            run_id: "r-1".to_string(),
            state: "RUNNING".to_string(),
            prompt: "릴리스 노트 작성".to_string(),
            summary: Some("릴리스 초안 도구 실행".to_string()),
            created_at: 1_000,
        }];
        let writing = build_bot_working_card_data(
            &bot,
            &running_run,
            &streaming_msgs,
            &[],
            SessionLiveness::Active,
            Some(&active_turn),
            9_000,
            palette,
        )
        .expect("active streaming turn with real work should build working card");
        assert!(!writing.header.is_plain());
        assert_eq!(writing.stage, WorkingStage::Writing);
        assert_eq!(writing.visual_state, WorkingVisualState::Active);
        assert_eq!(writing.elapsed_ms, 8_000);
        assert_eq!(writing.formatted_elapsed(), "8초");
        assert!(!writing.shows_streaming_prose());
        assert!(writing.streaming_prose.is_none());

        let late = build_bot_working_card_data(
            &bot,
            &[],
            &[],
            &[],
            SessionLiveness::QuietProbing,
            Some(&active_turn),
            30_000,
            palette,
        )
        .expect("late turn should build working card");
        assert_eq!(late.visual_state, WorkingVisualState::Late);
        assert!(late.note.is_some());

        let done_turn = BotWorkingTurnState {
            started_at_ms: 1_000,
            last_activity_ms: 5_200,
            final_elapsed_ms: Some(4_200),
            outcome: Some(WorkingVisualState::Done),
            details_expanded: false,
            last_prompt: Some("릴리스 노트 작성".to_string()),
            attachment_only: false,
            streaming_message_id: None,
            error_detail: None,
            phase_label: None,
        };
        assert!(
            build_bot_working_card_data(
                &bot,
                &[],
                &[],
                &[],
                SessionLiveness::Idle,
                Some(&done_turn),
                6_000,
                palette,
            )
            .is_none()
        );

        let done_with_work = build_bot_working_card_data(
            &bot,
            &running_run,
            &[],
            &[],
            SessionLiveness::Idle,
            Some(&done_turn),
            6_000,
            palette,
        )
        .expect("completed turn with real work should collapse in place");
        assert_eq!(done_with_work.visual_state, WorkingVisualState::Done);
        assert_eq!(done_with_work.stage, WorkingStage::Done);
        assert_eq!(done_with_work.formatted_elapsed(), "4.2초");
        assert!(!done_with_work.shows_steps());
    }

    #[test]
    fn bot_composer_active_turn_tracks_streaming_running_and_stopped_states() {
        let streaming_msgs = vec![BotChatMessageView {
            message_id: "m-1".to_string(),
            conversation_id: Some("conv-bot-1".to_string()),
            role: "assistant".to_string(),
            content: "답변 작성 중".to_string(),
            phase: BotMessagePhase::Pass1,
            local_stream_active: true,
            work_titles: Vec::new(),
            tool_events: Vec::new(),
            ..Default::default()
        }];
        let active_turn = BotWorkingTurnState {
            started_at_ms: 1_000,
            last_activity_ms: 2_000,
            final_elapsed_ms: None,
            outcome: None,
            details_expanded: false,
            last_prompt: Some("요약".to_string()),
            attachment_only: false,
            streaming_message_id: Some("m-1".to_string()),
            error_detail: None,
            phase_label: None,
        };
        let stopped_turn = BotWorkingTurnState {
            outcome: Some(WorkingVisualState::Stopped),
            final_elapsed_ms: Some(1_000),
            ..active_turn.clone()
        };
        let running_run = vec![BotRunItemView {
            run_id: "r-1".to_string(),
            state: "RUNNING".to_string(),
            prompt: "요약".to_string(),
            summary: None,
            created_at: 1_000,
        }];

        assert!(is_bot_working_active(
            &[],
            &streaming_msgs,
            SessionLiveness::Idle,
            None,
        ));
        assert!(is_bot_working_active(
            &running_run,
            &[],
            SessionLiveness::Idle,
            None,
        ));
        assert!(is_bot_working_active(
            &[],
            &[],
            SessionLiveness::Active,
            Some(&active_turn),
        ));
        assert!(!is_bot_working_active(
            &running_run,
            &streaming_msgs,
            SessionLiveness::Active,
            Some(&stopped_turn),
        ));
        assert!(!is_bot_working_active(
            &[],
            &[],
            SessionLiveness::Idle,
            None
        ));
    }

    #[test]
    fn bot_qa_request_filtering_excludes_discarded_and_room_modes_format_progress() {
        use desk_protocol::{QaRequestState, RoomMemberRef};

        let active_req = QaRequest {
            request_id: "req-1".to_string(),
            project_id: "proj-1".to_string(),
            af_run: "run-1".to_string(),
            card_key: None,
            af_request_id: None,
            commit_sha: "abc12345".to_string(),
            suite_id: "smoke".to_string(),
            suite_version: "1".to_string(),
            required_platforms: vec![QaPlatform::Android],
            payload_sha256: String::new(),
            state: QaRequestState::Draft,
            approved_by: None,
            approved_at: None,
            participants: vec!["bot-a".to_string(), "bot-b".to_string()],
            requested_by_bot_id: Some("bot-a".to_string()),
            bot_note: Some("로그인 확인 요청".to_string()),
            discarded_at: None,
            node_online: true,
            attempts: Vec::new(),
            is_af_run_done: false,
        };
        let mut discarded_req = active_req.clone();
        discarded_req.request_id = "req-2".to_string();
        discarded_req.discarded_at = Some("2026-11-29T00:00:00Z".to_string());

        let requests = vec![active_req, discarded_req];
        assert_eq!(qa_requests_for_bot(&requests, "bot-a").len(), 1);
        assert_eq!(qa_requests_for_bot(&requests, "bot-b").len(), 1);
        assert!(qa_requests_for_bot(&requests, "bot-c").is_empty());

        let pipeline_room = RoomSummary {
            room_id: "room-pipe".to_string(),
            name: "배포 점검".to_string(),
            mode: "pipeline".to_string(),
            state: "ACTIVE".to_string(),
            hop_count: 2,
            max_hops: 6,
            members: vec![
                RoomMemberRef::Id("bot-a".to_string()),
                RoomMemberRef::Id("bot-b".to_string()),
            ],
            ..Default::default()
        };
        assert_eq!(room_progress_label(&pipeline_room), "2/6");
        assert!(!room_is_terminal(&pipeline_room));
        assert_eq!(qa_requests_for_room(&requests, &pipeline_room).len(), 1);

        let standup_room = RoomSummary {
            room_id: "room-standup".to_string(),
            name: "주간 리뷰".to_string(),
            mode: "standup".to_string(),
            state: "HALTED_LOOP".to_string(),
            standup_next_index: 2,
            members: vec![
                RoomMemberRef::Id("bot-a".to_string()),
                RoomMemberRef::Id("bot-b".to_string()),
                RoomMemberRef::Id("bot-c".to_string()),
            ],
            ..Default::default()
        };
        assert_eq!(room_progress_label(&standup_room), "2/3명 차례");
        assert!(room_is_terminal(&standup_room));
        assert!(standup_room.is_halted_loop());
    }

    #[test]
    fn bot_chat_progress_keeps_liveness_fresh_displays_phase_and_rejects_late_events() {
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let bot = sample_bot("bot-dd", "딥 드릴", "심화 분석", None, "idle");
        let mut passes = HashMap::new();
        let mut finished = HashMap::new();
        let mut watchers = HashMap::new();
        let mut turns = HashMap::new();

        let pass1 = BotChatProgress {
            message_id: "msg-1".to_string(),
            phase: BotChatPhase::Pass1,
            is_final: Some(false),
            label: Some("1단계 심화 프롬프트 재작성 중…".to_string()),
            heartbeat: false,
        };
        assert_eq!(
            apply_bot_chat_progress_state(
                BotChatProgressInput {
                    bot_id: "bot-dd",
                    active_conversation_id: Some("conv-bot-dd"),
                    event_conversation_id: Some("conv-bot-dd"),
                    progress: &pass1,
                    now_ms: 1_000,
                    messages: &[],
                },
                &mut passes,
                &mut finished,
                &mut watchers,
                &mut turns,
            ),
            BotChatProgressOutcome::Updated
        );
        assert!(passes["bot-dd"].contains("msg-1"));
        assert!(watchers["bot-dd"].is_active());
        assert_eq!(turns["bot-dd"].last_activity_ms, 1_000);
        assert_eq!(
            turns["bot-dd"].phase_label.as_deref(),
            Some("1단계 심화 프롬프트 재작성 중…")
        );

        let pass2 = BotChatProgress {
            message_id: "msg-1".to_string(),
            phase: BotChatPhase::Pass2,
            is_final: Some(false),
            label: Some("2단계 심화 실행 중…".to_string()),
            heartbeat: false,
        };
        assert_eq!(
            apply_bot_chat_progress_state(
                BotChatProgressInput {
                    bot_id: "bot-dd",
                    active_conversation_id: Some("conv-bot-dd"),
                    event_conversation_id: Some("conv-bot-dd"),
                    progress: &pass2,
                    now_ms: 25_000,
                    messages: &[],
                },
                &mut passes,
                &mut finished,
                &mut watchers,
                &mut turns,
            ),
            BotChatProgressOutcome::Updated
        );
        assert_eq!(turns["bot-dd"].last_activity_ms, 25_000);
        let card = build_bot_working_card_data(
            &bot,
            &[],
            &[],
            &[],
            SessionLiveness::Active,
            turns.get("bot-dd"),
            30_000,
            palette,
        )
        .expect("active bot card");
        assert_eq!(card.visual_state, WorkingVisualState::Active);
        assert_eq!(card.header_status_label(), "2단계 심화 실행 중…");

        let done = BotChatProgress {
            message_id: "msg-1".to_string(),
            phase: BotChatPhase::Done,
            is_final: Some(true),
            label: None,
            heartbeat: false,
        };
        assert_eq!(
            apply_bot_chat_progress_state(
                BotChatProgressInput {
                    bot_id: "bot-dd",
                    active_conversation_id: Some("conv-bot-dd"),
                    event_conversation_id: Some("conv-bot-dd"),
                    progress: &done,
                    now_ms: 35_000,
                    messages: &[],
                },
                &mut passes,
                &mut finished,
                &mut watchers,
                &mut turns,
            ),
            BotChatProgressOutcome::Finished(WorkingVisualState::Done)
        );
        watchers.get_mut("bot-dd").expect("watcher").stop();
        assert!(!passes.contains_key("bot-dd"));

        let late_heartbeat = BotChatProgress {
            message_id: "msg-1".to_string(),
            phase: BotChatPhase::Pass2,
            is_final: Some(false),
            label: Some("늦은 하트비트".to_string()),
            heartbeat: true,
        };
        assert_eq!(
            apply_bot_chat_progress_state(
                BotChatProgressInput {
                    bot_id: "bot-dd",
                    active_conversation_id: Some("conv-bot-dd"),
                    event_conversation_id: Some("conv-bot-dd"),
                    progress: &late_heartbeat,
                    now_ms: 40_000,
                    messages: &[],
                },
                &mut passes,
                &mut finished,
                &mut watchers,
                &mut turns,
            ),
            BotChatProgressOutcome::Ignored
        );
        assert!(!passes.contains_key("bot-dd"));
        assert!(!watchers["bot-dd"].is_active());
    }

    #[test]
    fn bot_messages_resync_reconciles_finalized_replies_but_keeps_placeholders_active() {
        let mut passes: HashMap<String, HashSet<String>> = HashMap::new();
        passes
            .entry("bot-dd".to_string())
            .or_default()
            .insert("msg-2".to_string());
        let mut finished: HashMap<String, HashSet<String>> = HashMap::new();
        let mut watchers: HashMap<String, QuietRunWatcher> = HashMap::new();
        watchers.insert("bot-dd".to_string(), QuietRunWatcher::started_at(1_000));
        let mut turns: HashMap<String, BotWorkingTurnState> = HashMap::new();
        turns.insert(
            "bot-dd".to_string(),
            BotWorkingTurnState {
                started_at_ms: 1_000,
                last_activity_ms: 1_000,
                final_elapsed_ms: None,
                outcome: None,
                details_expanded: false,
                last_prompt: None,
                attachment_only: false,
                streaming_message_id: Some("msg-2".to_string()),
                error_detail: None,
                phase_label: Some("1단계 심화 프롬프트 재작성 중…".to_string()),
            },
        );

        for (phase, body) in [
            (BotMessagePhase::Pending, "1단계 심화 프롬프트 재작성 중…"),
            (
                BotMessagePhase::Pass1,
                "일반 문장으로 끝나는 1단계 초안입니다.",
            ),
            (BotMessagePhase::Pass2, "2단계 중간 결과"),
            (BotMessagePhase::Unknown, "phase 없는 구 서버 응답"),
        ] {
            let msgs = vec![BotChatMessageView {
                message_id: "msg-2".to_string(),
                conversation_id: Some("conv-bot-dd".to_string()),
                role: "assistant".to_string(),
                content: body.to_string(),
                content_revision: Some(3),
                phase,
                is_final: Some(false),
                created_label: Some("14:31".to_string()),
                work_titles: Vec::new(),
                tool_events: Vec::new(),
                ..Default::default()
            }];
            assert_eq!(
                reconcile_bot_messages_progress_state(
                    BotMessageReconcileInput {
                        bot_id: "bot-dd",
                        active_conversation_id: "conv-bot-dd",
                        messages: &msgs,
                        runs: &[],
                    },
                    &mut passes,
                    &mut finished,
                    &turns,
                    &watchers,
                ),
                None,
                "non-final phase {phase:?} must not finish active turn"
            );
            assert!(passes["bot-dd"].contains("msg-2"));
        }

        let finalized_msgs = vec![BotChatMessageView {
            message_id: "msg-2".to_string(),
            conversation_id: Some("conv-bot-dd".to_string()),
            role: "assistant".to_string(),
            content: "백그라운드 작업이 정상적으로 실행 중…".to_string(),
            content_revision: Some(4),
            phase: BotMessagePhase::Done,
            is_final: Some(true),
            created_label: Some("14:32".to_string()),
            work_titles: Vec::new(),
            tool_events: Vec::new(),
            ..Default::default()
        }];
        assert_eq!(
            reconcile_bot_messages_progress_state(
                BotMessageReconcileInput {
                    bot_id: "bot-dd",
                    active_conversation_id: "conv-bot-dd",
                    messages: &finalized_msgs,
                    runs: &[],
                },
                &mut passes,
                &mut finished,
                &turns,
                &watchers,
            ),
            Some(WorkingVisualState::Done)
        );
        assert!(!passes.contains_key("bot-dd"));
        assert!(finished["bot-dd"].contains("msg-2"));

        let late_single = BotChatProgress {
            message_id: "msg-2".to_string(),
            phase: BotChatPhase::Single,
            is_final: Some(false),
            label: Some("실행 중…".to_string()),
            heartbeat: true,
        };
        assert_eq!(
            apply_bot_chat_progress_state(
                BotChatProgressInput {
                    bot_id: "bot-dd",
                    active_conversation_id: Some("conv-bot-dd"),
                    event_conversation_id: Some("conv-bot-dd"),
                    progress: &late_single,
                    now_ms: 50_000,
                    messages: &finalized_msgs,
                },
                &mut passes,
                &mut finished,
                &mut watchers,
                &mut turns,
            ),
            BotChatProgressOutcome::Ignored
        );
        assert!(!passes.contains_key("bot-dd"));
    }

    #[test]
    fn remove_bot_from_roster_updates_selection_and_handles_empty_roster() {
        let make_bot = |id: &str, primary: bool| BotListItemView {
            bot_id: id.to_string(),
            slug: id.to_string(),
            execution_mode: None,
            name: id.to_string(),
            role: "research".to_string(),
            origin_template_id: None,
            conversation_id: Some(format!("conv-{id}")),
            avatar_seed: None,
            exec_host_id: None,
            state: "active".to_string(),
            autonomy_level: 1,
            approval_mode: None,
            write_mode: None,
            effective_write_scope: None,
            exec_tier: 1,
            policy_epoch: 1,
            soul_sha256: None,
            instructions_md: None,
            is_primary: primary,
        };

        let mut bots = vec![
            make_bot("bot-primary", true),
            make_bot("bot-deep-drill", false),
            make_bot("bot-design", false),
        ];
        let mut selected = Some("bot-deep-drill".to_string());

        assert!(!remove_bot_from_roster(
            &mut bots,
            &mut selected,
            "bot-design"
        ));
        assert_eq!(selected.as_deref(), Some("bot-deep-drill"));
        assert_eq!(bots.len(), 2);

        assert!(remove_bot_from_roster(
            &mut bots,
            &mut selected,
            "bot-deep-drill"
        ));
        assert_eq!(selected.as_deref(), Some("bot-primary"));
        assert_eq!(bots.len(), 1);

        assert!(remove_bot_from_roster(
            &mut bots,
            &mut selected,
            "bot-primary"
        ));
        assert_eq!(selected, None);
        assert!(bots.is_empty());
    }

    #[test]
    fn room_mention_scoping_completed_unlock_and_member_edit_request() {
        use desk_protocol::RoomMemberRef;

        let all_candidates = vec![
            BotMentionCandidate {
                bot_id: "bot-a".to_string(),
                display_name: "구현봇".to_string(),
                slug: "coder".to_string(),
                role: "코딩".to_string(),
                avatar_key: None,
            },
            BotMentionCandidate {
                bot_id: "bot-b".to_string(),
                display_name: "리뷰봇".to_string(),
                slug: "reviewer".to_string(),
                role: "리뷰".to_string(),
                avatar_key: None,
            },
            BotMentionCandidate {
                bot_id: "bot-c".to_string(),
                display_name: "외부봇".to_string(),
                slug: "outsider".to_string(),
                role: "기타".to_string(),
                avatar_key: None,
            },
        ];

        let mut completed_room = RoomSummary {
            room_id: "room-1".to_string(),
            name: "크로스 체크".to_string(),
            mode: "pipeline".to_string(),
            state: "COMPLETED".to_string(),
            members: vec![
                RoomMemberRef::Id("bot-b".to_string()),
                RoomMemberRef::Id("bot-a".to_string()),
            ],
            ..Default::default()
        };

        let scoped = scope_mention_candidates_for_room(&all_candidates, Some(&completed_room));
        let scoped_ids: Vec<&str> = scoped.iter().map(|c| c.bot_id.as_str()).collect();
        assert_eq!(scoped_ids, vec!["bot-b", "bot-a"]);
        let draft = "검토 @부탁해요";
        let (range, query) = extract_at_mention_query(draft, "검토 @".len()).unwrap();
        let choices = filter_mention_candidates(&scoped, &query);
        assert_eq!(choices.len(), 2);
        let (picked, cursor) = apply_at_mention(draft, range, choices[0].mention_name());
        assert_eq!(picked, "검토 @리뷰봇 부탁해요");
        assert_eq!(cursor, "검토 @리뷰봇 ".len());
        assert_eq!(
            scope_mention_candidates_for_room(&all_candidates, None).len(),
            3
        );

        assert!(!room_is_terminal(&completed_room));
        let ok_placeholder =
            room_composer_placeholder(true, HostMode::Normal, false, &completed_room);
        assert!(ok_placeholder.contains("후속 메시지"));

        let estop_placeholder =
            room_composer_placeholder(true, HostMode::Normal, true, &completed_room);
        assert!(estop_placeholder.contains("전체 정지"));
        let disconnected_placeholder =
            room_composer_placeholder(false, HostMode::Normal, false, &completed_room);
        assert!(disconnected_placeholder.contains("연결이 끊겨"));
        let boot_hold_placeholder =
            room_composer_placeholder(true, HostMode::BootHold, false, &completed_room);
        assert!(boot_hold_placeholder.contains("재개 대기"));
        let quarantine_placeholder =
            room_composer_placeholder(true, HostMode::Quarantine, false, &completed_room);
        assert!(quarantine_placeholder.contains("격리"));

        for locked_state in [
            "HALTED_LOOP",
            "HALTED",
            "HALTED_BUDGET",
            "ESTOPPED",
            "ARCHIVED",
        ] {
            completed_room.state = locked_state.to_string();
            assert!(
                room_is_terminal(&completed_room),
                "{locked_state} must remain terminal"
            );
        }

        let mut draft = vec!["bot-a".to_string(), "bot-b".to_string()];
        toggle_room_member_id(&mut draft, "bot-b");
        toggle_room_member_id(&mut draft, "bot-c");
        assert_eq!(draft, vec!["bot-a", "bot-c"]);
        let req = build_update_room_members_request(&draft).expect("non-empty update req");
        assert_eq!(
            req.member_bot_ids.as_deref(),
            Some(&["bot-a".to_string(), "bot-c".to_string()][..])
        );
        assert_eq!(build_update_room_members_request(&[]), None);
    }

    fn sample_bots_test_registry() -> ProviderRegistry {
        let make = |id: &str, display_name: &str, aliases: &[&str], auto_fallback: bool| {
            desk_protocol::ProviderDescriptorDto {
                id: id.to_string(),
                display_name: display_name.to_string(),
                aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
                enabled: true,
                setup_label: display_name.to_string(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    reasoning_effort: true,
                    routing_tools: false,
                    auto_fallback,
                    af_coding_delegation: auto_fallback,
                    read_only: true,
                },
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
            }
        };
        ProviderRegistry::new(vec![
            make("claude", "Claude", &["claude-code"], true),
            make("codex", "Codex", &[], true),
            make("gemini", "Gemini", &[], true),
            make("agy", "Antigravity", &["antigravity"], false),
        ])
    }

    #[test]
    fn collect_bot_activity_pill_items_accepts_kind_name_detail_and_legacy_tool() {
        let registry = sample_bots_test_registry();
        let server_tool: BotChatToolEventPayload =
            serde_json::from_str(r#"{"kind":"skill","name":"deep-drill","detail":"Pass 1"}"#)
                .expect("server skill payload");
        let collab_bot: BotChatToolEventPayload =
            serde_json::from_str(r#"{"kind":"bot","name":"@딥드릴","detail":"auto-delegation"}"#)
                .expect("collab bot payload");
        let legacy_tool: BotChatToolEventPayload = serde_json::from_str(
            r#"{"tool":"WebSearch","actionClass":"tool","summary":"competitors"}"#,
        )
        .expect("legacy tool payload");
        let payloads = [server_tool, collab_bot, legacy_tool];
        let items = collect_bot_activity_pill_items(&registry, &payloads);
        assert_eq!(
            items,
            vec![
                ("skill", "deep-drill", Some("Pass 1")),
                ("bot", "@딥드릴", Some("auto-delegation")),
                ("tool", "WebSearch", Some("competitors")),
            ]
        );
    }

    #[test]
    fn persisted_chat_refresh_retains_tool_events_and_non_empty_content_across_reload() {
        let tool_ev = BotChatToolEventPayload {
            tool: "WebSearch".to_string(),
            action_class: Some("read_remote".to_string()),
            status: "done".to_string(),
            summary: None,
            approval_id: None,
            kind: Some("tool".to_string()),
            name: Some("WebSearch".to_string()),
            detail: Some("GPUI specs".to_string()),
        };
        let mut persisted_snapshot = vec![BotChatMessageView {
            message_id: "m-persisted".to_string(),
            role: "assistant".to_string(),
            content: "저장된 최종 응답".to_string(),
            created_label: Some("10:12".to_string()),
            content_revision: Some(1),
            phase: BotMessagePhase::Done,
            is_final: Some(true),
            work_titles: vec!["조사 완료".to_string()],
            tool_events: vec![tool_ev.clone()],
            ..Default::default()
        }];
        let empty_live = vec![BotChatMessageView {
            message_id: "m-persisted".to_string(),
            role: "assistant".to_string(),
            content: String::new(),
            created_label: None,
            content_revision: None,
            phase: BotMessagePhase::Pending,
            is_final: Some(false),
            work_titles: Vec::new(),
            tool_events: Vec::new(),
            ..Default::default()
        }];
        merge_chat_snapshot(&mut persisted_snapshot, empty_live.into_iter());
        assert_eq!(persisted_snapshot[0].content, "저장된 최종 응답");
        assert_eq!(persisted_snapshot[0].tool_events, vec![tool_ev.clone()]);
        assert_eq!(
            persisted_snapshot[0].work_titles,
            vec!["조사 완료".to_string()]
        );

        let mut without_tools = vec![BotChatMessageView {
            message_id: "m-live".to_string(),
            role: "assistant".to_string(),
            content: "초기 본문".to_string(),
            created_label: None,
            work_titles: Vec::new(),
            tool_events: Vec::new(),
            ..Default::default()
        }];
        let live_with_tools = vec![BotChatMessageView {
            message_id: "m-live".to_string(),
            role: "assistant".to_string(),
            content: "갱신된 본문".to_string(),
            created_label: Some("10:15".to_string()),
            work_titles: Vec::new(),
            tool_events: vec![tool_ev.clone()],
            ..Default::default()
        }];
        merge_chat_snapshot(&mut without_tools, live_with_tools.into_iter());
        assert_eq!(without_tools[0].content, "갱신된 본문");
        assert_eq!(without_tools[0].tool_events, vec![tool_ev]);
        assert_eq!(without_tools[0].created_label.as_deref(), Some("10:15"));
    }

    #[test]
    fn enabled_bot_tools_tray_collects_integrations_and_browser_without_duplicating_mcp() {
        use desk_protocol::{McpPreviewServer, McpPreviewStatus};

        let mcp = vec![McpPreviewServer {
            id: "srv-github".to_string(),
            name: "GitHub MCP".to_string(),
            transport: "stdio".to_string(),
            status: McpPreviewStatus::Ready,
            scope: Some("bot".to_string()),
        }];
        let integrations = vec![
            BotIntegrationRecord {
                id: "srv-github".to_string(),
                name: Some("GitHub MCP".to_string()),
                connected: true,
                ..Default::default()
            },
            BotIntegrationRecord {
                id: "conn-slack".to_string(),
                display_name: Some("Slack 채널".to_string()),
                connected: true,
                ..Default::default()
            },
        ];
        let browser = BotBrowserViewState {
            read_enabled: true,
            interact_enabled: true,
            ..Default::default()
        };
        let extra = collect_extra_enabled_bot_tools(&integrations, Some(&browser), &mcp);
        assert_eq!(
            extra,
            vec![
                ("내장 브라우저 · 조작 가능".to_string(), StatusTone::Done),
                ("Slack 채널".to_string(), StatusTone::Done),
            ]
        );
        let dark = ThemePalette::for_mode(ThemeMode::Dark);
        let light = ThemePalette::for_mode(ThemeMode::Light);
        assert!(render_bot_enabled_tools_tray(&extra, dark).is_some());
        assert!(render_bot_enabled_tools_tray(&extra, light).is_some());
        assert!(render_bot_enabled_tools_tray(&[], dark).is_none());
    }

    #[test]
    fn format_bot_subagent_badge_and_tool_events_render_clearly_in_dark_and_light() {
        let auto_cfg = BotSubagentConfig::default();
        assert_eq!(
            format_bot_subagent_badge(&auto_cfg),
            Some(("서브 에이전트 · 자동".to_string(), StatusTone::Running))
        );

        let manual_cfg = BotSubagentConfig {
            mode: "manual".to_string(),
            max_concurrency: 3,
            failover_on_limit: true,
            sub_agents: vec![
                BotSubagentSpec {
                    harness: "codex".to_string(),
                    model: Some("gpt-5.4".to_string()),
                    effort: Some("high".to_string()),
                    account_id: None,
                    role: Some("코드 검증".to_string()),
                },
                BotSubagentSpec {
                    harness: "gemini".to_string(),
                    ..Default::default()
                },
            ],
        };
        assert_eq!(
            format_bot_subagent_badge(&manual_cfg),
            Some(("서브 2개 · 한도 자동 전환".to_string(), StatusTone::Done))
        );

        let off_no_failover = BotSubagentConfig {
            mode: "off".to_string(),
            max_concurrency: 1,
            failover_on_limit: false,
            sub_agents: Vec::new(),
        };
        assert_eq!(format_bot_subagent_badge(&off_no_failover), None);

        let off_with_failover = BotSubagentConfig {
            mode: "off".to_string(),
            max_concurrency: 1,
            failover_on_limit: true,
            sub_agents: Vec::new(),
        };
        assert_eq!(format_bot_subagent_badge(&off_with_failover), None);

        let mut slot = BotSubagentSpec {
            harness: "claude".to_string(),
            model: Some("sonnet".to_string()),
            effort: Some("high".to_string()),
            account_id: Some("acct-claude-1".to_string()),
            role: Some("검증".to_string()),
        };
        switch_subagent_slot_harness(&mut slot, "codex".to_string(), Some("gpt-5.4".to_string()));
        assert_eq!(slot.harness, "codex");
        assert_eq!(slot.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(slot.effort, None);
        assert_eq!(slot.account_id, None);

        let done_payload: BotChatToolEventPayload = serde_json::from_str(
            r#"{"kind":"subagent","name":"코드 구현","detail":"codex · gpt-5.4","status":"done","summary":"0단계"}"#,
        )
        .expect("done payload");
        let handed_back_payload: BotChatToolEventPayload = serde_json::from_str(
            r#"{"tool":"subagent","status":"handed_back","summary":"{\"provider\":\"claude\",\"model\":\"opus\",\"role\":\"승인 검토\",\"summary\":\"결제 승인 확인 필요\"}"}"#,
        )
        .expect("handed_back payload");
        let err_payload: BotChatToolEventPayload = serde_json::from_str(
            r#"{"kind":"subagent","detail":"gemini · gemini-2.5-pro","status":"error","summary":""}"#,
        )
        .expect("error payload");

        let registry = sample_bots_test_registry();
        let sub_items = collect_subagent_activity_items(
            &registry,
            &[
                done_payload.clone(),
                handed_back_payload.clone(),
                err_payload.clone(),
            ],
        );
        assert_eq!(sub_items.len(), 3);
        assert_eq!(sub_items[0].provider.as_deref(), Some("codex"));
        assert_eq!(sub_items[0].model.as_deref(), Some("gpt-5.4"));
        assert_eq!(sub_items[0].role.as_deref(), Some("코드 구현"));
        assert_eq!(sub_items[0].status, "done");
        assert_eq!(sub_items[0].summary, "직접 응답");

        assert_eq!(sub_items[1].provider.as_deref(), Some("claude"));
        assert_eq!(sub_items[1].model.as_deref(), Some("opus"));
        assert_eq!(sub_items[1].role.as_deref(), Some("승인 검토"));
        assert_eq!(sub_items[1].status, "handed_back");
        assert_eq!(sub_items[1].summary, "결제 승인 확인 필요");

        assert_eq!(sub_items[2].provider.as_deref(), Some("gemini"));
        assert_eq!(sub_items[2].model.as_deref(), Some("gemini-2.5-pro"));
        assert_eq!(sub_items[2].status, "error");
        assert_eq!(sub_items[2].summary, "직접 응답");

        let direct_room_val = serde_json::json!({
            "kind": "subagent",
            "provider": "codex",
            "model": "gpt-5.4",
            "status": "done",
            "summary": "직접 응답"
        });
        let room_item =
            parse_subagent_tool_event_value(&registry, &direct_room_val).expect("room subagent");
        assert!(!room_item.is_failover);
        assert_eq!(room_item.provider.as_deref(), Some("codex"));
        assert_eq!(room_item.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(room_item.summary, "직접 응답");

        let failover_val = serde_json::json!({
            "kind": "failover",
            "provider": "codex",
            "model": "gpt-5.4",
            "status": "done",
            "summary": "한도 도달로 전환됨"
        });
        let failover_item =
            parse_subagent_tool_event_value(&registry, &failover_val).expect("failover event");
        assert!(failover_item.is_failover);
        assert_eq!(failover_item.summary, "한도 도달로 전환됨");

        assert!(
            collect_bot_activity_pill_items(
                &registry,
                &[done_payload, handed_back_payload, err_payload],
            )
            .is_empty()
        );

        let dark = ThemePalette::for_mode(ThemeMode::Dark);
        let light = ThemePalette::for_mode(ThemeMode::Light);
        assert!(render_bot_subagent_event_strip(&registry, &sub_items, dark).is_some());
        assert!(render_bot_subagent_event_strip(&registry, &sub_items, light).is_some());
        assert!(render_bot_subagent_event_strip(&registry, &[], dark).is_none());
    }

    #[test]
    fn subagent_auto_mode_prunes_and_excludes_agy_while_manual_preserves_it() {
        let registry = sample_bots_test_registry();
        let manual_with_agy = BotSubagentConfig {
            mode: "manual".to_string(),
            max_concurrency: 2,
            failover_on_limit: true,
            sub_agents: vec![
                BotSubagentSpec {
                    harness: "agy".to_string(),
                    model: Some("gemini-3-pro".to_string()),
                    ..Default::default()
                },
                BotSubagentSpec {
                    harness: "codex".to_string(),
                    model: Some("gpt-5.4".to_string()),
                    ..Default::default()
                },
                BotSubagentSpec {
                    harness: " AntiGravity ".to_string(),
                    ..Default::default()
                },
            ],
        };
        let preserved = normalize_subagent_config_for_mode(&registry, &manual_with_agy);
        assert_eq!(preserved.mode, "manual");
        assert_eq!(preserved.sub_agents.len(), 3);

        let mut switched_to_auto = preserved;
        switched_to_auto.mode = "auto".to_string();
        let pruned = normalize_subagent_config_for_mode(&registry, &switched_to_auto);
        assert_eq!(pruned.mode, "auto");
        assert_eq!(pruned.sub_agents.len(), 1);
        assert_eq!(pruned.sub_agents[0].harness, "codex");

        let catalog: Vec<PickerProvider> = registry
            .descriptors()
            .iter()
            .map(|desc| PickerProvider {
                id: desc.id.clone(),
                display_name: desc.display_name.clone(),
                supports_effort: desc.capabilities.reasoning_effort,
                discovery_status: None,
                discovery_error: None,
                models: Vec::new(),
            })
            .collect();
        let auto_providers = filter_subagent_providers_for_mode(&registry, &catalog, "auto");
        assert!(auto_providers.iter().all(|p| p.id != "agy"));
        assert!(auto_providers.iter().any(|p| p.id == "codex"));
        let manual_providers = filter_subagent_providers_for_mode(&registry, &catalog, "manual");
        assert!(manual_providers.iter().any(|p| p.id == "agy"));

        let empty_registry = ProviderRegistry::default();
        let empty_auto = filter_subagent_providers_for_mode(&empty_registry, &catalog, "auto");
        assert!(empty_auto.is_empty());

        let raw_before_reset = BotSubagentConfig {
            mode: "auto".to_string(),
            max_concurrency: 2,
            failover_on_limit: true,
            sub_agents: vec![
                BotSubagentSpec {
                    harness: "claude".to_string(),
                    ..Default::default()
                },
                BotSubagentSpec {
                    harness: "codex".to_string(),
                    ..Default::default()
                },
                BotSubagentSpec {
                    harness: "agy".to_string(),
                    ..Default::default()
                },
            ],
        };
        let mut raw_configs: HashMap<String, BotSubagentConfig> = HashMap::new();
        raw_configs.insert("bot-1".to_string(), raw_before_reset.normalized());
        let preserved_across_reset: HashMap<String, BotSubagentConfig> = raw_configs
            .iter()
            .map(|(id, raw)| (id.clone(), raw.normalized()))
            .collect();
        let restored_after_snapshot: HashMap<String, BotSubagentConfig> = raw_configs
            .iter()
            .map(|(id, raw)| {
                (
                    id.clone(),
                    normalize_subagent_config_for_mode(&registry, raw),
                )
            })
            .collect();
        assert_eq!(preserved_across_reset["bot-1"].sub_agents.len(), 3);
        let restored_harnesses: Vec<&str> = restored_after_snapshot["bot-1"]
            .sub_agents
            .iter()
            .map(|s| s.harness.as_str())
            .collect();
        assert_eq!(restored_harnesses, vec!["claude", "codex"]);
    }

    #[test]
    fn subagent_inspector_agy_strips_effort_and_matches_alias_models() {
        let agy_desc = desk_protocol::ProviderDescriptorDto {
            id: "agy".to_string(),
            display_name: "Antigravity".to_string(),
            aliases: vec!["antigravity".to_string()],
            enabled: true,
            setup_label: "Antigravity (agy)".to_string(),
            setup_subtitle: String::new(),
            login_command: None,
            login_deferred_to_session: true,
            manual_refresh_only: true,
            model_refresh: desk_protocol::ModelRefreshDto::Manual,
            capabilities: desk_protocol::ProviderCapabilitiesDto {
                reasoning_effort: false,
                routing_tools: true,
                auto_fallback: false,
                af_coding_delegation: false,
                read_only: false,
            },
            cli_sync_supported: false,
            cli_sync_path: None,
            config_root: None,
        };
        let claude_desc = desk_protocol::ProviderDescriptorDto {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            aliases: vec!["claude-code".to_string()],
            enabled: true,
            setup_label: "Claude Code".to_string(),
            setup_subtitle: String::new(),
            login_command: None,
            login_deferred_to_session: false,
            manual_refresh_only: false,
            model_refresh: desk_protocol::ModelRefreshDto::Background,
            capabilities: desk_protocol::ProviderCapabilitiesDto {
                reasoning_effort: true,
                routing_tools: true,
                auto_fallback: true,
                af_coding_delegation: true,
                read_only: true,
            },
            cli_sync_supported: false,
            cli_sync_path: None,
            config_root: None,
        };
        let registry = ProviderRegistry::new(vec![claude_desc, agy_desc]);
        let raw_cfg = BotSubagentConfig {
            mode: "manual".to_string(),
            max_concurrency: 2,
            failover_on_limit: true,
            sub_agents: vec![
                BotSubagentSpec {
                    harness: "antigravity".to_string(),
                    model: Some("gemini-4-neon-high".to_string()),
                    effort: Some("high".to_string()),
                    ..Default::default()
                },
                BotSubagentSpec {
                    harness: "claude".to_string(),
                    model: Some("claude-opus-4-6".to_string()),
                    effort: Some("high".to_string()),
                    ..Default::default()
                },
            ],
        };
        let normalized = normalize_subagent_config_for_mode(&registry, &raw_cfg);
        assert_eq!(normalized.sub_agents[0].effort, None);
        assert_eq!(normalized.sub_agents[1].effort.as_deref(), Some("high"));

        let pending_providers = vec![PickerProvider {
            id: "agy".to_string(),
            display_name: "Antigravity".to_string(),
            supports_effort: false,
            discovery_status: Some("pending".to_string()),
            discovery_error: None,
            models: Vec::new(),
        }];
        assert_eq!(
            pending_subagent_model_refresh_provider_id(
                &registry,
                &pending_providers,
                "antigravity"
            )
            .as_deref(),
            Some("agy")
        );
        assert_eq!(
            subagent_models_status_notice(pending_providers.first(), true).as_deref(),
            Some("모델 목록을 불러오는 중...")
        );

        let live_providers = vec![PickerProvider {
            id: "agy".to_string(),
            display_name: "Antigravity".to_string(),
            supports_effort: false,
            discovery_status: Some("live".to_string()),
            discovery_error: None,
            models: vec![crate::model_picker::PickerModelOption {
                id: "gemini-4-neon-high".to_string(),
                label: "Gemini 4 Neon (High)".to_string(),
                resolved_id: None,
                description: None,
                efforts: Vec::new(),
                default_effort: None,
                is_default: true,
            }],
        }];
        let matched = find_subagent_provider(&registry, &live_providers, "antigravity")
            .expect("alias matches agy");
        assert_eq!(matched.models.len(), 1);
        assert_eq!(matched.models[0].id, "gemini-4-neon-high");
        assert_eq!(
            pending_subagent_model_refresh_provider_id(&registry, &live_providers, "agy"),
            None
        );
        assert_eq!(subagent_models_status_notice(Some(matched), false), None);
        assert!(
            subagent_effort_choices_for_slot(
                &registry,
                Some(matched),
                "antigravity",
                Some("gemini-4-neon-high"),
            )
            .is_empty()
        );

        let mut refreshing = HashSet::new();
        let mut auto_refreshed = HashSet::new();
        assert_eq!(
            begin_subagent_model_refresh(
                &registry,
                &mut refreshing,
                &mut auto_refreshed,
                "antigravity",
                true,
            )
            .as_deref(),
            Some("agy")
        );
        assert_eq!(
            begin_subagent_model_refresh(
                &registry,
                &mut refreshing,
                &mut auto_refreshed,
                "agy",
                true,
            ),
            None
        );
        assert!(retain_pending_subagent_refresh_providers(
            &registry,
            &live_providers,
            &mut refreshing,
        ));
        assert!(refreshing.is_empty());

        refreshing.insert("agy".to_string());
        assert!(retain_pending_subagent_refresh_providers(
            &registry,
            &[],
            &mut refreshing,
        ));
        assert!(refreshing.is_empty());
    }

    #[test]
    fn unbound_bot_channel_binding_defaults_to_owner_only_chat_and_preserves_existing() {
        assert!(resolved_binding_owner_only_chat(None));

        let existing_owner_only = BotChannelBinding {
            bot_id: "bot-1".to_string(),
            connector_id: "slack-primary".to_string(),
            kind: Some(desk_protocol::ExternalConnectorKind::Slack),
            label: Some("Slack".to_string()),
            mode: BotChannelBindingMode::ReadOnly,
            owner_only_chat: true,
            allowlist: desk_protocol::ChannelAllowlistRule::default(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert!(resolved_binding_owner_only_chat(Some(&existing_owner_only)));

        let mut existing_shared = existing_owner_only;
        existing_shared.owner_only_chat = false;
        assert!(!resolved_binding_owner_only_chat(Some(&existing_shared)));
    }

    #[test]
    fn summarize_bot_activity_pill_items_reproduces_screenshot_and_aggregates_repeated_tools() {
        let registry = sample_bots_test_registry();
        let raw_events = vec![
            serde_json::json!({"kind": "tool", "name": "Glob", "detail": ""}),
            serde_json::json!({"kind": "tool", "name": "Grep", "detail": ""}),
            serde_json::json!({"kind": "tool", "name": "Read", "detail": ""}),
            serde_json::json!({"kind": "tool", "name": "WebFetch", "detail": ""}),
            serde_json::json!({"kind": "tool", "name": "WebSearch", "detail": ""}),
            serde_json::json!({"kind": "tool", "name": "Grep", "detail": "/Users/dev/Developer/Aiproject/agentflow-desk/experiments/desk-gpui"}),
            serde_json::json!({"kind": "tool", "name": "Grep", "detail": "/Users/dev/Developer/Aiproject/agentflow-desk/server-rs/crates"}),
            serde_json::json!({"kind": "tool", "name": "Read", "detail": "/Users/dev/Developer/Aiproject/agentflow-desk/experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs"}),
            serde_json::json!({"kind": "tool", "name": "Grep", "detail": "/Users/dev/Developer/Aiproject/agentflow-desk/app/apps/web"}),
            serde_json::json!({"kind": "tool", "name": "Grep", "detail": "/Users/dev/Developer/Aiproject/agentflow-desk/mobile/android"}),
            serde_json::json!({"kind": "tool", "name": "Grep", "detail": "/Users/dev/Developer/Aiproject/agentflow-desk/mobile/ios"}),
            serde_json::json!({"kind": "tool", "name": "Grep", "detail": "/Users/dev/Developer/Aiproject/agentflow-desk/docs/adr"}),
            serde_json::json!({"kind": "tool", "name": "Grep", "detail": "/Users/dev/Developer/Aiproject/agentflow-desk/design/SPEC"}),
            serde_json::json!({"kind": "tool", "name": "Read", "detail": "/Users/dev/Developer/Aiproject/agentflow-desk/server-rs/crates/af-desk-server/src/room_runner.rs"}),
        ];
        let payloads: Vec<BotChatToolEventPayload> = raw_events
            .into_iter()
            .map(|val| serde_json::from_value(val).expect("tool payload"))
            .collect();
        let items = collect_bot_activity_pill_items(&registry, &payloads);
        let summarized = summarize_bot_activity_pill_items(&items);
        let labels: Vec<String> = summarized
            .iter()
            .map(format_summarized_activity_pill_label)
            .collect();

        assert_eq!(
            labels,
            vec![
                "도구 · Glob",
                "도구 · WebFetch",
                "도구 · WebSearch",
                "도구 · Grep ×7",
                "도구 · Read ×2",
            ]
        );
        for label in &labels {
            assert!(!label.contains("/Users/dev"), "leaked home prefix: {label}");
            assert!(
                !label.contains("Aiprojec"),
                "leaked truncated project prefix: {label}"
            );
        }

        let dark = ThemePalette::for_mode(ThemeMode::Dark);
        let light = ThemePalette::for_mode(ThemeMode::Light);
        assert!(render_bot_activity_pill_strip(&items, dark).is_some());
        assert!(render_bot_activity_pill_strip(&items, light).is_some());
    }

    #[test]
    fn format_activity_pill_detail_strips_project_path_prefix_and_preserves_meaningful_tail() {
        let single_cases = [
            (
                (
                    "tool",
                    "Read",
                    Some(
                        "/Users/dev/Developer/Aiproject/agentflow-desk/experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs",
                    ),
                ),
                "도구 · Read · bots_pane.rs",
            ),
            (
                (
                    "tool",
                    "Grep",
                    Some("/Users/dev/Developer/Aiproject/agentflow-desk"),
                ),
                "도구 · Grep · agentflow-desk",
            ),
            (
                (
                    "tool",
                    "Grep",
                    Some("/Users/dev/Developer/Aiproject/agentflow-desk/"),
                ),
                "도구 · Grep · agentflow-desk",
            ),
            (
                ("tool", "Read", Some("~/Developer/Aiproject/read_bots.rs")),
                "도구 · Read · read_bots.rs",
            ),
            (
                (
                    "tool",
                    "Read",
                    Some("experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs"),
                ),
                "도구 · Read · bots_pane.rs",
            ),
            (
                ("tool", "Glob", Some("docs/*.md")),
                "도구 · Glob · docs/*.md",
            ),
            (
                ("tool", "Read", Some("C:\\Users\\dev\\repo\\read_bots.rs")),
                "도구 · Read · read_bots.rs",
            ),
            (
                (
                    "tool",
                    "Bash",
                    Some("rg TODO /Users/dev/Developer/Aiproject/agentflow-desk/src/bots_pane.rs"),
                ),
                "도구 · Bash · rg TODO bots_pane.rs",
            ),
            (
                ("tool", "WebFetch", Some("https://github.com/org/repo")),
                "도구 · WebFetch · https://github.com/org/repo",
            ),
            (
                (
                    "tool",
                    "Read",
                    Some("/Users/dev/Developer/Aiproject/문서/설계_문서.md"),
                ),
                "도구 · Read · 설계_문서.md",
            ),
            (("tool", "Read", Some("/")), "도구 · Read"),
            (("tool", "Read", Some("~/")), "도구 · Read"),
            (("tool", "Read", Some("C:\\")), "도구 · Read"),
            (("tool", "Grep", Some("grep")), "도구 · Grep"),
        ];

        for (item, expected) in single_cases {
            let summarized = summarize_bot_activity_pill_items(&[item]);
            assert_eq!(summarized.len(), 1);
            let label = format_summarized_activity_pill_label(&summarized[0]);
            assert_eq!(label, expected);
            assert!(!label.contains("/Users/dev"));
            assert!(!label.contains("Aiprojec"));
        }
    }

    #[test]
    fn summarize_bot_activity_pill_items_handles_empty_mixed_and_preserves_bot_calls() {
        let registry = sample_bots_test_registry();
        let dark = ThemePalette::for_mode(ThemeMode::Dark);
        assert!(summarize_bot_activity_pill_items(&[]).is_empty());
        assert!(render_bot_activity_pill_strip(&[], dark).is_none());
        assert!(render_bot_activity_pill_strip(&[("tool", "   ", None)], dark).is_none());

        let mixed = [
            ("tool", "grep", Some("/Users/dev/Developer/Aiproject/a.rs")),
            ("tool", "Grep", Some("/Users/dev/Developer/Aiproject/b.rs")),
            ("tool", "review", Some("diff")),
            ("skill", "review", Some("활성 스킬")),
            ("bot", "@딥드릴", Some("협업 분석")),
            ("bot", "딥드릴", Some("추가 검증")),
        ];
        let labels: Vec<String> = summarize_bot_activity_pill_items(&mixed)
            .iter()
            .map(format_summarized_activity_pill_label)
            .collect();
        assert_eq!(
            labels,
            vec![
                "도구 · grep ×2",
                "도구 · review · diff",
                "스킬 · review · 활성 스킬",
                "협업 · @딥드릴 ×2",
            ]
        );

        let bot_call: BotChatToolEventPayload = serde_json::from_str(
            r#"{"tool":"call_bot","status":"done","summary":"{\"kind\":\"outgoing\",\"mode\":\"ask\",\"peerBotName\":\"리서처\",\"promptPreview\":\"시장 조사\"}"}"#,
        )
        .expect("bot call payload");
        let bare_read: BotChatToolEventPayload =
            serde_json::from_str(r#"{"kind":"tool","name":"Read","detail":""}"#)
                .expect("bare read payload");
        let single_read: BotChatToolEventPayload = serde_json::from_str(
            r#"{"kind":"tool","name":"Read","detail":"/Users/dev/Developer/Aiproject/agentflow-desk/README.md"}"#,
        )
        .expect("single read payload");

        let payloads = [bot_call, bare_read, single_read];
        let parsed_bot_calls = parse_bot_call_events(&payloads);
        assert_eq!(parsed_bot_calls.len(), 1);
        let pill_items = collect_bot_activity_pill_items(&registry, &payloads);
        let summarized_labels: Vec<String> = summarize_bot_activity_pill_items(&pill_items)
            .iter()
            .map(format_summarized_activity_pill_label)
            .collect();
        assert_eq!(summarized_labels, vec!["도구 · Read · README.md"]);
    }

    #[test]
    fn computer_control_banner_transitions_between_idle_bot_and_user_states() {
        let idle = ActiveComputerSessionDto {
            bot_id: "bot-1".to_string(),
            takeover_state: "idle".to_string(),
            arbiter_owner: "none".to_string(),
            active_app: None,
            last_action_summary: None,
            updated_at: "2026-12-02T12:00:00Z".to_string(),
        };
        assert!(build_computer_control_banner(&idle).is_none());

        let bot_active = ActiveComputerSessionDto {
            bot_id: "bot-1".to_string(),
            takeover_state: "bot_active".to_string(),
            arbiter_owner: "bot".to_string(),
            active_app: Some("Safari".to_string()),
            last_action_summary: Some("검색 결과에서 표를 읽고 있습니다.".to_string()),
            updated_at: "2026-12-02T12:01:00Z".to_string(),
        };
        let bot_vm = build_computer_control_banner(&bot_active).expect("bot active banner");
        assert_eq!(bot_vm.status_label, "컴퓨터 제어 중");
        assert_eq!(bot_vm.status_tone, StatusTone::Running);
        assert_eq!(bot_vm.toggle_label, "직접 제어");
        assert_eq!(bot_vm.toggle_mode, "user_takeover");
        assert_eq!(
            bot_vm.detail_line,
            "Safari · 검색 결과에서 표를 읽고 있습니다."
        );

        let user_takeover = ActiveComputerSessionDto {
            bot_id: "bot-1".to_string(),
            takeover_state: "user_takeover".to_string(),
            arbiter_owner: "user".to_string(),
            active_app: Some("Notes".to_string()),
            last_action_summary: None,
            updated_at: "2026-12-02T12:02:00Z".to_string(),
        };
        let user_vm = build_computer_control_banner(&user_takeover).expect("user takeover banner");
        assert_eq!(user_vm.status_label, "직접 제어 중");
        assert_eq!(user_vm.status_tone, StatusTone::Needs);
        assert_eq!(user_vm.toggle_label, "봇에게 돌려주기");
        assert_eq!(user_vm.toggle_mode, "release_to_bot");
        assert_eq!(user_vm.detail_line, "실행 앱: Notes");

        let estopped = ActiveComputerSessionDto {
            bot_id: "bot-1".to_string(),
            takeover_state: "estopped".to_string(),
            arbiter_owner: "none".to_string(),
            active_app: None,
            last_action_summary: Some("긴급 정지".to_string()),
            updated_at: "2026-12-02T12:03:00Z".to_string(),
        };
        assert!(build_computer_control_banner(&estopped).is_none());
    }

    #[test]
    fn room_handoff_chip_token_budget_placeholder_and_humanized_shell_pills() {
        let chip = format_room_handoff_chip_label(
            "기획 봇",
            "코딩 봇",
            Some("API 스키마 변경안과 테스트 계획을 검토해 주세요"),
            Some(2),
            6,
        );
        assert!(chip.starts_with("기획 봇 → 코딩 봇 · "));
        assert!(chip.ends_with(" · 단계 2/6"));

        assert_eq!(
            format_room_token_budget_pill(Some(14_200), Some(40_000)),
            Some(("토큰 14.2K / 40.0K".to_string(), StatusTone::Idle))
        );
        assert_eq!(
            format_room_token_budget_pill(Some(34_000), Some(40_000)),
            Some(("토큰 34.0K / 40.0K".to_string(), StatusTone::Needs))
        );
        assert_eq!(
            format_room_token_budget_pill(Some(42_000), Some(40_000)),
            Some(("토큰 42.0K / 40.0K".to_string(), StatusTone::Failed))
        );
        assert_eq!(format_room_token_budget_pill(None, None), None);

        let awaiting_room = RoomSummary {
            room_id: "room-ask".to_string(),
            name: "시장 조사".to_string(),
            mode: "pipeline".to_string(),
            state: "AWAITING_OWNER".to_string(),
            ..Default::default()
        };
        assert_eq!(
            room_composer_placeholder(true, HostMode::Normal, false, &awaiting_room),
            "확인이 필요한 질문에 답변하세요…"
        );

        let halted_budget = RoomSummary {
            state: "HALTED_BUDGET".to_string(),
            ..awaiting_room
        };
        assert!(
            room_composer_placeholder(true, HostMode::Normal, false, &halted_budget)
                .contains("다시 이어서 실행")
        );

        assert_eq!(
            humanize_shell_command_pill("/bin/zsh -lc 'rg -n RoomOwnerCard crates/'").as_deref(),
            Some("코드 검색")
        );
        assert_eq!(
            humanize_shell_command_pill("/bin/bash -lc 'git status --short'").as_deref(),
            Some("Git 상태 확인")
        );
        assert_eq!(
            humanize_shell_command_pill("/bin/zsh -lc 'cargo test -p desk-protocol'").as_deref(),
            Some("테스트 실행")
        );
        let shell_items = [
            (
                "tool",
                "Bash",
                Some("/bin/zsh -lc 'rg -n RoomOwnerCard crates/'"),
            ),
            ("tool", "Bash", Some("/bin/bash -lc 'git status --short'")),
            ("tool", "/bin/zsh -lc 'cargo test -p desk-protocol'", None),
            ("tool", "github_read_repo_activity", None),
            (
                "tool",
                "web_fetch_readonly",
                Some("https://example.com/report"),
            ),
        ];
        let labels: Vec<String> = shell_items
            .iter()
            .filter_map(|(k, n, d)| format_activity_pill_label(k, n, *d))
            .collect();
        for label in &labels {
            assert!(!label.contains("/bin/zsh"), "raw shell leaked: {label}");
            assert!(!label.contains("/bin/bash"), "raw shell leaked: {label}");
        }
        assert!(labels.iter().any(|l| l.contains("GitHub 활동 조회")));
        assert!(labels.iter().any(|l| l.contains("웹 문서 조회")));
        assert!(labels.iter().any(|l| l.contains("테스트 실행")));
    }

    #[test]
    fn dual_lru_enforces_five_by_200_count_cap_and_32_mib_byte_cap_preserving_active() {
        let mut lru = TranscriptLruCache::default();
        let mut bot_msgs: HashMap<String, Vec<BotChatMessageView>> = HashMap::new();
        let mut room_details: HashMap<String, RoomDetail> = HashMap::new();
        let mut bot_paging: HashMap<String, TranscriptPagingState> = HashMap::new();
        let mut room_paging: HashMap<String, TranscriptPagingState> = HashMap::new();

        for idx in 0..8 {
            let bot_id = format!("bot-{idx}");
            let mut rows = Vec::with_capacity(260);
            for m in 0..260 {
                rows.push(BotChatMessageView {
                    message_id: format!("{bot_id}-m-{m}"),
                    role: "assistant".to_string(),
                    content: format!("메시지 본문 {m}"),
                    page_seq: Some(m.to_string()),
                    ..Default::default()
                });
            }
            bot_msgs.insert(bot_id.clone(), rows);
            lru.touch(TranscriptCacheKey::Bot(bot_id));
        }

        let mut blobs: HashMap<String, ToolOutputBlobViewState> = HashMap::new();
        let mut blobs_order: VecDeque<String> = VecDeque::new();
        let active = TranscriptCacheKey::Bot("bot-7".to_string());
        let evicted = {
            let mut stores = TranscriptCacheStores {
                messages_by_bot: &mut bot_msgs,
                room_details: &mut room_details,
                bot_paging: &mut bot_paging,
                room_paging: &mut room_paging,
                tool_output_blobs: &mut blobs,
                tool_output_blobs_order: &mut blobs_order,
            };
            lru.enforce_caps(Some(&active), &mut stores)
        };
        assert_eq!(
            evicted,
            vec![
                TranscriptCacheKey::Bot("bot-0".to_string()),
                TranscriptCacheKey::Bot("bot-1".to_string()),
            ]
        );
        assert!(!bot_msgs.contains_key("bot-0"));
        assert!(!bot_msgs.contains_key("bot-1"));
        assert_eq!(bot_msgs["bot-7"].len(), 260);
        for kept in 2..=6 {
            let key = format!("bot-{kept}");
            assert_eq!(
                bot_msgs[&key].len(),
                MAX_INACTIVE_MESSAGES_PER_TRANSCRIPT,
                "inactive bot {key} must be trimmed to 200 messages"
            );
            assert_eq!(
                bot_msgs[&key].first().map(|m| m.message_id.as_str()),
                Some(format!("{key}-m-60").as_str())
            );
        }
        let (inactive_count, inactive_bytes) =
            lru.inactive_usage(Some(&active), &bot_msgs, &room_details, &blobs);
        assert_eq!(inactive_count, MAX_INACTIVE_TRANSCRIPTS);
        assert!(inactive_bytes <= MAX_INACTIVE_TRANSCRIPT_BYTES);

        let mut byte_lru = TranscriptLruCache::default();
        let mut byte_bots: HashMap<String, Vec<BotChatMessageView>> = HashMap::new();
        let mut byte_rooms: HashMap<String, RoomDetail> = HashMap::new();
        let mut byte_bot_paging: HashMap<String, TranscriptPagingState> = HashMap::new();
        let mut byte_room_paging: HashMap<String, TranscriptPagingState> = HashMap::new();
        let mut byte_blobs: HashMap<String, ToolOutputBlobViewState> = HashMap::new();
        let mut byte_blobs_order: VecDeque<String> = VecDeque::new();
        let eleven_mib_payload = "x".repeat(11 * 1024 * 1024);
        for idx in 0..4 {
            let room_id = format!("room-{idx}");
            byte_rooms.insert(
                room_id.clone(),
                RoomDetail {
                    room: RoomSummary {
                        room_id: room_id.clone(),
                        name: format!("방 {idx}"),
                        mode: "pipeline".to_string(),
                        state: "IDLE".to_string(),
                        ..Default::default()
                    },
                    messages: vec![RoomMessage {
                        message_id: format!("rm-{idx}"),
                        room_id: room_id.clone(),
                        sender_bot_id: Some("bot-a".to_string()),
                        sender_role: "assistant".to_string(),
                        content: eleven_mib_payload.clone(),
                        turn_seq: Some(idx as i64 + 1),
                        seq_order: Some(idx as i64 + 1),
                        tool_output_blob_id: Some(format!("blob-room-{idx}")),
                        truncated: true,
                        created_at: None,
                        ..Default::default()
                    }],
                },
            );
            byte_blobs.insert(
                format!("blob-room-{idx}"),
                ToolOutputBlobViewState::Loaded {
                    content: "b".repeat(256 * 1024),
                    byte_len: 262_144,
                    truncated: false,
                    expanded: false,
                },
            );
            byte_blobs_order.push_back(format!("blob-room-{idx}"));
            byte_lru.touch(TranscriptCacheKey::Room(room_id));
        }
        let active_room = TranscriptCacheKey::Room("room-3".to_string());
        let byte_evicted = {
            let mut stores = TranscriptCacheStores {
                messages_by_bot: &mut byte_bots,
                room_details: &mut byte_rooms,
                bot_paging: &mut byte_bot_paging,
                room_paging: &mut byte_room_paging,
                tool_output_blobs: &mut byte_blobs,
                tool_output_blobs_order: &mut byte_blobs_order,
            };
            byte_lru.enforce_caps(Some(&active_room), &mut stores)
        };
        assert_eq!(
            byte_evicted,
            vec![TranscriptCacheKey::Room("room-0".to_string())]
        );
        assert!(!byte_rooms.contains_key("room-0"));
        assert!(!byte_blobs.contains_key("blob-room-0"));
        assert!(byte_rooms.contains_key("room-1"));
        assert!(byte_rooms.contains_key("room-2"));
        assert!(byte_rooms.contains_key("room-3"));
        let (_, remaining_inactive_bytes) =
            byte_lru.inactive_usage(Some(&active_room), &byte_bots, &byte_rooms, &byte_blobs);
        assert!(
            remaining_inactive_bytes <= MAX_INACTIVE_TRANSCRIPT_BYTES,
            "inactive bytes {remaining_inactive_bytes} exceeded 32 MiB cap"
        );

        let mut blob_cap_lru = TranscriptLruCache::default();
        let mut blob_cap_bots: HashMap<String, Vec<BotChatMessageView>> = HashMap::new();
        let mut blob_cap_rooms: HashMap<String, RoomDetail> = HashMap::new();
        let mut blob_cap_bot_paging: HashMap<String, TranscriptPagingState> = HashMap::new();
        let mut blob_cap_room_paging: HashMap<String, TranscriptPagingState> = HashMap::new();
        let mut blob_cap_store: HashMap<String, ToolOutputBlobViewState> = HashMap::new();
        let mut blob_cap_order: VecDeque<String> = VecDeque::new();
        let ten_mib = "z".repeat(10 * 1024 * 1024);
        let active_bot_msgs: Vec<BotChatMessageView> = (0..4)
            .map(|i| BotChatMessageView {
                message_id: format!("bm-{i}"),
                role: "assistant".to_string(),
                content: "요약".to_string(),
                tool_output_blob_id: Some(format!("big-blob-{i}")),
                truncated: true,
                ..Default::default()
            })
            .collect();
        blob_cap_bots.insert("bot-active".to_string(), active_bot_msgs);
        blob_cap_lru.touch(TranscriptCacheKey::Bot("bot-active".to_string()));
        for i in 0..4 {
            let id = format!("big-blob-{i}");
            blob_cap_store.insert(
                id.clone(),
                ToolOutputBlobViewState::Loaded {
                    content: ten_mib.clone(),
                    byte_len: ten_mib.len() as u64,
                    truncated: false,
                    expanded: true,
                },
            );
            blob_cap_order.push_back(id);
        }
        let active_bot_key = TranscriptCacheKey::Bot("bot-active".to_string());
        {
            let mut stores = TranscriptCacheStores {
                messages_by_bot: &mut blob_cap_bots,
                room_details: &mut blob_cap_rooms,
                bot_paging: &mut blob_cap_bot_paging,
                room_paging: &mut blob_cap_room_paging,
                tool_output_blobs: &mut blob_cap_store,
                tool_output_blobs_order: &mut blob_cap_order,
            };
            blob_cap_lru.enforce_caps(Some(&active_bot_key), &mut stores);
        }
        assert!(!blob_cap_store.contains_key("big-blob-0"));
        let (_, total_blob_bytes) = blob_cap_lru.inactive_usage(
            Some(&active_bot_key),
            &blob_cap_bots,
            &blob_cap_rooms,
            &blob_cap_store,
        );
        assert!(total_blob_bytes <= MAX_INACTIVE_TRANSCRIPT_BYTES);
    }

    #[test]
    fn merge_bot_view_messages_rejects_stale_content_revision_and_counts_prepends() {
        let existing = vec![
            BotChatMessageView {
                message_id: "m-20".to_string(),
                role: "assistant".to_string(),
                content: "최신 스트리밍 본문".to_string(),
                page_seq: Some("20".to_string()),
                content_revision: Some(5),
                ..Default::default()
            },
            BotChatMessageView {
                message_id: "m-21".to_string(),
                role: "user".to_string(),
                content: "후속 질문".to_string(),
                page_seq: Some("21".to_string()),
                content_revision: Some(1),
                ..Default::default()
            },
        ];

        let incoming_older_page = vec![
            BotChatMessageView {
                message_id: "m-18".to_string(),
                role: "user".to_string(),
                content: "이전 질문".to_string(),
                page_seq: Some("18".to_string()),
                content_revision: Some(1),
                ..Default::default()
            },
            BotChatMessageView {
                message_id: "m-19".to_string(),
                role: "assistant".to_string(),
                content: "이전 답변".to_string(),
                page_seq: Some("19".to_string()),
                content_revision: Some(2),
                ..Default::default()
            },
            BotChatMessageView {
                message_id: "m-20".to_string(),
                role: "assistant".to_string(),
                content: "오래된 GET 본문".to_string(),
                page_seq: Some("20".to_string()),
                content_revision: Some(3),
                ..Default::default()
            },
        ];

        let (merged, prepended) =
            merge_bot_view_messages_page(&existing, &incoming_older_page, true);
        assert_eq!(prepended, 2);
        let ids: Vec<&str> = merged.iter().map(|m| m.message_id.as_str()).collect();
        assert_eq!(ids, vec!["m-18", "m-19", "m-20", "m-21"]);
        assert_eq!(merged[2].content, "최신 스트리밍 본문");
        assert_eq!(merged[2].content_revision, Some(5));

        let streamed_draft = vec![BotChatMessageView {
            message_id: "m-stream".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "델타1델타2델타3델타4델타5델타6델타7델타8델타9델타10".to_string(),
            created_label: None,
            content_revision: None,
            phase: BotMessagePhase::Pass1,
            is_final: Some(false),
            local_stream_active: true,
            ..Default::default()
        }];
        let server_rev1 = vec![BotChatMessageView {
            message_id: "m-stream".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "서버 확정 최종 응답".to_string(),
            created_label: Some("14:30".to_string()),
            page_seq: Some("99".to_string()),
            content_revision: Some(1),
            phase: BotMessagePhase::Done,
            is_final: Some(true),
            tool_output_blob_id: Some("blob-99".to_string()),
            truncated: true,
            local_stream_active: false,
            ..Default::default()
        }];
        let (reconciled, _) = merge_bot_view_messages_page(&streamed_draft, &server_rev1, false);
        assert_eq!(reconciled[0].content, "서버 확정 최종 응답");
        assert_eq!(reconciled[0].content_revision, Some(1));
        assert_eq!(reconciled[0].page_seq.as_deref(), Some("99"));
        assert_eq!(
            reconciled[0].tool_output_blob_id.as_deref(),
            Some("blob-99")
        );
        assert!(reconciled[0].truncated);
        assert!(!reconciled[0].local_stream_active);

        let rev3_missing_meta = vec![BotChatMessageView {
            message_id: "m-meta".to_string(),
            role: "assistant".to_string(),
            content: "서버 최신 리비전 3 본문".to_string(),
            content_revision: Some(3),
            ..Default::default()
        }];
        let stale_rev1_with_meta = vec![BotChatMessageView {
            message_id: "m-meta".to_string(),
            role: "assistant".to_string(),
            content: "오래된 리비전 1 본문".to_string(),
            page_seq: Some("105".to_string()),
            content_revision: Some(1),
            tool_output_blob_id: Some("blob-105".to_string()),
            truncated: true,
            ..Default::default()
        }];
        let (meta_merged, _) =
            merge_bot_view_messages_page(&rev3_missing_meta, &stale_rev1_with_meta, false);
        assert_eq!(meta_merged[0].content, "서버 최신 리비전 3 본문");
        assert_eq!(meta_merged[0].page_seq.as_deref(), Some("105"));
        assert_eq!(
            meta_merged[0].tool_output_blob_id.as_deref(),
            Some("blob-105")
        );
        assert!(meta_merged[0].truncated);
    }

    #[test]
    fn humanized_transcript_errors_and_blob_card_gating_follow_adr0003() {
        for raw in [
            "http error 502: bad gateway",
            "http error 404: blob_not_found",
            "connection refused: tcp connect timeout",
        ] {
            let blob_msg = humanize_tool_blob_error(raw);
            let page_msg = humanize_history_page_error(raw);
            for msg in [&blob_msg, &page_msg] {
                assert!(
                    !msg.to_ascii_lowercase().contains("http error"),
                    "leaked raw error: {msg}"
                );
                assert!(!msg.contains("502"), "leaked status code: {msg}");
                assert!(!msg.contains("404"), "leaked status code: {msg}");
                assert!(!msg.contains("blob_not_found"), "leaked code: {msg}");
            }
        }
        assert_eq!(
            extract_tool_output_blob_ref(Some("blob-1"), false, &[]),
            None
        );
        assert_eq!(
            extract_tool_output_blob_ref(Some("blob-1"), true, &[]),
            Some(("blob-1".to_string(), String::new()))
        );
    }

    #[test]
    fn prepend_anchor_offset_preserves_pixel_offset_and_utf8_tool_output_truncation() {
        let before = gpui::ListOffset {
            item_ix: 12,
            offset_in_item: px(18.5),
        };
        let shifted = compute_prepend_anchor_offset(before, 1, 1, 40);
        assert_eq!(shifted.item_ix, 52);
        assert!((f32::from(shifted.offset_in_item) - 18.5).abs() <= 0.001);

        let last_page_shifted = compute_prepend_anchor_offset(before, 1, 0, 40);
        assert_eq!(last_page_shifted.item_ix, 51);
        assert!((f32::from(last_page_shifted.offset_in_item) - 18.5).abs() <= 0.001);

        let on_load_older_row = gpui::ListOffset {
            item_ix: 0,
            offset_in_item: px(4.0),
        };
        let pinned_first_msg = compute_prepend_anchor_offset(on_load_older_row, 1, 1, 40);
        assert_eq!(pinned_first_msg.item_ix, 41);
        assert!(f32::from(pinned_first_msg.offset_in_item).abs() <= 0.001);

        let korean = "가".repeat(6000);
        assert!(korean.len() > TOOL_OUTPUT_PREVIEW_MAX_BYTES);
        let (preview, was_truncated) =
            truncate_tool_output_preview(&korean, TOOL_OUTPUT_PREVIEW_MAX_BYTES);
        assert!(was_truncated);
        assert!(preview.len() <= TOOL_OUTPUT_PREVIEW_MAX_BYTES);
        assert!(preview.chars().all(|c| c == '가'));

        let short = "정상 짧은 출력";
        let (short_preview, short_truncated) =
            truncate_tool_output_preview(short, TOOL_OUTPUT_PREVIEW_MAX_BYTES);
        assert!(!short_truncated);
        assert_eq!(short_preview, short);
    }

    #[test]
    fn room_send_mode_is_scoped_per_room_auto_resets_on_submit_and_prunes_removed_rooms() {
        let mut modes: HashMap<String, RoomSendModeArm> = HashMap::new();
        let room_a_turn5 = RoomSummary {
            room_id: "room-a".to_string(),
            state: "TURN_ACTIVE".to_string(),
            turn_seq: 5,
            active_chain_id: Some("chain-5".to_string()),
            ..Default::default()
        };
        let room_a_turn6 = RoomSummary {
            turn_seq: 6,
            active_chain_id: Some("chain-6".to_string()),
            ..room_a_turn5.clone()
        };
        let room_b_turn2 = RoomSummary {
            room_id: "room-b".to_string(),
            state: "TURN_ACTIVE".to_string(),
            turn_seq: 2,
            active_chain_id: Some("chain-b2".to_string()),
            ..Default::default()
        };

        assert_eq!(
            room_send_mode_in_map(&modes, &room_a_turn5),
            RoomSendMode::Steer
        );
        assert_eq!(
            room_send_mode_in_map(&modes, &room_b_turn2),
            RoomSendMode::Steer
        );

        set_room_send_mode_in_map(&mut modes, &room_a_turn5, RoomSendMode::StopAndSend);
        assert_eq!(
            room_send_mode_in_map(&modes, &room_a_turn5),
            RoomSendMode::StopAndSend
        );
        assert_eq!(
            room_send_mode_in_map(&modes, &room_b_turn2),
            RoomSendMode::Steer
        );
        assert_eq!(
            room_send_mode_in_map(&modes, &room_a_turn6),
            RoomSendMode::Steer
        );

        let (submitted_mode, submitted_turn_seq) =
            take_room_send_request_params(&mut modes, &room_a_turn5, true);
        assert_eq!(submitted_mode, Some(RoomSendMode::StopAndSend));
        assert_eq!(submitted_turn_seq, Some(5));
        assert_eq!(
            room_send_mode_in_map(&modes, &room_a_turn5),
            RoomSendMode::Steer
        );

        set_room_send_mode_in_map(&mut modes, &room_a_turn5, RoomSendMode::StopAndSend);
        let (stale_mode, stale_turn_seq) =
            take_room_send_request_params(&mut modes, &room_a_turn6, true);
        assert_eq!(stale_mode, Some(RoomSendMode::Steer));
        assert_eq!(stale_turn_seq, None);
        assert!(modes.is_empty());

        set_room_send_mode_in_map(&mut modes, &room_a_turn5, RoomSendMode::StopAndSend);
        disarm_room_send_mode_on_turn_change(
            &mut modes,
            "room-a",
            Some(6),
            None,
            Some("TURN_ACTIVE"),
        );
        assert_eq!(
            room_send_mode_in_map(&modes, &room_a_turn5),
            RoomSendMode::Steer
        );

        set_room_send_mode_in_map(&mut modes, &room_a_turn5, RoomSendMode::StopAndSend);
        disarm_room_send_mode_on_turn_change(&mut modes, "room-a", None, Some("chain-6"), None);
        assert_eq!(
            room_send_mode_in_map(&modes, &room_a_turn5),
            RoomSendMode::Steer
        );

        set_room_send_mode_in_map(&mut modes, &room_a_turn5, RoomSendMode::StopAndSend);
        set_room_send_mode_in_map(&mut modes, &room_b_turn2, RoomSendMode::StopAndSend);
        let (idle_mode, idle_turn_seq) =
            take_room_send_request_params(&mut modes, &room_a_turn5, false);
        assert_eq!(idle_mode, None);
        assert_eq!(idle_turn_seq, Some(5));
        assert_eq!(
            room_send_mode_in_map(&modes, &room_a_turn5),
            RoomSendMode::Steer
        );
        assert_eq!(
            room_send_mode_in_map(&modes, &room_b_turn2),
            RoomSendMode::StopAndSend
        );

        prune_room_send_modes(&mut modes, std::slice::from_ref(&room_a_turn5));
        assert_eq!(
            room_send_mode_in_map(&modes, &room_b_turn2),
            RoomSendMode::Steer
        );
        assert!(modes.is_empty());
    }

    #[test]
    fn room_submit_button_style_uses_danger_tokens_for_stop_and_send_in_both_themes() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            let (solid_fg, solid_bg) = palette.danger_solid_colors();

            let armed_enabled =
                room_submit_button_style(palette, true, true, RoomSendMode::StopAndSend);
            assert!(armed_enabled.is_danger);
            assert_eq!(armed_enabled.bg, solid_bg);
            assert_eq!(armed_enabled.fg, solid_fg);
            assert_eq!(armed_enabled.border, Some(danger_border));

            let armed_disabled =
                room_submit_button_style(palette, false, true, RoomSendMode::StopAndSend);
            assert!(armed_disabled.is_danger);
            assert_eq!(armed_disabled.bg, danger_bg);
            assert_eq!(armed_disabled.fg, danger_fg);
            assert_eq!(armed_disabled.border, Some(danger_border));

            let steer_running = room_submit_button_style(palette, true, true, RoomSendMode::Steer);
            assert!(!steer_running.is_danger);
            assert_eq!(steer_running.border, None);
            let (primary_bg, primary_fg) = primary_action_style(palette, true);
            assert_eq!(steer_running.bg, primary_bg);
            assert_eq!(steer_running.fg, primary_fg);

            let not_running =
                room_submit_button_style(palette, true, false, RoomSendMode::StopAndSend);
            assert!(!not_running.is_danger);
            assert_eq!(not_running.border, None);
        }

        assert!(room_send_mode_hint_text(RoomSendMode::StopAndSend).contains("즉시 멈추고"));
        assert!(room_send_mode_tooltip_text(RoomSendMode::StopAndSend).contains("기본 모드"));
        assert!(room_submit_button_tooltip(true, RoomSendMode::StopAndSend).contains("즉시 중단"));
    }

    #[test]
    fn bot_composer_stop_switches_to_send_when_draft_or_attachment_present() {
        assert!(should_render_bot_composer_stop(true, "", false));
        assert!(should_render_bot_composer_stop(true, "   \n\t ", false));
        assert!(!should_render_bot_composer_stop(true, "후속 질문", false));
        assert!(!should_render_bot_composer_stop(true, "", true));
        assert!(!should_render_bot_composer_stop(false, "", false));
    }

    #[test]
    fn room_composer_stop_renders_only_when_running_connected_and_draft_empty() {
        assert!(should_render_room_composer_stop(true, "", false, true));
        assert!(should_render_room_composer_stop(
            true, "   \n\t ", false, true
        ));
        assert!(!should_render_room_composer_stop(
            true,
            "방향 수정",
            false,
            true
        ));
        assert!(!should_render_room_composer_stop(true, "", true, true));
        assert!(!should_render_room_composer_stop(false, "", false, true));
        assert!(!should_render_room_composer_stop(true, "", false, false));
    }

    #[test]
    fn room_terminal_labels_qa_badges_and_particle_spacing_are_plain_korean() {
        assert_eq!(room_terminal_state_label("HALTED_LOOP"), "반복 중단");
        assert_eq!(
            room_terminal_state_label("HALTED_BUDGET"),
            "한도 도달로 중단"
        );
        assert_eq!(room_terminal_state_label("ESTOPPED"), "전체 정지");
        assert_eq!(room_terminal_state_label("ARCHIVED"), "보관됨");
        assert_eq!(room_terminal_state_label("HALTED"), "중단됨");
        assert_eq!(room_terminal_state_label("PAUSED"), "일시정지");
        for raw in [
            "HALTED",
            "HALTED_LOOP",
            "HALTED_BUDGET",
            "ESTOPPED",
            "ARCHIVED",
        ] {
            let label = room_terminal_state_label(raw);
            assert!(!label.contains(raw), "raw enum leaked: {label}");
        }

        let header_badge = format_room_qa_header_badge(3, 4, 2, 6);
        assert_eq!(header_badge, "QA 요청 3건 · 봇 4 · 단계 2/6");
        assert!(!header_badge.contains("hops"));

        let card_badge_room = format_qa_card_group_badge(3, Some((2, 6)));
        assert_eq!(card_badge_room, "QA 요청 · 봇 3 · 단계 2/6");
        assert!(!card_badge_room.contains("hops"));
        assert!(!card_badge_room.contains("QA 요청 1"));

        let card_badge_bot = format_qa_card_group_badge(2, None);
        assert_eq!(card_badge_bot, "QA 요청 · 봇 2");
        assert!(!card_badge_bot.contains("QA 요청 1"));

        let active_room = RoomSummary {
            room_id: "room-spacing".to_string(),
            name: "배포 점검".to_string(),
            state: "ACTIVE".to_string(),
            ..Default::default()
        };
        let active_placeholder =
            room_composer_placeholder(true, HostMode::Normal, false, &active_room);
        assert!(active_placeholder.contains("@봇이름으로"));
        assert!(!active_placeholder.contains("@봇이름 으로"));

        let completed_room = RoomSummary {
            state: "COMPLETED".to_string(),
            ..active_room
        };
        let completed_placeholder =
            room_composer_placeholder(true, HostMode::Normal, false, &completed_room);
        assert!(completed_placeholder.contains("@봇이름으로"));
        assert!(!completed_placeholder.contains("@봇이름 으로"));
    }

    #[test]
    fn a09_pass1_and_pass2_without_running_suffix_stay_streaming_with_positive_revision() {
        for phase in [
            BotMessagePhase::Pending,
            BotMessagePhase::Pass1,
            BotMessagePhase::Pass2,
        ] {
            let local = vec![BotChatMessageView {
                message_id: "m-pass".to_string(),
                conversation_id: Some("conv-1".to_string()),
                role: "assistant".to_string(),
                content: "초기 스트림".to_string(),
                content_revision: None,
                phase: BotMessagePhase::Pass1,
                is_final: Some(false),
                local_stream_active: true,
                ..Default::default()
            }];
            let incoming = vec![BotChatMessageView {
                message_id: "m-pass".to_string(),
                conversation_id: Some("conv-1".to_string()),
                role: "assistant".to_string(),
                content: "실행 중 문구가 전혀 없는 1단계 분석 초안입니다.".to_string(),
                created_label: Some("14:30".to_string()),
                content_revision: Some(3),
                phase,
                is_final: Some(false),
                local_stream_active: false,
                ..Default::default()
            }];

            let (merged, _) = merge_bot_view_messages_page(&local, &incoming, false);
            assert_eq!(merged.len(), 1);
            assert_eq!(merged[0].content_revision, Some(3));
            assert_eq!(merged[0].phase, phase);
            assert!(!is_final_bot_view_message(&merged[0]));
            assert!(is_streaming_bot_view_message(&merged[0]));
            assert!(merged[0].local_stream_active);
            assert!(!should_release_bot_stream(
                BotStreamDescriptor {
                    message_id: "m-pass",
                    conversation_id: "conv-1",
                },
                &merged,
                None,
            ));

            let mut passes: HashMap<String, HashSet<String>> = HashMap::new();
            passes
                .entry("bot-1".to_string())
                .or_default()
                .insert("m-pass".to_string());
            let mut finished = HashMap::new();
            let mut watchers = HashMap::new();
            watchers.insert("bot-1".to_string(), QuietRunWatcher::started_at(1_000));
            let mut turns = HashMap::new();
            turns.insert(
                "bot-1".to_string(),
                BotWorkingTurnState {
                    started_at_ms: 1_000,
                    last_activity_ms: 2_000,
                    final_elapsed_ms: None,
                    outcome: None,
                    details_expanded: false,
                    last_prompt: None,
                    attachment_only: false,
                    streaming_message_id: Some("m-pass".to_string()),
                    error_detail: None,
                    phase_label: None,
                },
            );
            assert_eq!(
                reconcile_bot_messages_progress_state(
                    BotMessageReconcileInput {
                        bot_id: "bot-1",
                        active_conversation_id: "conv-1",
                        messages: &merged,
                        runs: &[],
                    },
                    &mut passes,
                    &mut finished,
                    &turns,
                    &watchers,
                ),
                None
            );
            assert!(passes["bot-1"].contains("m-pass"));
            assert!(!finished.contains_key("bot-1"));
        }
    }

    #[test]
    fn a10_and_a11_content_revision_total_order_replaces_longer_stale_and_rejects_lower_rev() {
        let long_rev1 = BotChatMessageView {
            message_id: "m-1".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "아주 길고 상세한 1단계 초안 텍스트입니다. 최종 답변보다 길이가 훨씬 깁니다."
                .to_string(),
            content_revision: Some(1),
            phase: BotMessagePhase::Pass1,
            is_final: Some(false),
            local_stream_active: true,
            ..Default::default()
        };
        let short_rev2 = BotChatMessageView {
            message_id: "m-1".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "짧은 최종 요약".to_string(),
            content_revision: Some(2),
            phase: BotMessagePhase::Done,
            is_final: Some(true),
            local_stream_active: false,
            ..Default::default()
        };

        assert!(should_replace_bot_view_message(&long_rev1, &short_rev2));
        assert!(!should_replace_bot_view_message(&short_rev2, &long_rev1));

        let (merged_forward, _) = merge_bot_view_messages_page(
            std::slice::from_ref(&long_rev1),
            std::slice::from_ref(&short_rev2),
            false,
        );
        assert_eq!(merged_forward[0].content, "짧은 최종 요약");
        assert_eq!(merged_forward[0].content_revision, Some(2));
        assert_eq!(merged_forward[0].phase, BotMessagePhase::Done);
        assert!(!merged_forward[0].local_stream_active);

        let (merged_late_stale, _) =
            merge_bot_view_messages_page(&merged_forward, &[long_rev1], false);
        assert_eq!(merged_late_stale[0].content, "짧은 최종 요약");
        assert_eq!(merged_late_stale[0].content_revision, Some(2));
        assert_eq!(merged_late_stale[0].phase, BotMessagePhase::Done);

        let tie_done = BotChatMessageView {
            message_id: "m-tie".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "완료 본문".to_string(),
            content_revision: Some(2),
            phase: BotMessagePhase::Done,
            is_final: Some(true),
            ..Default::default()
        };
        let tie_pass2 = BotChatMessageView {
            message_id: "m-tie".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "2단계 본문".to_string(),
            content_revision: Some(2),
            phase: BotMessagePhase::Pass2,
            is_final: Some(false),
            ..Default::default()
        };
        let tie_pass1 = BotChatMessageView {
            message_id: "m-tie".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "1단계 본문이지만 훨씬 더 길게 작성된 문자열입니다".to_string(),
            content_revision: Some(2),
            phase: BotMessagePhase::Pass1,
            is_final: Some(false),
            ..Default::default()
        };
        assert!(!should_replace_bot_view_message(&tie_done, &tie_pass2));
        assert!(should_replace_bot_view_message(&tie_pass2, &tie_done));
        assert!(should_replace_bot_view_message(&tie_pass2, &tie_pass1));
        assert!(should_replace_bot_view_message(&tie_pass1, &tie_pass2));
    }

    #[test]
    fn a11_and_a12_exact_conversation_filter_drops_empty_missing_and_mismatched_items() {
        let rows = vec![
            BotChatMessageView {
                message_id: "m-missing".to_string(),
                conversation_id: None,
                role: "assistant".to_string(),
                content: "대화 ID 없음".to_string(),
                phase: BotMessagePhase::Done,
                ..Default::default()
            },
            BotChatMessageView {
                message_id: "m-empty".to_string(),
                conversation_id: Some(String::new()),
                role: "assistant".to_string(),
                content: "빈 대화 ID".to_string(),
                phase: BotMessagePhase::Done,
                ..Default::default()
            },
            BotChatMessageView {
                message_id: "m-blank".to_string(),
                conversation_id: Some("   ".to_string()),
                role: "assistant".to_string(),
                content: "공백 대화 ID".to_string(),
                phase: BotMessagePhase::Done,
                ..Default::default()
            },
            BotChatMessageView {
                message_id: "m-other".to_string(),
                conversation_id: Some("conv-other".to_string()),
                role: "assistant".to_string(),
                content: "다른 대화".to_string(),
                phase: BotMessagePhase::Done,
                ..Default::default()
            },
            BotChatMessageView {
                message_id: "m-match".to_string(),
                conversation_id: Some("conv-active".to_string()),
                role: "assistant".to_string(),
                content: "활성 대화".to_string(),
                phase: BotMessagePhase::Done,
                ..Default::default()
            },
        ];

        let filtered = filter_bot_messages_for_conversation("conv-active", rows.clone());
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].message_id, "m-match");
        assert!(filter_bot_messages_for_conversation("", rows).is_empty());

        assert!(!ws_event_matches_active_conversation(
            Some("conv-active"),
            None
        ));
        assert!(!ws_event_matches_active_conversation(
            Some("conv-active"),
            Some("")
        ));
        assert!(!ws_event_matches_active_conversation(
            Some("conv-active"),
            Some("conv-other")
        ));
        assert!(ws_event_matches_active_conversation(
            Some("conv-active"),
            Some("conv-active")
        ));

        let mut passes = HashMap::new();
        let mut finished = HashMap::new();
        let mut watchers = HashMap::new();
        let mut turns = HashMap::new();
        let ev = BotChatProgress {
            message_id: "m-1".to_string(),
            phase: BotChatPhase::Done,
            is_final: Some(true),
            label: None,
            heartbeat: false,
        };
        for bad_conv in [None, Some(""), Some("conv-other")] {
            assert_eq!(
                apply_bot_chat_progress_state(
                    BotChatProgressInput {
                        bot_id: "bot-1",
                        active_conversation_id: Some("conv-active"),
                        event_conversation_id: bad_conv,
                        progress: &ev,
                        now_ms: 1_000,
                        messages: &[],
                    },
                    &mut passes,
                    &mut finished,
                    &mut watchers,
                    &mut turns,
                ),
                BotChatProgressOutcome::Ignored
            );
        }
        assert!(finished.is_empty());
    }

    #[test]
    fn a12_done_message_ending_with_running_suffix_finalizes_and_releases_stream() {
        let local = vec![BotChatMessageView {
            message_id: "m-done".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "초안".to_string(),
            content_revision: Some(1),
            phase: BotMessagePhase::Pass2,
            is_final: Some(false),
            local_stream_active: true,
            ..Default::default()
        }];
        let done_running_suffix = vec![BotChatMessageView {
            message_id: "m-done".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "배포 상태 점검 완료: 백그라운드 워커가 실행 중…".to_string(),
            created_label: Some("14:35".to_string()),
            content_revision: Some(2),
            phase: BotMessagePhase::Done,
            is_final: Some(true),
            local_stream_active: false,
            ..Default::default()
        }];

        let (merged, _) = merge_bot_view_messages_page(&local, &done_running_suffix, false);
        assert!(is_final_bot_view_message(&merged[0]));
        assert!(!is_streaming_bot_view_message(&merged[0]));
        assert!(!merged[0].local_stream_active);
        assert!(should_release_bot_stream(
            BotStreamDescriptor {
                message_id: "m-done",
                conversation_id: "conv-1",
            },
            &merged,
            None,
        ));
        assert!(!should_release_bot_stream(
            BotStreamDescriptor {
                message_id: "m-done",
                conversation_id: "conv-other",
            },
            &merged,
            None,
        ));

        let mut passes: HashMap<String, HashSet<String>> = HashMap::new();
        passes
            .entry("bot-1".to_string())
            .or_default()
            .insert("m-done".to_string());
        let mut finished = HashMap::new();
        let watchers = HashMap::new();
        let turns = HashMap::new();
        assert_eq!(
            reconcile_bot_messages_progress_state(
                BotMessageReconcileInput {
                    bot_id: "bot-1",
                    active_conversation_id: "conv-1",
                    messages: &merged,
                    runs: &[],
                },
                &mut passes,
                &mut finished,
                &turns,
                &watchers,
            ),
            Some(WorkingVisualState::Done)
        );
        assert!(!passes.contains_key("bot-1"));
        assert!(finished["bot-1"].contains("m-done"));

        let failed_rows = vec![BotChatMessageView {
            message_id: "m-fail".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "실행 중…".to_string(),
            content_revision: Some(2),
            phase: BotMessagePhase::Failed,
            is_final: Some(true),
            ..Default::default()
        }];
        let mut fail_passes: HashMap<String, HashSet<String>> = HashMap::new();
        fail_passes
            .entry("bot-1".to_string())
            .or_default()
            .insert("m-fail".to_string());
        let mut fail_finished = HashMap::new();
        assert_eq!(
            reconcile_bot_messages_progress_state(
                BotMessageReconcileInput {
                    bot_id: "bot-1",
                    active_conversation_id: "conv-1",
                    messages: &failed_rows,
                    runs: &[],
                },
                &mut fail_passes,
                &mut fail_finished,
                &turns,
                &watchers,
            ),
            Some(WorkingVisualState::Failed)
        );
    }

    #[test]
    fn a13_and_a17_request_binding_drops_stale_responses_and_unknown_phase_stays_non_final() {
        assert_eq!(
            resolve_bot_message_target(
                BotMessagePageTargetState {
                    active_bot_id: Some("bot-1"),
                    active_conversation_id: Some("conv-new"),
                    current_generation: 2,
                },
                BotMessagePageTargetRequest {
                    bot_id: "bot-1",
                    conversation_id: Some("conv-old"),
                    request_generation: Some(2),
                },
                Some("conv-old"),
            ),
            None
        );
        assert_eq!(
            resolve_bot_message_target(
                BotMessagePageTargetState {
                    active_bot_id: Some("bot-1"),
                    active_conversation_id: Some("conv-new"),
                    current_generation: 2,
                },
                BotMessagePageTargetRequest {
                    bot_id: "bot-1",
                    conversation_id: None,
                    request_generation: Some(2),
                },
                Some("conv-old"),
            ),
            None
        );
        assert_eq!(
            resolve_bot_message_target(
                BotMessagePageTargetState {
                    active_bot_id: Some("bot-1"),
                    active_conversation_id: Some("conv-new"),
                    current_generation: 2,
                },
                BotMessagePageTargetRequest {
                    bot_id: "bot-1",
                    conversation_id: Some("conv-new"),
                    request_generation: Some(1),
                },
                Some("conv-new"),
            ),
            None
        );
        assert_eq!(
            resolve_bot_message_target(
                BotMessagePageTargetState {
                    active_bot_id: Some("bot-1"),
                    active_conversation_id: Some("conv-new"),
                    current_generation: 2,
                },
                BotMessagePageTargetRequest {
                    bot_id: "bot-2",
                    conversation_id: Some("conv-new"),
                    request_generation: Some(2),
                },
                Some("conv-new"),
            ),
            None
        );
        assert_eq!(
            resolve_bot_message_target(
                BotMessagePageTargetState {
                    active_bot_id: Some("bot-1"),
                    active_conversation_id: None,
                    current_generation: 0,
                },
                BotMessagePageTargetRequest {
                    bot_id: "bot-1",
                    conversation_id: None,
                    request_generation: Some(0),
                },
                Some("conv-first"),
            ),
            Some("conv-first".to_string())
        );
        assert_eq!(
            resolve_bot_message_target(
                BotMessagePageTargetState {
                    active_bot_id: Some("bot-1"),
                    active_conversation_id: None,
                    current_generation: 0,
                },
                BotMessagePageTargetRequest {
                    bot_id: "bot-1",
                    conversation_id: None,
                    request_generation: Some(0),
                },
                None,
            ),
            None
        );

        let local_stream = vec![BotChatMessageView {
            message_id: "m-legacy".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "라이브 버퍼".to_string(),
            content_revision: None,
            phase: BotMessagePhase::Unknown,
            is_final: None,
            local_stream_active: true,
            ..Default::default()
        }];
        let legacy_server_row = vec![BotChatMessageView {
            message_id: "m-legacy".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "구 서버 응답 본문".to_string(),
            content_revision: Some(5),
            phase: BotMessagePhase::Unknown,
            is_final: Some(true),
            local_stream_active: false,
            ..Default::default()
        }];

        let (merged, _) = merge_bot_view_messages_page(&local_stream, &legacy_server_row, false);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].content, "구 서버 응답 본문");
        assert!(!is_final_bot_view_message(&merged[0]));
        assert!(merged[0].local_stream_active);
        assert!(is_streaming_bot_view_message(&merged[0]));
        assert!(!should_release_bot_stream(
            BotStreamDescriptor {
                message_id: "m-legacy",
                conversation_id: "conv-1",
            },
            &merged,
            Some(BotTerminalStreamEvent {
                message_id: "m-legacy",
                conversation_id: "conv-1",
                phase: BotMessagePhase::Unknown,
                is_final: Some(true),
            }),
        ));

        let mut passes = HashMap::new();
        let mut finished = HashMap::new();
        let mut watchers = HashMap::new();
        let mut turns = HashMap::new();
        let unknown_ws = BotChatProgress {
            message_id: "m-legacy".to_string(),
            phase: BotChatPhase::Unknown,
            is_final: Some(true),
            label: None,
            heartbeat: false,
        };
        assert_eq!(
            apply_bot_chat_progress_state(
                BotChatProgressInput {
                    bot_id: "bot-1",
                    active_conversation_id: Some("conv-1"),
                    event_conversation_id: Some("conv-1"),
                    progress: &unknown_ws,
                    now_ms: 5_000,
                    messages: &merged,
                },
                &mut passes,
                &mut finished,
                &mut watchers,
                &mut turns,
            ),
            BotChatProgressOutcome::Ignored
        );
        assert!(finished.is_empty());
    }

    #[test]
    fn a14_previous_turn_final_row_or_unrelated_terminal_ws_never_releases_new_active_turn() {
        let prev_turn_done = vec![BotChatMessageView {
            message_id: "m-prev".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "assistant".to_string(),
            content: "이전 턴 완료 답변".to_string(),
            content_revision: Some(2),
            phase: BotMessagePhase::Done,
            is_final: Some(true),
            ..Default::default()
        }];

        let mut passes = HashMap::new();
        let mut finished = HashMap::new();
        let mut watchers = HashMap::new();
        watchers.insert("bot-1".to_string(), QuietRunWatcher::started_at(1_000));
        let mut turns = HashMap::new();
        turns.insert(
            "bot-1".to_string(),
            BotWorkingTurnState {
                started_at_ms: 1_000,
                last_activity_ms: 1_000,
                final_elapsed_ms: None,
                outcome: None,
                details_expanded: false,
                last_prompt: Some("새 질문".to_string()),
                attachment_only: false,
                streaming_message_id: None,
                error_detail: None,
                phase_label: None,
            },
        );

        assert_eq!(
            reconcile_bot_messages_progress_state(
                BotMessageReconcileInput {
                    bot_id: "bot-1",
                    active_conversation_id: "conv-1",
                    messages: &prev_turn_done,
                    runs: &[],
                },
                &mut passes,
                &mut finished,
                &turns,
                &watchers,
            ),
            None
        );

        let unrelated_done = BotChatProgress {
            message_id: "m-prev".to_string(),
            phase: BotChatPhase::Done,
            is_final: Some(true),
            label: None,
            heartbeat: false,
        };
        assert_eq!(
            apply_bot_chat_progress_state(
                BotChatProgressInput {
                    bot_id: "bot-1",
                    active_conversation_id: Some("conv-1"),
                    event_conversation_id: Some("conv-1"),
                    progress: &unrelated_done,
                    now_ms: 2_000,
                    messages: &prev_turn_done,
                },
                &mut passes,
                &mut finished,
                &mut watchers,
                &mut turns,
            ),
            BotChatProgressOutcome::Ignored
        );

        turns
            .get_mut("bot-1")
            .expect("active turn")
            .streaming_message_id = Some("m-new".to_string());
        assert_eq!(
            apply_bot_chat_progress_state(
                BotChatProgressInput {
                    bot_id: "bot-1",
                    active_conversation_id: Some("conv-1"),
                    event_conversation_id: Some("conv-1"),
                    progress: &unrelated_done,
                    now_ms: 3_000,
                    messages: &prev_turn_done,
                },
                &mut passes,
                &mut finished,
                &mut watchers,
                &mut turns,
            ),
            BotChatProgressOutcome::Ignored
        );

        let matching_done = BotChatProgress {
            message_id: "m-new".to_string(),
            phase: BotChatPhase::Done,
            is_final: Some(true),
            label: None,
            heartbeat: false,
        };
        assert_eq!(
            apply_bot_chat_progress_state(
                BotChatProgressInput {
                    bot_id: "bot-1",
                    active_conversation_id: Some("conv-1"),
                    event_conversation_id: Some("conv-1"),
                    progress: &matching_done,
                    now_ms: 4_000,
                    messages: &prev_turn_done,
                },
                &mut passes,
                &mut finished,
                &mut watchers,
                &mut turns,
            ),
            BotChatProgressOutcome::Finished(WorkingVisualState::Done)
        );
    }

    #[test]
    fn outdated_and_legacy_upgradeable_bots_filter_active_templates_safely() {
        let mut outdated_empty = sample_bot("b-coding", "코딩", "개발", None, "active");
        outdated_empty.slug = "coding-lead-2".to_string();
        outdated_empty.instructions_md = None;

        let mut outdated_legacy = sample_bot("b-redteam", "레드팀 검증 봇", "검증", None, "idle");
        outdated_legacy.slug = "redteam-verifier".to_string();
        outdated_legacy.instructions_md = Some(
            "칭찬 금지. 출처 없는 주장은 전부 표시하고 가장 약한 가정 3가지만 공격적으로 반박한 뒤 통과·보류·기각을 판정합니다."
                .to_string(),
        );

        let mut outdated_custom = sample_bot(
            "b-custom-watch",
            "경쟁 레포 일일 감시",
            "감시",
            None,
            "active",
        );
        outdated_custom.slug = "daily-watch-competitors".to_string();
        outdated_custom.instructions_md = Some("사용자 지정 감시 지침".to_string());

        let mut already_latest = sample_bot(
            "b-latest",
            "시장조사",
            "조사",
            Some("market-research"),
            "active",
        );
        already_latest.slug = "market-research".to_string();
        already_latest.instructions_md =
            Some(crate::add_bot_modal::MARKET_RESEARCH_DEFAULT_INSTRUCTIONS.to_string());

        let mut archived_outdated = sample_bot("b-archived", "코딩", "개발", None, "archived");
        archived_outdated.slug = "coding-lead".to_string();
        archived_outdated.instructions_md = None;

        let mut unmatched_custom =
            sample_bot("b-unmatched", "개인 메모 도우미", "메모", None, "active");
        unmatched_custom.slug = "personal-memo-bot".to_string();
        unmatched_custom.instructions_md = None;

        let roster = vec![
            outdated_empty,
            outdated_legacy,
            outdated_custom,
            already_latest,
            archived_outdated,
            unmatched_custom,
        ];

        let outdated = outdated_template_bots(&roster);
        assert_eq!(
            outdated,
            vec![
                (
                    "b-coding".to_string(),
                    crate::add_bot_modal::CODING_LEAD_DEFAULT_INSTRUCTIONS
                ),
                (
                    "b-redteam".to_string(),
                    crate::add_bot_modal::ROOM_REDTEAM_VERIFIER_INSTRUCTIONS
                ),
                (
                    "b-custom-watch".to_string(),
                    crate::add_bot_modal::COMPETITOR_REPO_WATCH_DEFAULT_INSTRUCTIONS
                ),
            ]
        );

        let legacy_auto = legacy_upgradeable_bots(&roster);
        assert_eq!(
            legacy_auto,
            vec![
                (
                    "b-coding".to_string(),
                    crate::add_bot_modal::CODING_LEAD_DEFAULT_INSTRUCTIONS
                ),
                (
                    "b-redteam".to_string(),
                    crate::add_bot_modal::ROOM_REDTEAM_VERIFIER_INSTRUCTIONS
                ),
            ]
        );
    }

    fn known_scope(direct: BotDirectWriteScope) -> EffectiveWriteScopeView {
        EffectiveWriteScopeView::Known(desk_protocol::BotEffectiveWriteScope { direct })
    }

    fn unavailable(reason: BotWriteScopeReason) -> EffectiveWriteScopeView {
        known_scope(BotDirectWriteScope::Unavailable {
            reason,
            blocked_by: "providers.agy_read_only".to_string(),
        })
    }

    fn notice_of(
        configured: BotWriteMode,
        scope: &EffectiveWriteScopeView,
    ) -> Option<&'static str> {
        effective_write_scope_line(configured, Some(scope)).and_then(|line| line.notice)
    }

    #[test]
    fn effective_write_scope_line_labels_each_server_scope_and_pins_its_notice_constant() {
        let read_only = known_scope(BotDirectWriteScope::ReadOnly {
            reason: BotWriteScopeReason::AsConfigured,
        });
        let agy = unavailable(BotWriteScopeReason::AsConfigured);
        assert_eq!(
            effective_write_scope_line(BotWriteMode::ReadOnly, Some(&read_only)),
            Some(EffectiveWriteScopeLine {
                label: "읽기 전용",
                notice: None
            })
        );
        assert_eq!(
            effective_write_scope_line(BotWriteMode::ReadOnly, Some(&agy)),
            Some(EffectiveWriteScopeLine {
                label: "사용할 수 없음",
                notice: Some(WRITE_SCOPE_NOTICE_UNAVAILABLE)
            })
        );
        assert_eq!(
            notice_of(
                BotWriteMode::WorkspaceWrite,
                &known_scope(BotDirectWriteScope::ReadOnly {
                    reason: BotWriteScopeReason::RepoTree
                })
            ),
            Some(WRITE_SCOPE_NOTICE_REPO_TREE)
        );
        assert_eq!(
            notice_of(
                BotWriteMode::WorkspaceWrite,
                &known_scope(BotDirectWriteScope::ReadOnly {
                    reason: BotWriteScopeReason::WorkspaceUnverified
                })
            ),
            Some(WRITE_SCOPE_NOTICE_UNVERIFIED)
        );
        assert_eq!(
            effective_write_scope_line(
                BotWriteMode::WorkspaceWrite,
                Some(&known_scope(BotDirectWriteScope::WorkspaceWrite))
            ),
            Some(EffectiveWriteScopeLine {
                label: "작업 폴더 수정",
                notice: None
            })
        );
    }

    #[test]
    fn effective_write_scope_notice_flags_a_mode_that_differs_from_the_configured_one() {
        let read_only = known_scope(BotDirectWriteScope::ReadOnly {
            reason: BotWriteScopeReason::AsConfigured,
        });
        assert_eq!(
            notice_of(BotWriteMode::WorkspaceWrite, &read_only),
            Some(WRITE_SCOPE_NOTICE_READ_ONLY_MISMATCH)
        );
        assert_eq!(notice_of(BotWriteMode::ReadOnly, &read_only), None);
        assert_eq!(
            notice_of(
                BotWriteMode::ReadOnly,
                &known_scope(BotDirectWriteScope::WorkspaceWrite)
            ),
            Some(WRITE_SCOPE_NOTICE_WRITE_MISMATCH)
        );
    }

    #[test]
    fn unavailable_notice_names_the_repository_only_when_the_reason_is_repo_tree() {
        assert_eq!(
            notice_of(
                BotWriteMode::ReadOnly,
                &unavailable(BotWriteScopeReason::RepoTree)
            ),
            Some(WRITE_SCOPE_NOTICE_UNAVAILABLE_REPO_TREE)
        );
        assert_eq!(
            notice_of(
                BotWriteMode::ReadOnly,
                &unavailable(BotWriteScopeReason::WorkspaceUnverified)
            ),
            Some(WRITE_SCOPE_NOTICE_UNAVAILABLE_UNVERIFIED)
        );
        assert_eq!(
            notice_of(
                BotWriteMode::ReadOnly,
                &unavailable(BotWriteScopeReason::AsConfigured)
            ),
            Some(WRITE_SCOPE_NOTICE_UNAVAILABLE)
        );
    }

    #[test]
    fn write_scope_session_note_appears_only_for_write_bots_whose_toggle_differs_from_the_default()
    {
        let write = BotWriteMode::WorkspaceWrite;
        let read = BotWriteMode::ReadOnly;
        let deep_drill_bot = BotListItemView {
            slug: "deep-drill".to_string(),
            ..BotListItemView::from_summary(BotSummary::default())
        };
        let plain_bot = BotListItemView::from_summary(BotSummary::default());
        let default_of = is_default_deep_drill_bot;
        assert!(default_of(&deep_drill_bot));
        assert!(!default_of(&plain_bot));
        assert_eq!(
            write_scope_session_note(write, default_of(&plain_bot), false),
            None
        );
        assert_eq!(
            write_scope_session_note(write, default_of(&plain_bot), true),
            Some(WRITE_SCOPE_SESSION_NOTE)
        );
        assert_eq!(
            write_scope_session_note(write, default_of(&deep_drill_bot), false),
            Some(WRITE_SCOPE_SESSION_NOTE)
        );
        assert_eq!(
            write_scope_session_note(write, default_of(&deep_drill_bot), true),
            None
        );
        assert_eq!(
            write_scope_session_note(read, default_of(&deep_drill_bot), false),
            None
        );
        assert_eq!(
            write_scope_session_note(read, default_of(&plain_bot), true),
            None
        );
    }

    #[test]
    fn inspector_width_shrinks_on_narrow_viewports_and_caps_on_wide_ones() {
        assert_eq!(inspector_width_px(1440.0), INSPECTOR_WIDTH_PX);
        assert!(inspector_width_px(900.0) < INSPECTOR_WIDTH_PX);
        assert!(inspector_width_px(900.0) >= 220.0);
    }

    #[test]
    fn effective_write_scope_reads_unknown_values_as_read_only_and_old_servers_as_silent() {
        let unknown = EffectiveWriteScopeView::Unrecognized(serde_json::json!({
            "direct": { "mode": "teleport" }
        }));
        assert_eq!(
            effective_write_scope_line(BotWriteMode::ReadOnly, Some(&unknown)),
            Some(EffectiveWriteScopeLine {
                label: "읽기 전용",
                notice: Some(WRITE_SCOPE_NOTICE_UNRECOGNIZED)
            })
        );
        assert_eq!(
            effective_write_scope_line(BotWriteMode::ReadOnly, None),
            None
        );
        assert_eq!(effective_write_scope_raw(None), "-");
        assert_eq!(
            effective_write_scope_raw(Some(&unknown)),
            r#"{"direct":{"mode":"teleport"}}"#
        );
        assert_eq!(
            effective_write_scope_raw(Some(&unavailable(BotWriteScopeReason::AsConfigured))),
            r#"{"direct":{"mode":"unavailable","reason":"as_configured","blockedBy":"providers.agy_read_only"}}"#
        );
    }

    #[test]
    fn bot_list_item_view_from_summary_carries_the_effective_write_scope() {
        let scope = known_scope(BotDirectWriteScope::WorkspaceWrite);
        let view = BotListItemView::from_summary(BotSummary {
            bot_id: "b1".to_string(),
            slug: "b1".to_string(),
            effective_write_scope: Some(scope.clone()),
            ..Default::default()
        });
        assert_eq!(view.effective_write_scope, Some(scope));
        assert_eq!(view.name, "b1");
    }

    #[test]
    fn bot_write_mode_heartbeat_silence_and_room_progress_guards_hold() {
        assert_eq!(BotWriteMode::from_wire(None), BotWriteMode::ReadOnly);
        assert_eq!(
            BotWriteMode::from_wire(Some("read_only")).label(),
            "읽기 전용"
        );
        assert_eq!(
            BotWriteMode::from_wire(Some("workspace_write")).label(),
            "작업 폴더 수정"
        );

        assert!(!should_accept_room_progress_event(
            Some("COMPLETED"),
            Some("chain-1"),
            Some("chain-1")
        ));
        assert!(!should_accept_room_progress_event(
            Some("HALTED"),
            Some("chain-1"),
            Some("chain-1")
        ));
        assert!(!should_accept_room_progress_event(
            Some("ACTIVE"),
            Some("chain-2"),
            Some("chain-1")
        ));
        assert!(should_accept_room_progress_event(
            Some("ACTIVE"),
            Some("chain-2"),
            Some("chain-2")
        ));

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let bot = sample_bot("bot-hb", "UI 디자인", "UI 디자인", None, "active");
        let mut passes = HashMap::new();
        let mut finished = HashMap::new();
        let mut watchers = HashMap::new();
        let mut turns = HashMap::new();

        let real_start = BotChatProgress {
            message_id: "m-hb".to_string(),
            phase: BotChatPhase::Single,
            is_final: Some(false),
            label: Some("응답 생성 중…".to_string()),
            heartbeat: false,
        };
        apply_bot_chat_progress_state(
            BotChatProgressInput {
                bot_id: "bot-hb",
                active_conversation_id: Some("conv-bot-hb"),
                event_conversation_id: Some("conv-bot-hb"),
                progress: &real_start,
                now_ms: 1_000,
                messages: &[],
            },
            &mut passes,
            &mut finished,
            &mut watchers,
            &mut turns,
        );
        assert_eq!(turns["bot-hb"].last_activity_ms, 1_000);

        let hb_only = BotChatProgress {
            message_id: "m-hb".to_string(),
            phase: BotChatPhase::Single,
            is_final: Some(false),
            label: Some("응답 생성 중…".to_string()),
            heartbeat: true,
        };
        apply_bot_chat_progress_state(
            BotChatProgressInput {
                bot_id: "bot-hb",
                active_conversation_id: Some("conv-bot-hb"),
                event_conversation_id: Some("conv-bot-hb"),
                progress: &hb_only,
                now_ms: 25_000,
                messages: &[],
            },
            &mut passes,
            &mut finished,
            &mut watchers,
            &mut turns,
        );
        assert_eq!(turns["bot-hb"].last_activity_ms, 1_000);

        let late_card = build_bot_working_card_data(
            &bot,
            &[],
            &[],
            &[],
            SessionLiveness::Active,
            turns.get("bot-hb"),
            25_000,
            palette,
        )
        .expect("late bot card");
        assert_eq!(late_card.visual_state, WorkingVisualState::Late);
    }

    #[test]
    fn bot_retry_preserves_clipboard_temp_files_and_distinguishes_attachment_only_turns() {
        let png = gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        );
        let mut kept_list = Vec::new();
        let (added_kept, errs_kept) = crate::composer::add_composer_clipboard_images(
            &mut kept_list,
            std::slice::from_ref(&png),
        );
        assert_eq!(added_kept, 1);
        assert!(errs_kept.is_empty());

        let mut orphan_list = Vec::new();
        let (added_orphan, errs_orphan) =
            crate::composer::add_composer_clipboard_images(&mut orphan_list, &[png]);
        assert_eq!(added_orphan, 1);
        assert!(errs_orphan.is_empty());

        let mut retry_map = HashMap::new();
        retry_map.insert("bot-att".to_string(), kept_list.clone());
        let mut combined = kept_list.clone();
        combined.extend(orphan_list.clone());

        cleanup_unreferenced_clipboard_attachments(&combined, &[], &retry_map);
        assert!(kept_list[0].path.exists());
        assert!(!orphan_list[0].path.exists());

        let older_user_msg = vec![BotChatMessageView {
            message_id: "m-old".to_string(),
            conversation_id: Some("conv-1".to_string()),
            role: "user".to_string(),
            content: "이전 질문".to_string(),
            ..Default::default()
        }];

        let att_only_turn = BotWorkingTurnState {
            started_at_ms: 1_000,
            last_activity_ms: 1_000,
            final_elapsed_ms: Some(500),
            outcome: Some(WorkingVisualState::Failed),
            details_expanded: false,
            last_prompt: None,
            attachment_only: true,
            streaming_message_id: None,
            error_detail: None,
            phase_label: None,
        };
        let (retry_text, retry_flag, retry_atts) =
            resolve_bot_retry_payload(Some(&att_only_turn), &kept_list, &older_user_msg, &[])
                .expect("attachment-only retry payload");
        assert!(retry_text.is_empty());
        assert!(retry_flag);
        assert_eq!(retry_atts.len(), 1);

        let literal_sentinel_turn = BotWorkingTurnState {
            last_prompt: Some("[첨부 파일]".to_string()),
            attachment_only: false,
            ..att_only_turn
        };
        let (literal_text, literal_flag, literal_atts) = resolve_bot_retry_payload(
            Some(&literal_sentinel_turn),
            &kept_list,
            &older_user_msg,
            &[],
        )
        .expect("literal prompt retry payload");
        assert_eq!(literal_text, "[첨부 파일]");
        assert!(!literal_flag);
        assert_eq!(literal_atts.len(), 1);

        retry_map.clear();
        cleanup_unreferenced_clipboard_attachments(&kept_list, &[], &retry_map);
        assert!(!kept_list[0].path.exists());
    }

    #[test]
    fn room_message_duration_never_implies_success() {
        let mut msg = RoomMessage {
            sender_role: "bot".into(),
            duration_ms: Some(1_000),
            ..Default::default()
        };
        for (status, expected) in [
            (Some("failed"), Some(("실행 실패", StatusTone::Failed))),
            (Some("cancelled"), Some(("취소됨", StatusTone::Refusal))),
            (Some("canceled"), Some(("취소됨", StatusTone::Refusal))),
            (Some("aborted"), Some(("취소됨", StatusTone::Refusal))),
            (Some("done"), None),
            (Some("passed"), None),
            (None, None),
        ] {
            msg.status = status.map(str::to_owned);
            let (duration, badge) = room_message_meta(&msg);
            assert_eq!(duration.as_deref(), Some("1초 소요"));
            assert_eq!(badge.map(|b| (b.label, b.tone)), expected);
        }
        msg.sender_role = "user".into();
        assert_eq!(room_message_meta(&msg), (None, None));
        msg.sender_role = "bot".into();
        msg.duration_ms = None;
        msg.status = Some("failed".into());
        let (duration, badge) = room_message_meta(&msg);
        assert_eq!(duration, None);
        assert_eq!(badge.unwrap().label, "실행 실패");
    }

    #[test]
    fn room_reply_target_pruning_and_duration_formatting_work_cleanly() {
        assert_eq!(format_room_duration_label(300), "1초 소요");
        assert_eq!(format_room_duration_label(3_400), "3초 소요");
        assert_eq!(format_room_duration_label(60_000), "1분 소요");
        assert_eq!(format_room_duration_label(92_000), "1분 32초 소요");
        assert_eq!(
            truncate_room_pill_label("답장: 모든 봇", 18),
            "답장: 모든 봇"
        );
        assert_eq!(
            truncate_room_pill_label("답장: 프로덕트 전략 및 시장조사 리드 봇", 12),
            "답장: 프로덕트 전략 …"
        );

        let room = RoomSummary {
            room_id: "room-1".to_string(),
            members: vec![
                RoomMemberRef::Id("bot-a".to_string()),
                RoomMemberRef::Id("bot-b".to_string()),
            ],
            ..Default::default()
        };
        let mut map = HashMap::new();
        map.insert(
            "room-1".to_string(),
            RoomReplyTarget::Bot {
                bot_id: "bot-a".to_string(),
            },
        );
        map.insert("room-removed".to_string(), RoomReplyTarget::All);
        prune_room_reply_targets(&mut map, std::slice::from_ref(&room));
        assert_eq!(
            map.get("room-1"),
            Some(&RoomReplyTarget::Bot {
                bot_id: "bot-a".to_string()
            })
        );
        assert!(!map.contains_key("room-removed"));

        let shrunk_room = RoomSummary {
            room_id: "room-1".to_string(),
            members: vec![RoomMemberRef::Id("bot-b".to_string())],
            ..Default::default()
        };
        prune_room_reply_targets(&mut map, std::slice::from_ref(&shrunk_room));
        assert!(!map.contains_key("room-1"));

        map.insert("room-1".to_string(), RoomReplyTarget::All);
        prune_room_reply_targets(&mut map, &[shrunk_room]);
        assert_eq!(map.get("room-1"), Some(&RoomReplyTarget::All));
    }
}

const BOT_TONE_FILE_MAX_BYTES: usize = 64 * 1024;
const BOT_SKILL_ZIP_MAX_BYTES: usize = 2 * 1024 * 1024;

fn read_bot_tone_file(path: &Path) -> Result<(String, String), String> {
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "말투 파일 이름을 확인할 수 없습니다.".to_string())?
        .to_string();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if ext != "md" && ext != "txt" {
        return Err("말투 파일은 .md 또는 .txt 파일만 업로드할 수 있습니다.".to_string());
    }
    let bytes = std::fs::read(path).map_err(|err| format!("말투 파일을 읽지 못했습니다: {err}"))?;
    if bytes.is_empty() || bytes.len() > BOT_TONE_FILE_MAX_BYTES {
        return Err("말투 파일은 1B 이상 64 KiB 이하만 지원합니다.".to_string());
    }
    let content = String::from_utf8(bytes)
        .map_err(|_| "UTF-8 텍스트 파일만 말투 파일로 업로드할 수 있습니다.".to_string())?;
    if content.trim().is_empty() {
        return Err("말투 파일 내용이 비어 있습니다.".to_string());
    }
    Ok((filename, content))
}

fn read_bot_skill_zip_file(path: &Path) -> Result<(String, String), String> {
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "스킬 ZIP 파일 이름을 확인할 수 없습니다.".to_string())?
        .to_string();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if ext != "zip" {
        return Err("스킬 패키지는 .zip 파일만 가져올 수 있습니다.".to_string());
    }
    let bytes =
        std::fs::read(path).map_err(|err| format!("스킬 ZIP 파일을 읽지 못했습니다: {err}"))?;
    if bytes.is_empty() || bytes.len() > BOT_SKILL_ZIP_MAX_BYTES {
        return Err("스킬 ZIP 파일은 1B 이상 2 MiB 이하만 지원합니다.".to_string());
    }
    Ok((filename, crate::composer::encode_base64(&bytes)))
}

#[cfg(test)]
mod bot_tone_picker_tests {
    use super::*;

    #[test]
    fn validates_bot_tone_files() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root =
            std::env::temp_dir().join(format!("bots-pane-tone-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&root).expect("temp dir");

        let bad_ext = root.join("tone.json");
        std::fs::write(&bad_ext, "{}").expect("write bad ext");
        assert!(read_bot_tone_file(&bad_ext).is_err());

        let too_big_tone = root.join("huge.md");
        std::fs::write(&too_big_tone, vec![b'a'; BOT_TONE_FILE_MAX_BYTES + 1]).expect("write big");
        assert!(read_bot_tone_file(&too_big_tone).is_err());

        let good_tone = root.join("polite-tone.md");
        std::fs::write(&good_tone, "항상 정중한 문체를 유지하세요.\n").expect("write tone");
        let (tone_name, tone_content) = read_bot_tone_file(&good_tone).expect("valid tone");
        assert_eq!(tone_name, "polite-tone.md");
        assert!(tone_content.contains("정중한 문체"));

        let bad_zip = root.join("skill.tar");
        std::fs::write(&bad_zip, b"PK\x05\x06").expect("write bad zip");
        assert!(read_bot_skill_zip_file(&bad_zip).is_err());

        let good_zip = root.join("my-skill.zip");
        std::fs::write(&good_zip, b"PK\x05\x06\x00\x00").expect("write zip");
        let (zip_name, zip_b64) = read_bot_skill_zip_file(&good_zip).expect("valid zip");
        assert_eq!(zip_name, "my-skill.zip");
        assert!(!zip_b64.is_empty());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn settling_a_room_send_keeps_drafts_that_were_not_submitted() {
        let none = HashMap::new();
        let parked = ("아직 보내지 않은 초안".to_string(), Vec::new());
        let sent = ("보낸 메시지".to_string(), Vec::new());

        let mut inline_choice = RoomDelivery {
            draft: Some(parked.clone()),
            ..Default::default()
        };
        inline_choice.settle_submitted(true, &[], &none);
        assert_eq!(
            inline_choice.draft.as_ref().map(|d| d.0.as_str()),
            Some("아직 보내지 않은 초안")
        );

        let mut saved = RoomDelivery {
            draft: Some(parked.clone()),
            submitted: Some(sent.clone()),
            ..Default::default()
        };
        saved.settle_submitted(true, &[], &none);
        assert_eq!(
            saved.draft.as_ref().map(|d| d.0.as_str()),
            Some("아직 보내지 않은 초안")
        );
        assert!(saved.submitted.is_none());

        let mut failed = RoomDelivery {
            submitted: Some(sent.clone()),
            ..Default::default()
        };
        failed.settle_submitted(false, &[], &none);
        assert_eq!(
            failed.draft.as_ref().map(|d| d.0.as_str()),
            Some("보낸 메시지")
        );
        assert!(failed.submitted.is_none());

        let mut failed_after_parking = RoomDelivery {
            draft: Some(parked),
            submitted: Some(sent),
            ..Default::default()
        };
        failed_after_parking.settle_submitted(false, &[], &none);
        assert_eq!(
            failed_after_parking.draft.as_ref().map(|d| d.0.as_str()),
            Some("아직 보내지 않은 초안")
        );
    }
}
