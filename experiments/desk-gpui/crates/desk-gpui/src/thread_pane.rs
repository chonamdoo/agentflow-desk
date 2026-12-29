#[path = "chat_send.rs"]
pub mod chat_send;
#[path = "dictation.rs"]
pub(crate) mod dictation;
#[path = "login_again.rs"]
pub(crate) mod login_again;
#[path = "moved_chat.rs"]
pub(crate) mod moved_chat;
#[path = "send_recovery.rs"]
mod send_recovery;
#[path = "session_tool_approvals.rs"]
pub mod session_tool_approvals;
#[path = "slash_commands.rs"]
pub mod slash_commands;
#[path = "turn_diff.rs"]
mod turn_diff;
use crate::secret_request_card::SecretRequestCard;
use crate::theme::{border, component_size, dim};
use crate::ui_components::{
    render_fill_column_clip, render_note_panel, render_ui_title_semibold, render_wrap_row_between,
    render_wrap_row_between_fit, render_wrap_row_between_tight_clamped,
};
use chat_send::{Chat, Origin, SendContent, SendFailure, SendIntent, SendOutbox};

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{
    ApprovalOutcome, FoldedApprovalDecision, FoldedApprovalRecord, FollowupSuggestion, GenUiField,
    GenUiKind, McpPreviewServer, QueuedMessageRecord, ResumableSessionEntry,
    SendMessageModelSelection, SessionContextUsageSummary, SessionFollowups,
    SessionToolApprovalRecord, SessionTranscriptExport, SessionWorkItem,
    SessionWorkItemHistoryEntry, SlashCommand, StartSessionRequest, SubagentControlCoordinator,
    SubagentParentProjection, SubagentStopContext, SubagentStopDenial, UpdateSessionRequest,
    is_fence_close, is_inline_report_entry, is_target_fence_info, parse_fence_open,
};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context,
    CursorStyle, DispatchPhase, Div, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    ExternalPaths, FocusHandle, Focusable, FontWeight, Hitbox, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, ListAlignment, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Rgba, ScrollHandle,
    ScrollWheelEvent, SharedString, Styled, StyledText, TextAlign, TextRun, UTF16Selection, Window,
    WrappedLine, actions, anchored, deferred, div, list, prelude::*, px, rgb, rgba, size,
};
use session_tool_approvals::{
    ToolApprovalCard, ToolApprovalFailure, ToolApprovalGate, ToolApprovalLoad, ToolApprovals,
    is_tool_approval_item,
};

use crate::a2ui_card_view::render_unstored_card;
use crate::completion_check;
use crate::composer::{
    ComposerAttachment, ComposerBuffer, ComposerChrome, ComposerDragState, ComposerSendButton,
    ComposerToolHost, CursorBlink, add_composer_attachments, add_composer_clipboard_images,
    append_inline_attachments_within_byte_limit, build_composer_text_runs, clamp_composer_scroll,
    cleanup_clipboard_temp_attachment, clipboard_item_images, composer_chrome,
    compute_wrapped_caret, drop_inline_attachments_within_byte_limit, estimate_wrapped_rows,
    hit_test_wrapped_lines, paint_wrapped_selection, prune_deferred_temp_paths,
    release_or_defer_temp_path, render_attach_button, render_composer_send_button,
    render_nara_attachment_strip, step_inline_history_removed_paths, visual_vertical_move_utf8,
};
use crate::evidence_decision_card::BlockProvenance;
use crate::genui_view::{
    CoreInlineBlock, GenUiCallbacks, GenUiChoiceHandler, GenUiClickProbe, GenUiFormSubmitHandler,
    GenUiLayoutProbe, GenUiRenderContext, GenUiToggleHandler, ResolvedInlineA2UiBlock,
    clear_form_draft_values, inline_a2ui_block_id, render_genui_block,
    resolve_host_inline_a2ui_block, resolve_inline_card_fallback_state,
};
use crate::icons::{IconName, icon_svg};
use crate::inbox_pane::{ApproveHandler, InboxItemView};
use crate::media_preview::{
    OpenImagePreviewHandler, OpenLoopbackUrlHandler, extract_chat_media_references,
    render_chat_image_gallery, render_chat_loopback_links,
};
use crate::model_picker::{
    AccountFooter, ModelPickerHandlers, ModelPickerNaraExtras, ModelPickerPopover, ModelSelection,
    PermissionFooter, PickerProvider, ResolvedModelSelection, format_picker_trigger_label_for_lang,
    normalize_selection, render_model_picker_anchored_overlay,
    render_model_picker_fallback_overlay, render_model_picker_popover_full,
    render_sized_model_picker_trigger_with_options,
};
use crate::selectable_text::{
    ChatTextSelection, ContextMenuTarget, SelectableLinkClickHandler, SelectableText,
    SharedChatTextSelection, context_menu_container, context_menu_divider, context_menu_header,
    context_menu_item, context_menu_section_label, excerpt_for_followup, make_block_id,
    matches_chat_search, render_copy_chip, render_labeled_copy_chip, selection_highlight_color,
};
use crate::task_pane::normalize_session_title;
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, amber_rimmed_card,
    badge_for_session_status, danger_pill_colors, primary_action_style, radius, space, spacing,
    status_badge, status_pill, thread_layout, type_scale,
};
use crate::todo_list::{self, TodoList};
use crate::ui_components::{
    BotMentionCandidate, ChildLayoutProbe, HoverPausableTimer, MentionSegment,
    UserMessageBubbleStyle, apply_at_mention, explain_inbox_approval_reason_ko,
    extract_at_mention_query, filter_mention_candidates, parse_mention_segments,
    probe_div_children, render_approval_reason_callout, render_block_scroll_viewport,
    render_bot_mention_popup, render_mcp_preview_tray, render_mono_tag_chip,
    render_pill_toggle_button, render_restart_recovery_card, render_secondary_button,
    render_user_message_bubble, render_user_message_with_mentions,
};
use crate::working_card::{
    WORKING_LATE_THRESHOLD_MS, WorkingCardCallbacks, WorkingCardData, WorkingDetails,
    WorkingFileEntry, WorkingHeaderKind, WorkingStage, WorkingStep, WorkingStepKind,
    WorkingVisualState, default_failed_note_with_code, default_late_note,
    default_stopped_note_with_reason, format_done_summary, render_working_card,
};
use slash_commands::{
    SIDE_CHAT_NEEDS_REPLY_REASON_KO, SIDE_CHAT_NESTED_REASON_KO, SideChatVerb, SlashSuggestion,
    apply_slash_command, build_slash_suggestions, compact_pending_chip_label,
    compact_pending_reason, compact_running_reason, extract_slash_command_query, is_compact_draft,
    parse_side_chat_draft, render_slash_command_popup,
};

pub use crate::theme::thread_layout::READING_MAX_WIDTH_PX as THREAD_READING_MAX_WIDTH_PX;
const THREAD_COMPOSER_FONT_SIZE_PX: f32 = type_scale::MESSAGE;
const THREAD_COMPOSER_LINE_HEIGHT_PX: f32 = crate::theme::voice_toolbar::LINE_HEIGHT;
const THREAD_COMPOSER_PAD_X_PX: f32 = 0.0;
const THREAD_COMPOSER_PAD_Y_PX: f32 = 0.0;
const THREAD_COMPOSER_MIN_HEIGHT_PX: f32 = crate::theme::component_size::CONTROL_LG;

actions!(
    desk_thread,
    [
        ComposerPaste,
        ThreadCopySelection,
        ThreadCutSelection,
        ThreadSelectAll,
        ThreadFindInChat
    ]
);

#[derive(Debug, Clone, PartialEq, Eq)]
struct SearchJumpAnchor {
    session_id: String,
    thread_id: String,
    anchor_item_id: String,
}

pub fn find_jump_anchor_row_index(
    items: &[ThreadItemView],
    item_thread_ids: &HashMap<String, String>,
    target_thread_id: &str,
    target_item_id: &str,
    show_completion_checks: bool,
) -> Option<(usize, String)> {
    let tid = target_thread_id.trim();
    let iid = target_item_id.trim();
    let visible: Vec<(usize, &ThreadItemView)> = items
        .iter()
        .filter(|item| is_visible_thread_item_for(item, show_completion_checks))
        .enumerate()
        .collect();
    if !iid.is_empty() {
        let hook_id = format!("hooks-{iid}");
        if !tid.is_empty()
            && let Some((ix, item)) = visible.iter().find(|(_, it)| {
                (it.id == iid || it.id == hook_id)
                    && item_thread_ids.get(&it.id).map(String::as_str) == Some(tid)
            })
        {
            return Some((*ix, item.id.clone()));
        }
        if let Some((ix, item)) = visible
            .iter()
            .find(|(_, it)| it.id == iid || it.id == hook_id)
        {
            return Some((*ix, item.id.clone()));
        }
    }
    if !tid.is_empty()
        && let Some((ix, item)) = visible
            .iter()
            .find(|(_, it)| item_thread_ids.get(&it.id).map(String::as_str) == Some(tid))
    {
        return Some((*ix, item.id.clone()));
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadItemView {
    pub id: String,
    pub badge: String,
    pub role_kind: ThreadRoleKind,
    pub body: String,
    pub meta: Option<String>,
    pub error_summary: Option<String>,
    pub file_evidence: Option<Arc<desk_protocol::file_evidence::FileEvidence>>,
    pub genui_blocks: Option<Arc<Vec<CoreInlineBlock>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadRoleKind {
    User,
    Assistant,
    Tool,
    HookSummary,
    Error,
    TodoList(Arc<TodoList>),
    CompletionCheck(Arc<desk_protocol::CompletionCheckItem>),
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MessageBlock {
    Prose(String),
    Heading {
        level: u8,
        text: String,
    },
    BulletList {
        ordered: bool,
        items: Vec<String>,
    },
    Blockquote(String),
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Code {
        lang: Option<String>,
        content: String,
        closed: bool,
    },
    A2UiSentinel {
        raw: String,
        closed: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSpan {
    Plain(String),
    Bold(String),
    Italic(String),
    Code(String),
    Link { label: String, target: String },
}

/// Validated target category for an inline Markdown link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownLinkTarget {
    ExternalHttps(String),
    LoopbackHttp(String),
    WorkspaceFile { path: String, line: Option<u32> },
    Rejected,
}

fn split_workspace_file_and_line(raw: &str) -> Option<(&str, Option<u32>)> {
    if raw.is_empty() || raw.contains('\\') || raw.contains('\0') {
        return None;
    }
    if let Some((head, tail)) = raw.rsplit_once(':') {
        let mut line_str = tail;
        if let Some((line_part, col_part)) = tail.split_once(':') {
            if !col_part.is_empty() && col_part.bytes().all(|b| b.is_ascii_digit()) {
                line_str = line_part;
            } else {
                return None;
            }
        }
        if let Some((start_part, end_part)) = line_str.split_once('-') {
            if !start_part.is_empty()
                && !end_part.is_empty()
                && start_part.bytes().all(|b| b.is_ascii_digit())
                && end_part.bytes().all(|b| b.is_ascii_digit())
            {
                let line = start_part.parse::<u32>().ok()?;
                return Some((head, Some(line)));
            }
            return None;
        }
        if !line_str.is_empty() && line_str.bytes().all(|b| b.is_ascii_digit()) {
            let line = line_str.parse::<u32>().ok()?;
            return Some((head, Some(line)));
        }
        return None;
    }
    Some((raw, None))
}

fn has_path_traversal(path_str: &str) -> bool {
    if path_str.starts_with('~') || path_str.contains('\\') || path_str.contains('\0') {
        return true;
    }
    Path::new(path_str)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
}

fn is_safe_workspace_text_file(path: &Path) -> bool {
    let has_bundle_component = path.components().any(|component| {
        let Some(name) = component.as_os_str().to_str() else {
            return true;
        };
        let lower = name.to_ascii_lowercase();
        lower.ends_with(".app")
            || lower.ends_with(".workflow")
            || lower.ends_with(".action")
            || lower.ends_with(".pkg")
            || lower.ends_with(".dmg")
    });
    if has_bundle_component {
        return false;
    }
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        return matches!(
            ext.to_ascii_lowercase().as_str(),
            "md" | "mdx"
                | "txt"
                | "rs"
                | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "json"
                | "jsonc"
                | "toml"
                | "yaml"
                | "yml"
                | "sql"
                | "kt"
                | "kts"
                | "java"
                | "swift"
                | "py"
                | "rb"
                | "go"
                | "c"
                | "h"
                | "cc"
                | "cpp"
                | "hpp"
                | "html"
                | "htm"
                | "css"
                | "scss"
                | "less"
                | "xml"
                | "svg"
                | "csv"
                | "tsv"
                | "log"
                | "ini"
                | "cfg"
                | "conf"
                | "lock"
                | "proto"
                | "graphql"
                | "gql"
                | "vue"
                | "svelte"
                | "dart"
                | "zig"
                | "nix"
                | "tf"
                | "hcl"
                | "mk"
                | "cmake"
                | "gradle"
                | "properties"
                | "gitignore"
                | "editorconfig"
        );
    }
    matches!(
        file_name.to_ascii_lowercase().as_str(),
        "readme"
            | "license"
            | "changelog"
            | "makefile"
            | "dockerfile"
            | "justfile"
            | "procfile"
            | "gemfile"
            | "rakefile"
            | "podfile"
            | "brewfile"
    )
}

fn parse_workspace_link_syntax(trimmed: &str) -> Option<(&str, Option<u32>)> {
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("://")
        || lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("file:")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
    {
        return None;
    }

    let (path_part, line) = split_workspace_file_and_line(trimmed)?;
    if path_part.is_empty()
        || path_part == "."
        || path_part == ".."
        || path_part.contains(':')
        || has_path_traversal(path_part)
    {
        return None;
    }

    let looks_like_file_path =
        path_part.starts_with('/') || path_part.contains('/') || path_part.contains('.');
    if !looks_like_file_path || !is_safe_workspace_text_file(Path::new(path_part)) {
        return None;
    }
    Some((path_part, line))
}

fn is_parseable_markdown_link_target(target: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") {
        let rest = &trimmed[8..];
        let host = rest
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .trim();
        return !host.is_empty() && !host.starts_with('.') && !host.contains('@');
    }
    if lower.starts_with("http://") {
        return crate::backend::is_allowed_local_browser_url(trimmed);
    }
    parse_workspace_link_syntax(trimmed).is_some()
}

/// Classifies and validates a Markdown link target, failing closed when `workspace_root` is missing or the file is unsafe.
pub fn classify_markdown_link_target(
    target: &str,
    workspace_root: Option<&Path>,
) -> MarkdownLinkTarget {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return MarkdownLinkTarget::Rejected;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") {
        let rest = &trimmed[8..];
        let host = rest
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .trim();
        if host.is_empty() || host.starts_with('.') || host.contains('@') {
            return MarkdownLinkTarget::Rejected;
        }
        return MarkdownLinkTarget::ExternalHttps(trimmed.to_string());
    }

    if lower.starts_with("http://") {
        if crate::backend::is_allowed_local_browser_url(trimmed) {
            return MarkdownLinkTarget::LoopbackHttp(trimmed.to_string());
        }
        return MarkdownLinkTarget::Rejected;
    }

    let Some((path_part, line)) = parse_workspace_link_syntax(trimmed) else {
        return MarkdownLinkTarget::Rejected;
    };
    let Some(root) = workspace_root else {
        return MarkdownLinkTarget::Rejected;
    };

    let candidate = if Path::new(path_part).is_absolute() {
        PathBuf::from(path_part)
    } else {
        root.join(path_part)
    };
    if !candidate.starts_with(root) || !is_safe_workspace_text_file(&candidate) {
        return MarkdownLinkTarget::Rejected;
    }
    if let (Ok(canon_root), Ok(canon_candidate)) = (root.canonicalize(), candidate.canonicalize())
        && (!canon_candidate.starts_with(&canon_root)
            || !is_safe_workspace_text_file(&canon_candidate))
    {
        return MarkdownLinkTarget::Rejected;
    }
    MarkdownLinkTarget::WorkspaceFile {
        path: candidate.to_string_lossy().into_owned(),
        line,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkspaceFileRevealOs {
    MacOs,
    Windows,
    Linux,
}

impl WorkspaceFileRevealOs {
    fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkspaceRevealCommand {
    program: &'static str,
    args: Vec<std::ffi::OsString>,
}

fn strip_windows_verbatim_prefix(path: &std::ffi::OsStr) -> std::ffi::OsString {
    if let Some(raw) = path.to_str() {
        if let Some(unc_tail) = raw.strip_prefix(r"\\?\UNC\") {
            return std::ffi::OsString::from(format!(r"\\{unc_tail}"));
        }
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return std::ffi::OsString::from(stripped);
        }
    }
    path.to_os_string()
}

fn build_workspace_file_reveal_command(
    target_path: &Path,
    workspace_root: &Path,
    os: WorkspaceFileRevealOs,
) -> Option<WorkspaceRevealCommand> {
    let canon_root = workspace_root.canonicalize().ok()?;
    let canon_target = target_path.canonicalize().ok()?;
    if !canon_target.is_file()
        || !canon_target.starts_with(&canon_root)
        || !is_safe_workspace_text_file(&canon_target)
    {
        return None;
    }
    match os {
        WorkspaceFileRevealOs::MacOs => Some(WorkspaceRevealCommand {
            program: "open",
            args: vec![
                std::ffi::OsString::from("-R"),
                std::ffi::OsString::from("--"),
                canon_target.into_os_string(),
            ],
        }),
        WorkspaceFileRevealOs::Windows => {
            let explorer_target = strip_windows_verbatim_prefix(canon_target.as_os_str());
            let mut select_arg = std::ffi::OsString::from("/select,");
            select_arg.push(explorer_target);
            Some(WorkspaceRevealCommand {
                program: "explorer",
                args: vec![select_arg],
            })
        }
        WorkspaceFileRevealOs::Linux => {
            let parent_dir = canon_target.parent()?;
            if !parent_dir.is_dir() || !parent_dir.starts_with(&canon_root) {
                return None;
            }
            Some(WorkspaceRevealCommand {
                program: "xdg-open",
                args: vec![parent_dir.as_os_str().to_os_string()],
            })
        }
    }
}

/// Opens a validated Markdown link target safely, revealing workspace text files without executing them.
pub fn open_safe_markdown_link(
    target: &str,
    workspace_root: Option<&Path>,
    on_open_loopback: Option<&OpenLoopbackUrlHandler>,
    cx: &mut App,
) -> bool {
    match classify_markdown_link_target(target, workspace_root) {
        MarkdownLinkTarget::ExternalHttps(url) => {
            cx.open_url(&url);
            true
        }
        MarkdownLinkTarget::LoopbackHttp(url) => {
            if let Some(cb) = on_open_loopback {
                cb(url);
            } else {
                cx.open_url(&url);
            }
            true
        }
        MarkdownLinkTarget::WorkspaceFile { path, .. } => {
            let Some(root) = workspace_root else {
                return false;
            };
            let Some(cmd) = build_workspace_file_reveal_command(
                Path::new(&path),
                root,
                WorkspaceFileRevealOs::current(),
            ) else {
                return false;
            };
            std::process::Command::new(cmd.program)
                .args(cmd.args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .is_ok()
        }
        MarkdownLinkTarget::Rejected => false,
    }
}

fn parse_markdown_link_prefix(rest: &str) -> Option<(&str, &str, usize)> {
    let after_open = rest.strip_prefix('[')?;
    let close_bracket = after_open.find(']')?;
    let label = &after_open[..close_bracket];
    if label.is_empty() || label.contains('\n') || label.contains('[') {
        return None;
    }
    let after_bracket = &after_open[close_bracket + 1..];
    let after_paren = after_bracket.strip_prefix('(')?;
    let mut depth = 0usize;
    let mut close_paren = None;
    for (idx, ch) in after_paren.char_indices() {
        match ch {
            '\n' | '\r' => return None,
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    close_paren = Some(idx);
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    let close_paren = close_paren?;
    let target = &after_paren[..close_paren];
    if target.trim().is_empty() {
        return None;
    }
    let consumed = 1 + close_bracket + 1 + 1 + close_paren + 1;
    Some((label, target, consumed))
}

pub fn parse_inline_markdown(input: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut plain_buf = String::new();
    let mut rest = input;

    while !rest.is_empty() {
        if let Some(after_tick) = rest.strip_prefix('`') {
            if let Some(close_ix) = after_tick.find('`')
                && close_ix > 0
            {
                if !plain_buf.is_empty() {
                    spans.push(InlineSpan::Plain(std::mem::take(&mut plain_buf)));
                }
                spans.push(InlineSpan::Code(after_tick[..close_ix].to_string()));
                rest = &after_tick[close_ix + 1..];
                continue;
            }
            plain_buf.push('`');
            rest = after_tick;
            continue;
        }

        if rest.starts_with('[') {
            if let Some((label, target, consumed)) = parse_markdown_link_prefix(rest) {
                let target_trimmed = target.trim();
                if is_parseable_markdown_link_target(target_trimmed) {
                    if !plain_buf.is_empty() {
                        spans.push(InlineSpan::Plain(std::mem::take(&mut plain_buf)));
                    }
                    spans.push(InlineSpan::Link {
                        label: label.to_string(),
                        target: target_trimmed.to_string(),
                    });
                } else {
                    plain_buf.push_str(label);
                }
                rest = &rest[consumed..];
                continue;
            }
            plain_buf.push('[');
            rest = &rest[1..];
            continue;
        }

        if let Some(after_bold) = rest.strip_prefix("**") {
            if let Some(close_ix) = find_closing_double_asterisk(after_bold)
                && close_ix > 0
            {
                if !plain_buf.is_empty() {
                    spans.push(InlineSpan::Plain(std::mem::take(&mut plain_buf)));
                }
                spans.push(InlineSpan::Bold(after_bold[..close_ix].to_string()));
                rest = &after_bold[close_ix + 2..];
                continue;
            }
            plain_buf.push_str("**");
            rest = after_bold;
            continue;
        }

        if let Some(after_italic) = rest.strip_prefix('*') {
            let can_open =
                !after_italic.is_empty() && !after_italic.starts_with(char::is_whitespace);
            if can_open && let Some(close_ix) = find_closing_single_asterisk(after_italic) {
                if !plain_buf.is_empty() {
                    spans.push(InlineSpan::Plain(std::mem::take(&mut plain_buf)));
                }
                spans.push(InlineSpan::Italic(after_italic[..close_ix].to_string()));
                rest = &after_italic[close_ix + 1..];
                continue;
            }
            plain_buf.push('*');
            rest = after_italic;
            continue;
        }

        let next_special = rest
            .char_indices()
            .skip(1)
            .find(|(_, ch)| matches!(*ch, '`' | '*' | '['))
            .map(|(ix, _)| ix)
            .unwrap_or(rest.len());
        plain_buf.push_str(&rest[..next_special]);
        rest = &rest[next_special..];
    }

    if !plain_buf.is_empty() || spans.is_empty() {
        spans.push(InlineSpan::Plain(plain_buf));
    }
    spans
}

fn find_closing_double_asterisk(after_open: &str) -> Option<usize> {
    let bytes = after_open.as_bytes();
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'*' && bytes[i + 1] == b'*' {
            if i + 2 < bytes.len() && bytes[i + 2] == b'*' {
                i += 1;
                continue;
            }
            return Some(i);
        }
        let ch_len = after_open[i..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
        i += ch_len;
    }
    None
}

fn find_closing_single_asterisk(after_open: &str) -> Option<usize> {
    let bytes = after_open.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'*' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                i += 2;
                continue;
            }
            if i > 0 && !after_open[..i].ends_with(char::is_whitespace) {
                return Some(i);
            }
        }
        let ch_len = after_open[i..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
        i += ch_len;
    }
    None
}

pub type MarkdownLinkSpan = (Range<usize>, String);

pub fn build_inline_markdown_runs_with_links(
    input: &str,
    palette: &'static ThemePalette,
    base_color: Rgba,
    code_bg: Rgba,
) -> (String, Vec<TextRun>, Vec<MarkdownLinkSpan>) {
    let spans = parse_inline_markdown(input);
    let mut text = String::with_capacity(input.len());
    let mut runs = Vec::with_capacity(spans.len());
    let mut link_ranges = Vec::new();

    let plain_font = gpui::font(".SystemUIFont");
    let mut bold_font = gpui::font(".SystemUIFont");
    bold_font.weight = FontWeight::BOLD;
    let mut italic_font = gpui::font(".SystemUIFont");
    italic_font.style = gpui::FontStyle::Italic;
    let mut code_font = gpui::font(crate::theme::MONO_FONT_FAMILY);
    code_font.weight = FontWeight::MEDIUM;
    let mut link_font = gpui::font(".SystemUIFont");
    link_font.weight = FontWeight::MEDIUM;

    for span in spans {
        match span {
            InlineSpan::Plain(s) => {
                if s.is_empty() {
                    continue;
                }
                text.push_str(&s);
                runs.push(TextRun {
                    len: s.len(),
                    font: plain_font.clone(),
                    color: base_color.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            InlineSpan::Bold(s) => {
                if s.is_empty() {
                    continue;
                }
                text.push_str(&s);
                runs.push(TextRun {
                    len: s.len(),
                    font: bold_font.clone(),
                    color: rgb(palette.fg).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            InlineSpan::Italic(s) => {
                if s.is_empty() {
                    continue;
                }
                text.push_str(&s);
                runs.push(TextRun {
                    len: s.len(),
                    font: italic_font.clone(),
                    color: base_color.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            InlineSpan::Code(s) => {
                if s.is_empty() {
                    continue;
                }
                let bg = (code_bg.a > 0.0).then(|| code_bg.into());
                let rendered = if bg.is_some() { format!(" {s} ") } else { s };
                text.push_str(&rendered);
                runs.push(TextRun {
                    len: rendered.len(),
                    font: code_font.clone(),
                    color: rgb(palette.ember).into(),
                    background_color: bg,
                    underline: None,
                    strikethrough: None,
                });
            }
            InlineSpan::Link { label, target } => {
                if label.is_empty() {
                    continue;
                }
                let start = text.len();
                text.push_str(&label);
                let end = text.len();
                link_ranges.push((start..end, target));
                let link_color = rgb(palette.running);
                runs.push(TextRun {
                    len: label.len(),
                    font: link_font.clone(),
                    color: link_color.into(),
                    background_color: None,
                    underline: Some(gpui::UnderlineStyle {
                        thickness: px(border::HAIRLINE),
                        color: Some(link_color.into()),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
        }
    }

    if text.is_empty() {
        runs.clear();
        link_ranges.clear();
    }

    (text, runs, link_ranges)
}

#[cfg(test)]
pub fn build_inline_markdown_runs(
    input: &str,
    palette: &'static ThemePalette,
    base_color: Rgba,
    code_bg: Rgba,
) -> (String, Vec<TextRun>) {
    let (text, runs, _) =
        build_inline_markdown_runs_with_links(input, palette, base_color, code_bg);
    (text, runs)
}

pub fn render_inline_markdown_with_links(
    input: &str,
    palette: &'static ThemePalette,
    base_color: Rgba,
    code_bg: Rgba,
) -> (StyledText, Vec<MarkdownLinkSpan>) {
    let (text, runs, links) =
        build_inline_markdown_runs_with_links(input, palette, base_color, code_bg);
    let styled = if runs.is_empty() {
        StyledText::new(text)
    } else {
        StyledText::new(text).with_runs(runs)
    };
    (styled, links)
}

pub fn render_inline_markdown(
    input: &str,
    palette: &'static ThemePalette,
    base_color: Rgba,
    code_bg: Rgba,
) -> StyledText {
    render_inline_markdown_with_links(input, palette, base_color, code_bg).0
}

/// Shared typography and color tokens for SSOT Markdown block rendering.
#[derive(Clone, Copy)]
pub struct MarkdownBlockStyle {
    pub palette: &'static ThemePalette,
    pub base_color: Rgba,
    pub code_bg: Rgba,
    pub text_size_px: f32,
    pub line_height_px: f32,
}

impl MarkdownBlockStyle {
    pub(crate) fn message(palette: &'static ThemePalette, base_color: Rgba, code_bg: Rgba) -> Self {
        Self {
            palette,
            base_color,
            code_bg,
            text_size_px: type_scale::MESSAGE,
            line_height_px: type_scale::LH_MESSAGE,
        }
    }
}

/// Shared selection, link-handling, and monotonic block-ID context for Markdown block rendering.
#[derive(Clone)]
pub struct MarkdownBlockTextCtx {
    pub card_ix: usize,
    pub section: u8,
    pub next_block_seq: std::rc::Rc<std::cell::Cell<usize>>,
    pub selection: SharedChatTextSelection,
    pub focus_handle: FocusHandle,
    pub on_click_link: Option<SelectableLinkClickHandler>,
}

/// Allocates the next monotonically increasing `SelectableText` block ID for a card section.
pub fn allocate_markdown_block_id(
    card_ix: usize,
    section: u8,
    counter: &std::cell::Cell<usize>,
) -> u64 {
    let seq = counter.get();
    counter.set(seq.saturating_add(1));
    make_block_id(card_ix, section, seq)
}

impl MarkdownBlockTextCtx {
    pub fn new_counter() -> std::rc::Rc<std::cell::Cell<usize>> {
        std::rc::Rc::new(std::cell::Cell::new(0))
    }

    pub fn next_block_id(&self) -> u64 {
        allocate_markdown_block_id(self.card_ix, self.section, &self.next_block_seq)
    }
}

/// Renders a Markdown heading block (`#`..`######`) with optional selectable text and clickable links.
pub fn render_markdown_heading_block(
    level: u8,
    text: &str,
    style: MarkdownBlockStyle,
    text_ctx: Option<&MarkdownBlockTextCtx>,
) -> Div {
    let palette = style.palette;
    let (size_px, line_px, weight, bottom_border) = match level {
        1 => (16.5, 24.0, FontWeight::BOLD, true),
        2 => (15.0, 22.0, FontWeight::BOLD, false),
        3 => (13.8, 20.5, FontWeight::SEMIBOLD, false),
        _ => (13.0, 19.5, FontWeight::SEMIBOLD, false),
    };
    let mut heading = div()
        .w_full()
        .min_w(px(dim::legacy::D120))
        .pt(px(space::S0_5U))
        .text_size(px(size_px))
        .line_height(px(line_px))
        .font_weight(weight)
        .text_color(rgb(palette.fg));
    if bottom_border {
        heading = heading
            .pb(px(space::S1U))
            .border_b_1()
            .border_color(rgba(palette.line));
    }
    let child = if let Some(ctx) = text_ctx {
        let (styled, links) =
            render_inline_markdown_with_links(text, palette, rgb(palette.fg), style.code_bg);
        SelectableText::new(
            ctx.next_block_id(),
            styled,
            ctx.selection.clone(),
            ctx.focus_handle.clone(),
            palette.mode,
        )
        .with_links(links, ctx.on_click_link.clone())
        .into_any_element()
    } else {
        render_inline_markdown(text, palette, rgb(palette.fg), style.code_bg).into_any_element()
    };
    heading.child(child)
}

/// Renders an ordered or unordered Markdown list block with non-crushed rows and optional selectable links.
pub fn render_markdown_list_block(
    ordered: bool,
    items: &[String],
    style: MarkdownBlockStyle,
    text_ctx: Option<&MarkdownBlockTextCtx>,
) -> Div {
    let palette = style.palette;
    let mut list = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .pl(px(space::S1U));
    for (item_ix, item) in items.iter().enumerate() {
        let marker = if ordered {
            format!("{}.", item_ix + 1)
        } else {
            "•".to_string()
        };
        let row_child = if let Some(ctx) = text_ctx {
            let (styled, links) =
                render_inline_markdown_with_links(item, palette, style.base_color, style.code_bg);
            SelectableText::new(
                ctx.next_block_id(),
                styled,
                ctx.selection.clone(),
                ctx.focus_handle.clone(),
                palette.mode,
            )
            .with_links(links, ctx.on_click_link.clone())
            .into_any_element()
        } else {
            render_inline_markdown(item, palette, style.base_color, style.code_bg)
                .into_any_element()
        };
        list = list.child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(space::S1_5U))
                .text_size(px(style.text_size_px))
                .line_height(px(style.line_height_px))
                .text_color(style.base_color)
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb(palette.fg3))
                        .font_weight(FontWeight::MEDIUM)
                        .child(marker),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D120))
                        .max_w_full()
                        .child(row_child),
                ),
        );
    }
    list
}

/// Renders a Markdown blockquote block with left accent rail and optional selectable inline spans.
pub fn render_markdown_blockquote_block(
    quote: &str,
    style: MarkdownBlockStyle,
    text_ctx: Option<&MarkdownBlockTextCtx>,
) -> Div {
    let palette = style.palette;
    let child = if let Some(ctx) = text_ctx {
        let (styled, links) =
            render_inline_markdown_with_links(quote, palette, rgb(palette.fg2), style.code_bg);
        SelectableText::new(
            ctx.next_block_id(),
            styled,
            ctx.selection.clone(),
            ctx.focus_handle.clone(),
            palette.mode,
        )
        .with_links(links, ctx.on_click_link.clone())
        .into_any_element()
    } else {
        render_inline_markdown(quote, palette, rgb(palette.fg2), style.code_bg).into_any_element()
    };
    div()
        .w_full()
        .min_w(px(dim::legacy::D120))
        .pl(px(space::S2_5U))
        .py(px(space::legacy::PX3))
        .border_l(px(border::THICK))
        .border_color(rgba(palette.line2))
        .text_size(px(style.text_size_px))
        .line_height(px(style.line_height_px))
        .text_color(rgb(palette.fg2))
        .child(child)
}

/// Renders the inner GFM table box with non-crushed column minimums (`108px` per column).
pub fn render_markdown_table_inner(
    headers: &[String],
    rows: &[Vec<String>],
    style: MarkdownBlockStyle,
    text_ctx: Option<&MarkdownBlockTextCtx>,
) -> Div {
    let palette = style.palette;
    let code_bg = style.code_bg;
    let col_count = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    let min_table_w = (col_count as f32) * 108.0;
    let mut table_box = div()
        .w_full()
        .min_w(px(min_table_w))
        .flex()
        .flex_col()
        .rounded(px(radius::MD))
        .overflow_hidden()
        .border_1()
        .border_color(rgba(palette.line))
        .bg(rgb(palette.sunk));

    if !headers.is_empty() {
        let mut header_row = div()
            .w_full()
            .min_w(px(min_table_w))
            .flex()
            .flex_row()
            .bg(rgb(palette.s2))
            .border_b_1()
            .border_color(rgba(palette.line));
        for header in headers {
            let cell_child = if let Some(ctx) = text_ctx {
                let (styled, links) =
                    render_inline_markdown_with_links(header, palette, rgb(palette.fg3), code_bg);
                SelectableText::new(
                    ctx.next_block_id(),
                    styled,
                    ctx.selection.clone(),
                    ctx.focus_handle.clone(),
                    palette.mode,
                )
                .with_links(links, ctx.on_click_link.clone())
                .into_any_element()
            } else {
                render_inline_markdown(header, palette, rgb(palette.fg3), code_bg)
                    .into_any_element()
            };
            header_row = header_row.child(
                div()
                    .flex_1()
                    .min_w(px(dim::legacy::D108))
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child(cell_child),
            );
        }
        table_box = table_box.child(header_row);
    }

    for (row_idx, row) in rows.iter().enumerate() {
        let mut row_el =
            div()
                .w_full()
                .min_w(px(min_table_w))
                .flex()
                .flex_row()
                .bg(if row_idx % 2 == 1 {
                    rgb(palette.s1)
                } else {
                    rgb(palette.sunk)
                });
        if row_idx + 1 < rows.len() {
            row_el = row_el.border_b_1().border_color(rgba(palette.line));
        }
        for (col_ix, cell) in row.iter().enumerate() {
            let cell_color = if col_ix == 0 {
                rgb(palette.fg)
            } else {
                rgb(palette.fg2)
            };
            let cell_child = if let Some(ctx) = text_ctx {
                let (styled, links) =
                    render_inline_markdown_with_links(cell, palette, cell_color, code_bg);
                SelectableText::new(
                    ctx.next_block_id(),
                    styled,
                    ctx.selection.clone(),
                    ctx.focus_handle.clone(),
                    palette.mode,
                )
                .with_links(links, ctx.on_click_link.clone())
                .into_any_element()
            } else {
                render_inline_markdown(cell, palette, cell_color, code_bg).into_any_element()
            };
            row_el = row_el.child(
                div()
                    .flex_1()
                    .min_w(px(dim::legacy::D108))
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(cell_color)
                    .child(cell_child),
            );
        }
        table_box = table_box.child(row_el);
    }

    table_box
}

/// Renders a GFM table reusing `genui_view.rs` table tokens with horizontal scroll and non-crushed columns.
pub fn render_markdown_table_block(
    scroll_id: impl Into<ElementId>,
    headers: &[String],
    rows: &[Vec<String>],
    style: MarkdownBlockStyle,
    text_ctx: Option<&MarkdownBlockTextCtx>,
) -> gpui::Stateful<Div> {
    let table_box = render_markdown_table_inner(headers, rows, style, text_ctx);
    div()
        .id(scroll_id)
        .w_full()
        .overflow_x_scroll()
        .child(table_box)
}

pub fn is_session_halted(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "" | "loading"
            | "stopped"
            | "completed"
            | "done"
            | "closed"
            | "aborted"
            | "cancelled"
            | "failed"
            | "error"
            | "interrupted"
    )
}

pub fn can_interrupt_session(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "active" | "working" | "running" | "busy" | "starting" | "queued"
    )
}

pub fn can_stop_session(status: &str) -> bool {
    !is_session_halted(status)
}

pub type SendMessageHandler = Arc<dyn Fn(Arc<SendIntent>) + Send + Sync>;
pub type InterruptHandler = Arc<dyn Fn() + Send + Sync>;
pub type StopSessionHandler = Arc<dyn Fn() + Send + Sync>;
pub type ThreadContextActionHandler = Arc<dyn Fn() + Send + Sync>;

pub fn new_task_empty_copy(project_name: Option<&str>) -> (String, &'static str) {
    match project_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => (
            format!("{name} · 새 작업"),
            "새 작업 — 이 프로젝트 PM에게 할 일을 입력하면 바로 시작합니다.",
        ),
        None => (
            "새 작업".to_string(),
            "새 작업 — PM에게 할 일을 입력하면 바로 시작합니다.",
        ),
    }
}

const DRAFT_A2UI_SCOPE: &str = "__draft__";
const MAX_THREAD_A2UI_SESSIONS: usize = 64;
const MAX_THREAD_WORK_ITEMS_ORDER_SESSIONS: usize = 64;
const MAX_THREAD_SAVED_COMPOSER_ORIGINS: usize = 32;

fn touch_bounded_session_map_with_cap<'a, V: Default>(
    map: &'a mut HashMap<String, V>,
    order: &mut std::collections::VecDeque<String>,
    scope: &str,
    max_entries: usize,
) -> &'a mut V {
    order.retain(|s| s != scope);
    order.push_back(scope.to_string());
    if !map.contains_key(scope) {
        while map.len() >= max_entries {
            let Some(oldest) = order.pop_front() else {
                break;
            };
            if oldest == scope {
                continue;
            }
            map.remove(&oldest);
        }
    }
    map.entry(scope.to_string()).or_default()
}

fn touch_bounded_session_map<'a, V: Default>(
    map: &'a mut HashMap<String, V>,
    order: &mut std::collections::VecDeque<String>,
    scope: &str,
) -> &'a mut V {
    touch_bounded_session_map_with_cap(map, order, scope, MAX_THREAD_A2UI_SESSIONS)
}

fn a2ui_scope_key(session_id: Option<&str>) -> String {
    session_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DRAFT_A2UI_SCOPE)
        .to_string()
}

fn format_a2ui_form_reply(
    title: &str,
    fields: &[GenUiField],
    values: &HashMap<String, String>,
) -> Result<(String, String), String> {
    let mut lines = Vec::new();
    let mut summary_parts = Vec::new();
    for field in fields {
        let label = {
            let trimmed = field.label.trim();
            if trimmed.is_empty() {
                field.id.as_str()
            } else {
                trimmed
            }
        };
        let raw = values
            .get(&field.id)
            .map(String::as_str)
            .unwrap_or(field.value.as_str())
            .trim();
        if field.required && raw.is_empty() {
            return Err(format!("필수 입력 항목을 입력해 주세요: {label}"));
        }
        if !raw.is_empty() {
            lines.push(format!("{label}: {raw}"));
            summary_parts.push(format!("{label}: {raw}"));
        }
    }
    if lines.is_empty() {
        return Err("입력된 항목이 없습니다.".to_string());
    }
    let summary = summary_parts.join(" · ");
    let trimmed_title = title.trim();
    let reply_text = if trimmed_title.is_empty() {
        lines.join("\n")
    } else {
        format!("{trimmed_title}\n{}", lines.join("\n"))
    };
    Ok((summary, reply_text))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingA2uiSubmit {
    scope: String,
    block_id: String,
    sent_text: String,
    done_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum A2uiSubmitOutcome {
    Unrelated,
    Failed { scope: String, block_id: String },
    Sent(PendingA2uiSubmit),
}

fn resolve_a2ui_submit(
    pending: &mut Option<PendingA2uiSubmit>,
    failed: bool,
    sent_text: &str,
) -> A2uiSubmitOutcome {
    if pending.as_ref().is_none_or(|p| p.sent_text != sent_text) {
        return A2uiSubmitOutcome::Unrelated;
    }
    let Some(done) = pending.take() else {
        return A2uiSubmitOutcome::Unrelated;
    };
    if failed {
        A2uiSubmitOutcome::Failed {
            scope: done.scope,
            block_id: done.block_id,
        }
    } else {
        A2uiSubmitOutcome::Sent(done)
    }
}

enum A2UiThreadAction {
    SelectChoice {
        session_id: Option<String>,
        block_id: String,
        label: String,
    },
    SubmitForm {
        session_id: Option<String>,
        block_id: String,
        title: String,
        fields: Vec<GenUiField>,
        values: HashMap<String, String>,
    },
    Toggle {
        session_id: Option<String>,
        block_id: String,
        toggle_id: String,
        enabled: bool,
    },
    ValidationError {
        session_id: Option<String>,
        message: String,
    },
    QuestionDockToggleOption {
        option_id: String,
    },
    QuestionDockStep {
        delta: isize,
    },
    QuestionDockToggleCollapse,
    QuestionDockSubmit,
    QuestionDockStop,
}

type MessageModelResolver = dyn Fn(
    Option<&str>,
    &str,
    &ModelSelection,
    &[PickerProvider],
) -> Option<SendMessageModelSelection>;

type ModelChangeHandler = Arc<dyn Fn(Option<String>, ModelSelection) + Send + Sync>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum PickerScope {
    #[default]
    Home,
    Project(String),
    Session(String),
}

#[derive(Default)]
struct ThreadModelPickerController {
    scope: PickerScope,
    choices: HashMap<PickerScope, Option<ModelSelection>>,
    awaiting_catalog: bool,
    on_change_model: Option<ModelChangeHandler>,
    provider_registry: desk_protocol::ProviderRegistry,
    picker_providers: Vec<PickerProvider>,
    auth_needed_providers: HashSet<String>,
    model_selection: Option<ModelSelection>,
    resolved_model: Option<ResolvedModelSelection>,
    model_picker_open: bool,
    model_picker_tab_provider: Option<String>,
    lock_provider_for_session: bool,
}

impl ThreadModelPickerController {
    fn selection_available(&self) -> bool {
        !self.awaiting_catalog && !matches!(self.choices.get(&self.scope), Some(None))
    }

    fn can_resume(&self, rendered: &PickerScope, session: &str) -> bool {
        &self.scope == rendered
            && self.selection_available()
            && !matches!(
                self.choices.get(&PickerScope::Session(session.to_owned())),
                Some(None)
            )
    }

    fn receive_catalog(
        &mut self,
        providers: Option<Vec<PickerProvider>>,
        selection: Option<ModelSelection>,
        locked: bool,
    ) -> bool {
        if let Some(providers) = providers {
            let pending = std::mem::take(&mut self.awaiting_catalog);
            self.set_state(providers, selection, locked) || pending
        } else {
            let waiting = selection.is_some();
            let changed = self.awaiting_catalog != waiting || self.model_selection != selection;
            self.awaiting_catalog = waiting;
            self.model_selection = selection;
            changed
        }
    }

    fn selected_provider_lacks_read_only(&self) -> bool {
        self.model_selection
            .as_ref()
            .is_some_and(|sel| !self.provider_registry.supports_read_only(&sel.provider))
    }

    fn read_only_unsupported_providers(&self) -> HashSet<String> {
        self.picker_providers
            .iter()
            .filter(|p| !self.provider_registry.supports_read_only(&p.id))
            .map(|p| p.id.clone())
            .collect()
    }

    fn set_state(
        &mut self,
        providers: Vec<PickerProvider>,
        selection: Option<ModelSelection>,
        lock_provider_for_session: bool,
    ) -> bool {
        let catalog_changed = self.picker_providers != providers;
        if catalog_changed {
            for choice in self.choices.values_mut() {
                if let Some(sel) = choice
                    && !providers.iter().any(|provider| {
                        provider.id == sel.provider
                            && sel.model.as_deref().is_none_or(|id| {
                                id.trim().is_empty()
                                    || crate::model_picker::resolve_selected_model(
                                        provider,
                                        Some(id),
                                    )
                                    .is_some()
                            })
                    })
                {
                    *choice = None;
                }
            }
        }
        let normalized = selection.map(|sel| {
            let valid = normalize_selection(&providers, &sel, true);
            if self.selection_available() && self.choices.get(&self.scope) != Some(&valid) {
                self.choices.insert(self.scope.clone(), valid.clone());
            }
            valid.unwrap_or(sel)
        });
        let selection_changed = self.model_selection != normalized;
        let tab_valid = self
            .model_picker_tab_provider
            .as_deref()
            .is_some_and(|tab| {
                if tab == crate::model_picker::FAVORITES_TAB_ID || providers.is_empty() {
                    true
                } else {
                    providers.iter().any(|p| p.id == tab)
                }
            });
        let needs_tab_sync = !providers.is_empty() && (selection_changed || !tab_valid);
        let unchanged = !catalog_changed
            && !selection_changed
            && self.lock_provider_for_session == lock_provider_for_session
            && !needs_tab_sync;
        if unchanged {
            return false;
        }
        self.picker_providers = providers;
        self.model_selection = normalized;
        self.lock_provider_for_session = lock_provider_for_session;
        let on_favorites_tab = !lock_provider_for_session
            && self.model_picker_tab_provider.as_deref()
                == Some(crate::model_picker::FAVORITES_TAB_ID);
        if !self.picker_providers.is_empty() {
            if (!on_favorites_tab && selection_changed) || !tab_valid || lock_provider_for_session {
                self.model_picker_tab_provider = self
                    .model_selection
                    .as_ref()
                    .map(|sel| sel.provider.clone())
                    .filter(|pid| self.picker_providers.iter().any(|p| &p.id == pid))
                    .or_else(|| self.picker_providers.first().map(|p| p.id.clone()));
            }
        } else if let Some(sel) = &self.model_selection {
            self.model_picker_tab_provider = Some(sel.provider.clone());
        }
        true
    }

    fn toggle(&mut self) {
        if self.model_picker_open {
            self.model_picker_open = false;
        } else {
            self.model_picker_open = true;
            self.model_picker_tab_provider = self
                .model_selection
                .as_ref()
                .map(|sel| sel.provider.clone())
                .filter(|pid| self.picker_providers.iter().any(|p| &p.id == pid))
                .or_else(|| self.picker_providers.first().map(|p| p.id.clone()))
                .or_else(|| {
                    self.model_selection
                        .as_ref()
                        .map(|sel| sel.provider.clone())
                });
        }
    }

    fn close(&mut self) -> bool {
        if self.model_picker_open {
            self.model_picker_open = false;
            true
        } else {
            false
        }
    }

    fn switch_tab(&mut self, provider_id: String) -> bool {
        if self.lock_provider_for_session {
            return false;
        }
        self.model_picker_tab_provider = Some(provider_id);
        true
    }

    fn select_option(&mut self, session_id: Option<String>, next: ModelSelection) {
        let Some(normalized) = normalize_selection(&self.picker_providers, &next, true) else {
            self.model_picker_open = false;
            return;
        };
        self.choices
            .insert(self.scope.clone(), Some(normalized.clone()));
        self.model_selection = Some(normalized.clone());
        self.model_picker_tab_provider = Some(normalized.provider.clone());
        self.model_picker_open = false;
        if let Some(cb) = &self.on_change_model {
            cb(session_id, normalized);
        }
    }
}

pub(crate) struct InspectWorkflow(pub Option<String>);

impl gpui::EventEmitter<InspectWorkflow> for ThreadPane {}

pub(crate) struct ModelPickerSelectionUpdated;

impl gpui::EventEmitter<ModelPickerSelectionUpdated> for ThreadPane {}

pub(crate) struct ModelPickerResetToDefault;

impl gpui::EventEmitter<ModelPickerResetToDefault> for ThreadPane {}

fn is_workflow_lookup(text: &str) -> bool {
    text.split_whitespace().next() == Some("/btw")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ComposerSpecialRoute {
    SideChat(slash_commands::ParsedSideChatDraft),
    InspectWorkflow,
    Compact,
}

fn resolve_composer_special_route(
    text: &str,
    workflow_btw_priority: bool,
    has_side_chat_handler: bool,
    has_session: bool,
) -> Option<ComposerSpecialRoute> {
    if let Some(parsed) = parse_side_chat_draft(text) {
        if parsed.command == SideChatVerb::Btw && (workflow_btw_priority || !has_side_chat_handler)
        {
            return Some(ComposerSpecialRoute::InspectWorkflow);
        }
        if has_side_chat_handler {
            return Some(ComposerSpecialRoute::SideChat(parsed));
        }
    }
    if is_workflow_lookup(text) && (workflow_btw_priority || !has_side_chat_handler) {
        return Some(ComposerSpecialRoute::InspectWorkflow);
    }
    if is_compact_draft(text) && has_session {
        return Some(ComposerSpecialRoute::Compact);
    }
    None
}

pub struct WorkItemOpError {
    pub message: String,
    pub code: Option<String>,
    pub is_revision_conflict: bool,
    pub is_read_only_device: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkItemsUpdateKind {
    Load,
    ConflictRefresh,
    Create,
    Transition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkItemDraftField {
    Title,
    Constraint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkItemDraftKey {
    title: String,
    constraint: String,
    key: String,
}

#[derive(Debug, Clone)]
struct WorkItemMenuTarget {
    item_id: String,
    title: String,
    status: String,
    revision: i64,
    position: Point<Pixels>,
}

type WorkItemsApply = (WorkItemsOrderMarker, Option<Vec<SessionWorkItem>>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum WorkItemsErrorUpdate {
    Keep,
    Set {
        message: String,
        item_id: Option<String>,
    },
    ClearForItem(Option<String>),
    ClearAll,
}

fn apply_work_items_error_update(
    current_error: &mut Option<String>,
    current_item_id: &mut Option<String>,
    update: WorkItemsErrorUpdate,
) {
    match update {
        WorkItemsErrorUpdate::Keep => {}
        WorkItemsErrorUpdate::Set { message, item_id } => {
            *current_error = Some(message);
            *current_item_id = item_id;
        }
        WorkItemsErrorUpdate::ClearForItem(item_id) => {
            let matches = match (current_item_id.as_deref(), item_id.as_deref()) {
                (None, _) => true,
                (Some(err_id), Some(target_id)) => err_id == target_id,
                (Some(_), None) => false,
            };
            if matches {
                *current_error = None;
                *current_item_id = None;
            }
        }
        WorkItemsErrorUpdate::ClearAll => {
            *current_error = None;
            *current_item_id = None;
        }
    }
}

fn apply_work_item_transition_start(
    pending_ids: &mut HashSet<String>,
    current_error: &mut Option<String>,
    current_item_id: &mut Option<String>,
    item_id: String,
) {
    pending_ids.insert(item_id);
    apply_work_items_error_update(current_error, current_item_id, WorkItemsErrorUpdate::Keep);
}

struct WorkItemsUpdateEffect {
    needs_conflict_refresh: bool,
    applied: bool,
    clear_create_draft: bool,
    clear_create_key: bool,
    clear_create_in_flight: bool,
    create_error: Option<String>,
    work_items_error: WorkItemsErrorUpdate,
    lock_device_read_only: bool,
    close_menu: bool,
    remove_pending_id: Option<String>,
    record_item_req_seq: Option<(String, u64)>,
}

struct WorkItemsUpdateInput<'a> {
    order: Option<WorkItemsOrderMarker>,
    current_items: &'a [SessionWorkItem],
    prev_item_req_seq: Option<u64>,
    in_flight_create_key: Option<&'a str>,
    kind: WorkItemsUpdateKind,
    request_seq: u64,
    target_item_id: Option<&'a str>,
    idempotency_key: Option<&'a str>,
    result: Result<(Vec<SessionWorkItem>, Option<u64>), WorkItemOpError>,
}

fn evaluate_work_items_update(
    input: WorkItemsUpdateInput<'_>,
) -> (WorkItemsUpdateEffect, Option<WorkItemsApply>) {
    let WorkItemsUpdateInput {
        order,
        current_items,
        prev_item_req_seq,
        in_flight_create_key,
        kind,
        request_seq,
        target_item_id,
        idempotency_key,
        result,
    } = input;
    let remove_pending_id = target_item_id.map(ToString::to_string);
    let matches_in_flight_create = kind == WorkItemsUpdateKind::Create
        && in_flight_create_key.is_some()
        && in_flight_create_key == idempotency_key;
    match result {
        Ok((items, seq)) => {
            let incoming = WorkItemsOrderMarker {
                ledger_seq: seq,
                request_seq: Some(request_seq),
            };
            let applied =
                should_apply_work_items_update_with_items(order, incoming, current_items, &items);
            let order_update =
                applied.then(|| (merge_work_items_order(order, incoming), Some(items)));
            let record_item_req_seq = if kind == WorkItemsUpdateKind::Transition {
                target_item_id.map(|id| (id.to_string(), request_seq))
            } else {
                None
            };
            let work_items_error = if !applied || kind == WorkItemsUpdateKind::ConflictRefresh {
                WorkItemsErrorUpdate::Keep
            } else {
                match kind {
                    WorkItemsUpdateKind::Load => WorkItemsErrorUpdate::ClearAll,
                    WorkItemsUpdateKind::Transition => {
                        WorkItemsErrorUpdate::ClearForItem(target_item_id.map(ToString::to_string))
                    }
                    WorkItemsUpdateKind::Create => WorkItemsErrorUpdate::ClearForItem(None),
                    WorkItemsUpdateKind::ConflictRefresh => WorkItemsErrorUpdate::Keep,
                }
            };
            let effect = WorkItemsUpdateEffect {
                needs_conflict_refresh: false,
                applied,
                clear_create_draft: matches_in_flight_create,
                clear_create_key: matches_in_flight_create,
                clear_create_in_flight: matches_in_flight_create,
                create_error: None,
                work_items_error,
                lock_device_read_only: false,
                close_menu: applied
                    && matches!(
                        kind,
                        WorkItemsUpdateKind::Create | WorkItemsUpdateKind::Transition
                    ),
                remove_pending_id,
                record_item_req_seq,
            };
            (effect, order_update)
        }
        Err(err) => {
            if kind == WorkItemsUpdateKind::Create {
                let clear_create_key = matches_in_flight_create
                    && err.code.as_deref() == Some("work_item_idempotency_conflict");
                let lock_ro = matches_in_flight_create && err.is_read_only_device;
                let work_items_error = if lock_ro {
                    WorkItemsErrorUpdate::Set {
                        message: err.message.clone(),
                        item_id: None,
                    }
                } else {
                    WorkItemsErrorUpdate::Keep
                };
                let effect = WorkItemsUpdateEffect {
                    needs_conflict_refresh: false,
                    applied: false,
                    clear_create_draft: false,
                    clear_create_key,
                    clear_create_in_flight: matches_in_flight_create,
                    create_error: matches_in_flight_create.then_some(err.message),
                    work_items_error,
                    lock_device_read_only: lock_ro,
                    close_menu: lock_ro,
                    remove_pending_id: None,
                    record_item_req_seq: None,
                };
                return (effect, None);
            }
            let accepts_error =
                if kind == WorkItemsUpdateKind::Transition && target_item_id.is_some() {
                    prev_item_req_seq.is_none_or(|prev| request_seq >= prev)
                } else {
                    order
                        .and_then(|m| m.request_seq)
                        .is_none_or(|prev| request_seq >= prev)
                };
            let record_item_req_seq = if accepts_error && kind == WorkItemsUpdateKind::Transition {
                target_item_id.map(|id| (id.to_string(), request_seq))
            } else {
                None
            };
            let order_update = if accepts_error
                && !(kind == WorkItemsUpdateKind::Transition && target_item_id.is_some())
            {
                Some((
                    merge_work_items_order(
                        order,
                        WorkItemsOrderMarker {
                            ledger_seq: None,
                            request_seq: Some(request_seq),
                        },
                    ),
                    None,
                ))
            } else {
                None
            };
            let work_items_error = if accepts_error {
                WorkItemsErrorUpdate::Set {
                    message: err.message,
                    item_id: target_item_id.map(ToString::to_string),
                }
            } else {
                WorkItemsErrorUpdate::Keep
            };
            let effect = WorkItemsUpdateEffect {
                needs_conflict_refresh: accepts_error && err.is_revision_conflict,
                applied: false,
                clear_create_draft: false,
                clear_create_key: false,
                clear_create_in_flight: false,
                create_error: None,
                work_items_error,
                lock_device_read_only: err.is_read_only_device,
                close_menu: err.is_read_only_device,
                remove_pending_id,
                record_item_req_seq,
            };
            (effect, order_update)
        }
    }
}

static WORK_ITEM_IDEMPOTENCY_SEQ: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

fn generate_work_item_idempotency_key() -> String {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0u8; 16];
    if SystemRandom::new().fill(&mut bytes).is_ok() {
        let mut out = String::with_capacity(3 + bytes.len() * 2);
        out.push_str("wi-");
        for byte in bytes {
            use std::fmt::Write;
            let _ = write!(out, "{byte:02x}");
        }
        return out;
    }
    let seq = WORK_ITEM_IDEMPOTENCY_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("wi-{}-{seq}", thread_now_epoch_ms())
}

fn resolve_work_item_idempotency_key(
    existing: &mut Option<WorkItemDraftKey>,
    title: &str,
    constraint: &str,
    generate: impl FnOnce() -> String,
) -> String {
    if let Some(current) = existing.as_ref()
        && current.title == title
        && current.constraint == constraint
    {
        return current.key.clone();
    }
    let key = generate();
    *existing = Some(WorkItemDraftKey {
        title: title.to_string(),
        constraint: constraint.to_string(),
        key: key.clone(),
    });
    key
}

fn work_item_more_menu_transitions(status: &str) -> &'static [(&'static str, &'static str)] {
    match status {
        "open" => &[
            ("in_progress", "진행 중으로 바꾸기"),
            ("blocked", "막힘으로 바꾸기"),
        ],
        "in_progress" => &[("blocked", "막힘으로 바꾸기")],
        "blocked" => &[("in_progress", "진행 중으로 바꾸기")],
        "verified_done" | "dropped_by_user" => &[("open", "다시 열기")],
        _ => &[],
    }
}

fn format_work_item_history_entry_ko(
    entry: &SessionWorkItemHistoryEntry,
) -> (String, String, String) {
    let time = crate::backend::format_iso_hhmm(&entry.created_at)
        .unwrap_or_else(|| entry.created_at.clone());
    let actor = match entry.actor.as_str() {
        "user_host" => "나".to_string(),
        "agent_mcp" => "AI".to_string(),
        other => other.to_string(),
    };
    let to_label = work_item_status_badge_spec(&entry.to_status).label;
    let summary = match entry.action.as_str() {
        "created" => format!("{} 추가 ({to_label})", entry.title),
        "transitioned" => match entry.from_status.as_deref() {
            Some(from) => {
                let from_label = work_item_status_badge_spec(from).label;
                format!("{}: {from_label} → {to_label}", entry.title)
            }
            None => format!("{} ({to_label})", entry.title),
        },
        "updated" => match entry.from_status.as_deref() {
            Some(from) if from != entry.to_status => {
                let from_label = work_item_status_badge_spec(from).label;
                format!("{} 수정 ({from_label} → {to_label})", entry.title)
            }
            _ => format!("{} 수정 ({to_label})", entry.title),
        },
        _ => format!("{} ({to_label})", entry.title),
    };
    (time, summary, actor)
}

fn format_work_item_done_report_ko(item: &SessionWorkItem) -> Option<String> {
    let report = item.done_report.as_ref()?;
    let evidence = report.evidence.trim();
    if evidence.is_empty() {
        return None;
    }
    let time = crate::backend::format_iso_hhmm(&report.reported_at);
    match time {
        Some(hhmm) => Some(format!("AI 완료 보고 ({hhmm}): {evidence}")),
        None => Some(format!("AI 완료 보고: {evidence}")),
    }
}

pub type WorkItemCreateHandler = Arc<dyn Fn(String, String, Option<String>, String) + Send + Sync>;

/// Callback invoked when the user confirms or drops a session work item from the thread checklist bar.
pub type WorkItemTransitionHandler =
    Arc<dyn Fn(String, String, String, Option<String>, i64) + Send + Sync>;

pub type WorkItemHistoryHandler = Arc<dyn Fn(String) + Send + Sync>;

/// Callback invoked when the user triggers `/btw` or `/side` to open a read-only side chat.
pub type SideChatHandler = Arc<
    dyn Fn(String, Option<String>, Vec<desk_protocol::MessageAttachment>, Option<String>)
        + Send
        + Sync,
>;

pub type ToolApprovalDecideHandler = Arc<dyn Fn(SessionToolApprovalRecord, bool) + Send + Sync>;
pub type QueueMessageHandler = Arc<dyn Fn(String, String) + Send + Sync>;
pub type QueueEditHandler = Arc<dyn Fn(String, String, String) + Send + Sync>;

/// Callback invoked when the user triggers `/compact` from the thread composer.
pub type CompactSessionHandler = Arc<dyn Fn(String, u64) + Send + Sync>;

pub type UpdateSessionCompactionHandler = Arc<dyn Fn(String, UpdateSessionRequest) + Send + Sync>;

type StopSubagentHandler = Arc<dyn Fn(Arc<desk_protocol::SubagentStopPlan>) -> bool + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadExportFormat {
    Markdown,
    Json,
}

pub type ExportThreadHandler = Arc<dyn Fn(String, ThreadExportFormat) + Send + Sync>;

/// Returns the plain-Korean SSOT status badge specification for a work-item status.
pub fn work_item_status_badge_spec(status: &str) -> StatusBadgeSpec {
    match status {
        "in_progress" => StatusBadgeSpec {
            glyph: "●",
            label: "진행 중",
            tone: StatusTone::Running,
        },
        "blocked" => StatusBadgeSpec {
            glyph: "!",
            label: "막힘",
            tone: StatusTone::Needs,
        },
        "verified_done" => StatusBadgeSpec {
            glyph: "✓",
            label: "완료",
            tone: StatusTone::Done,
        },
        "dropped_by_user" => StatusBadgeSpec {
            glyph: "–",
            label: "제외됨",
            tone: StatusTone::Idle,
        },
        _ => StatusBadgeSpec {
            glyph: "○",
            label: "대기",
            tone: StatusTone::Idle,
        },
    }
}

/// Maximum vertical height for the expanded work-items scroll viewport inside `ThreadPane`.
pub const WORK_ITEMS_LIST_MAX_H_PX: f32 = dim::legacy::D152;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct WorkItemsOrderMarker {
    ledger_seq: Option<u64>,
    request_seq: Option<u64>,
}

fn incoming_work_items_regress(current: &[SessionWorkItem], incoming: &[SessionWorkItem]) -> bool {
    let incoming_by_id: HashMap<&str, i64> = incoming
        .iter()
        .map(|item| (item.id.as_str(), item.revision))
        .collect();
    current.iter().any(|cur| {
        incoming_by_id
            .get(cur.id.as_str())
            .is_none_or(|next_rev| *next_rev < cur.revision)
    })
}

fn should_apply_work_items_update_with_items(
    last: Option<WorkItemsOrderMarker>,
    incoming: WorkItemsOrderMarker,
    current_items: &[SessionWorkItem],
    incoming_items: &[SessionWorkItem],
) -> bool {
    if !should_apply_work_items_update(last, incoming) {
        return false;
    }
    if incoming.ledger_seq.is_none() && incoming_work_items_regress(current_items, incoming_items) {
        return false;
    }
    true
}

fn should_apply_work_items_update(
    last: Option<WorkItemsOrderMarker>,
    incoming: WorkItemsOrderMarker,
) -> bool {
    let Some(prev) = last else {
        return true;
    };
    match (prev.ledger_seq, incoming.ledger_seq) {
        (Some(prev_seq), Some(next_seq)) => next_seq >= prev_seq,
        (Some(_), None) => match (prev.request_seq, incoming.request_seq) {
            (Some(prev_req), Some(next_req)) => next_req >= prev_req,
            (None, Some(_)) => true,
            _ => false,
        },
        (None, Some(_)) => true,
        (None, None) => match (prev.request_seq, incoming.request_seq) {
            (Some(prev_req), Some(next_req)) => next_req >= prev_req,
            _ => true,
        },
    }
}

fn merge_work_items_order(
    last: Option<WorkItemsOrderMarker>,
    incoming: WorkItemsOrderMarker,
) -> WorkItemsOrderMarker {
    let prev = last.unwrap_or_default();
    WorkItemsOrderMarker {
        ledger_seq: match (prev.ledger_seq, incoming.ledger_seq) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        },
        request_seq: match (prev.request_seq, incoming.request_seq) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        },
    }
}

/// Counts unfinished work items (`open`, `in_progress`, or `blocked`).
pub fn count_open_work_items(items: &[SessionWorkItem]) -> usize {
    items.iter().filter(|item| item.is_open()).count()
}

/// Returns the work items to display in the expanded checklist bar, showing only unfinished items unless `show_closed` is enabled.
pub fn filter_displayed_work_items(
    items: &[SessionWorkItem],
    show_closed: bool,
) -> Vec<&SessionWorkItem> {
    if show_closed {
        items.iter().collect()
    } else {
        items.iter().filter(|item| item.is_open()).collect()
    }
}

/// Formats the primary summary badge label for the collapsed work-items bar.
pub fn format_work_items_summary_badge_label(open_count: usize, done_count: usize) -> String {
    if open_count > 0 {
        format!("남은 작업 {open_count}건")
    } else {
        format!("모두 완료 ({done_count}건)")
    }
}

/// Formats the optional secondary count text shown next to the summary badge when helpful.
pub fn format_work_items_secondary_count(
    open_count: usize,
    done_count: usize,
    total: usize,
) -> Option<String> {
    if open_count > 0 {
        (done_count > 0).then(|| format!("완료 {done_count}건"))
    } else {
        let dropped_count = total.saturating_sub(done_count);
        (dropped_count > 0).then(|| format!("제외 {dropped_count}건"))
    }
}

/// Returns the expand/collapse button label for the work-items checklist bar.
pub fn work_items_expand_button_label(expanded: bool, open_count: usize) -> &'static str {
    if expanded {
        "접기"
    } else if open_count > 0 {
        "펼치기"
    } else {
        "내역 보기"
    }
}

/// Formats the toggle chip label for showing or hiding closed (`verified_done` / `dropped_by_user`) work items.
pub fn work_items_closed_toggle_label(closed_count: usize, show_closed: bool) -> Option<String> {
    if closed_count == 0 {
        return None;
    }
    if show_closed {
        Some("완료·제외 숨기기".to_string())
    } else {
        Some(format!("완료·제외 보기 ({closed_count})"))
    }
}

/// Formats a plain-Korean continuation prompt containing only unfinished work items and their verbatim constraints.
pub fn build_unfinished_work_items_resume_prompt(items: &[SessionWorkItem]) -> Option<String> {
    let open: Vec<&SessionWorkItem> = items.iter().filter(|item| item.is_open()).collect();
    if open.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(open.len() + 2);
    lines.push(
        "남은 작업 항목을 이어서 진행해 주세요. 각 항목의 조건을 그대로 지켜 주세요.".to_string(),
    );
    lines.push(String::new());
    for item in open {
        let status_label = work_item_status_badge_spec(&item.status).label;
        match item
            .verbatim_constraint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(constraint) => lines.push(format!(
                "- [{status_label}] #{} {} (조건: {})",
                item.origin_turn_seq, item.title, constraint
            )),
            None => lines.push(format!(
                "- [{status_label}] #{} {}",
                item.origin_turn_seq, item.title
            )),
        }
    }
    Some(lines.join("\n"))
}

struct SavedComposer {
    composer: ComposerBuffer,
    inline_composer: crate::composer_ux::ComposerInlineState,
    files: Vec<ComposerAttachment>,
    project: Option<String>,
}

fn detach_restored_files(working: &mut Vec<ComposerAttachment>, files: &[ComposerAttachment]) {
    working.retain(|kept| !files.iter().any(|file| file.path == kept.path));
}

impl SendOutbox {
    fn forget_restored_send(&mut self, id: u64, working: &mut Vec<ComposerAttachment>) {
        if let Some(entry) = self.entries.remove(&id) {
            detach_restored_files(working, &entry.intent.content.files);
        }
    }

    fn verified_connection(&self, ready: bool, locked: bool) -> Option<u64> {
        (ready && !locked).then_some(self.generation)
    }

    fn take_saved_input(
        &self,
        ready: bool,
        locked: bool,
        inputs: &mut std::collections::BTreeMap<Origin, SavedComposer>,
        order: &mut std::collections::VecDeque<Origin>,
    ) -> Option<SavedComposer> {
        self.verified_connection(ready, locked)?;
        let origin = self.active.as_ref()?;
        let saved = inputs.remove(origin)?;
        order.retain(|key| key != origin);
        Some(saved)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FollowupKeyAction {
    Insert,
    Dismiss,
    Cycle(isize),
}

fn should_send_followup_on_apply(is_click: bool, send_on_click: bool, can_send: bool) -> bool {
    is_click && send_on_click && can_send
}

fn resolve_followup_key_action(key: &str, count: usize) -> Option<FollowupKeyAction> {
    if count == 0 {
        return None;
    }
    match key {
        "tab" => Some(FollowupKeyAction::Insert),
        "escape" => Some(FollowupKeyAction::Dismiss),
        "down" if count > 1 => Some(FollowupKeyAction::Cycle(1)),
        "up" if count > 1 => Some(FollowupKeyAction::Cycle(-1)),
        _ => None,
    }
}

fn has_active_decision_card_in_items(
    items: &[ThreadItemView],
    submitted: Option<&HashMap<String, String>>,
    pending_block_id: Option<&str>,
) -> bool {
    for item in items.iter().rev() {
        match item.role_kind {
            ThreadRoleKind::User => return false,
            ThreadRoleKind::Assistant => {
                if let Some(blocks) = &item.genui_blocks {
                    for blk in blocks.iter() {
                        let is_choice = blk
                            .source()
                            .block
                            .get("kind")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|k| k.eq_ignore_ascii_case("choice_list"));
                        if !is_choice {
                            continue;
                        }
                        let block_id = inline_a2ui_block_id(&item.id, blk.fence_index());
                        let already_submitted =
                            submitted.is_some_and(|map| map.contains_key(&block_id));
                        let is_pending = pending_block_id == Some(block_id.as_str());
                        if !already_submitted && !is_pending {
                            return true;
                        }
                    }
                }
                return false;
            }
            _ => {}
        }
    }
    false
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct FollowupSuggestionState {
    followups: Option<SessionFollowups>,
    signature: String,
    index: usize,
    dismissed: bool,
}

impl FollowupSuggestionState {
    fn signature_for(followups: &SessionFollowups) -> String {
        let mut sig = String::with_capacity(
            followups.item_id.len() + followups.turn_id.as_deref().map_or(0, str::len) + 64,
        );
        sig.push_str(&followups.item_id);
        sig.push('\0');
        if let Some(turn_id) = followups.turn_id.as_deref() {
            sig.push_str(turn_id);
        }
        for entry in &followups.suggestions {
            sig.push('\0');
            sig.push_str(&entry.prompt);
        }
        sig
    }

    fn set(&mut self, next: Option<SessionFollowups>) -> bool {
        let Some(next) = next.filter(|f| !f.suggestions.is_empty()) else {
            return self.clear();
        };
        let next_sig = Self::signature_for(&next);
        if self.signature != next_sig {
            self.signature = next_sig;
            self.followups = Some(next);
            self.index = 0;
            self.dismissed = false;
            return true;
        }
        let len = next.suggestions.len();
        self.followups = Some(next);
        self.index %= len;
        false
    }

    fn clear(&mut self) -> bool {
        let had = self.followups.is_some()
            || !self.signature.is_empty()
            || self.index != 0
            || self.dismissed;
        self.followups = None;
        self.signature.clear();
        self.index = 0;
        self.dismissed = false;
        had
    }

    fn len(&self) -> usize {
        self.followups.as_ref().map_or(0, |f| f.suggestions.len())
    }

    fn active(&self) -> Option<&FollowupSuggestion> {
        if self.dismissed {
            return None;
        }
        let list = &self.followups.as_ref()?.suggestions;
        if list.is_empty() {
            return None;
        }
        list.get(self.index % list.len())
    }

    fn cycle(&mut self, delta: isize) -> bool {
        let len = self.len();
        if self.dismissed || len <= 1 {
            return false;
        }
        let next = (self.index as isize + delta).rem_euclid(len as isize) as usize;
        if next == self.index {
            return false;
        }
        self.index = next;
        true
    }

    fn dismiss(&mut self) -> bool {
        if self.dismissed || self.followups.is_none() {
            return false;
        }
        self.dismissed = true;
        true
    }
}

#[derive(Debug, Default)]
struct SessionFailoverNotices {
    by_session: HashMap<String, (String, bool)>,
}

impl SessionFailoverNotices {
    fn record(&mut self, event: &desk_protocol::ProviderFailoverEvent) -> bool {
        let Some(target_sid) = event.session_target_id() else {
            return false;
        };
        let Some(line) = crate::failover_toast::format_failover_timeline_line(event) else {
            return false;
        };
        let is_exhausted = event.reason == "all_exhausted" || event.to.is_none();
        self.by_session
            .insert(target_sid.to_string(), (line, is_exhausted));
        true
    }

    fn notice_for(&self, session_id: Option<&str>) -> Option<(&str, bool)> {
        let sid = session_id?;
        self.by_session
            .get(sid)
            .map(|(line, exhausted)| (line.as_str(), *exhausted))
    }

    fn clear_session(&mut self, session_id: &str) -> bool {
        self.by_session.remove(session_id).is_some()
    }

    fn clear_all(&mut self) {
        self.by_session.clear();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloatingDevicePillData {
    pub pill_id: &'static str,
    pub label: String,
    pub device_count: usize,
    pub tone: StatusTone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingDockMode {
    Hidden,
    ActivityOnly,
    ScrollOnly,
    ActivityAndScroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityPillMode {
    Hidden,
    DevicesOnly,
    AgentsOnly,
    DevicesAndAgents,
}

pub fn resolve_activity_pill_mode(
    has_devices: bool,
    active_agents: usize,
    total_agents: usize,
) -> ActivityPillMode {
    let has_agents = active_agents > 0 && total_agents > 0;
    match (has_devices, has_agents) {
        (false, false) => ActivityPillMode::Hidden,
        (true, false) => ActivityPillMode::DevicesOnly,
        (false, true) => ActivityPillMode::AgentsOnly,
        (true, true) => ActivityPillMode::DevicesAndAgents,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CompactionPhase {
    Busy,
    Done,
    Failed(String),
    Interrupted(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CompactionStatusState {
    request_seq: u64,
    phase: CompactionPhase,
    expanded: bool,
    anchor_item_id: Option<String>,
}

pub fn resolve_floating_dock_mode(
    has_activity: bool,
    can_scroll_to_bottom: bool,
    suppressed: bool,
) -> FloatingDockMode {
    if suppressed {
        return FloatingDockMode::Hidden;
    }
    match (has_activity, can_scroll_to_bottom) {
        (false, false) => FloatingDockMode::Hidden,
        (true, false) => FloatingDockMode::ActivityOnly,
        (false, true) => FloatingDockMode::ScrollOnly,
        (true, true) => FloatingDockMode::ActivityAndScroll,
    }
}

pub struct ThreadPane {
    pub focus_handle: FocusHandle,
    pub question_dock_focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub display_lang: crate::ui_components::nara::NaraDisplayLang,
    pub completion_checks_available: bool,
    pub session_completion_check_usage: Option<desk_protocol::SessionCheckUsageSummary>,
    pub show_header: bool,
    pub(crate) delegate_jump_to_bottom: bool,
    pub(crate) floating_device_pill: Option<FloatingDevicePillData>,
    pub(crate) floating_dock_suppressed: bool,
    floating_scroll_reveal_epoch: u64,
    pub(crate) on_open_live_surface: Option<Arc<dyn Fn(&mut App) + 'static>>,
    pub new_task_draft: bool,
    pub new_task_project_name: Option<String>,
    pub session_id: Option<String>,
    pub session_provider: Option<String>,
    pub session_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    pub session_requested_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    pub session_effective_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    pub default_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    pub session_limit_resume: Option<desk_protocol::LimitResume>,
    pub latest_turn_id: Option<String>,
    pub latest_limit_resets_at: Option<String>,
    pub item_error_resets_at: HashMap<String, String>,
    pub displayed_session_id: Option<String>,
    pub session_title: String,
    pub session_status: String,
    pub session_archived: bool,
    pub(crate) own_archive: bool,
    pub(crate) af_bound_session: Option<String>,
    inbox_notice: Option<&'static str>,
    failover_notices: SessionFailoverNotices,
    pub(crate) archive_project_id: Option<String>,
    pub items: Vec<ThreadItemView>,
    pub selected_item_id: Option<String>,
    item_thread_ids: HashMap<String, String>,
    rail_meta_by_item_id: HashMap<String, crate::ui_components::turn_jump_rail::TurnRailItemMeta>,
    has_more_before: bool,
    turn_bookmarks: crate::turn_bookmarks::TurnBookmarkHandle,
    turn_rail: Entity<crate::ui_components::turn_jump_rail::TurnJumpRail>,
    pending_rail_scroll_align: std::cell::Cell<Option<usize>>,
    rail_highlight_item_id: Option<String>,
    rail_highlight_task: Option<gpui::Task<()>>,
    measured_rail_column_left: std::rc::Rc<std::cell::Cell<Option<f32>>>,
    pending_jump_anchor: Option<SearchJumpAnchor>,
    expanded_file_records: HashSet<String>,
    collapsed_inline_reports: HashSet<String>,
    pub composer: ComposerBuffer,
    pub(crate) inline_composer: crate::composer_ux::ComposerInlineState,
    pub(crate) effort_cycle: crate::composer_ux::EffortCycleState,
    effort_target_generation: u64,
    pending_effort_selection: Option<(
        crate::composer_ux::EffortTarget,
        u64,
        Option<ModelSelection>,
    )>,
    pending_effort_dispatch: Arc<Mutex<Option<(crate::composer_ux::EffortTarget, u64)>>>,
    dictation: Option<dictation::Session>,
    pub(crate) dictation_owner: Option<gpui::WeakEntity<crate::DeskApp>>,
    pub pending_attachments: Vec<ComposerAttachment>,
    deferred_temp_attachments: HashSet<PathBuf>,
    pub loading: bool,
    pub error_message: Option<String>,
    pub pending_approvals: Vec<InboxItemView>,
    pub folded_approvals: Vec<FoldedApprovalRecord>,
    tool_approvals: ToolApprovals,
    pub(crate) secret_requests: Entity<SecretRequestCard>,
    on_decide_tool_approval: Option<ToolApprovalDecideHandler>,
    pub queued_messages: Vec<QueuedMessageRecord>,
    preserved_queue_message_ids: HashSet<String>,
    pending_queued_snapshots: Vec<PendingQueuedSnapshot>,
    preserved_recovery_keys: std::collections::BTreeMap<u64, PreservedQueueKey>,
    queue_load_seq: u64,
    queue_stop_pending: bool,
    queue_stop_seq: u64,
    pub busy_queue_message_id: Option<String>,
    pub queue_editing_message_id: Option<String>,
    queue_saved_composer_text: Option<String>,
    queue_saved_inline_composer: Option<crate::composer_ux::ComposerInlineState>,
    on_queue_send_now: Option<QueueMessageHandler>,
    on_queue_edit: Option<QueueEditHandler>,
    on_queue_delete: Option<QueueMessageHandler>,
    cursor_blink: CursorBlink,
    list_state: ListState,
    pub(crate) approvals_scroll_handle: ScrollHandle,
    unread_message_id: Option<String>,
    composer_tools_open: bool,
    composer_bounds: Option<Bounds<Pixels>>,
    composer_caret_pos: Option<Point<Pixels>>,
    composer_lines: Rc<Vec<WrappedLine>>,
    composer_drag: ComposerDragState,
    composer_scroll_y: Pixels,
    composer_content_height: Pixels,
    composer_viewport_height: Pixels,
    outbox: SendOutbox,
    queued_send_ids: HashSet<u64>,
    queued_send_inline: HashMap<u64, crate::composer_ux::ComposerInlineState>,
    moved_chats: moved_chat::MovedChats,
    send_server: Option<Arc<str>>,
    send_ready: bool,
    pub connected: bool,
    pub(crate) draft_scope_locked: bool,
    expanded_send_files: Option<u64>,
    draft_project: Option<String>,
    saved_inputs: std::collections::BTreeMap<Origin, SavedComposer>,
    saved_inputs_order: std::collections::VecDeque<Origin>,
    text_selection: SharedChatTextSelection,
    copied_item_id: Option<String>,
    copy_feedback_gen: u64,
    pub search_open: bool,
    search_focused: bool,
    search_composer: ComposerBuffer,
    search_match_indices: Vec<usize>,
    search_list_state: Option<ListState>,
    context_menu: Option<ContextMenuTarget>,
    on_decide_approval: Option<ApproveHandler>,
    on_send: SendMessageHandler,
    capture_start: Box<dyn Fn() -> StartSessionRequest>,
    resolve_message_model_selection: Box<MessageModelResolver>,
    on_interrupt: InterruptHandler,
    on_stop_session: StopSessionHandler,
    on_open_new_session: ThreadContextActionHandler,
    on_toggle_diff: ThreadContextActionHandler,
    active_account_label: Option<String>,
    can_switch_account_new_session: bool,
    model_picker: ThreadModelPickerController,
    model_picker_focus: FocusHandle,
    model_picker_search: String,
    model_picker_search_focus: FocusHandle,
    pub model_favorites: Vec<desk_protocol::FavoriteModelEntry>,
    pub owner_autonomy_cap: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    pub draft_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    pub model_picker_permission_error: Option<String>,
    pub on_toggle_favorite_model: Option<Arc<dyn Fn(ModelSelection) + Send + Sync>>,
    pub on_change_autonomy: Option<
        Arc<dyn Fn(Option<String>, crate::ui_components::nara::NaraAutonomyLevel) + Send + Sync>,
    >,
    pub model_picker_trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    pub(crate) home_mode_active: Arc<AtomicBool>,
    mention_candidates: Vec<BotMentionCandidate>,
    home_mention_candidates: Vec<BotMentionCandidate>,
    mention_active_index: usize,
    mention_dismissed_start: Option<usize>,
    slash_commands: Vec<SlashCommand>,
    slash_active_index: usize,
    slash_dismissed_start: Option<usize>,
    is_side_chat_session: bool,
    side_chat_parent_id: Option<String>,
    pub(crate) side_chat_parent_blocked_reason: Option<&'static str>,
    side_chat_deliveries: HashMap<String, desk_protocol::SideChatDelivery>,
    pub(crate) side_chat_completed_answer: Option<String>,
    on_add_side_chat_to_parent: Option<Arc<dyn Fn(String, String) + Send + Sync>>,
    workflow_btw_priority: bool,
    on_side_chat: Option<SideChatHandler>,
    pub(crate) pending_side_chat_child: Option<(String, String)>,
    pub(crate) side_chat_submitting: bool,
    on_compact_session: Option<CompactSessionHandler>,
    on_update_compaction_policy: Option<UpdateSessionCompactionHandler>,
    on_export_thread: Option<ExportThreadHandler>,
    working_started_at: Option<Instant>,
    working_last_activity_at: Option<Instant>,
    working_final_elapsed_ms: Option<u64>,
    working_details_expanded: bool,
    working_stopped_by_user: bool,
    working_dismissed_note_key: Option<String>,
    working_last_user_item_id: Option<String>,
    working_last_prompt: Option<gpui::SharedString>,
    working_last_attachments: Vec<ComposerAttachment>,
    working_progress: ThreadTurnProgressTracker,
    pub(crate) awaiting_turn_confirmation: bool,
    pub(crate) working_was_active: bool,
    pub(crate) pending_stop_after_send: bool,
    working_tick_gen: u64,
    working_tick_task: Option<gpui::Task<()>>,
    submitted_a2ui_labels_by_session: HashMap<String, HashMap<String, String>>,
    a2ui_label_session_order: std::collections::VecDeque<String>,
    last_a2ui_submit: Option<PendingA2uiSubmit>,
    pub a2ui_toggle_overrides_by_session: HashMap<String, HashMap<String, HashMap<String, bool>>>,
    a2ui_toggle_session_order: std::collections::VecDeque<String>,
    a2ui_action_tx: async_channel::Sender<A2UiThreadAction>,
    _a2ui_action_task: gpui::Task<()>,
    pub a2ui_layout_probe: Option<GenUiLayoutProbe>,
    pub a2ui_click_probe: Option<GenUiClickProbe>,
    #[cfg(feature = "test-support")]
    pub dock_click_probe: Option<crate::features::workflows::af_start_modal::AfStartClickProbe>,
    mcp_preview_servers: Vec<McpPreviewServer>,
    recovery: ThreadRecoveryState,
    on_resume_recovery: Option<Arc<dyn Fn(String) + Send + Sync>>,
    on_dismiss_recovery: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_refresh_models: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_connect_provider: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_sign_in_again: Option<Arc<dyn Fn(String) + Send + Sync>>,
    login_again: login_again::LoginAgain,
    pub on_open_image_preview: Option<OpenImagePreviewHandler>,
    pub on_open_loopback_url: Option<OpenLoopbackUrlHandler>,
    pub workspace_root: Option<PathBuf>,
    pub session_context_tokens: Option<u64>,
    pub session_context_usage: Option<SessionContextUsageSummary>,
    session_usage_stale: bool,
    pub context_panel_expanded: bool,
    context_toggle_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    compact_pending_sessions: HashMap<String, u64>,
    compact_pending_seq: u64,
    compact_status_sessions: HashMap<String, CompactionStatusState>,
    pub compaction_policy_pending: bool,
    pub compaction_threshold_draft_percent: Option<u8>,
    compact_suggestion_dismissed_sessions: std::collections::VecDeque<String>,
    subagents: Option<SubagentControlCoordinator>,
    live_todo_support: desk_protocol::LiveStreamSupport,
    live_subagent_support: desk_protocol::LiveStreamSupport,
    pub(crate) subagent_scroll_handle: ScrollHandle,
    pub(crate) subtasks_sheet_open: bool,
    on_stop_subagent: Option<StopSubagentHandler>,
    subagents_connected: bool,
    subagent_auth_revoked: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub work_items: Vec<SessionWorkItem>,
    work_items_session_id: Option<String>,
    work_items_order: HashMap<String, WorkItemsOrderMarker>,
    work_items_order_sessions: std::collections::VecDeque<String>,
    pub(crate) work_items_scroll_handle: ScrollHandle,
    pub work_items_expanded: bool,
    pub work_items_show_closed: bool,
    pub(crate) work_items_connection_writable: bool,
    pub(crate) work_items_device_read_only: bool,
    pub work_items_error: Option<String>,
    work_items_error_item_id: Option<String>,
    pub work_item_add_open: bool,
    work_item_title_composer: ComposerBuffer,
    work_item_constraint_composer: ComposerBuffer,
    work_item_active_field: Option<WorkItemDraftField>,
    work_item_draft_key: Option<WorkItemDraftKey>,
    work_item_create_in_flight: bool,
    work_item_create_in_flight_key: Option<String>,
    pub work_item_create_error: Option<String>,
    work_item_pending_ids: HashSet<String>,
    work_item_req_seq_by_item: HashMap<String, u64>,
    work_item_menu: Option<WorkItemMenuTarget>,
    pub work_items_history_open: bool,
    pub work_items_history: Vec<SessionWorkItemHistoryEntry>,
    work_items_history_session_id: Option<String>,
    pub work_items_history_loading: bool,
    pub work_items_history_error: Option<String>,
    work_items_history_req_seq: u64,
    work_items_history_scroll_handle: ScrollHandle,
    on_create_work_item: Option<WorkItemCreateHandler>,
    on_transition_work_item: Option<WorkItemTransitionHandler>,
    on_refresh_work_items: Option<Arc<dyn Fn(String) + Send + Sync>>,
    on_load_work_item_history: Option<WorkItemHistoryHandler>,
    pub(crate) streaming_md_cache: Arc<Mutex<StreamingMarkdownCache>>,
    followups_enabled: bool,
    followups_send_on_click: bool,
    has_pending_user_question: bool,
    pub(crate) question_dock: crate::question_dock_state::QuestionDockController,
    followup_state: FollowupSuggestionState,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
    pub work_items_layout_probe: Option<ChildLayoutProbe>,
    suppress_empty_placeholder: bool,
    pub(crate) send_held_by_modal: bool,
    pub(crate) start: Option<crate::remote_access::ComposerStart>,
    pub(crate) start_tx: Option<async_channel::Sender<crate::backend::BackendMsg>>,
}

impl ThreadPane {
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn offscreen_cache_counts(&self) -> (usize, usize, usize, usize) {
        let md_entries = self
            .streaming_md_cache
            .lock()
            .map(|c| c.streaming_entry_count())
            .unwrap_or(0);
        (
            self.work_items_order.len(),
            self.saved_inputs.len(),
            self.expanded_file_records.len(),
            md_entries,
        )
    }

    pub(crate) fn reopen_draft(&mut self, id: u64) -> bool {
        let Some(server) = self.send_server.as_ref() else {
            return false;
        };
        let origin = Origin {
            server: server.clone(),
            chat: Chat::New(id),
        };
        if !self.new_task_draft
            || self.send_connection().is_none()
            || self
                .saved_inputs
                .get(&origin)
                .is_none_or(|saved| saved.project != self.draft_project)
        {
            return false;
        }
        self.select_chat(origin.chat);
        self.reset_working_tracking();
        true
    }

    pub fn new(
        cx: &mut Context<Self>,
        on_send: SendMessageHandler,
        on_interrupt: InterruptHandler,
        on_stop_session: StopSessionHandler,
    ) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let question_dock_focus_handle = cx.focus_handle().tab_stop(true);
        let secret_requests = {
            let return_focus = focus_handle.clone();
            cx.new(|cx| SecretRequestCard::new(return_focus, cx))
        };
        cx.observe(&secret_requests, |_, _, cx| cx.notify())
            .detach();
        let (a2ui_action_tx, a2ui_action_rx) = async_channel::unbounded::<A2UiThreadAction>();
        let a2ui_action_task = cx.spawn(async move |this, cx| {
            while let Ok(action) = a2ui_action_rx.recv().await {
                if this
                    .update(cx, |pane, cx| {
                        pane.handle_a2ui_action(action, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let turn_bookmarks = crate::turn_bookmarks::TurnBookmarkHandle::in_memory();
        let turn_rail = cx.new(crate::ui_components::turn_jump_rail::TurnJumpRail::new);
        let weak_self = cx.entity().downgrade();
        let bookmarks_for_toggle = turn_bookmarks.clone();
        turn_rail.update(cx, |rail, _| {
            rail.set_handlers(
                Arc::new(move |entry, _window, cx| {
                    let _ = weak_self.update(cx, |pane, cx| {
                        pane.scroll_to_item(&entry.anchor_item_id, cx);
                    });
                }),
                Arc::new(move |entry, _cx| {
                    bookmarks_for_toggle
                        .toggle(entry.scope, entry.target)
                        .map_err(|err| err.to_string())
                }),
            );
        });
        Self {
            focus_handle,
            question_dock_focus_handle,
            theme_mode: ThemeMode::Dark,
            display_lang: crate::ui_components::nara::NaraDisplayLang::Ko,
            completion_checks_available: false,
            session_completion_check_usage: None,
            show_header: false,
            delegate_jump_to_bottom: false,
            floating_device_pill: None,
            floating_dock_suppressed: false,
            floating_scroll_reveal_epoch: 0,
            on_open_live_surface: None,
            new_task_draft: false,
            new_task_project_name: None,
            session_id: None,
            session_provider: None,
            session_autonomy: None,
            session_requested_autonomy: None,
            session_effective_autonomy: None,
            default_autonomy: None,
            session_limit_resume: None,
            latest_turn_id: None,
            latest_limit_resets_at: None,
            item_error_resets_at: HashMap::new(),
            displayed_session_id: None,
            session_title: "새 대화".to_string(),
            session_status: "idle".to_string(),
            session_archived: false,
            own_archive: false,
            af_bound_session: None,
            inbox_notice: None,
            failover_notices: SessionFailoverNotices::default(),
            archive_project_id: None,
            items: Vec::new(),
            selected_item_id: None,
            item_thread_ids: HashMap::new(),
            rail_meta_by_item_id: HashMap::new(),
            has_more_before: false,
            turn_bookmarks,
            turn_rail,
            pending_rail_scroll_align: std::cell::Cell::new(None),
            rail_highlight_item_id: None,
            rail_highlight_task: None,
            measured_rail_column_left: std::rc::Rc::new(std::cell::Cell::new(None)),
            pending_jump_anchor: None,
            expanded_file_records: HashSet::new(),
            collapsed_inline_reports: HashSet::new(),
            composer: ComposerBuffer::new(),
            inline_composer: crate::composer_ux::ComposerInlineState::new(),
            effort_cycle: crate::composer_ux::EffortCycleState::new(),
            effort_target_generation: 0,
            pending_effort_selection: None,
            pending_effort_dispatch: Arc::new(Mutex::new(None)),
            dictation: None,
            dictation_owner: None,
            pending_attachments: Vec::new(),
            deferred_temp_attachments: HashSet::new(),
            loading: false,
            error_message: None,
            pending_approvals: Vec::new(),
            folded_approvals: Vec::new(),
            tool_approvals: ToolApprovals::default(),
            secret_requests,
            on_decide_tool_approval: None,
            queued_messages: Vec::new(),
            preserved_queue_message_ids: HashSet::new(),
            pending_queued_snapshots: Vec::new(),
            preserved_recovery_keys: std::collections::BTreeMap::new(),
            queue_load_seq: 0,
            queue_stop_pending: false,
            queue_stop_seq: 0,
            busy_queue_message_id: None,
            queue_editing_message_id: None,
            queue_saved_composer_text: None,
            queue_saved_inline_composer: None,
            on_queue_send_now: None,
            on_queue_edit: None,
            on_queue_delete: None,
            cursor_blink: CursorBlink::default(),
            list_state: ListState::new(0, ListAlignment::Bottom, px(dim::legacy::D400)),
            approvals_scroll_handle: ScrollHandle::new(),
            subagents: None,
            live_todo_support: desk_protocol::LiveStreamSupport::Unknown,
            live_subagent_support: desk_protocol::LiveStreamSupport::Unknown,
            subagent_scroll_handle: ScrollHandle::new(),
            subtasks_sheet_open: false,
            on_stop_subagent: None,
            subagents_connected: false,
            subagent_auth_revoked: None,
            unread_message_id: None,
            composer_tools_open: false,
            composer_bounds: None,
            composer_caret_pos: None,
            composer_lines: Rc::new(Vec::new()),
            composer_drag: ComposerDragState::default(),
            composer_scroll_y: px(0.0),
            composer_content_height: px(THREAD_COMPOSER_LINE_HEIGHT_PX),
            composer_viewport_height: px(THREAD_COMPOSER_MIN_HEIGHT_PX),
            outbox: SendOutbox::default(),
            queued_send_ids: HashSet::new(),
            queued_send_inline: HashMap::new(),
            moved_chats: moved_chat::MovedChats::default(),
            send_server: None,
            send_ready: false,
            connected: true,
            draft_scope_locked: false,
            expanded_send_files: None,
            draft_project: None,
            saved_inputs: Default::default(),
            saved_inputs_order: std::collections::VecDeque::new(),
            text_selection: ChatTextSelection::shared(),
            copied_item_id: None,
            copy_feedback_gen: 0,
            search_open: false,
            search_focused: false,
            search_composer: ComposerBuffer::new(),
            search_match_indices: Vec::new(),
            search_list_state: None,
            context_menu: None,
            on_decide_approval: None,
            on_send,
            capture_start: Box::new(StartSessionRequest::default),
            resolve_message_model_selection: Box::new(|_, _, _, _| None),
            on_interrupt,
            on_stop_session,
            on_open_new_session: Arc::new(|| {}),
            on_toggle_diff: Arc::new(|| {}),
            active_account_label: None,
            can_switch_account_new_session: false,
            model_picker: ThreadModelPickerController::default(),
            model_picker_focus: cx.focus_handle().tab_stop(true),
            model_picker_search: String::new(),
            model_picker_search_focus: cx.focus_handle().tab_stop(true),
            model_favorites: Vec::new(),
            owner_autonomy_cap: None,
            draft_autonomy: None,
            model_picker_permission_error: None,
            on_toggle_favorite_model: None,
            on_change_autonomy: None,
            model_picker_trigger_bounds: Arc::new(Mutex::new(None)),
            home_mode_active: Arc::default(),
            mention_candidates: Vec::new(),
            home_mention_candidates: Vec::new(),
            mention_active_index: 0,
            mention_dismissed_start: None,
            slash_commands: Vec::new(),
            slash_active_index: 0,
            slash_dismissed_start: None,
            is_side_chat_session: false,
            side_chat_parent_id: None,
            side_chat_parent_blocked_reason: None,
            side_chat_deliveries: HashMap::new(),
            side_chat_completed_answer: None,
            on_add_side_chat_to_parent: None,
            workflow_btw_priority: false,
            on_side_chat: None,
            pending_side_chat_child: None,
            side_chat_submitting: false,
            on_compact_session: None,
            on_update_compaction_policy: None,
            on_export_thread: None,
            working_started_at: None,
            working_last_activity_at: None,
            working_final_elapsed_ms: None,
            working_details_expanded: false,
            working_stopped_by_user: false,
            working_dismissed_note_key: None,
            working_last_user_item_id: None,
            working_last_prompt: None,
            working_last_attachments: Vec::new(),
            working_progress: ThreadTurnProgressTracker::default(),
            awaiting_turn_confirmation: false,
            working_was_active: false,
            pending_stop_after_send: false,
            working_tick_gen: 0,
            working_tick_task: None,
            submitted_a2ui_labels_by_session: HashMap::new(),
            a2ui_label_session_order: std::collections::VecDeque::new(),
            last_a2ui_submit: None,
            a2ui_toggle_overrides_by_session: HashMap::new(),
            a2ui_toggle_session_order: std::collections::VecDeque::new(),
            a2ui_action_tx,
            _a2ui_action_task: a2ui_action_task,
            a2ui_layout_probe: None,
            a2ui_click_probe: None,
            #[cfg(feature = "test-support")]
            dock_click_probe: None,
            mcp_preview_servers: Vec::new(),
            recovery: ThreadRecoveryState::default(),
            on_resume_recovery: None,
            on_dismiss_recovery: None,
            on_refresh_models: None,
            on_connect_provider: None,
            on_sign_in_again: None,
            login_again: Default::default(),
            on_open_image_preview: None,
            on_open_loopback_url: None,
            workspace_root: None,
            session_context_tokens: None,
            session_context_usage: None,
            session_usage_stale: false,
            context_panel_expanded: false,
            context_toggle_bounds: Arc::new(Mutex::new(None)),
            compact_pending_sessions: HashMap::new(),
            compact_pending_seq: 0,
            compact_status_sessions: HashMap::new(),
            compaction_policy_pending: false,
            compaction_threshold_draft_percent: None,
            compact_suggestion_dismissed_sessions: std::collections::VecDeque::new(),
            work_items: Vec::new(),
            work_items_session_id: None,
            work_items_order: HashMap::new(),
            work_items_order_sessions: std::collections::VecDeque::new(),
            work_items_scroll_handle: ScrollHandle::new(),
            work_items_expanded: false,
            work_items_show_closed: false,
            work_items_connection_writable: true,
            work_items_device_read_only: false,
            work_items_error: None,
            work_items_error_item_id: None,
            work_item_add_open: false,
            work_item_title_composer: ComposerBuffer::new(),
            work_item_constraint_composer: ComposerBuffer::new(),
            work_item_active_field: None,
            work_item_draft_key: None,
            work_item_create_in_flight: false,
            work_item_create_in_flight_key: None,
            work_item_create_error: None,
            work_item_pending_ids: HashSet::new(),
            work_item_req_seq_by_item: HashMap::new(),
            work_item_menu: None,
            work_items_history_open: false,
            work_items_history: Vec::new(),
            work_items_history_session_id: None,
            work_items_history_loading: false,
            work_items_history_error: None,
            work_items_history_req_seq: 0,
            work_items_history_scroll_handle: ScrollHandle::new(),
            on_create_work_item: None,
            on_transition_work_item: None,
            on_refresh_work_items: None,
            on_load_work_item_history: None,
            streaming_md_cache: Arc::new(Mutex::new(StreamingMarkdownCache::default())),
            followups_enabled: true,
            followups_send_on_click: false,
            has_pending_user_question: false,
            question_dock: crate::question_dock_state::QuestionDockController::default(),
            followup_state: FollowupSuggestionState::default(),
            layout_probe: None,
            work_items_layout_probe: None,
            suppress_empty_placeholder: false,
            send_held_by_modal: false,
            start: None,
            start_tx: None,
        }
    }

    pub fn set_suppress_empty_placeholder(&mut self, suppress: bool) {
        self.suppress_empty_placeholder = suppress;
    }

    pub fn set_followups_enabled(&mut self, enabled: bool) -> bool {
        if self.followups_enabled == enabled {
            return false;
        }
        self.followups_enabled = enabled;
        true
    }

    pub fn set_followups_send_on_click(&mut self, enabled: bool) -> bool {
        if self.followups_send_on_click == enabled {
            return false;
        }
        self.followups_send_on_click = enabled;
        true
    }

    pub fn set_has_pending_user_question(&mut self, pending: bool) -> bool {
        if self.has_pending_user_question == pending {
            return false;
        }
        self.has_pending_user_question = pending;
        true
    }

    pub fn set_followups(&mut self, session_id: &str, followups: Option<SessionFollowups>) -> bool {
        if self.session_id.as_deref() != Some(session_id) {
            return false;
        }
        self.followup_state.set(followups)
    }

    pub fn clear_followups(&mut self) -> bool {
        self.followup_state.clear()
    }

    fn has_active_decision_card(&self) -> bool {
        let scope = a2ui_scope_key(self.session_id.as_deref());
        let submitted = self.submitted_a2ui_labels_by_session.get(&scope);
        let pending = self
            .last_a2ui_submit
            .as_ref()
            .filter(|p| p.scope == scope)
            .map(|p| p.block_id.as_str());
        has_active_decision_card_in_items(&self.items, submitted, pending)
    }

    pub fn visible_followup_suggestion(&self) -> Option<&FollowupSuggestion> {
        if !self.followups_enabled
            || self.new_task_draft
            || self.displayed_session_id.is_none()
            || self.displayed_session_id != self.session_id
            || self.is_session_archived()
            || self.loading
            || self.draft_scope_locked
            || self.send_connection().is_none()
            || self.is_turn_active()
            || self.dictation.is_some()
            || self.composer.is_composing()
            || !self.composer.text().is_empty()
            || !self.pending_attachments.is_empty()
            || self.outbox.recall.is_some()
            || !self.pending_approvals.is_empty()
            || self.has_pending_user_question
            || self.has_active_decision_card()
            || self.active_slash_popup().is_some()
            || self.active_mention_popup().is_some()
        {
            return None;
        }
        self.followup_state.active()
    }

    fn insert_active_followup_draft(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prompt) = self.visible_followup_suggestion().map(|s| s.prompt.clone()) else {
            return false;
        };
        self.search_focused = false;
        self.context_menu = None;
        self.model_picker.close();
        self.composer.clear();
        self.composer.replace_text_in_range(None, &prompt);
        self.composer.set_cursor_utf8(prompt.len());
        self.inline_composer
            .reset_to_plain_text_preserving_attachment_count(&prompt, prompt.len());
        self.composer_scroll_y = px(0.0);
        self.reset_mention_nav();
        self.reset_slash_nav();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
        true
    }

    pub fn apply_active_followup_suggestion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.insert_active_followup_draft(cx) {
            return false;
        }
        self.focus_handle.focus(window);
        true
    }

    pub fn click_active_followup_suggestion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if should_send_followup_on_apply(true, self.followups_send_on_click, self.can_send())
            && let Some(prompt) = self.visible_followup_suggestion().map(|s| s.prompt.clone())
        {
            self.submit_content(prompt, Vec::new(), cx);
            self.focus_handle.focus(window);
            return true;
        }
        self.apply_active_followup_suggestion(window, cx)
    }

    pub fn set_on_create_work_item(&mut self, handler: WorkItemCreateHandler) {
        self.on_create_work_item = Some(handler);
    }

    pub fn set_on_transition_work_item(&mut self, handler: WorkItemTransitionHandler) {
        self.on_transition_work_item = Some(handler);
    }

    pub fn set_on_refresh_work_items(&mut self, handler: Arc<dyn Fn(String) + Send + Sync>) {
        self.on_refresh_work_items = Some(handler);
    }

    pub fn set_on_load_work_item_history(&mut self, handler: WorkItemHistoryHandler) {
        self.on_load_work_item_history = Some(handler);
    }

    pub(crate) fn can_mutate_work_items(&self) -> bool {
        !self.is_session_archived()
            && self.work_items_connection_writable
            && !self.work_items_device_read_only
    }

    pub(crate) fn on_work_items_connection_reset(&mut self) {
        self.work_item_create_in_flight = false;
        self.work_item_create_in_flight_key = None;
        self.work_item_active_field = None;
        self.work_item_pending_ids.clear();
        self.work_items_history_loading = false;
        self.work_item_menu = None;
    }

    pub(crate) fn reset_work_items_for_server_change(&mut self) {
        self.work_items.clear();
        self.work_items_session_id = None;
        self.work_items_order.clear();
        self.work_items_order_sessions.clear();
        self.work_items_device_read_only = false;
        self.reset_work_items_session_ui_state();
    }

    fn reset_work_items_session_ui_state(&mut self) {
        self.work_items_expanded = false;
        self.work_items_show_closed = false;
        self.work_items_error = None;
        self.work_items_error_item_id = None;
        self.work_item_add_open = false;
        self.work_item_title_composer.clear();
        self.work_item_constraint_composer.clear();
        self.work_item_active_field = None;
        self.work_item_draft_key = None;
        self.work_item_create_in_flight = false;
        self.work_item_create_in_flight_key = None;
        self.work_item_create_error = None;
        self.work_item_pending_ids.clear();
        self.work_item_req_seq_by_item.clear();
        self.work_item_menu = None;
        self.work_items_history_open = false;
        self.work_items_history.clear();
        self.work_items_history_session_id = None;
        self.work_items_history_loading = false;
        self.work_items_history_error = None;
        self.work_items_history_req_seq = 0;
    }

    fn in_work_item_form(&self) -> bool {
        !self.new_task_draft
            && self.session_id.is_some()
            && self.can_mutate_work_items()
            && self.work_item_add_open
            && self.work_item_active_field.is_some()
    }

    fn in_secondary_input(&self) -> bool {
        self.in_work_item_form() || (self.search_open && self.search_focused)
    }

    fn focus_work_item_field(
        &mut self,
        field: WorkItemDraftField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.work_item_menu = None;
        self.model_picker.close();
        self.search_focused = false;
        self.work_item_active_field = Some(field);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn trigger_work_items_refresh(&self) {
        if let (Some(sid), Some(cb)) =
            (self.session_id.clone(), self.on_refresh_work_items.as_ref())
        {
            cb(sid);
        }
    }

    fn trigger_work_items_history_refresh(&mut self) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        if !self.work_items_history_open {
            return;
        }
        self.work_items_history_loading = true;
        self.work_items_history_error = None;
        if let Some(cb) = self.on_load_work_item_history.as_ref() {
            cb(sid);
        } else {
            self.work_items_history_loading = false;
            self.work_items_history_error =
                Some("기록을 불러올 수 없는 상태예요. 다시 시도해 주세요.".to_string());
        }
    }

    pub fn submit_new_work_item(&mut self, cx: &mut Context<Self>) -> bool {
        if self.work_item_create_in_flight {
            return false;
        }
        if !self.can_mutate_work_items() {
            self.work_item_create_error = Some(
                "지금은 읽기 전용이거나 연결이 끊겨서 할 일을 저장할 수 없어요. 작성한 내용은 그대로 남겨 뒀어요."
                    .to_string(),
            );
            cx.notify();
            return false;
        }
        let Some(sid) = self.session_id.clone() else {
            return false;
        };
        let title = self.work_item_title_composer.text().trim().to_string();
        if title.is_empty() {
            self.work_item_create_error = Some("할 일 제목을 입력해 주세요.".to_string());
            cx.notify();
            return false;
        }
        let constraint_trimmed = self.work_item_constraint_composer.text().trim().to_string();
        let key = resolve_work_item_idempotency_key(
            &mut self.work_item_draft_key,
            &title,
            &constraint_trimmed,
            generate_work_item_idempotency_key,
        );
        let constraint = (!constraint_trimmed.is_empty()).then_some(constraint_trimmed);
        let Some(cb) = self.on_create_work_item.clone() else {
            self.work_item_create_error =
                Some("서버와 연결되지 않았어요. 작성한 내용은 그대로 남겨 뒀어요.".to_string());
            cx.notify();
            return false;
        };
        self.work_item_create_in_flight = true;
        self.work_item_create_in_flight_key = Some(key.clone());
        self.work_item_create_error = None;
        cb(sid, title, constraint, key);
        cx.notify();
        true
    }

    pub(crate) fn handle_work_items_update_result(
        &mut self,
        session_id: String,
        request_seq: u64,
        kind: WorkItemsUpdateKind,
        target_item_id: Option<&str>,
        idempotency_key: Option<&str>,
        result: Result<(Vec<SessionWorkItem>, Option<u64>), WorkItemOpError>,
    ) -> bool {
        if self.session_id.as_deref() != Some(session_id.as_str()) {
            return false;
        }
        let last_order = self.work_items_order.get(&session_id).copied();
        let prev_item_req_seq =
            target_item_id.and_then(|id| self.work_item_req_seq_by_item.get(id).copied());
        let current_items = if self.work_items_session_id.as_deref() == Some(session_id.as_str()) {
            self.work_items.as_slice()
        } else {
            &[]
        };
        let (effect, order_update) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: last_order,
            current_items,
            prev_item_req_seq,
            in_flight_create_key: self.work_item_create_in_flight_key.as_deref(),
            kind,
            request_seq,
            target_item_id,
            idempotency_key,
            result,
        });
        if effect.clear_create_in_flight {
            self.work_item_create_in_flight = false;
            self.work_item_create_in_flight_key = None;
        }
        if effect.clear_create_key {
            self.work_item_draft_key = None;
        }
        if effect.clear_create_draft {
            self.work_item_create_error = None;
            self.work_item_title_composer.clear();
            self.work_item_constraint_composer.clear();
            self.work_item_active_field = None;
            self.work_item_add_open = false;
        } else if let Some(err) = effect.create_error {
            self.work_item_create_error = Some(err);
        }
        if let Some((item_id, seq)) = effect.record_item_req_seq {
            let entry = self.work_item_req_seq_by_item.entry(item_id).or_insert(0);
            *entry = (*entry).max(seq);
        }
        if let Some(item_id) = effect.remove_pending_id {
            self.work_item_pending_ids.remove(&item_id);
        }
        if effect.lock_device_read_only {
            self.work_items_device_read_only = true;
            self.work_item_active_field = None;
        }
        if effect.close_menu {
            self.work_item_menu = None;
        }
        if let Some((merged, maybe_items)) = order_update {
            let slot = touch_bounded_session_map_with_cap(
                &mut self.work_items_order,
                &mut self.work_items_order_sessions,
                &session_id,
                MAX_THREAD_WORK_ITEMS_ORDER_SESSIONS,
            );
            *slot = merged;
            if let Some(items) = maybe_items {
                self.set_work_items(session_id, items);
            }
        }
        apply_work_items_error_update(
            &mut self.work_items_error,
            &mut self.work_items_error_item_id,
            effect.work_items_error,
        );
        let _ = effect.applied;
        effect.needs_conflict_refresh
    }

    pub(crate) fn apply_work_item_history_result(
        &mut self,
        session_id: String,
        request_seq: u64,
        result: Result<Vec<SessionWorkItemHistoryEntry>, String>,
    ) -> bool {
        if self.session_id.as_deref() != Some(session_id.as_str()) {
            return false;
        }
        if self.work_items_history_session_id.as_deref() == Some(session_id.as_str())
            && request_seq < self.work_items_history_req_seq
        {
            return false;
        }
        self.work_items_history_session_id = Some(session_id);
        self.work_items_history_req_seq = request_seq;
        self.work_items_history_loading = false;
        match result {
            Ok(entries) => {
                self.work_items_history = entries;
                self.work_items_history_error = None;
            }
            Err(err) => {
                self.work_items_history_error = Some(err);
            }
        }
        true
    }

    pub fn set_work_items(&mut self, session_id: String, items: Vec<SessionWorkItem>) {
        if self.work_items_session_id.as_deref() != Some(session_id.as_str()) {
            self.work_items_session_id = Some(session_id);
            self.reset_work_items_session_ui_state();
        }
        self.work_items = items;
    }

    pub fn work_items_summary_for_session(&self, session_id: &str) -> Option<(usize, usize)> {
        if self.work_items_session_id.as_deref() != Some(session_id) {
            return None;
        }
        crate::overview_rail::summarize_work_items_progress(&self.work_items)
    }

    pub fn open_work_items_panel(&mut self, cx: &mut Context<Self>) {
        self.work_items_expanded = true;
        if count_open_work_items(&self.work_items) == 0 && !self.work_items.is_empty() {
            self.work_items_show_closed = true;
        }
        self.work_item_add_open = false;
        self.work_item_active_field = None;
        self.work_items_history_open = false;
        cx.notify();
    }

    /// Applies a work-items update only when its ledger/request sequence is not older than the last applied update for that session.
    pub fn apply_ordered_work_items(
        &mut self,
        session_id: String,
        ledger_seq: Option<u64>,
        request_seq: Option<u64>,
        items: Vec<SessionWorkItem>,
    ) -> bool {
        let incoming = WorkItemsOrderMarker {
            ledger_seq,
            request_seq,
        };
        let last = self.work_items_order.get(&session_id).copied();
        let current_items = if self.work_items_session_id.as_deref() == Some(session_id.as_str()) {
            self.work_items.as_slice()
        } else {
            &[]
        };
        if !should_apply_work_items_update_with_items(last, incoming, current_items, &items) {
            return false;
        }
        let merged = merge_work_items_order(last, incoming);
        let slot = touch_bounded_session_map_with_cap(
            &mut self.work_items_order,
            &mut self.work_items_order_sessions,
            &session_id,
            MAX_THREAD_WORK_ITEMS_ORDER_SESSIONS,
        );
        *slot = merged;
        self.set_work_items(session_id, items);
        true
    }

    pub fn visible_work_items(&self) -> &[SessionWorkItem] {
        if self.new_task_draft {
            return &[];
        }
        let Some(active_sid) = self.session_id.as_deref() else {
            return &[];
        };
        if self.work_items_session_id.as_deref() != Some(active_sid) {
            return &[];
        }
        &self.work_items
    }

    fn insert_unfinished_work_items_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = build_unfinished_work_items_resume_prompt(self.visible_work_items())
        else {
            return;
        };
        self.search_focused = false;
        self.work_item_active_field = None;
        self.composer.clear();
        self.composer.replace_text_in_range(None, &prompt);
        self.inline_composer
            .reset_to_plain_text_preserving_attachment_count(&prompt, prompt.len());
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn trigger_work_item_transition(
        &mut self,
        item_id: String,
        status: &str,
        evidence_ref: Option<&str>,
        expected_revision: i64,
    ) {
        if !self.can_mutate_work_items() {
            self.work_items_error =
                Some("보관한 대화나 읽기 전용 연결에서는 할 일을 바꿀 수 없어요.".to_string());
            self.work_items_error_item_id = None;
            return;
        }
        if self.work_item_pending_ids.contains(&item_id) {
            return;
        }
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        if let Some(cb) = &self.on_transition_work_item {
            apply_work_item_transition_start(
                &mut self.work_item_pending_ids,
                &mut self.work_items_error,
                &mut self.work_items_error_item_id,
                item_id.clone(),
            );
            cb(
                sid,
                item_id,
                status.to_string(),
                evidence_ref.map(ToString::to_string),
                expected_revision,
            );
        }
    }

    fn render_work_item_draft_field(
        &self,
        id: &'static str,
        field: WorkItemDraftField,
        placeholder: &'static str,
        window: &Window,
        palette: &ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let focused = self.focus_handle.is_focused(window)
            && self.work_item_add_open
            && self.work_item_active_field == Some(field);
        let value = match field {
            WorkItemDraftField::Title => self.work_item_title_composer.text(),
            WorkItemDraftField::Constraint => self.work_item_constraint_composer.text(),
        };
        div()
            .id(id)
            .w_full()
            .min_w_0()
            .min_h(px(component_size::CONTROL_SM))
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(palette.field_border(focused))
            .flex()
            .items_center()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_work_item_field(field, window, cx);
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(type_scale::UI))
                    .text_color(if value.is_empty() {
                        rgb(palette.fg4)
                    } else {
                        rgb(palette.fg)
                    })
                    .truncate()
                    .child(if value.is_empty() {
                        placeholder.to_string()
                    } else {
                        value.to_string()
                    }),
            )
    }

    /// Returns true when the active session (or its owning project) is archived and work items are read-only.
    pub fn is_session_archived(&self) -> bool {
        self.archive_project_id.is_some()
            || self.session_archived
            || self.session_status.eq_ignore_ascii_case("archived")
    }

    pub(crate) fn archive_notice(&self) -> &'static str {
        if self.own_archive
            || self.archive_project_id.is_some()
            || self.session_status.eq_ignore_ascii_case("archived")
        {
            "보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요."
        } else {
            "프로젝트가 보관돼 있어서 읽기만 할 수 있어요."
        }
    }

    fn render_work_items_checklist_bar(
        &self,
        window: &Window,
        palette: &ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.new_task_draft || self.session_id.is_none() {
            return None;
        }
        let items = self.visible_work_items();
        if items.is_empty()
            && (self.loading || self.suppress_empty_placeholder || self.items.is_empty())
        {
            return None;
        }
        let total = items.len();
        let open_count = count_open_work_items(items);
        let closed_count = total.saturating_sub(open_count);
        let done_count = items
            .iter()
            .filter(|item| item.status == "verified_done")
            .count();
        let is_archived = self.is_session_archived();
        let can_mutate = self.can_mutate_work_items();
        let (summary_badge_label, summary_badge_tone, summary_badge_glyph) = if total == 0 {
            ("아직 없음".to_string(), StatusTone::Idle, "○")
        } else if open_count > 0 {
            (
                format_work_items_summary_badge_label(open_count, done_count),
                StatusTone::Running,
                "●",
            )
        } else {
            (
                format_work_items_summary_badge_label(open_count, done_count),
                StatusTone::Done,
                "✓",
            )
        };
        let secondary_count = if total == 0 {
            None
        } else {
            format_work_items_secondary_count(open_count, done_count, total)
        };
        let (resume_bg, resume_fg) = primary_action_style(palette, true);
        let probe = self.layout_probe.clone();
        let child_probe = self.work_items_layout_probe.as_ref();
        let toggle_label = work_items_expand_button_label(self.work_items_expanded, open_count);

        let mut header_left_div = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U))
            .child(render_ui_title_semibold(palette).child("할 일"))
            .child(status_pill(
                palette,
                summary_badge_glyph,
                summary_badge_label,
                summary_badge_tone,
            ));
        if let Some(secondary) = secondary_count {
            header_left_div = header_left_div.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(secondary),
            );
        }
        if is_archived {
            header_left_div = header_left_div.child(status_pill(
                palette,
                "•",
                "보관된 대화 · 읽기 전용",
                StatusTone::Idle,
            ));
        } else if !can_mutate {
            header_left_div =
                header_left_div.child(status_pill(palette, "•", "읽기 전용", StatusTone::Idle));
        }
        if let Some(label) =
            live_stream_unsupported_label_ko(self.live_todo_support, self.live_subagent_support)
        {
            header_left_div =
                header_left_div.child(status_pill(palette, "•", label, StatusTone::Idle));
        }
        let header_left =
            probe_div_children(child_probe, "work-items-header-left", header_left_div);

        let header_probe = probe.clone();
        let header_child_probe = child_probe.cloned();
        let mut header_row = render_wrap_row_between_fit()
            .when(
                header_probe.is_some() || header_child_probe.is_some(),
                |el| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Some(p) = &header_probe
                            && let Ok(mut map) = p.lock()
                        {
                            if let Some(b) = children.first().copied() {
                                map.insert("work-items-header-left", b);
                            }
                            if let Some(b) = children.get(1).copied() {
                                map.insert("work-items-header-actions", b);
                            }
                        }
                        if let Some(cp) = &header_child_probe {
                            let mut sink = cp.borrow_mut();
                            for (ix, child) in children.iter().enumerate() {
                                sink.push((format!("work-items-header[{ix}]"), *child));
                            }
                        }
                    })
                },
            )
            .child(header_left);

        let mut actions_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1U))
            .max_w_full();
        if open_count > 0 && can_mutate {
            actions_row = actions_row.child(
                div()
                    .id("work-items-resume-unfinished")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(resume_bg)
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(resume_fg)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.insert_unfinished_work_items_prompt(window, cx);
                    }))
                    .child("남은 작업 이어서 하기"),
            );
        }
        if can_mutate {
            actions_row = actions_row.child(
                div()
                    .id("work-items-add-toggle")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.work_item_add_open = !this.work_item_add_open;
                        this.work_item_create_error = None;
                        if this.work_item_add_open {
                            this.work_items_history_open = false;
                            this.work_items_expanded = false;
                            this.focus_work_item_field(WorkItemDraftField::Title, window, cx);
                        } else {
                            this.work_item_active_field = None;
                            cx.notify();
                        }
                    }))
                    .child(if self.work_item_add_open {
                        "넣기 닫기"
                    } else {
                        "할 일 넣기"
                    }),
            );
        }
        actions_row = actions_row.child(
            div()
                .id("work-items-history-toggle")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::SM))
                .bg(if self.work_items_history_open {
                    rgb(palette.s3)
                } else {
                    rgb(palette.s2)
                })
                .hover(|s| s.bg(rgb(palette.s3)))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.work_items_history_open = !this.work_items_history_open;
                    if this.work_items_history_open {
                        this.work_item_add_open = false;
                        this.work_item_active_field = None;
                        this.work_items_expanded = false;
                        this.trigger_work_items_history_refresh();
                    }
                    cx.notify();
                }))
                .child(if self.work_items_history_open {
                    "기록 닫기"
                } else {
                    "바뀐 기록"
                }),
        );
        actions_row = actions_row.child(
            div()
                .id("work-items-refresh")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.trigger_work_items_refresh();
                    if this.work_items_history_open {
                        this.trigger_work_items_history_refresh();
                    }
                    cx.notify();
                }))
                .child("새로고침"),
        );
        if total > 0 {
            actions_row = actions_row.child(
                div()
                    .id("work-items-toggle")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.work_items_expanded = !this.work_items_expanded;
                        if this.work_items_expanded {
                            this.work_item_add_open = false;
                            this.work_item_active_field = None;
                            this.work_items_history_open = false;
                        }
                        cx.notify();
                    }))
                    .child(toggle_label),
            );
        }
        header_row = header_row.child(probe_div_children(
            child_probe,
            "work-items-header-actions",
            actions_row,
        ));

        let mut card = div()
            .w_full()
            .mt(px(space::S2U))
            .px(px(space::S3U))
            .py(px(space::S1_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s1))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .when_some(child_probe.cloned(), |el, p| {
                el.on_children_prepainted(move |children, _, _| {
                    let mut sink = p.borrow_mut();
                    for (ix, child) in children.iter().enumerate() {
                        sink.push((format!("work-items-card-sections[{ix}]"), *child));
                    }
                })
            })
            .id("thread-work-items-bar")
            .child(header_row);

        let viewport_max_h = if self.work_items_error.is_some() {
            dim::legacy::D96
        } else {
            WORK_ITEMS_LIST_MAX_H_PX
        };
        if let Some(err) = self.work_items_error.as_deref() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            card = card.child(
                div()
                    .id("work-items-error-banner")
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .text_color(danger_fg)
                            .child(err.to_string()),
                    )
                    .child(
                        div()
                            .id("work-items-error-dismiss")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s1))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(danger_border)
                            .text_size(px(type_scale::XS2))
                            .text_color(danger_fg)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.work_items_error = None;
                                this.work_items_error_item_id = None;
                                cx.notify();
                            }))
                            .child("닫기"),
                    ),
            );
        }

        if self.work_item_add_open && can_mutate {
            let can_submit = !self.work_item_create_in_flight
                && !self.work_item_title_composer.text().trim().is_empty();
            let (submit_bg, submit_fg) = primary_action_style(palette, can_submit);
            let (danger_fg, _, _) = danger_pill_colors(palette);
            let mut form = div()
                .id("work-items-add-form")
                .w_full()
                .p(px(space::S2_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child("할 일 제목 (필수)"),
                )
                .child(self.render_work_item_draft_field(
                    "work-item-title-input",
                    WorkItemDraftField::Title,
                    "예: 오래된 기기에서도 저장되는지 보기",
                    window,
                    palette,
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child("지킬 것 (선택)"),
                )
                .child(self.render_work_item_draft_field(
                    "work-item-constraint-input",
                    WorkItemDraftField::Constraint,
                    "예: 30번 저장해서 모두 남아 있음",
                    window,
                    palette,
                    cx,
                ));
            if let Some(create_err) = self.work_item_create_error.as_deref() {
                form = form.child(
                    div()
                        .id("work-item-create-error")
                        .text_size(px(type_scale::XS2))
                        .text_color(danger_fg)
                        .child(create_err.to_string()),
                );
            }
            form = form.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("work-item-create-submit")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S3U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(submit_bg)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(submit_fg)
                            .when(can_submit, |el| el.cursor_pointer())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_new_work_item(cx);
                            }))
                            .child(if self.work_item_create_in_flight {
                                "저장하는 중…"
                            } else {
                                "넣기"
                            }),
                    )
                    .child(
                        div()
                            .id("work-item-create-cancel")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s1))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.work_item_add_open = false;
                                this.work_item_active_field = None;
                                this.work_item_create_error = None;
                                cx.notify();
                            }))
                            .child("취소"),
                    ),
            );
            card = card.child(form);
        }

        if self.work_items_history_open {
            let mut history_panel = div()
                .id("work-items-history-panel")
                .w_full()
                .p(px(space::S2_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child("바뀐 기록"),
                );
            if self.work_items_history_loading {
                history_panel = history_panel.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("기록을 불러오는 중…"),
                );
            } else if let Some(hist_err) = self.work_items_history_error.as_deref() {
                let (danger_fg, _, _) = danger_pill_colors(palette);
                history_panel = history_panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(type_scale::XS2))
                                .text_color(danger_fg)
                                .child(hist_err.to_string()),
                        )
                        .child(
                            div()
                                .id("work-items-history-retry")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S2U))
                                .py(px(space::S1U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s1))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_work_items_history_refresh();
                                    cx.notify();
                                }))
                                .child("다시 불러오기"),
                        ),
                );
            } else if self.work_items_history.is_empty() {
                history_panel = history_panel.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("아직 바뀐 기록이 없어요."),
                );
            } else {
                let mut rows = div().w_full().flex().flex_col().gap(px(space::S1U));
                for entry in self.work_items_history.iter().rev() {
                    let (time, summary, actor) = format_work_item_history_entry_ko(entry);
                    let mut detail_col = div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .child(summary),
                        );
                    if let Some(ev) = entry
                        .evidence_ref
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        detail_col = detail_col.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(format!("근거: {ev}")),
                        );
                    }
                    rows = rows.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(time),
                            )
                            .child(detail_col)
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(actor),
                            ),
                    );
                }
                history_panel = history_panel.child(
                    render_block_scroll_viewport(
                        "thread-work-items-history-scroll",
                        &self.work_items_history_scroll_handle,
                        rows,
                    )
                    .flex_none()
                    .max_h(px(viewport_max_h)),
                );
            }
            card = card.child(history_panel);
        }

        if self.work_items_expanded && total > 0 {
            let displayed_items = filter_displayed_work_items(items, self.work_items_show_closed);
            if let Some(closed_toggle_label) =
                work_items_closed_toggle_label(closed_count, self.work_items_show_closed)
            {
                let mut filter_bar = render_wrap_row_between();
                if displayed_items.is_empty() {
                    filter_bar = filter_bar.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child("남은 작업이 없습니다."),
                    );
                }
                filter_bar = filter_bar.child(
                    div()
                        .id("work-items-toggle-closed")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::PILL))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.work_items_show_closed = !this.work_items_show_closed;
                            cx.notify();
                        }))
                        .child(closed_toggle_label),
                );
                card = card.child(probe_div_children(
                    child_probe,
                    "work-items-filter-bar",
                    filter_bar,
                ));
            }
            if !displayed_items.is_empty() {
                let mut list_col = div().w_full().flex().flex_col().gap(px(space::S1U));
                for (idx, item) in displayed_items.iter().enumerate() {
                    let badge = work_item_status_badge_spec(&item.status);
                    let item_id_confirm = item.id.clone();
                    let item_id_drop = item.id.clone();
                    let is_open = item.is_open();

                    let mut text_col = div()
                        .min_w(px(dim::legacy::D120))
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_open {
                                    rgb(palette.fg)
                                } else {
                                    rgb(palette.fg3)
                                })
                                .child(item.title.clone()),
                        );
                    if let Some(constraint) = item
                        .verbatim_constraint
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        text_col = text_col.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(format!("조건: {constraint}")),
                        );
                    }
                    if let Some(report_line) = format_work_item_done_report_ko(item) {
                        let (report_fg, _, _) = palette.badge_colors(StatusTone::Running);
                        text_col = text_col.child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "work-item-done-report-{idx}"
                                ))))
                                .text_size(px(type_scale::XS2))
                                .text_color(report_fg)
                                .child(report_line),
                        );
                    }

                    let row_left = div()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(px(space::S2U))
                        .min_w(px(dim::legacy::D120))
                        .flex_1()
                        .when_some(child_probe.cloned(), |el, p| {
                            el.on_children_prepainted(move |children, _, _| {
                                let mut sink = p.borrow_mut();
                                for (ix, child) in children.iter().enumerate() {
                                    sink.push((format!("work-items-row-left-{idx}[{ix}]"), *child));
                                }
                            })
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child(status_badge(palette, badge)),
                        )
                        .child(text_col);

                    let mut row = div()
                        .w_full()
                        .px(px(space::S3U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .justify_between()
                        .gap(px(space::S2U))
                        .when_some(child_probe.cloned(), |el, p| {
                            el.on_children_prepainted(move |children, _, _| {
                                let mut sink = p.borrow_mut();
                                for (ix, child) in children.iter().enumerate() {
                                    sink.push((format!("work-items-row-{idx}[{ix}]"), *child));
                                }
                            })
                        })
                        .id(ElementId::Name(SharedString::from(format!(
                            "work-item-row-{idx}"
                        ))))
                        .child(row_left);

                    let transitions = work_item_more_menu_transitions(&item.status);
                    if can_mutate && (is_open || !transitions.is_empty()) {
                        let is_pending = self.work_item_pending_ids.contains(&item.id);
                        let item_revision = item.revision;
                        let item_id_more = item.id.clone();
                        let item_title_more = item.title.clone();
                        let item_status_more = item.status.clone();
                        let mut row_actions = div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1U))
                            .max_w_full()
                            .when_some(child_probe.cloned(), |el, p| {
                                el.on_children_prepainted(move |children, _, _| {
                                    let mut sink = p.borrow_mut();
                                    for (ix, child) in children.iter().enumerate() {
                                        sink.push((
                                            format!("work-items-row-actions-{idx}[{ix}]"),
                                            *child,
                                        ));
                                    }
                                })
                            });
                        if is_open {
                            row_actions = row_actions
                                .child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "work-item-confirm-{idx}"
                                        ))))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s1))
                                        .when(!is_pending, |el| {
                                            el.hover(|s| s.bg(rgb(palette.s3))).cursor_pointer()
                                        })
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(if is_pending {
                                            rgb(palette.fg4)
                                        } else {
                                            rgb(palette.fg)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.trigger_work_item_transition(
                                                item_id_confirm.clone(),
                                                "verified_done",
                                                Some("user_confirmed"),
                                                item_revision,
                                            );
                                            cx.notify();
                                        }))
                                        .child("완료 처리"),
                                )
                                .child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "work-item-drop-{idx}"
                                        ))))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s1))
                                        .when(!is_pending, |el| {
                                            el.hover(|s| s.bg(rgb(palette.s3))).cursor_pointer()
                                        })
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(if is_pending {
                                            rgb(palette.fg4)
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.trigger_work_item_transition(
                                                item_id_drop.clone(),
                                                "dropped_by_user",
                                                None,
                                                item_revision,
                                            );
                                            cx.notify();
                                        }))
                                        .child("제외"),
                                );
                        }
                        if !transitions.is_empty() {
                            row_actions = row_actions.child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "work-item-more-{idx}"
                                    ))))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s1))
                                    .when(!is_pending, |el| {
                                        el.hover(|s| s.bg(rgb(palette.s3))).cursor_pointer()
                                    })
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(if is_pending {
                                        rgb(palette.fg4)
                                    } else {
                                        rgb(palette.fg2)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            if this.work_item_pending_ids.contains(&item_id_more) {
                                                return;
                                            }
                                            this.context_menu = None;
                                            this.model_picker.close();
                                            let already_open = this
                                                .work_item_menu
                                                .as_ref()
                                                .is_some_and(|m| m.item_id == item_id_more);
                                            if already_open {
                                                this.work_item_menu = None;
                                            } else {
                                                this.work_item_menu = Some(WorkItemMenuTarget {
                                                    item_id: item_id_more.clone(),
                                                    title: item_title_more.clone(),
                                                    status: item_status_more.clone(),
                                                    revision: item_revision,
                                                    position: event.position,
                                                });
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .child("더 보기"),
                            );
                        }
                        row = row.child(row_actions);
                    }
                    list_col = list_col.child(row);
                }
                let list_viewport = render_block_scroll_viewport(
                    "thread-work-items-scroll",
                    &self.work_items_scroll_handle,
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .w_full()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(
                                    "긴 대화나 요약 뒤에도 남은 작업이 빠지지 않도록 자동 유지합니다.",
                                ),
                        )
                        .child(probe_div_children(
                            child_probe,
                            "work-items-rows",
                            list_col,
                        )),
                )
                .flex_none()
                .max_h(px(viewport_max_h));
                card = card.child(probe_div_children(
                    child_probe,
                    "work-items-viewport",
                    div().w_full().flex_none().child(list_viewport),
                ));
            }
        }

        Some(
            probe_div_children(child_probe, "work-items-bar", centered_reading_row(card))
                .flex_shrink_0(),
        )
    }

    pub fn set_session_context_usage(
        &mut self,
        tokens: Option<u64>,
        context_usage: Option<SessionContextUsageSummary>,
        stale: bool,
        cx: &mut Context<Self>,
    ) {
        let mut changed = self.session_usage_stale != stale;
        self.session_usage_stale = stale;
        if self.session_context_tokens != tokens {
            self.session_context_tokens = tokens;
            changed = true;
        }
        if self.session_context_usage != context_usage {
            if context_usage.is_none() {
                self.context_panel_expanded = false;
                self.close_composer_tools();
            }
            self.session_context_usage = context_usage;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    pub fn set_display_lang(
        &mut self,
        lang: crate::ui_components::nara::NaraDisplayLang,
        cx: &mut Context<Self>,
    ) {
        if self.display_lang == lang {
            return;
        }
        self.display_lang = lang;
        self.sync_search_list();
        cx.notify();
    }

    pub fn set_completion_checks_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.completion_checks_available == available {
            return;
        }
        self.completion_checks_available = available;
        let count = visible_thread_item_count_for(&self.items, available);
        self.list_state.reset(count);
        self.sync_search_list();
        cx.notify();
    }

    pub fn set_session_completion_check_usage(
        &mut self,
        usage: Option<desk_protocol::SessionCheckUsageSummary>,
        cx: &mut Context<Self>,
    ) {
        if self.session_completion_check_usage != usage {
            self.session_completion_check_usage = usage;
            cx.notify();
        }
    }

    pub fn apply_compaction_policy_result(
        &mut self,
        result: Result<Option<SessionContextUsageSummary>, String>,
        cx: &mut Context<Self>,
    ) {
        self.compaction_policy_pending = false;
        match result {
            Ok(context_usage) => {
                if context_usage.is_none() {
                    self.context_panel_expanded = false;
                    self.close_composer_tools();
                }
                self.compaction_threshold_draft_percent = None;
                self.session_context_usage = context_usage;
                self.error_message = None;
            }
            Err(err) => {
                self.error_message = Some(err);
            }
        }
        cx.notify();
    }

    pub fn apply_session_compaction_custom_percent(&mut self, pct: u8, cx: &mut Context<Self>) {
        if self.compaction_policy_pending || self.is_compact_pending() || self.is_session_archived()
        {
            return;
        }
        if !(1..=100).contains(&pct) {
            self.error_message =
                Some("세션 자동 압축 임계값은 1~100 사이 정수여야 합니다.".to_string());
            cx.notify();
            return;
        }
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        let Some(handler) = self.on_update_compaction_policy.clone() else {
            return;
        };
        self.compaction_threshold_draft_percent = Some(pct);
        self.compaction_policy_pending = true;
        self.error_message = None;
        cx.notify();
        handler(
            session_id,
            UpdateSessionRequest {
                auto_compact_mode: Some("custom".to_string()),
                auto_compact_threshold_percent: Some(Some(pct)),
                ..Default::default()
            },
        );
    }

    pub fn delegate_session_compaction_to_provider(&mut self, cx: &mut Context<Self>) {
        if self.compaction_policy_pending || self.is_compact_pending() || self.is_session_archived()
        {
            return;
        }
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        let Some(handler) = self.on_update_compaction_policy.clone() else {
            return;
        };
        self.compaction_policy_pending = true;
        self.error_message = None;
        cx.notify();
        handler(
            session_id,
            UpdateSessionRequest {
                auto_compact_mode: Some("provider".to_string()),
                ..Default::default()
            },
        );
    }

    pub fn release_session_compaction_override(&mut self, cx: &mut Context<Self>) {
        if self.compaction_policy_pending || self.is_compact_pending() || self.is_session_archived()
        {
            return;
        }
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        let Some(handler) = self.on_update_compaction_policy.clone() else {
            return;
        };
        self.compaction_policy_pending = true;
        self.error_message = None;
        cx.notify();
        handler(
            session_id,
            UpdateSessionRequest {
                auto_compact_mode: Some("inherit".to_string()),
                ..Default::default()
            },
        );
    }

    pub fn is_compact_pending(&self) -> bool {
        self.session_id
            .as_deref()
            .is_some_and(|sid| self.compact_pending_sessions.contains_key(sid))
    }

    pub fn is_session_compact_pending(&self, session_id: &str) -> bool {
        self.compact_pending_sessions.contains_key(session_id)
    }

    pub fn clear_all_compact_pending(&mut self) {
        self.compact_pending_sessions.clear();
        for status in self.compact_status_sessions.values_mut() {
            if matches!(status.phase, CompactionPhase::Busy) {
                status.phase = CompactionPhase::Interrupted(None);
            }
        }
    }

    pub fn compact_pending_reason(&self) -> Option<&'static str> {
        self.is_compact_pending()
            .then_some(compact_pending_reason(self.display_lang))
    }

    pub fn can_retry_manual_compact(&self) -> bool {
        !self.is_session_archived()
            && !self.is_compact_pending()
            && !self.is_turn_active()
            && self.session_id.is_some()
            && self.on_compact_session.is_some()
            && self.send_connection().is_some()
            && self.controls_ready()
    }

    pub fn trigger_manual_compact(&mut self, cx: &mut Context<Self>) {
        let _ = self.start_manual_compact(cx);
    }

    fn start_manual_compact(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_session_archived() {
            return false;
        }
        if self.is_compact_pending() {
            cx.notify();
            return false;
        }
        if self.is_turn_active() {
            self.error_message = Some(compact_running_reason(self.display_lang).to_string());
            cx.notify();
            return false;
        }
        let Some(session_id) = self.session_id.clone() else {
            return false;
        };
        let Some(handler) = self.on_compact_session.clone() else {
            return false;
        };
        if self.send_connection().is_none() || !self.controls_ready() {
            return false;
        }
        self.compact_pending_seq = self.compact_pending_seq.wrapping_add(1);
        let request_seq = self.compact_pending_seq;
        self.compact_pending_sessions
            .insert(session_id.clone(), request_seq);
        self.compact_status_sessions.insert(
            session_id.clone(),
            CompactionStatusState {
                request_seq,
                phase: CompactionPhase::Busy,
                expanded: false,
                anchor_item_id: None,
            },
        );
        self.error_message = None;
        cx.notify();
        handler(session_id, request_seq);
        true
    }

    pub fn finish_manual_compact(
        &mut self,
        session_id: &str,
        request_seq: u64,
        error: Option<String>,
        show_error: bool,
        cx: &mut Context<Self>,
    ) {
        let _ = show_error;
        let matched = self.compact_pending_sessions.get(session_id).copied() == Some(request_seq);
        if matched {
            self.compact_pending_sessions.remove(session_id);
        }
        let status_matches = self
            .compact_status_sessions
            .get(session_id)
            .is_some_and(|s| s.request_seq == request_seq);
        if status_matches || matched {
            let phase = match error {
                Some(err) => CompactionPhase::Failed(err),
                None => CompactionPhase::Done,
            };
            let anchor_item_id = (matches!(phase, CompactionPhase::Done)
                && self.session_id.as_deref() == Some(session_id))
            .then(|| self.items.last().map(|it| it.id.clone()))
            .flatten();
            self.compact_status_sessions.insert(
                session_id.to_string(),
                CompactionStatusState {
                    request_seq,
                    phase,
                    expanded: false,
                    anchor_item_id,
                },
            );
        }
        cx.notify();
    }

    fn render_compaction_status_bar(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let sid = self.session_id.as_deref()?;
        let status = self.compact_status_sessions.get(sid)?;
        if matches!(status.phase, CompactionPhase::Done)
            && let (Some(anchor_id), Some(latest_item)) =
                (status.anchor_item_id.as_deref(), self.items.last())
            && latest_item.id != anchor_id
        {
            return None;
        }
        let is_ko = matches!(
            self.display_lang,
            crate::ui_components::nara::NaraDisplayLang::Ko
        );
        let disconnected = self.send_connection().is_none();
        let (icon_name, icon_color, label, error_detail, is_retryable) = match &status.phase {
            CompactionPhase::Busy if disconnected => (
                IconName::Stop,
                palette.fg3,
                if is_ko {
                    "대화 압축이 중단됐어요"
                } else {
                    "Compaction interrupted"
                },
                None,
                true,
            ),
            CompactionPhase::Busy => (
                IconName::Refresh,
                palette.fg2,
                if is_ko {
                    "대화 압축 요청 중"
                } else {
                    "Requesting compaction"
                },
                None,
                false,
            ),
            CompactionPhase::Done => (
                IconName::Check,
                palette.done,
                if is_ko {
                    "압축 준비됨 · 다음 답변부터 적용"
                } else {
                    "Compaction queued · applies next reply"
                },
                None,
                false,
            ),
            CompactionPhase::Failed(err) => (
                IconName::Alert,
                palette.failed,
                if is_ko {
                    "대화를 압축하지 못했어요"
                } else {
                    "Couldn't compact the conversation"
                },
                (!err.trim().is_empty()).then_some(err.as_str()),
                true,
            ),
            CompactionPhase::Interrupted(err) => (
                IconName::Stop,
                palette.fg3,
                if is_ko {
                    "대화 압축이 중단됐어요"
                } else {
                    "Compaction interrupted"
                },
                err.as_deref().filter(|s| !s.trim().is_empty()),
                true,
            ),
        };
        let can_retry = is_retryable && self.can_retry_manual_compact();
        let detail_text = if is_ko {
            "이전 대화를 요약해 다음 답변부터 사용해요. 대화 기록과 작성 중인 글은 그대로 남아요."
        } else {
            "Older messages are summarized for the next reply. Your history and draft stay intact."
        };
        let expanded = status.expanded;
        let action_el = if is_retryable {
            div()
                .id("thread-compaction-retry")
                .flex_shrink_0()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::PILL))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(if can_retry { palette.fg } else { palette.fg3 }))
                .when(can_retry, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.can_retry_manual_compact() {
                                this.trigger_manual_compact(cx);
                            }
                        }))
                })
                .when(!can_retry, |d| d.opacity(crate::theme::opacity::DISABLED))
                .child(if is_ko { "다시 시도" } else { "Retry" })
                .into_any_element()
        } else {
            div()
                .id("thread-compaction-explain-toggle")
                .flex_shrink_0()
                .px(px(space::S1_5U))
                .py(px(space::S1U))
                .rounded(px(radius::PILL))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(palette.hov)))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(sid) = this.session_id.as_deref()
                        && let Some(entry) = this.compact_status_sessions.get_mut(sid)
                    {
                        entry.expanded = !entry.expanded;
                        cx.notify();
                    }
                }))
                .child(icon_svg(
                    if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg3)),
                ))
                .into_any_element()
        };
        let mut bar = div()
            .id("thread-compaction-status-bar")
            .w_full()
            .flex_shrink_0()
            .px(px(space::S3U))
            .pb(px(space::S1U))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(space::S0_5U))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg2))
                    .child(icon_svg(
                        icon_name,
                        component_size::ICON_SM,
                        Hsla::from(rgb(icon_color)),
                    ))
                    .child(label)
                    .child(action_el),
            );
        if is_retryable {
            if let Some(err) = error_detail {
                bar = bar.child(
                    div()
                        .max_w(px(crate::theme::modal_layout::LIMIT_SWITCH_MAX_WIDTH_PX))
                        .px(px(space::S2U))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(err.to_string()),
                );
            }
        } else if expanded {
            bar = bar.child(
                div()
                    .id("thread-compaction-explain")
                    .max_w(px(crate::theme::modal_layout::LIMIT_SWITCH_MAX_WIDTH_PX))
                    .px(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(detail_text),
            );
        }
        Some(bar.into_any_element())
    }

    fn context_popup(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.context_panel_expanded || self.new_task_draft || self.session_id.is_none() {
            return None;
        }
        let usage = self.session_context_usage.as_ref()?;
        let display = build_session_context_display(usage).with_freshness(self.session_usage_stale);
        let is_archived = self.is_session_archived();
        let is_compact_pending = self.is_compact_pending();
        let is_pending = self.compaction_policy_pending || is_compact_pending;
        let draft_pct = self
            .compaction_threshold_draft_percent
            .or(usage.compaction.threshold_percent)
            .unwrap_or(50);
        let bounds = self.composer_bounds?;
        let (mut card, top) = crate::composer::context_card(
            bounds,
            self.context_toggle_bounds.clone(),
            &display,
            palette,
            window,
            cx,
            |pane| pane.context_panel_expanded = false,
        );
        if !is_archived {
            let mut preset_row = div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1U));
            for pct in [10u8, 25, 40, 50, 75, 85] {
                let active = draft_pct == pct;
                preset_row = preset_row.child(
                    render_pill_toggle_button(
                        ("thread-compaction-preset", u32::from(pct)),
                        format!("{pct}%"),
                        active,
                        palette,
                    )
                    .when(!is_pending, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.compaction_threshold_draft_percent = Some(pct);
                            cx.notify();
                        }))
                    }),
                );
            }

            let mut actions_row = div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U))
                .child(
                    render_secondary_button(
                        "thread-compaction-apply-custom",
                        format!("{draft_pct}% 적용"),
                        palette,
                    )
                    .when(!is_pending, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_session_compaction_custom_percent(draft_pct, cx);
                        }))
                    }),
                )
                .child(
                    render_secondary_button(
                        "thread-compaction-delegate-provider",
                        "프로바이더 위임",
                        palette,
                    )
                    .when(
                        !is_pending && !display.is_provider_delegated,
                        |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.delegate_session_compaction_to_provider(cx);
                            }))
                        },
                    ),
                )
                .child(
                    render_secondary_button(
                        "thread-compaction-release-override",
                        "해제 (상속)",
                        palette,
                    )
                    .when(!is_pending && display.can_release_override, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.release_session_compaction_override(cx);
                        }))
                    }),
                )
                .child(
                    render_secondary_button("thread-compaction-compact-now", "지금 압축", palette)
                        .when(!is_pending, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_manual_compact(cx);
                            }))
                        }),
                );
            if is_compact_pending {
                actions_row = actions_row.child(render_mono_tag_chip(
                    compact_pending_chip_label(self.display_lang),
                    palette,
                ));
            } else if is_pending {
                actions_row = actions_row.child(render_mono_tag_chip("저장 중…", palette));
            }
            card = card.child(preset_row).child(actions_row);
        }
        Some(crate::composer::place_context_card(bounds, top, card))
    }

    pub fn dismiss_compact_suggestion(&mut self, cx: &mut Context<Self>) {
        if let Some(sid) = self.session_id.clone() {
            record_dismissed_compact_session(&mut self.compact_suggestion_dismissed_sessions, sid);
            cx.notify();
        }
    }

    pub fn set_recovery_handlers(
        &mut self,
        on_resume: Arc<dyn Fn(String) + Send + Sync>,
        on_dismiss: Arc<dyn Fn(String) + Send + Sync>,
    ) {
        self.on_resume_recovery = Some(on_resume);
        self.on_dismiss_recovery = Some(on_dismiss);
    }

    pub fn set_mcp_preview(&mut self, servers: Vec<McpPreviewServer>, cx: &mut Context<Self>) {
        if self.mcp_preview_servers != servers {
            self.mcp_preview_servers = servers;
            cx.notify();
        }
    }

    pub fn dismiss_resumable_session(&mut self, cx: &mut Context<Self>) {
        let dismissed_id = self.recovery.dismiss();
        if let Some(sid) = dismissed_id {
            if let Some(handler) = self.on_dismiss_recovery.clone() {
                handler(sid);
            }
            cx.notify();
        }
    }

    pub fn set_resumable_session(
        &mut self,
        entry: Option<ResumableSessionEntry>,
        now_ms: u64,
        cx: &mut Context<Self>,
    ) {
        if self.recovery.set_resumable_session(entry, now_ms) {
            cx.notify();
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn resumable_session_id(&self) -> Option<&str> {
        self.recovery
            .resumable_session
            .as_ref()
            .map(|entry| entry.id.as_str())
    }

    pub fn set_resuming_recovery(&mut self, resuming: bool, cx: &mut Context<Self>) {
        if self.recovery.set_resuming(resuming) {
            cx.notify();
        }
    }

    pub fn tick_recovery_timer(&mut self, now_ms: u64) -> bool {
        self.recovery.tick_timer(now_ms)
    }

    pub fn set_on_decide_approval(&mut self, handler: ApproveHandler) {
        self.on_decide_approval = Some(handler);
    }

    pub fn set_on_decide_tool_approval(&mut self, handler: ToolApprovalDecideHandler) {
        self.on_decide_tool_approval = Some(handler);
    }

    pub fn set_shared_tool_approval_deciding(&mut self, shared: Arc<Mutex<HashSet<String>>>) {
        self.tool_approvals.set_shared_deciding(shared);
    }

    pub fn set_on_queue_handlers(
        &mut self,
        on_send_now: QueueMessageHandler,
        on_edit: QueueEditHandler,
        on_delete: QueueMessageHandler,
    ) {
        self.on_queue_send_now = Some(on_send_now);
        self.on_queue_edit = Some(on_edit);
        self.on_queue_delete = Some(on_delete);
    }

    pub fn sync_tool_approvals(
        &mut self,
        session_id: Option<&str>,
        generation: u64,
        gate: ToolApprovalGate,
        cx: &mut Context<Self>,
    ) -> Option<ToolApprovalLoad> {
        let before = self.approval_cards();
        let before_notice = self.tool_approvals.load_notice();
        let load = self.tool_approvals.sync(session_id, generation, gate);
        if self.approval_cards() != before || self.tool_approvals.load_notice() != before_notice {
            cx.notify();
        }
        load
    }

    pub fn reload_tool_approvals(&mut self, session_id: &str) -> Option<ToolApprovalLoad> {
        self.tool_approvals.reload_for(session_id)
    }

    pub fn retry_tool_approvals(&mut self) -> Option<ToolApprovalLoad> {
        self.tool_approvals.retry_failed_load()
    }

    pub fn tool_approvals_loaded(
        &mut self,
        load: &ToolApprovalLoad,
        result: Result<Vec<SessionToolApprovalRecord>, ToolApprovalFailure>,
        cx: &mut Context<Self>,
    ) {
        let folded = self.tool_approvals.loaded(load, result);
        for record in folded {
            self.upsert_folded_approval(record);
        }
        cx.notify();
    }

    pub fn tool_approval_decided(
        &mut self,
        approval: &SessionToolApprovalRecord,
        result: Result<SessionToolApprovalRecord, ToolApprovalFailure>,
        cx: &mut Context<Self>,
    ) -> Option<ToolApprovalLoad> {
        let (folded, load) = self.tool_approvals.decided(approval, result);
        if let Some(record) = folded {
            self.upsert_folded_approval(record);
        }
        cx.notify();
        load
    }

    pub fn record_provider_failover_event(
        &mut self,
        event: &desk_protocol::ProviderFailoverEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let recorded = self.failover_notices.record(event);
        if recorded && self.session_id.as_deref() == event.session_target_id() {
            cx.notify();
        }
        recorded
    }

    pub fn active_failover_notice(&self) -> Option<(&str, bool)> {
        self.failover_notices.notice_for(self.session_id.as_deref())
    }

    pub fn clear_failover_notice_for_session(&mut self, session_id: &str) -> bool {
        self.failover_notices.clear_session(session_id)
    }

    pub fn clear_all_failover_notices(&mut self) {
        self.failover_notices.clear_all();
    }

    pub fn set_inbox_notice(&mut self, notice: Option<&'static str>, cx: &mut Context<Self>) {
        if self.inbox_notice != notice {
            self.inbox_notice = notice;
            cx.notify();
        }
    }

    pub fn clear_tool_approvals_and_queue_on_disconnect(&mut self) {
        self.tool_approvals.clear_for_disconnect();
        self.inbox_notice = None;
        self.cancel_queue_edit();
        self.clear_queue_state();
    }

    pub fn approval_cards(&self) -> Vec<ToolApprovalCard> {
        let mut cards: Vec<ToolApprovalCard> = self
            .pending_approvals
            .iter()
            .map(|item| ToolApprovalCard::from_inbox(item.clone(), self.inbox_notice))
            .collect();
        cards.extend(self.tool_approvals.cards());
        cards
    }

    pub fn has_tool_approval_surface(&self) -> bool {
        !self.folded_approvals.is_empty()
            || !self.pending_approvals.is_empty()
            || self.tool_approvals.shows(self.session_id.as_deref())
    }

    fn answer_approval_card(
        &mut self,
        card: &ToolApprovalCard,
        approve: bool,
        cx: &mut Context<Self>,
    ) {
        if is_tool_approval_item(&card.item.id) {
            if let Some(record) = self.tool_approvals.begin(&card.item.id, approve) {
                if let Some(cb) = self.on_decide_tool_approval.clone() {
                    cb(record, approve);
                }
                cx.notify();
            }
            return;
        }
        let allowed = if approve {
            card.can_approve
        } else {
            card.can_reject
        };
        if !allowed {
            return;
        }
        self.record_inline_approval_decision(&card.item, approve);
        if let Some(cb) = &self.on_decide_approval {
            cb(card.item.clone(), approve);
        }
        cx.notify();
    }

    pub fn sync_queue_issued_seq(&mut self, seq: u64) {
        self.queue_load_seq = self.queue_load_seq.max(seq);
    }

    pub fn clear_queue_stop_pending_on_error(&mut self) -> bool {
        let was_pending = self.queue_stop_pending;
        self.queue_stop_pending = false;
        was_pending
    }

    pub fn apply_queue_loaded_with_seq(
        &mut self,
        sid: &str,
        msgs: Vec<QueuedMessageRecord>,
        loaded_seq: u64,
    ) {
        if self.session_id.as_deref() != Some(sid) {
            return;
        }
        self.queue_load_seq = self.queue_load_seq.max(loaded_seq);
        if self.queue_stop_pending
            && loaded_seq > self.queue_stop_seq
            && (!can_interrupt_session(&self.session_status) || msgs.is_empty())
        {
            self.queue_stop_pending = false;
        }
        reconcile_queue_snapshot_and_recovery(
            &msgs,
            &mut self.pending_queued_snapshots,
            &mut self.preserved_recovery_keys,
            &mut self.preserved_queue_message_ids,
            &mut self.outbox,
            Some(loaded_seq),
            self.queue_stop_pending,
        );
        let cancel_edit =
            should_cancel_queue_edit_after_load(self.queue_editing_message_id.as_deref(), &msgs);
        self.queued_messages = msgs;
        if cancel_edit {
            self.cancel_queue_edit();
        }
    }

    pub fn apply_queue_action_result(
        &mut self,
        sid: &str,
        message_id: &str,
        result: Result<Vec<QueuedMessageRecord>, String>,
    ) {
        if self.session_id.as_deref() != Some(sid) {
            return;
        }
        if self.busy_queue_message_id.as_deref() == Some(message_id) {
            self.busy_queue_message_id = None;
        }
        match result {
            Ok(msgs) => {
                reconcile_queue_snapshot_and_recovery(
                    &msgs,
                    &mut self.pending_queued_snapshots,
                    &mut self.preserved_recovery_keys,
                    &mut self.preserved_queue_message_ids,
                    &mut self.outbox,
                    None,
                    self.queue_stop_pending,
                );
                let cancel_edit = should_cancel_queue_edit_after_action(
                    self.queue_editing_message_id.as_deref(),
                    message_id,
                    &msgs,
                );
                self.queued_messages = msgs;
                if cancel_edit {
                    self.cancel_queue_edit();
                }
            }
            Err(err) => {
                self.error_message = Some(err);
            }
        }
    }

    pub fn begin_queue_edit(&mut self, msg: &QueuedMessageRecord) {
        if self.queue_editing_message_id.is_none() {
            self.queue_saved_composer_text = Some(self.composer.text().to_string());
            self.queue_saved_inline_composer = Some(self.inline_composer.clone());
        }
        self.queue_editing_message_id = Some(msg.id.clone());
        self.composer.clear();
        self.composer.replace_text_in_range(None, msg.text());
        self.inline_composer
            .reset_to_plain_text_preserving_attachment_count(
                msg.text(),
                self.composer.cursor_utf8(),
            );
        self.composer_scroll_y = px(0.0);
        self.error_message = None;
    }

    pub fn cancel_queue_edit(&mut self) {
        if restore_queue_edit_draft_with_inline(
            &mut self.queue_editing_message_id,
            &mut self.queue_saved_composer_text,
            &mut self.queue_saved_inline_composer,
            &mut self.composer,
            &mut self.inline_composer,
            &mut self.pending_attachments,
        ) {
            self.composer_scroll_y = px(0.0);
        }
        self.prune_deferred_temp_attachments();
    }

    pub fn clear_queue_state(&mut self) {
        self.queued_messages.clear();
        self.preserved_queue_message_ids.clear();
        self.pending_queued_snapshots.clear();
        self.preserved_recovery_keys.clear();
        self.queue_stop_pending = false;
        self.queue_stop_seq = 0;
        self.busy_queue_message_id = None;
        self.queue_editing_message_id = None;
        self.queue_saved_composer_text = None;
        self.queue_saved_inline_composer = None;
        self.prune_deferred_temp_attachments();
    }

    pub fn submit_queue_edit(&mut self, cx: &mut Context<Self>) {
        if self.is_compact_pending() {
            self.error_message = Some(compact_pending_reason(self.display_lang).to_string());
            cx.notify();
            return;
        }
        let Some((sid, mid)) = resolve_queue_edit_submit_target(
            self.session_id.as_deref(),
            self.queue_editing_message_id.as_deref(),
            self.on_queue_edit.is_some(),
            self.busy_queue_message_id.is_some(),
            self.connected,
            self.is_session_archived(),
            self.work_items_device_read_only,
        ) else {
            return;
        };
        let Some(cb) = self.on_queue_edit.clone() else {
            return;
        };
        let next_text = self.composer.text().trim().to_string();
        if next_text.is_empty() {
            self.error_message = Some("수정할 내용을 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        self.busy_queue_message_id = Some(mid.clone());
        self.error_message = None;
        cb(sid, mid, next_text);
        cx.notify();
    }

    pub fn set_start_options(&mut self, capture: impl Fn() -> StartSessionRequest + 'static) {
        self.capture_start = Box::new(capture);
    }

    pub fn set_model_selection_resolver(
        &mut self,
        resolver: impl Fn(
            Option<&str>,
            &str,
            &ModelSelection,
            &[PickerProvider],
        ) -> Option<SendMessageModelSelection>
        + 'static,
    ) {
        self.resolve_message_model_selection = Box::new(resolver);
    }

    fn active_send_model_selection(&self, text: &str) -> Option<SendMessageModelSelection> {
        let selection = self.model_picker.model_selection.as_ref()?;
        (self.resolve_message_model_selection)(
            self.session_id.as_deref(),
            text,
            selection,
            &self.model_picker.picker_providers,
        )
    }

    pub fn send_connection(&self) -> Option<u64> {
        self.outbox
            .verified_connection(self.send_ready, self.draft_scope_locked)
    }

    pub(crate) fn set_draft_scope_locked(&mut self, locked: bool) {
        if locked {
            self.dictation = None;
        }
        let was_locked = self.draft_scope_locked;
        self.draft_scope_locked = locked;
        if was_locked && !locked {
            self.restore_selected_input();
        }
    }

    fn restore_selected_input(&mut self) {
        if self.composer.is_composing()
            || !self.composer.text().is_empty()
            || !self.pending_attachments.is_empty()
        {
            return;
        }
        if let Some(saved) = self.outbox.take_saved_input(
            self.send_ready,
            self.draft_scope_locked,
            &mut self.saved_inputs,
            &mut self.saved_inputs_order,
        ) {
            self.composer = saved.composer;
            self.pending_attachments = saved.files;
            let inline_matches = saved.inline_composer.serialize_text() == self.composer.text()
                && saved.inline_composer.attachments().len() == self.pending_attachments.len();
            if inline_matches {
                self.inline_composer = saved.inline_composer;
            } else {
                self.inline_composer.reset_to_plain_text_and_attachments(
                    self.composer.text(),
                    self.pending_attachments.clone(),
                );
            }
            self.draft_project = saved.project;
        }
    }

    pub fn suspend_send(&mut self) {
        self.dictation = None;
        self.outbox.sync_recall(None, false, false);
        self.invalidate_effort_target("");
        self.effort_cycle.on_blur();
        self.send_ready = false;
        self.displayed_session_id = None;
        self.items.clear();
        self.followup_state.clear();
        self.collapsed_inline_reports.clear();
        self.list_state.reset(0);
        self.login_again.clear_sessions();
        self.reset_working_tracking();
    }

    pub fn set_send_connection(&mut self, generation: u64, server: Arc<str>) {
        if self.send_ready
            && self
                .send_server
                .as_ref()
                .is_some_and(|previous| previous != &server)
        {
            self.suspend_send();
        }
        self.send_ready = true;
        if self.outbox.generation != generation {
            self.dictation = None;
            self.outbox.sync_recall(None, false, false);
        }
        self.outbox.generation = generation;
        if self.send_server.as_ref() == Some(&server) && self.outbox.active.is_some() {
            return;
        }
        self.send_server = Some(server);
        let chat = if let Some(sid) = &self.session_id {
            Chat::Existing(Arc::from(sid.as_str()))
        } else {
            self.outbox.fresh_chat()
        };
        self.select_chat(chat);
    }

    fn select_chat(&mut self, chat: Chat) {
        let next = self
            .send_server
            .as_ref()
            .filter(|_| self.send_ready)
            .map(|server| Origin {
                server: server.clone(),
                chat,
            });
        if next == self.outbox.active {
            return;
        }
        self.dictation = None;
        self.outbox.recall = None;
        self.composer_drag.end_drag();
        self.inline_composer.clear_drag_hover();
        self.effort_target_generation = self.effort_target_generation.wrapping_add(1);
        let next_effort_target = crate::composer_ux::EffortTarget {
            scope: match &next {
                Some(origin) => match &origin.chat {
                    Chat::Existing(sid) => format!("session:{sid}"),
                    Chat::New(_) => "draft".to_string(),
                },
                None => "draft".to_string(),
            },
            account: self.active_account_label.clone().unwrap_or_default(),
            model: self
                .current_effort_descriptor()
                .2
                .and_then(|s| s.model)
                .unwrap_or_default(),
            generation: self.effort_target_generation,
        };
        self.effort_cycle
            .invalidate_on_target_change(&next_effort_target);
        self.pending_effort_selection = None;
        self.effort_cycle.on_blur();
        self.expanded_send_files = None;
        if self.outbox.active.is_none() {
            if should_clear_inline_on_first_origin(&self.composer, &self.pending_attachments) {
                self.inline_composer.clear();
                self.prune_deferred_temp_attachments();
            }
            self.outbox.active = next;
            self.restore_selected_input();
            return;
        }
        let composer = std::mem::take(&mut self.composer);
        let inline_composer = std::mem::take(&mut self.inline_composer);
        let files = std::mem::take(&mut self.pending_attachments);
        let old = self.outbox.active.take().expect("previous origin");
        let keep_request = matches!(old.chat, Chat::New(_))
            && self
                .outbox
                .entries
                .values()
                .any(|entry| entry.intent.origin == old);
        if keep_request || !composer.text().is_empty() || !files.is_empty() {
            self.saved_inputs_order.retain(|o| o != &old);
            self.saved_inputs_order.push_back(old.clone());
            self.saved_inputs.insert(
                old,
                SavedComposer {
                    composer,
                    inline_composer,
                    files,
                    project: self.draft_project.clone(),
                },
            );
            while self.saved_inputs.len() > MAX_THREAD_SAVED_COMPOSER_ORIGINS {
                let evict_idx = self.saved_inputs_order.iter().position(|candidate| {
                    !self
                        .outbox
                        .entries
                        .values()
                        .any(|entry| &entry.intent.origin == candidate)
                });
                let Some(idx) = evict_idx else {
                    break;
                };
                if let Some(evict_origin) = self.saved_inputs_order.remove(idx) {
                    self.saved_inputs.remove(&evict_origin);
                    self.prune_deferred_temp_attachments();
                }
            }
        }
        self.outbox.active = next;
        self.restore_selected_input();
    }

    pub fn sending(&self) -> bool {
        self.outbox.sending()
    }

    pub fn set_on_change_model(&mut self, handler: ModelChangeHandler) {
        self.model_picker.on_change_model = Some(handler);
    }

    pub fn set_mention_candidates(
        &mut self,
        candidates: Vec<BotMentionCandidate>,
        home_candidates: Vec<BotMentionCandidate>,
        cx: &mut Context<Self>,
    ) {
        if self.mention_candidates != candidates || self.home_mention_candidates != home_candidates
        {
            self.mention_candidates = candidates;
            self.home_mention_candidates = home_candidates;
            self.mention_active_index = 0;
            cx.notify();
        }
    }

    fn reset_mention_nav(&mut self) {
        self.mention_active_index = 0;
        self.mention_dismissed_start = None;
    }

    fn reset_slash_nav(&mut self) {
        self.slash_active_index = 0;
        self.slash_dismissed_start = None;
    }

    pub fn set_slash_commands(&mut self, commands: Vec<SlashCommand>, cx: &mut Context<Self>) {
        if self.slash_commands != commands {
            self.slash_commands = commands;
            self.slash_active_index = 0;
            cx.notify();
        }
    }

    pub fn set_side_chat_context(
        &mut self,
        is_side_chat: bool,
        workflow_btw_priority: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_side_chat_session != is_side_chat
            || self.workflow_btw_priority != workflow_btw_priority
        {
            self.is_side_chat_session = is_side_chat;
            self.workflow_btw_priority = workflow_btw_priority;
            cx.notify();
        }
    }

    pub fn set_side_chat_parent_state(
        &mut self,
        parent_id: Option<String>,
        blocked_reason: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if self.side_chat_parent_id != parent_id
            || self.side_chat_parent_blocked_reason != blocked_reason
        {
            self.side_chat_parent_id = parent_id;
            self.side_chat_parent_blocked_reason = blocked_reason;
            cx.notify();
        }
    }

    pub fn set_side_chat_deliveries(
        &mut self,
        deliveries: HashMap<String, desk_protocol::SideChatDelivery>,
    ) {
        self.side_chat_deliveries = deliveries;
    }

    pub fn set_side_chat_completed_answer(&mut self, answer: Option<String>) {
        self.side_chat_completed_answer = answer;
    }

    pub fn trigger_side_chat_add_to_parent(&self) -> bool {
        if !self.is_side_chat_session || self.is_turn_active() {
            return false;
        }
        if self.side_chat_parent_blocked_reason.is_some() {
            return false;
        }
        let (Some(parent_id), Some(answer), Some(cb)) = (
            self.side_chat_parent_id.clone(),
            self.side_chat_completed_answer.clone(),
            self.on_add_side_chat_to_parent.clone(),
        ) else {
            return false;
        };
        cb(parent_id, answer);
        true
    }

    fn clear_side_chat_state(&mut self) {
        self.is_side_chat_session = false;
        self.side_chat_parent_id = None;
        self.side_chat_parent_blocked_reason = None;
        self.side_chat_deliveries.clear();
        self.side_chat_completed_answer = None;
    }

    pub fn set_on_add_side_chat_to_parent(
        &mut self,
        handler: Arc<dyn Fn(String, String) + Send + Sync>,
    ) {
        self.on_add_side_chat_to_parent = Some(handler);
    }

    pub fn set_on_side_chat(&mut self, handler: SideChatHandler) {
        self.on_side_chat = Some(handler);
    }

    pub(crate) fn clear_side_chat_submit_lock(
        &mut self,
        parent_session_id: Option<&str>,
        retained_child_id: Option<String>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.side_chat_submitting = false;
        if let (Some(parent), Some(child)) = (parent_session_id, retained_child_id)
            && self.session_id.as_deref() == Some(parent)
        {
            self.pending_side_chat_child = Some((parent.to_string(), child));
        } else if parent_session_id.is_none() {
            self.pending_side_chat_child = None;
        }
        if let Some(msg) = error
            && (parent_session_id.is_none() || self.session_id.as_deref() == parent_session_id)
        {
            self.error_message = Some(msg);
        }
        cx.notify();
    }

    pub(crate) fn finish_side_chat_success(&mut self, clear_draft: bool, cx: &mut Context<Self>) {
        self.side_chat_submitting = false;
        self.pending_side_chat_child = None;
        if clear_draft {
            self.composer.clear();
            self.composer_scroll_y = px(0.0);
            self.pending_attachments.clear();
            self.inline_composer.clear();
            self.prune_deferred_temp_attachments();
            self.reset_slash_nav();
        }
        cx.notify();
    }

    pub fn set_on_compact_session(&mut self, handler: CompactSessionHandler) {
        self.on_compact_session = Some(handler);
    }

    pub fn set_on_update_compaction_policy(&mut self, handler: UpdateSessionCompactionHandler) {
        self.on_update_compaction_policy = Some(handler);
    }

    pub fn set_on_stop_subagent(
        &mut self,
        auth_revoked: Arc<dyn Fn() -> bool + Send + Sync>,
        handler: StopSubagentHandler,
    ) {
        self.subagent_auth_revoked = Some(auth_revoked);
        self.on_stop_subagent = Some(handler);
    }

    pub fn set_subagents(
        &mut self,
        session_id: &str,
        projection: SubagentParentProjection,
        provider_support: desk_protocol::LiveStreamSupport,
    ) {
        if projection.session_id != session_id || projection.children.is_empty() {
            self.subagents = None;
            return;
        }
        match self.subagents.as_mut() {
            Some(coord) if coord.projection().session_id == session_id => {
                coord.reconcile_projection(projection);
            }
            _ => {
                self.subagent_scroll_handle = ScrollHandle::new();
                self.subagents = Some(SubagentControlCoordinator::from_projection(projection));
            }
        }
        if let Some(coord) = self.subagents.as_mut() {
            coord.set_connected(self.subagents_connected);
            coord.set_provider_support(provider_support);
        }
    }

    pub fn reset_subagents(&mut self) {
        self.subagents_connected = false;
        self.subagents = None;
        self.subtasks_sheet_open = false;
    }

    pub fn set_live_stream_support(
        &mut self,
        todo_support: desk_protocol::LiveStreamSupport,
        subagent_support: desk_protocol::LiveStreamSupport,
    ) {
        self.live_todo_support = todo_support;
        self.live_subagent_support = subagent_support;
    }

    pub fn refresh_subagent_support(
        &mut self,
        session_id: &str,
        support: desk_protocol::LiveStreamSupport,
    ) {
        if let Some(coord) = self.subagents.as_mut()
            && coord.projection().session_id == session_id
        {
            coord.set_provider_support(support);
        }
    }

    pub fn set_subagents_connected(&mut self, connected: bool) {
        self.subagents_connected = connected;
        if let Some(coord) = self.subagents.as_mut() {
            coord.set_connected(connected);
        }
    }

    pub fn subagent_coordinator(&self) -> Option<&SubagentControlCoordinator> {
        self.subagents.as_ref()
    }

    pub fn can_scroll_to_bottom(&self) -> bool {
        self.visible_item_count() > 0 && !self.is_search_filtering() && !self.is_following_latest()
    }

    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.floating_scroll_reveal_epoch = self.floating_scroll_reveal_epoch.wrapping_add(1);
        self.snap_to_bottom();
        cx.notify();
    }

    pub(crate) fn set_floating_dock_state(
        &mut self,
        device: Option<FloatingDevicePillData>,
        suppressed: bool,
    ) {
        if suppressed && !self.floating_dock_suppressed {
            self.floating_scroll_reveal_epoch = self.floating_scroll_reveal_epoch.wrapping_add(1);
        }
        self.floating_device_pill = device;
        self.floating_dock_suppressed = suppressed;
    }

    pub(crate) fn render_floating_dock(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        if !self.delegate_jump_to_bottom {
            return None;
        }
        let (active_subagents, total_subagents) = self.subagent_counts();
        let pill_mode = resolve_activity_pill_mode(
            self.floating_device_pill.is_some(),
            active_subagents,
            total_subagents,
        );
        let mode = resolve_floating_dock_mode(
            pill_mode != ActivityPillMode::Hidden,
            self.can_scroll_to_bottom(),
            self.floating_dock_suppressed,
        );
        if mode == FloatingDockMode::Hidden {
            return None;
        }
        let activity_pill = if matches!(
            mode,
            FloatingDockMode::ActivityOnly | FloatingDockMode::ActivityAndScroll
        ) {
            match (pill_mode, self.floating_device_pill.as_ref()) {
                (ActivityPillMode::DevicesAndAgents, Some(device)) => {
                    let dot_color = palette.tone_hex(device.tone);
                    Some(
                        div()
                            .id("concurrent-activity-pill")
                            .h(px(space::S8U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.surface_card))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .shadow(palette.lift_2())
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id(device.pill_id)
                                    .h_full()
                                    .cursor_pointer()
                                    .px(px(space::S3U))
                                    .hover(|s| s.bg(rgb(palette.s2)))
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .child(
                                        crate::features::live_surface::panel::render_device_glyph(
                                            palette.text_secondary,
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.text_primary))
                                            .whitespace_nowrap()
                                            .child(device.device_count.to_string()),
                                    )
                                    .child(
                                        div()
                                            .size(px(space::S1_5U))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(rgb(dot_color)),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(cb) = this.on_open_live_surface.clone() {
                                            cb(cx);
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(crate::theme::border::HAIRLINE))
                                    .h(px(space::S3U))
                                    .flex_shrink_0()
                                    .bg(rgba(palette.border_subtle)),
                            )
                            .child(
                                div()
                                    .id("concurrent-subagents-pill")
                                    .h_full()
                                    .cursor_pointer()
                                    .px(px(space::S3U))
                                    .hover(|s| s.bg(rgb(palette.s2)))
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .child(icon_svg(
                                        IconName::Bots,
                                        space::S3U,
                                        rgb(palette.text_secondary).into(),
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.text_primary))
                                            .whitespace_nowrap()
                                            .child(format!("{active_subagents}/{total_subagents}")),
                                    )
                                    .child(
                                        div()
                                            .size(px(space::S1_5U))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(rgb(palette.running)),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_subtasks_sheet(cx);
                                    })),
                            )
                            .into_any_element(),
                    )
                }
                (ActivityPillMode::DevicesOnly, Some(device)) => {
                    let dot_color = palette.tone_hex(device.tone);
                    Some(
                        div()
                            .id(device.pill_id)
                            .h(px(space::S8U))
                            .occlude()
                            .cursor_pointer()
                            .px(px(space::S3U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.surface_card))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .shadow(palette.lift_2())
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(crate::features::live_surface::panel::render_device_glyph(
                                palette.text_secondary,
                            ))
                            .child(
                                div()
                                    .max_w(px(dim::legacy::D248))
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.text_primary))
                                    .whitespace_nowrap()
                                    .child(device.label.clone()),
                            )
                            .child(
                                div()
                                    .size(px(space::S1_5U))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(rgb(dot_color)),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(cb) = this.on_open_live_surface.clone() {
                                    cb(cx);
                                }
                            }))
                            .into_any_element(),
                    )
                }
                (ActivityPillMode::AgentsOnly, _) => {
                    let label = match self.display_lang {
                        crate::ui_components::nara::NaraDisplayLang::Ko => {
                            format!("{active_subagents}/{total_subagents} 실행 중")
                        }
                        crate::ui_components::nara::NaraDisplayLang::En => {
                            format!("{active_subagents}/{total_subagents} running")
                        }
                    };
                    Some(
                        div()
                            .id("standalone-subagents-pill")
                            .h(px(space::S8U))
                            .occlude()
                            .cursor_pointer()
                            .px(px(space::S3U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.surface_card))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .shadow(palette.lift_2())
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(icon_svg(
                                IconName::Bots,
                                space::S3U,
                                rgb(palette.text_secondary).into(),
                            ))
                            .child(
                                div()
                                    .max_w(px(dim::legacy::D248))
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.text_primary))
                                    .whitespace_nowrap()
                                    .child(label),
                            )
                            .child(
                                div()
                                    .size(px(space::S1_5U))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(rgb(palette.running)),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_subtasks_sheet(cx);
                            }))
                            .into_any_element(),
                    )
                }
                _ => None,
            }
        } else {
            None
        };
        let has_activity = activity_pill.is_some();
        let reveal_epoch = self.floating_scroll_reveal_epoch;
        let scroll_btn = matches!(
            mode,
            FloatingDockMode::ScrollOnly | FloatingDockMode::ActivityAndScroll
        )
        .then(|| {
            let pane_entity = cx.entity().clone();
            let scroll_click: crate::features::workflows::af_start_modal::AfStartClickHandler =
                Rc::new(move |_, cx| {
                    pane_entity.update(cx, |this, cx| {
                        this.scroll_to_bottom(cx);
                    });
                });
            #[cfg(feature = "test-support")]
            if let Some(probe) = &self.dock_click_probe {
                probe
                    .borrow_mut()
                    .insert("floating-scroll-to-bottom-btn", Rc::clone(&scroll_click));
            }
            let gap_px = if has_activity { space::S2U } else { 0.0 };
            let has_unread = self.unread_message_id.is_some();
            let is_ko = matches!(
                self.display_lang,
                crate::ui_components::nara::NaraDisplayLang::Ko
            );
            let btn = div()
                .id("floating-scroll-to-bottom-btn")
                .flex_shrink_0()
                .h(px(space::S8U))
                .when(!has_unread, |d| d.w(px(space::S8U)))
                .when(has_unread, |d| d.px(px(space::S2_5U)).gap(px(space::S1U)))
                .rounded_full()
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .bg(rgb(palette.surface_card))
                .hover(|s| s.bg(rgb(palette.s2)))
                .shadow(palette.lift_2())
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, window, cx| scroll_click(window, cx))
                .child(icon_svg(
                    IconName::ChevronDown,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.text_secondary)),
                ))
                .when(has_unread, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg))
                            .child(if is_ko { "새 응답" } else { "New reply" }),
                    )
                });
            let target_w = if has_unread {
                space::S8U + space::S8U + space::S4U
            } else {
                space::S8U
            };
            div()
                .flex_shrink_0()
                .h(px(space::S8U))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_end()
                .child(btn)
                .with_animation(
                    ("floating-scroll-to-bottom-reveal", reveal_epoch),
                    Animation::new(crate::theme::motion::DUR_2)
                        .with_easing(crate::theme::motion::spring_ease_out),
                    move |this, delta| {
                        let base = this.ml(px(gap_px * delta)).opacity(delta);
                        if has_unread && delta >= 1.0 {
                            base
                        } else {
                            base.w(px(target_w * delta))
                        }
                    },
                )
        });
        let has_scroll_btn = scroll_btn.is_some();
        let dock_probe = self.layout_probe.clone();
        Some(
            div()
                .id("floating-activity-scroll-dock")
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3U))
                .pt(px(space::S1U))
                .pb(px(space::S2U))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(dock_probe, |el, probe| {
                            el.on_children_prepainted(move |children, _, _| {
                                if let Ok(mut map) = probe.lock() {
                                    if has_scroll_btn && let Some(btn_b) = children.last().copied()
                                    {
                                        map.insert("floating-scroll-to-bottom-btn", btn_b);
                                    }
                                    if let Some(first) = children.first().copied() {
                                        let last = children.last().copied().unwrap_or(first);
                                        let min_x = first.origin.x.min(last.origin.x);
                                        let min_y = first.origin.y.min(last.origin.y);
                                        let max_x = (first.origin.x + first.size.width)
                                            .max(last.origin.x + last.size.width);
                                        let max_y = (first.origin.y + first.size.height)
                                            .max(last.origin.y + last.size.height);
                                        map.insert(
                                            "floating-activity-scroll-dock",
                                            gpui::Bounds::from_corners(
                                                gpui::point(min_x, min_y),
                                                gpui::point(max_x, max_y),
                                            ),
                                        );
                                    }
                                }
                            })
                        })
                        .children(activity_pill)
                        .children(scroll_btn),
                ),
        )
    }

    pub fn subagent_counts(&self) -> (usize, usize) {
        let Some(coord) = self.visible_subagents() else {
            return (0, 0);
        };
        let children = &coord.projection().children;
        let active = children
            .iter()
            .filter(|c| c.status == desk_protocol::ItemStatus::InProgress)
            .count();
        (active, children.len())
    }

    #[cfg(feature = "test-support")]
    pub fn subagent_row_models(&self) -> Vec<crate::working_card::SubagentRowRenderModel> {
        self.visible_subagents()
            .map(|coord| {
                crate::working_card::build_subagent_panel_models(
                    coord,
                    &self.subagent_stop_context(coord),
                )
            })
            .unwrap_or_default()
    }

    fn visible_subagents(&self) -> Option<&SubagentControlCoordinator> {
        let coord = self.subagents.as_ref()?;
        let shown = self
            .displayed_session_id
            .as_deref()
            .or(self.session_id.as_deref());
        (shown == Some(coord.projection().session_id.as_str())).then_some(coord)
    }

    fn subagent_stop_context(&self, coord: &SubagentControlCoordinator) -> SubagentStopContext {
        let projection = coord.projection();
        SubagentStopContext {
            session_id: projection.session_id.clone(),
            parent_thread_id: projection.root_thread_id.clone(),
            parent_autonomy: projection.parent_autonomy,
            is_read_only_client: self.is_session_archived(),
            auth_revoked: self
                .subagent_auth_revoked
                .as_ref()
                .is_none_or(|revoked| revoked()),
            connected: coord.is_connected(),
        }
    }

    pub fn open_subagent_child(&mut self, child_thread_id: &str) {
        if let Some(coord) = self.subagents.as_mut() {
            coord.open_child(child_thread_id);
        }
    }

    pub fn return_to_subagent_parent(&mut self) {
        if let Some(coord) = self.subagents.as_mut() {
            coord.return_to_parent();
        }
    }

    pub fn subagent_stop_failed(&mut self, plan: &Arc<desk_protocol::SubagentStopPlan>) {
        if self
            .subagents
            .as_mut()
            .is_some_and(|coord| coord.invalidate_sent_control(plan))
        {
            self.error_message = Some(
                "멈춤 요청 결과를 확인하지 못했습니다. 하위 작업 상태를 다시 확인해 주세요."
                    .to_string(),
            );
        }
    }

    pub fn request_stop_subagent(&mut self, child_thread_id: &str) {
        let Some(coord) = self.visible_subagents() else {
            return;
        };
        let ctx = self.subagent_stop_context(coord);
        let Some(coord) = self.subagents.as_mut() else {
            return;
        };
        match coord.request_stop_child(child_thread_id, &ctx) {
            Ok(plan) => {
                if self
                    .on_stop_subagent
                    .as_ref()
                    .is_none_or(|handler| !handler(plan.clone()))
                {
                    self.subagent_stop_failed(&plan);
                }
            }
            Err(denial) => {
                self.error_message = Some(subagent_stop_denial_message_ko(denial).to_string());
            }
        }
    }

    fn render_subagent_panel(&self, palette: &ThemePalette, cx: &mut Context<Self>) -> Option<Div> {
        let coord = self.visible_subagents()?;
        let ctx = self.subagent_stop_context(coord);
        let rows = crate::working_card::build_subagent_panel_models(coord, &ctx);
        let breadcrumb = coord.active_return_breadcrumb();
        let weak_open = cx.entity().downgrade();
        let weak_stop = weak_open.clone();
        let weak_return = weak_open.clone();
        let callbacks = crate::working_card::SubagentPanelCallbacks {
            on_open_child: Some(Arc::new(move |cid: String, cx: &mut App| {
                let _ = weak_open.update(cx, |pane, cx| {
                    pane.open_subagent_child(&cid);
                    cx.notify();
                });
            })),
            on_stop_child: Some(Arc::new(move |cid: String, cx: &mut App| {
                let _ = weak_stop.update(cx, |pane, cx| {
                    pane.request_stop_subagent(&cid);
                    cx.notify();
                });
            })),
            on_return_parent: Some(Arc::new(move |cx: &mut App| {
                let _ = weak_return.update(cx, |pane, cx| {
                    pane.return_to_subagent_parent();
                    cx.notify();
                });
            })),
        };
        Some(crate::working_card::render_subagent_panel(
            coord.projection(),
            &rows,
            breadcrumb.as_ref(),
            &callbacks,
            palette,
        ))
    }

    pub fn set_on_export_thread(&mut self, handler: ExportThreadHandler) {
        self.on_export_thread = Some(handler);
    }

    fn has_completed_reply(&self) -> bool {
        self.items.iter().any(|it| {
            it.role_kind == ThreadRoleKind::Assistant && it.meta.as_deref() != Some("작성 중…")
        })
    }

    fn side_chat_disabled_reason(&self) -> Option<&'static str> {
        if self.is_side_chat_session {
            Some(SIDE_CHAT_NESTED_REASON_KO)
        } else if self.session_id.is_none() || !self.has_completed_reply() {
            Some(SIDE_CHAT_NEEDS_REPLY_REASON_KO)
        } else {
            None
        }
    }

    pub(crate) fn active_slash_popup(&self) -> Option<(Range<usize>, Vec<SlashSuggestion>, usize)> {
        if self.composer.is_composing() || self.in_secondary_input() {
            return None;
        }
        let cursor_byte = self.composer.selected_range().end;
        let (range, query) = extract_slash_command_query(self.composer.text(), cursor_byte)?;
        if self.slash_dismissed_start == Some(range.start) {
            return None;
        }
        let compact_disabled = if self.is_compact_pending() {
            Some(compact_pending_reason(self.display_lang))
        } else if self.is_turn_active() || self.sending() {
            Some(compact_running_reason(self.display_lang))
        } else {
            None
        };
        let items = build_slash_suggestions(
            &self.slash_commands,
            &query,
            self.side_chat_disabled_reason(),
            compact_disabled,
            self.session_id.is_some(),
            self.workflow_btw_priority,
        );
        let active_ix = if items.is_empty() {
            0
        } else {
            self.slash_active_index.min(items.len() - 1)
        };
        Some((range, items, active_ix))
    }

    pub(crate) fn apply_slash_pick(
        &mut self,
        range: Range<usize>,
        insert: &str,
        cx: &mut Context<Self>,
    ) {
        let prev_text = self.composer.text().to_string();
        let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
        let (next_text, next_cursor) = apply_slash_command(&prev_text, range.clone(), insert);
        if next_text.len() > self.composer.max_bytes() {
            self.error_message =
                Some("입력 길이 한도를 넘어 명령을 적용하지 못했어요.".to_string());
            cx.notify();
            return;
        }
        self.composer.clear();
        if !next_text.is_empty() {
            self.composer.replace_text_in_range(None, &next_text);
        }
        self.composer.set_cursor_utf8(next_cursor);
        self.sync_inline_after_range_rewrite(&prev_text, range, &next_text, pre_sel, next_cursor);
        self.reset_slash_nav();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn active_mention_popup(&self) -> Option<(Range<usize>, Vec<BotMentionCandidate>, usize)> {
        if self.sending() || self.composer.is_composing() || self.in_secondary_input() {
            return None;
        }
        let cursor_byte = self.composer.selected_range().end;
        let (range, query) = extract_at_mention_query(self.composer.text(), cursor_byte)?;
        if self.mention_dismissed_start == Some(range.start) {
            return None;
        }
        let filtered: Vec<BotMentionCandidate> = filter_mention_candidates(
            if self.home_mode_active.load(Ordering::Acquire) {
                &self.home_mention_candidates
            } else {
                &self.mention_candidates
            },
            &query,
        )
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
        candidate: &BotMentionCandidate,
        cx: &mut Context<Self>,
    ) {
        let home = self.home_mode_active.load(Ordering::Acquire);
        if home && !self.home_mention_candidates.contains(candidate) {
            return;
        }
        let name = thread_mention_name(candidate, home);
        let prev_text = self.composer.text().to_string();
        let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
        let (next_text, next_cursor) = apply_at_mention(&prev_text, range.clone(), name);
        if next_text.len() > self.composer.max_bytes() {
            self.error_message =
                Some("입력 길이 한도를 넘어 멘션을 적용하지 못했어요.".to_string());
            cx.notify();
            return;
        }
        self.composer.clear();
        if !next_text.is_empty() {
            self.composer.replace_text_in_range(None, &next_text);
        }
        self.composer.set_cursor_utf8(next_cursor);
        self.sync_inline_after_range_rewrite(&prev_text, range, &next_text, pre_sel, next_cursor);
        self.reset_mention_nav();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    pub fn set_provider_registry(
        &mut self,
        registry: desk_protocol::ProviderRegistry,
        cx: &mut Context<Self>,
    ) {
        if self.model_picker.provider_registry != registry {
            self.model_picker.provider_registry = registry;
            cx.notify();
        }
    }

    pub fn set_model_picker_state(
        &mut self,
        scope: PickerScope,
        providers: Option<Vec<PickerProvider>>,
        selection: Option<ModelSelection>,
        lock_provider_for_session: bool,
        cx: &mut Context<Self>,
    ) {
        let changed_scope = self.model_picker.scope != scope;
        if changed_scope {
            self.model_picker.close();
            self.model_picker.scope = scope;
        }
        if self
            .model_picker
            .receive_catalog(providers, selection, lock_provider_for_session)
            || changed_scope
        {
            cx.notify();
        }
    }

    pub fn set_model_picker_resolved(
        &mut self,
        resolved: Option<ResolvedModelSelection>,
        cx: &mut Context<Self>,
    ) {
        if self.model_picker.resolved_model != resolved {
            self.model_picker.resolved_model = resolved;
            cx.notify();
        }
    }

    pub(crate) fn shows_login_banner(&self) -> bool {
        self.start
            .as_ref()
            .is_some_and(crate::remote_access::ComposerStart::shows_banner)
    }

    pub(crate) fn chosen_provider_id(&self) -> Option<String> {
        use crate::model_picker::ModelSelectionSource as Source;
        let resolved = self.model_picker.resolved_model.as_ref()?;
        matches!(
            resolved.provider_source,
            Some(Source::Session | Source::SavedDraft | Source::RunManualOverride)
        )
        .then(|| resolved.selection.as_ref().map(|sel| sel.provider.clone()))
        .flatten()
    }

    pub fn selected_provider_id(&self) -> Option<String> {
        self.model_picker
            .model_selection
            .as_ref()
            .map(|sel| sel.provider.as_str())
            .or_else(|| {
                self.model_picker
                    .resolved_model
                    .as_ref()
                    .and_then(|res| res.selection.as_ref().map(|sel| sel.provider.as_str()))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    }

    pub fn effective_resolved_model(&self) -> Option<ResolvedModelSelection> {
        let mut resolved = self.model_picker.resolved_model.clone()?;
        if self.session_id.is_some()
            && resolved.observed_model.is_none()
            && let Some(usage) = self.session_context_usage.as_ref()
            && usage.usage_status == "observed"
            && let Some(model) = usage
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            resolved.observed_model = Some(model.to_string());
        }
        Some(resolved)
    }

    pub fn is_model_picker_open(&self) -> bool {
        self.model_picker.model_picker_open
    }

    pub fn model_picker_focus_handle(&self) -> &FocusHandle {
        &self.model_picker_focus
    }

    pub fn set_auth_needed_providers(
        &mut self,
        providers: HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        if self.model_picker.auth_needed_providers != providers {
            self.model_picker.auth_needed_providers = providers;
            cx.notify();
        }
    }

    pub fn set_active_account_indicator(
        &mut self,
        account_label: Option<String>,
        can_switch_new_session: bool,
        cx: &mut Context<Self>,
    ) {
        let account_changed = self.active_account_label != account_label;
        if account_changed || self.can_switch_account_new_session != can_switch_new_session {
            self.active_account_label = account_label;
            self.can_switch_account_new_session = can_switch_new_session;
            if account_changed {
                let model = self
                    .model_picker
                    .model_selection
                    .as_ref()
                    .and_then(|s| s.model.clone())
                    .unwrap_or_default();
                self.invalidate_effort_target(&model);
            }
            cx.notify();
        }
    }

    pub(crate) fn close_composer_tools(&mut self) {
        self.composer_tools_open = false;
        crate::composer::clear_context_toggle_bounds(&self.context_toggle_bounds);
    }

    pub fn toggle_model_picker(&mut self, cx: &mut Context<Self>) {
        self.close_composer_tools();
        self.context_panel_expanded = false;
        self.model_picker.toggle();
        if !self.model_picker.model_picker_open {
            self.model_picker_search.clear();
        }
        cx.notify();
    }

    fn close_model_picker(&mut self, cx: &mut Context<Self>) {
        if self.model_picker.close() {
            self.model_picker_search.clear();
            cx.notify();
        }
    }

    fn switch_model_picker_tab(&mut self, provider_id: String, cx: &mut Context<Self>) {
        if self.model_picker.switch_tab(provider_id) {
            cx.notify();
        }
    }

    pub fn select_model_option(&mut self, next: ModelSelection, cx: &mut Context<Self>) {
        self.apply_model_selection(next, true, cx);
    }

    fn invalidate_effort_target(&mut self, model: &str) {
        self.effort_target_generation = self.effort_target_generation.wrapping_add(1);
        let next_target = crate::composer_ux::EffortTarget {
            scope: self
                .session_id
                .as_deref()
                .map(|s| format!("session:{s}"))
                .unwrap_or_else(|| "draft".to_string()),
            account: self.active_account_label.clone().unwrap_or_default(),
            model: model.to_string(),
            generation: self.effort_target_generation,
        };
        self.effort_cycle.invalidate_on_target_change(&next_target);
        self.pending_effort_selection = None;
        if let Ok(mut slot) = self.pending_effort_dispatch.lock() {
            *slot = None;
        }
    }

    fn apply_model_selection(
        &mut self,
        next: ModelSelection,
        invalidate_effort: bool,
        cx: &mut Context<Self>,
    ) {
        if invalidate_effort {
            let next_model = next.model.clone().unwrap_or_default();
            self.invalidate_effort_target(&next_model);
        } else if let Some((target, req_id, _)) = self.pending_effort_selection.as_ref()
            && let Ok(mut slot) = self.pending_effort_dispatch.lock()
        {
            *slot = Some((target.clone(), *req_id));
        }
        self.model_picker
            .select_option(self.session_id.clone(), next);
        if let Ok(mut slot) = self.pending_effort_dispatch.lock() {
            *slot = None;
        }
        self.model_picker_search.clear();
        cx.emit(ModelPickerSelectionUpdated);
        cx.notify();
    }

    pub(crate) fn pending_effort_dispatch_slot(
        &self,
    ) -> Arc<Mutex<Option<(crate::composer_ux::EffortTarget, u64)>>> {
        self.pending_effort_dispatch.clone()
    }

    pub(crate) fn apply_effort_patch_response(
        &mut self,
        target: &crate::composer_ux::EffortTarget,
        request_id: u64,
        ok: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(_resolved_effort) = self.effort_cycle.apply_response(target, request_id, ok)
        else {
            return;
        };
        let rollback = self
            .pending_effort_selection
            .take()
            .filter(|(t, id, _)| t == target && *id == request_id)
            .map(|(_, _, old_sel)| old_sel);
        if !ok && let Some(old_sel) = rollback {
            match old_sel.clone() {
                Some(sel) => {
                    self.model_picker
                        .choices
                        .insert(self.model_picker.scope.clone(), Some(sel));
                }
                None => {
                    self.model_picker.choices.remove(&self.model_picker.scope);
                }
            }
            self.model_picker.model_selection = old_sel;
        }
        cx.notify();
    }

    pub fn reset_model_to_default(&mut self, cx: &mut Context<Self>) {
        self.invalidate_effort_target("");
        self.model_picker.close();
        self.model_picker_search.clear();
        cx.emit(ModelPickerResetToDefault);
        cx.notify();
    }

    fn current_effort_descriptor(&self) -> (Vec<String>, Option<String>, Option<ModelSelection>) {
        let sel_owned = self
            .model_picker
            .model_selection
            .clone()
            .or_else(|| self.effective_resolved_model().and_then(|r| r.selection));
        let Some(sel) = sel_owned else {
            return (Vec::new(), None, None);
        };
        let Some(provider) = self
            .model_picker
            .picker_providers
            .iter()
            .find(|p| p.id == sel.provider && p.supports_effort)
        else {
            return (Vec::new(), None, None);
        };
        let Some(model) =
            crate::model_picker::resolve_selected_model(provider, sel.model.as_deref())
        else {
            return (Vec::new(), None, None);
        };
        let levels = crate::composer_ux::filter_supported_effort_levels(&model.efforts);
        let current = sel
            .effort
            .clone()
            .or_else(|| model.default_effort.clone())
            .or_else(|| {
                if levels.iter().any(|l| l == "medium") {
                    Some("medium".to_string())
                } else {
                    levels.first().cloned()
                }
            });
        (levels, current, Some(sel))
    }

    fn effort_cycle_context(&self, editor_focused: bool) -> crate::composer_ux::EffortCycleContext {
        let (supported_levels, current_effort, sel) = self.current_effort_descriptor();
        let overlay_open = self.model_picker.model_picker_open
            || self.composer_tools_open
            || self.work_item_menu.is_some()
            || self.context_panel_expanded
            || self.context_menu.is_some()
            || self.search_open
            || self.question_dock.active_payload.is_some()
            || self.active_mention_popup().is_some()
            || self.active_slash_popup().is_some()
            || self.visible_followup_suggestion().is_some();
        let locked = self.draft_scope_locked
            || self.is_session_archived()
            || self.is_turn_active()
            || self.is_compact_pending()
            || !self.connected
            || self.dictation.is_some();
        crate::composer_ux::EffortCycleContext {
            os: crate::composer_ux::ShortcutOs::current(),
            editor_focused,
            overlay_open,
            ime_composing: self.composer.is_composing(),
            locked,
            raw_text_len: self.composer.text().len(),
            attachment_count: self.pending_attachments.len(),
            pending_attachments: self.pending_attachments.len(),
            selection_collapsed: self.composer.selected_range().is_empty(),
            supported_levels,
            current_effort,
            target: crate::composer_ux::EffortTarget {
                scope: self
                    .session_id
                    .as_deref()
                    .map(|s| format!("session:{s}"))
                    .unwrap_or_else(|| "draft".to_string()),
                account: self.active_account_label.clone().unwrap_or_default(),
                model: sel.and_then(|s| s.model).unwrap_or_default(),
                generation: self.effort_target_generation,
            },
        }
    }

    fn build_model_picker_popover(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane_for_close = cx.entity().clone();
        let pane_for_tab = cx.entity().clone();
        let pane_for_sel = cx.entity().clone();
        let pane_for_reset = cx.entity().clone();
        let scope = self.model_picker.scope.clone();
        let resolved = self.effective_resolved_model();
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
        let on_reset: Option<crate::model_picker::ModelPickerCloseHandler> = resolved
            .as_ref()
            .filter(|r| r.can_reset_to_default())
            .map(|_| {
                let handler: crate::model_picker::ModelPickerCloseHandler =
                    Arc::new(move |_, app| {
                        pane_for_reset.update(app, |this, cx| {
                            this.reset_model_to_default(cx);
                        });
                    });
                handler
            });
        let pane_for_fav = cx.entity().clone();
        let pane_for_search = cx.entity().clone();
        let pane_for_clear_search = cx.entity().clone();
        let read_only_unsupported_providers = self.model_picker.read_only_unsupported_providers();
        let on_toggle_favorite: Option<crate::model_picker::ModelSelectHandler> =
            self.on_toggle_favorite_model.clone().map(|cb| {
                let pane = pane_for_fav.clone();
                let handler: crate::model_picker::ModelSelectHandler =
                    Arc::new(move |sel, _, app| {
                        let model_id = sel.model.as_deref().unwrap_or_default().trim();
                        if !model_id.is_empty() {
                            pane.update(app, |this, cx| {
                                this.model_favorites = crate::model_picker::toggle_favorite_models(
                                    &this.model_favorites,
                                    &sel.provider,
                                    model_id,
                                    sel.effort.as_deref(),
                                );
                                cx.notify();
                            });
                        }
                        cb(sel);
                    });
                handler
            });
        let on_search_change: crate::model_picker::ModelTabSwitchHandler =
            Arc::new(move |q, _, app| {
                pane_for_search.update(app, |this, cx| {
                    this.model_picker_search = q;
                    cx.notify();
                });
            });
        let on_clear_search: crate::model_picker::ModelPickerCloseHandler =
            Arc::new(move |_, app| {
                pane_for_clear_search.update(app, |this, cx| {
                    this.model_picker_search.clear();
                    cx.notify();
                });
            });
        render_model_picker_popover_full(
            ModelPickerPopover {
                id_prefix: "thread-model-popover",
                providers: &self.model_picker.picker_providers,
                selection: self.model_picker.model_selection.as_ref(),
                active_tab_provider: self.model_picker.model_picker_tab_provider.as_deref(),
                lock_provider_for_session: self.model_picker.lock_provider_for_session,
                show_effort: true,
                show_service_tier: true,
                palette,
                trigger_bounds: self.model_picker_trigger_bounds.clone(),
                auth_needed_providers: Some(&self.model_picker.auth_needed_providers),
            },
            ModelPickerHandlers {
                on_switch_tab: Arc::new(move |pid, _, app| {
                    pane_for_tab.update(app, |this, cx| {
                        this.model_picker_search.clear();
                        this.switch_model_picker_tab(pid, cx);
                    });
                }),
                on_select: Arc::new(move |sel, _, app| {
                    pane_for_sel.update(app, |this, cx| {
                        if this.model_picker.scope == scope && this.model_picker.model_picker_open {
                            this.select_model_option(sel, cx);
                        }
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
            resolved.as_ref(),
            on_reset,
            self.account_footer(cx),
            self.permission_footer(cx),
            ModelPickerNaraExtras {
                display_lang: self.display_lang,
                favorites: &self.model_favorites,
                search_query: &self.model_picker_search,
                search_focus: Some(self.model_picker_search_focus.clone()),
                on_toggle_favorite,
                on_search_change: Some(on_search_change),
                on_clear_search: Some(on_clear_search),
                read_only_unsupported_providers: Some(&read_only_unsupported_providers),
                recipient_label: None,
                on_switch_recipient: None,
            },
        )
    }

    fn account_footer(&self, cx: &mut Context<Self>) -> Option<AccountFooter> {
        let label = self.active_account_label.clone()?;
        let on_switch = self.can_switch_account_new_session.then(|| {
            let pane = cx.entity().clone();
            let on_new = self.on_open_new_session.clone();
            let handler: crate::model_picker::ModelPickerCloseHandler = Arc::new(move |_, app| {
                pane.update(app, |this, cx| this.close_model_picker(cx));
                on_new();
            });
            handler
        });
        Some(AccountFooter { label, on_switch })
    }

    fn resolve_permission_levels(
        &self,
    ) -> (
        crate::ui_components::nara::NaraAutonomyLevel,
        crate::ui_components::nara::NaraAutonomyLevel,
    ) {
        resolve_permission_levels_from(
            self.session_id.is_none() || self.new_task_draft,
            self.draft_autonomy,
            self.session_autonomy,
            self.session_effective_autonomy,
            self.default_autonomy,
            self.owner_autonomy_cap,
        )
    }

    fn is_full_access_effective(&self) -> bool {
        if self.session_id.is_none() || self.new_task_draft {
            return self.resolve_permission_levels().1
                == crate::ui_components::nara::NaraAutonomyLevel::Full;
        }
        let effective = self
            .session_effective_autonomy
            .or(self.session_autonomy)
            .or(self.default_autonomy);
        effective == Some(crate::ui_components::nara::NaraAutonomyLevel::Full)
    }

    fn permission_footer(&self, cx: &mut Context<Self>) -> Option<PermissionFooter> {
        let (level, effective) = self.resolve_permission_levels();
        let is_draft = self.session_id.is_none() || self.new_task_draft;
        let lang = self.display_lang;
        let (label, capped_note) = if is_draft {
            format_thread_autonomy_notice(level, Some(level), Some(effective), lang)
        } else {
            format_thread_autonomy_notice(
                level,
                self.session_requested_autonomy,
                self.session_effective_autonomy,
                lang,
            )
        };
        let on_select = self.on_change_autonomy.clone().map(|cb| {
            let pane = cx.entity().clone();
            let session_id = (!is_draft).then(|| self.session_id.clone()).flatten();
            let handler: crate::model_picker::ModelPermissionHandler =
                Arc::new(move |next_level, _, app| {
                    pane.update(app, |this, cx| {
                        apply_permission_selection_to_fields(
                            session_id.is_none(),
                            next_level,
                            this.owner_autonomy_cap,
                            &mut this.draft_autonomy,
                            &mut this.session_autonomy,
                            &mut this.session_requested_autonomy,
                            &mut this.session_effective_autonomy,
                            &mut this.model_picker_permission_error,
                        );
                        cx.notify();
                    });
                    cb(session_id.clone(), next_level);
                });
            handler
        });
        Some(PermissionFooter {
            label,
            hint: effective.hint(lang),
            capped_note,
            full_access: effective == crate::ui_components::nara::NaraAutonomyLevel::Full,
            selected: effective,
            owner_cap: self.owner_autonomy_cap,
            read_only_unsupported: self.model_picker.selected_provider_lacks_read_only(),
            error_message: self.model_picker_permission_error.clone(),
            on_select,
        })
    }

    fn sync_inline_selection(&mut self) {
        self.inline_composer
            .set_selection(self.composer.anchor_utf8(), self.composer.cursor_utf8());
    }

    fn thread_references_temp_attachment(&self, path: &Path) -> bool {
        self.pending_attachments.iter().any(|a| a.path == path)
            || self.inline_composer.references_attachment_path(path)
            || self
                .queue_saved_inline_composer
                .as_ref()
                .is_some_and(|s| s.references_attachment_path(path))
            || self
                .queued_send_inline
                .values()
                .any(|s| s.references_attachment_path(path))
            || self.saved_inputs.values().any(|s| {
                s.files.iter().any(|a| a.path == path)
                    || s.inline_composer.references_attachment_path(path)
            })
            || self.working_last_attachments.iter().any(|a| a.path == path)
            || self
                .outbox
                .entries
                .values()
                .any(|e| e.intent.content.files.iter().any(|a| a.path == path))
    }

    fn release_or_defer_temp_attachment(&mut self, path: &Path) {
        let referenced = self.thread_references_temp_attachment(path);
        release_or_defer_temp_path(
            &mut self.deferred_temp_attachments,
            path,
            |_| referenced,
            cleanup_clipboard_temp_attachment,
        );
    }

    fn prune_deferred_temp_attachments(&mut self) {
        if self.deferred_temp_attachments.is_empty() {
            return;
        }
        let mut deferred = std::mem::take(&mut self.deferred_temp_attachments);
        prune_deferred_temp_paths(
            &mut deferred,
            |p| self.thread_references_temp_attachment(p),
            cleanup_clipboard_temp_attachment,
        );
        self.deferred_temp_attachments = deferred;
    }

    fn sync_inline_after_range_rewrite(
        &mut self,
        prev_text: &str,
        range: Range<usize>,
        next_text: &str,
        pre_sel: (usize, usize),
        next_cursor: usize,
    ) {
        let suffix_len = prev_text.len().saturating_sub(range.end);
        let valid_prefix = next_text.len() >= range.start
            && prev_text.get(..range.start) == next_text.get(..range.start);
        let valid_suffix = next_text.len() >= range.start + suffix_len
            && prev_text.get(range.end..) == next_text.get(next_text.len() - suffix_len..);
        if valid_prefix && valid_suffix {
            let replacement = &next_text[range.start..next_text.len() - suffix_len];
            let removed_paths = self.inline_composer.apply_edit_range_with_pre_selection(
                range.start,
                range.end,
                replacement,
                pre_sel,
                (next_cursor, next_cursor),
            );
            self.finish_inline_removed_paths(&removed_paths, next_text);
        } else {
            self.inline_composer
                .reset_to_plain_text_preserving_attachment_count(next_text, next_cursor);
            self.prune_deferred_temp_attachments();
        }
    }

    fn sync_composer_text_and_selection_from_inline(&mut self, current_text: &str) {
        if self.composer.is_composing() {
            return;
        }
        let synced_text = self.inline_composer.serialize_text();
        let (anchor, head) = self.inline_composer.selection();
        let clamped_anchor = anchor.min(synced_text.len());
        let clamped_head = head.min(synced_text.len());
        if synced_text != current_text {
            self.composer.clear();
            if !synced_text.is_empty() {
                self.composer.replace_text_in_range(None, &synced_text);
            }
            self.composer
                .set_selection_utf8(clamped_anchor, clamped_head);
        } else if (self.composer.anchor_utf8(), self.composer.cursor_utf8())
            != (clamped_anchor, clamped_head)
        {
            self.composer
                .set_selection_utf8(clamped_anchor, clamped_head);
        }
    }

    fn finish_inline_removed_paths(&mut self, removed_paths: &[PathBuf], current_text: &str) {
        for p in removed_paths {
            self.pending_attachments.retain(|item| item.path != *p);
            self.release_or_defer_temp_attachment(p);
        }
        self.prune_deferred_temp_attachments();
        self.sync_composer_text_and_selection_from_inline(current_text);
    }

    fn apply_inline_edit_range(
        &mut self,
        old_range: Range<usize>,
        replacement: &str,
        pre_sel: (usize, usize),
    ) {
        let current_text = self.composer.text().to_string();
        let new_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
        let removed_paths = self.inline_composer.apply_edit_range_with_pre_selection(
            old_range.start,
            old_range.end,
            replacement,
            pre_sel,
            new_sel,
        );
        self.finish_inline_removed_paths(&removed_paths, &current_text);
    }

    fn apply_inline_ime_edit_range(
        &mut self,
        old_range: Range<usize>,
        replacement: &str,
        pre_sel: (usize, usize),
        replacing_marked: bool,
    ) {
        let current_text = self.composer.text().to_string();
        let new_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
        let next_composing = self.composer.is_composing();
        let removed_paths = self.inline_composer.apply_ime_edit_range(
            old_range.start,
            old_range.end,
            replacement,
            pre_sel,
            new_sel,
            replacing_marked,
            next_composing,
        );
        self.finish_inline_removed_paths(&removed_paths, &current_text);
    }

    fn step_inline_history(&mut self, redo: bool) -> bool {
        let Some(removed_paths) =
            step_inline_history_removed_paths(&mut self.inline_composer, redo)
        else {
            return false;
        };
        self.apply_inline_to_composer(None);
        for path in removed_paths {
            self.release_or_defer_temp_attachment(&path);
        }
        true
    }

    fn apply_inline_to_composer(&mut self, cursor_utf8: Option<usize>) {
        let text = self.inline_composer.serialize_text();
        let items = self.inline_composer.attachment_items();
        self.pending_attachments = items;
        self.composer.clear();
        if !text.is_empty() {
            self.composer.replace_text_in_range(None, &text);
        }
        match cursor_utf8 {
            Some(pos) => self.composer.set_cursor_utf8(pos.min(text.len())),
            None => {
                let (anchor, head) = self.inline_composer.selection();
                self.composer
                    .set_selection_utf8(anchor.min(text.len()), head.min(text.len()));
            }
        }
    }

    fn composer_hit_test_utf8_with_chips(&self, position: Point<Pixels>) -> usize {
        let Some(origin) = self.composer_text_origin() else {
            return self.composer.text().len();
        };
        crate::composer_ux::hit_test_wrapped_lines_with_chips(
            self.composer.text(),
            &self.composer_lines,
            &self.inline_composer.chip_spans(),
            origin.x,
            origin.y,
            px(THREAD_COMPOSER_LINE_HEIGHT_PX),
            position,
        )
    }

    fn update_composer_drag_hover(
        &mut self,
        position: Point<Pixels>,
        card_bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.draft_scope_locked || self.is_session_archived() || !card_bounds.contains(&position)
        {
            if self.inline_composer.drag_hover_utf8().is_some() {
                self.inline_composer.clear_drag_hover();
                cx.notify();
            }
            return;
        }
        let Some(origin) = self.composer_text_origin() else {
            return;
        };
        let Some(field_bounds) = self.composer_bounds else {
            return;
        };
        if !field_bounds.contains(&position) {
            if self.inline_composer.drag_hover_utf8().is_some() {
                self.inline_composer.clear_drag_hover();
                cx.notify();
            }
            return;
        }
        let offset = self.composer_hit_test_utf8_with_chips(position);
        let caret = crate::composer_ux::chip_indicator_position(
            self.composer.text(),
            offset,
            &self.composer_lines,
            origin.x,
            origin.y,
            px(THREAD_COMPOSER_LINE_HEIGHT_PX),
        );
        let (chip_on_left, chip_on_right) =
            crate::composer_ux::chip_adjacent_sides(offset, &self.inline_composer.chip_spans());
        let indicator = crate::composer_ux::compute_drop_indicator_rect_outside(
            f32::from(caret.x),
            f32::from(caret.y),
            THREAD_COMPOSER_LINE_HEIGHT_PX,
            f32::from(field_bounds.left()),
            f32::from(field_bounds.right()),
            chip_on_left,
            chip_on_right,
        );
        if self.inline_composer.drag_hover_utf8() != Some(offset)
            || self.inline_composer.drag_indicator() != Some(indicator)
        {
            self.inline_composer
                .set_drag_hover(Some(offset), Some(indicator));
            cx.notify();
        }
    }

    pub fn add_attachment_paths_at(
        &mut self,
        paths: &[PathBuf],
        utf8_offset: usize,
        cx: &mut Context<Self>,
    ) {
        if self.draft_scope_locked || self.is_session_archived() || paths.is_empty() {
            self.inline_composer.clear_drag_hover();
            return;
        }
        let mut parsed = Vec::with_capacity(paths.len());
        let mut errors = Vec::new();
        for path in paths {
            match ComposerAttachment::from_path(path) {
                Ok(att) => parsed.push(att),
                Err(err) => errors.push(err),
            }
        }
        let ime_composing =
            self.composer.is_composing() || self.inline_composer.is_ime_batch_active();
        let (outcome, overflowed) = drop_inline_attachments_within_byte_limit(
            &mut self.inline_composer,
            utf8_offset,
            parsed,
            ime_composing,
            self.composer.max_bytes(),
        );
        errors.extend(outcome.errors);
        if overflowed {
            errors.push("입력 길이 한도를 넘어 첨부하지 못했어요.".to_string());
        } else if outcome.added_count > 0 {
            self.apply_inline_to_composer(Some(outcome.new_cursor_utf8));
        }
        self.prune_deferred_temp_attachments();
        if !errors.is_empty() {
            self.error_message = Some(errors.join(" · "));
        } else if outcome.added_count > 0 {
            self.error_message = None;
        }
        cx.notify();
    }

    pub fn add_attachment_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let cursor = self.composer.cursor_utf8();
        self.add_attachment_paths_at(paths, cursor, cx);
    }

    pub fn remove_attachment(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(removed) = self.inline_composer.remove_by_path(path) {
            self.apply_inline_to_composer(None);
            self.release_or_defer_temp_attachment(&removed.removed_path);
            self.prune_deferred_temp_attachments();
            cx.notify();
            return;
        }
        let before = self.pending_attachments.len();
        self.pending_attachments.retain(|item| item.path != path);
        if self.pending_attachments.len() != before {
            self.release_or_defer_temp_attachment(path);
            self.prune_deferred_temp_attachments();
            cx.notify();
        }
    }

    fn open_attachment_picker(&mut self, cx: &mut Context<Self>) {
        if self.composer_tools_open {
            self.close_composer_tools();
            cx.notify();
        }
        if self.draft_scope_locked {
            return;
        }
        let origin = self.outbox.active.clone();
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
                if pane.outbox.active == origin {
                    pane.add_attachment_paths(&paths, cx);
                }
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

    pub fn record_inline_approval_decision(&mut self, item: &InboxItemView, approved: bool) {
        self.pending_approvals
            .retain(|pending| pending.id != item.id);
        let record = FoldedApprovalRecord::from_inline_decision(
            item.id.clone(),
            item.title.clone(),
            approved,
        );
        self.upsert_folded_approval(record);
    }

    pub fn mark_last_approval_outcome(&mut self, outcome: ApprovalOutcome) {
        if let Some(last) = self.folded_approvals.last_mut() {
            last.decision = match &outcome {
                ApprovalOutcome::DeclinedByPerson => FoldedApprovalDecision::Declined,
                ApprovalOutcome::AlreadyWaiting => FoldedApprovalDecision::Deferred,
                ApprovalOutcome::OutcomeUnknown | ApprovalOutcome::NotRun { .. } => {
                    FoldedApprovalDecision::Unknown
                }
            };
            last.outcome = Some(outcome);
        }
    }

    fn upsert_folded_approval(&mut self, record: FoldedApprovalRecord) {
        if let Some(existing) = self
            .folded_approvals
            .iter_mut()
            .find(|r| r.item_id == record.item_id)
        {
            *existing = record;
        } else {
            self.folded_approvals.push(record);
        }
        const MAX_FOLDED_HISTORY: usize = 8;
        if self.folded_approvals.len() > MAX_FOLDED_HISTORY {
            let drop_count = self.folded_approvals.len() - MAX_FOLDED_HISTORY;
            self.folded_approvals.drain(..drop_count);
        }
    }

    pub fn set_context_callbacks(
        &mut self,
        on_open_new_session: ThreadContextActionHandler,
        on_toggle_diff: ThreadContextActionHandler,
    ) {
        self.on_open_new_session = on_open_new_session;
        self.on_toggle_diff = on_toggle_diff;
    }

    pub(crate) fn sync_recall_access(
        &mut self,
        cycle: Option<u64>,
        quote: bool,
        memory: bool,
        cx: &mut Context<Self>,
    ) {
        if self.outbox.sync_recall(cycle, quote, memory) {
            cx.notify();
        }
    }

    pub(crate) fn recall_selection(&self) -> Option<&desk_protocol::recall::RecallSelection> {
        self.outbox.recall.as_ref()
    }

    pub(crate) fn remove_revoked_recall(
        &mut self,
        remaining: Option<desk_protocol::recall::RecallSelection>,
        cx: &mut Context<Self>,
    ) {
        self.outbox.recall = remaining;
        cx.notify();
    }

    pub(crate) fn choose_recall(
        &mut self,
        generation: u64,
        origin: &Origin,
        selection: Option<desk_protocol::recall::RecallSelection>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.outbox.active.as_ref() != Some(origin)
            || self.send_connection() != Some(generation)
            || self.is_session_archived()
            || self.sending()
            || (matches!(origin.chat, Chat::New(_))
                && selection.as_ref().is_some_and(|s| s.has_quotes()))
        {
            return false;
        }
        self.outbox.recall = selection;
        cx.notify();
        true
    }

    pub fn detach_send_origin(&mut self) {
        self.dictation = None;
        self.outbox.recall = None;
        self.outbox.active = None;
    }

    pub fn discard_active_draft(&mut self) {
        self.dictation = None;
        self.outbox.recall = None;
        self.composer_drag.end_drag();
        self.composer.clear();
        self.pending_attachments.clear();
        self.inline_composer.clear();
        if let Some(origin) = self.outbox.active.clone() {
            self.saved_inputs.remove(&origin);
            self.saved_inputs_order.retain(|o| o != &origin);
        }
        self.prune_deferred_temp_attachments();
    }

    pub fn draft_origin(&self) -> Option<Origin> {
        self.outbox.active.clone()
    }

    pub fn saved_draft_for(
        &self,
        origin: &Origin,
    ) -> Option<crate::project_home_starters::IsolatedComposerDraft> {
        self.saved_inputs.get(origin).map(|saved| {
            crate::project_home_starters::IsolatedComposerDraft {
                text: saved.composer.text().to_string(),
                cursor_utf8: saved.composer.cursor_utf8(),
                attachments: saved.files.clone(),
            }
        })
    }

    pub fn set_session_provider(&mut self, provider: Option<String>) {
        self.session_provider = provider
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty());
    }

    pub fn set_session_autonomy(
        &mut self,
        level: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    ) {
        self.session_autonomy = level;
        self.session_requested_autonomy = level;
        self.session_effective_autonomy = None;
    }

    pub fn set_session_autonomy_details(
        &mut self,
        displayed: Option<crate::ui_components::nara::NaraAutonomyLevel>,
        requested: Option<crate::ui_components::nara::NaraAutonomyLevel>,
        effective: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    ) {
        self.session_autonomy = displayed;
        self.session_requested_autonomy = requested;
        self.session_effective_autonomy = effective;
    }

    pub fn has_limit_resume(&self) -> bool {
        self.session_limit_resume.is_some()
    }

    pub fn set_limit_resume_state(
        &mut self,
        limit_resume: Option<desk_protocol::LimitResume>,
        latest_turn_id: Option<String>,
        latest_limit_resets_at: Option<String>,
        item_error_resets_at: HashMap<String, String>,
    ) {
        self.session_limit_resume = limit_resume;
        self.latest_turn_id = latest_turn_id;
        self.latest_limit_resets_at = latest_limit_resets_at;
        self.item_error_resets_at = item_error_resets_at;
    }

    pub fn clear_limit_resume_state(&mut self) {
        self.session_limit_resume = None;
        self.latest_turn_id = None;
        self.latest_limit_resets_at = None;
        self.item_error_resets_at.clear();
    }

    pub fn relogin_provider_id(&self) -> Option<String> {
        resolve_relogin_provider_id(
            self.session_provider.as_deref(),
            self.model_picker
                .model_selection
                .as_ref()
                .map(|sel| sel.provider.as_str()),
        )
    }

    fn restore_composer_before_question_session_switch(&mut self) {
        let Some(prev_sid) = self.session_id.clone() else {
            return;
        };
        let current = self.composer.text().to_string();
        let lock = self.question_dock_edit_lock();
        if let Some(saved) = self
            .question_dock
            .prepare_session_switch(&prev_sid, &current, lock)
        {
            self.apply_composer_text_silently(&saved);
        }
    }

    pub fn begin_new_task_draft(&mut self, project_name: Option<String>) {
        self.composer_drag.end_drag();
        self.cancel_queue_edit();
        self.restore_composer_before_question_session_switch();
        let chat = self.outbox.fresh_chat();
        self.select_chat(chat);
        self.draft_project = (self.capture_start)().project_id;
        self.new_task_draft = true;
        self.unread_message_id = None;
        self.subtasks_sheet_open = false;
        self.new_task_project_name = project_name;
        if let Some(prev_sid) = self.session_id.take() {
            self.failover_notices.clear_session(&prev_sid);
        }
        self.session_provider = None;
        self.live_todo_support = desk_protocol::LiveStreamSupport::Unknown;
        self.live_subagent_support = desk_protocol::LiveStreamSupport::Unknown;
        self.session_autonomy = None;
        self.session_requested_autonomy = None;
        self.session_effective_autonomy = None;
        self.draft_autonomy = None;
        self.model_picker_permission_error = None;
        self.clear_limit_resume_state();
        self.session_context_usage = None;
        self.session_completion_check_usage = None;
        self.close_composer_tools();
        self.context_panel_expanded = false;
        self.compaction_policy_pending = false;
        self.compaction_threshold_draft_percent = None;
        self.archive_project_id = None;
        self.session_archived = false;
        self.own_archive = false;
        self.clear_side_chat_state();
        self.displayed_session_id = None;
        self.items.clear();
        self.collapsed_inline_reports.clear();
        self.pending_approvals.clear();
        self.folded_approvals.clear();
        self.work_items.clear();
        self.work_items_session_id = None;
        self.reset_work_items_session_ui_state();
        self.af_bound_session = None;
        self.clear_queue_state();
        if let Ok(mut cache) = self.streaming_md_cache.lock() {
            cache.clear();
        }
        self.reset_transcript_search();
        self.list_state.reset(0);
        self.selected_item_id = None;
        self.rail_highlight_item_id = None;
        self.rail_highlight_task = None;
        self.context_menu = None;
        self.model_picker.close();
        self.text_selection.borrow_mut().clear();
        self.session_title = "새 작업".to_string();
        self.session_status = "draft".to_string();
        self.loading = false;
        self.error_message = None;
        self.composer_scroll_y = px(0.0);
        self.submitted_a2ui_labels_by_session
            .remove(DRAFT_A2UI_SCOPE);
        self.a2ui_label_session_order
            .retain(|s| s != DRAFT_A2UI_SCOPE);
        self.last_a2ui_submit = None;
        self.a2ui_toggle_overrides_by_session
            .remove(DRAFT_A2UI_SCOPE);
        self.a2ui_toggle_session_order
            .retain(|s| s != DRAFT_A2UI_SCOPE);
        self.has_pending_user_question = false;
        self.question_dock.clear_for_session_switch();
        self.followup_state.clear();
        self.login_again.clear_sessions();
        self.reset_working_tracking();
    }

    pub(crate) fn question_dock_blocks_free_text(&self) -> bool {
        if self.question_dock.active_payload.is_none() {
            return false;
        }
        !self.question_dock_edit_lock().can_edit()
            || self
                .question_dock
                .current_prompt()
                .is_some_and(|p| !p.allow_free_text)
    }

    pub(crate) fn question_dock_edit_lock(
        &self,
    ) -> crate::ui_components::nara::QuestionDockEditLock {
        if self.is_session_archived() || self.draft_scope_locked {
            crate::ui_components::nara::QuestionDockEditLock::ReadOnly
        } else if self.question_dock.respond_gate_blocked
            && self.question_dock.respond_payload.is_some()
        {
            if self.send_connection().is_none() {
                crate::ui_components::nara::QuestionDockEditLock::Offline
            } else {
                crate::ui_components::nara::QuestionDockEditLock::ReadOnly
            }
        } else if self.send_connection().is_none() {
            crate::ui_components::nara::QuestionDockEditLock::Offline
        } else {
            crate::ui_components::nara::QuestionDockEditLock::Open
        }
    }

    fn apply_composer_text_silently(&mut self, text: &str) {
        self.composer.clear();
        if !text.is_empty() {
            self.composer.replace_text_in_range(None, text);
        }
        self.inline_composer
            .reset_to_plain_text_preserving_attachment_count(text, self.composer.cursor_utf8());
    }

    pub(crate) fn sync_a2ui_question_dock(&mut self) {
        let sid = self.session_id.as_deref().unwrap_or("").to_string();
        let turn_active = self.is_turn_active();
        if let Some(mut next) = self.question_dock.respond_payload.clone() {
            next.turn_active = next.turn_active || turn_active;
            if let Some(text) =
                self.question_dock
                    .sync_active_payload(&sid, Some(next), self.composer.text())
            {
                self.apply_composer_text_silently(&text);
            }
            return;
        }
        let next = if sid.is_empty() {
            None
        } else {
            crate::question_dock_state::find_active_a2ui_express_question(
                &self.items,
                &sid,
                &self.question_dock.submitted_a2ui_keys,
                turn_active,
            )
        };
        if let Some(text) = self
            .question_dock
            .sync_active_payload(&sid, next, self.composer.text())
        {
            self.apply_composer_text_silently(&text);
        }
    }

    pub(crate) fn set_respond_question_dock(
        &mut self,
        meta: Option<crate::session_question_card::SessionQuestionMeta>,
        turn_active: bool,
        gate_blocked: bool,
        in_flight: bool,
        respond_handler: Option<crate::session_question_card::SessionQuestionRespondHandler>,
        stop_handler: Option<Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
    ) {
        let meta = meta.filter(|m| {
            !self
                .question_dock
                .is_respond_settled(&m.session_id, &m.request_id)
        });
        self.question_dock.respond_handler = respond_handler;
        self.question_dock.stop_handler = stop_handler;
        self.question_dock.respond_gate_blocked = gate_blocked;
        self.question_dock.respond_payload = meta
            .as_ref()
            .map(|m| crate::question_dock_state::payload_from_session_question(m, turn_active));
        if let Some(m) = &meta
            && in_flight
        {
            self.question_dock.submitting_dock_key =
                Some(crate::ui_components::nara::QuestionDockKey::Respond {
                    session_id: m.session_id.clone(),
                    request_id: m.request_id.clone(),
                });
        }
        self.question_dock.respond_meta = meta;
        self.sync_a2ui_question_dock();
    }

    pub(crate) fn finish_question_dock_respond(
        &mut self,
        session_id: &str,
        request_id: &str,
        result: &Result<
            desk_protocol::SessionRequestRespondReceipt,
            crate::session_question_card::SessionQuestionRespondError,
        >,
    ) {
        let (ok, closed_reason, error_message) = match result {
            Ok(_) => (true, None, None),
            Err(err) => {
                let reason = crate::ui_components::nara::classify_respond_close(
                    err.is_already_settled,
                    err.is_turn_not_active,
                );
                (false, reason, Some(err.message.clone()))
            }
        };
        if let Some(saved) = self.question_dock.finish_respond(
            session_id,
            request_id,
            ok,
            closed_reason,
            error_message,
        ) && self.session_id.as_deref() == Some(session_id)
        {
            self.apply_composer_text_silently(&saved);
        }
    }

    pub(crate) fn mark_question_dock_closed_for_session(&mut self, session_id: &str) {
        let restored = self.question_dock.mark_closed_for_session(session_id);
        if self.session_id.as_deref() == Some(session_id)
            && let Some(saved) = restored
        {
            self.apply_composer_text_silently(&saved);
        }
    }

    pub(crate) fn has_active_question_dock(&self) -> bool {
        self.question_dock.active_payload.is_some()
            || self
                .question_dock
                .should_show_closed_notice(self.session_id.as_deref())
    }

    fn toggle_question_dock_option(&mut self, option_id: String, cx: &mut Context<Self>) {
        let lock = self.question_dock_edit_lock();
        self.question_dock
            .toggle_option_for_current(&option_id, lock);
        cx.notify();
    }

    fn step_question_dock(&mut self, delta: isize, cx: &mut Context<Self>) {
        let lock = self.question_dock_edit_lock();
        let current = self.composer.text().to_string();
        if let Some(next_text) = self.question_dock.step_question(delta, &current, lock) {
            self.apply_composer_text_silently(&next_text);
            self.composer_scroll_y = px(0.0);
        }
        cx.notify();
    }

    fn toggle_question_dock_collapse(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self
            .question_dock
            .active_payload
            .as_ref()
            .map(|p| p.key.clone())
        {
            self.question_dock.draft_mut(&key).toggle_collapsed();
            cx.notify();
        }
    }

    fn stop_question_dock_turn(&mut self, cx: &mut Context<Self>) {
        let lock = self.question_dock_edit_lock();
        if !lock.can_send() {
            return;
        }
        if self.question_dock.respond_meta.is_some()
            && let Some(handler) = self.question_dock.stop_handler.clone()
            && let Err(msg) = handler()
        {
            let sid = self
                .question_dock
                .respond_meta
                .as_ref()
                .map(|m| m.session_id.clone())
                .or_else(|| self.session_id.clone())
                .unwrap_or_default();
            if let Some(saved) = self.question_dock.mark_respond_error(&sid, msg, None)
                && self.session_id.as_deref() == Some(sid.as_str())
            {
                self.apply_composer_text_silently(&saved);
            }
            if let Some(key) = self
                .question_dock
                .active_payload
                .as_ref()
                .map(|p| p.key.clone())
            {
                self.question_dock.draft_mut(&key).collapsed = false;
            }
            cx.notify();
            return;
        }
        self.stop_active_working_turn(cx);
        if let Some(sid) = self.session_id.clone() {
            self.mark_question_dock_closed_for_session(&sid);
        }
        cx.notify();
    }

    fn try_question_dock_numeric_shortcut(
        &mut self,
        ks: &gpui::Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.question_dock.active_payload.is_none() {
            return false;
        }
        let modal_open = self.model_picker.model_picker_open
            || self.context_menu.is_some()
            || self.composer_tools_open
            || self.work_item_menu.is_some()
            || self.context_panel_expanded
            || self.search_open
            || self.in_work_item_form();
        let text_input_focused = self.focus_handle.is_focused(window)
            || !self.question_dock_focus_handle.is_focused(window)
            || self.in_secondary_input();
        let has_modifier =
            ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform || ks.modifiers.shift;
        if self.question_dock.try_numeric_shortcut(
            ks.key.as_str(),
            text_input_focused,
            modal_open,
            self.is_any_composer_composing(),
            has_modifier,
            self.question_dock_edit_lock(),
        ) {
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        false
    }

    fn submit_question_dock(&mut self, cx: &mut Context<Self>) {
        let lock = self.question_dock_edit_lock();
        let current_text = self.composer.text().to_string();
        let (action, next_text) = self.question_dock.advance_or_submit(&current_text, lock);
        if let Some(text) = next_text {
            self.apply_composer_text_silently(&text);
            self.composer_scroll_y = px(0.0);
            cx.notify();
            return;
        }
        match action {
            crate::ui_components::nara::QuestionDockAction::Submit(
                crate::ui_components::nara::QuestionDockSubmitPayload::Respond {
                    request_id,
                    answers,
                },
            ) => {
                let Some(meta) = self.question_dock.respond_meta.clone() else {
                    self.question_dock.set_submitting_for_active(false);
                    return;
                };
                if self.session_id.as_deref() != Some(meta.session_id.as_str()) {
                    self.question_dock.set_submitting_for_active(false);
                    self.question_dock.mark_respond_error(
                        &meta.session_id,
                        "현재 열린 대화 세션이 변경되어 응답을 전송할 수 없습니다.".to_string(),
                        None,
                    );
                    cx.notify();
                    return;
                }
                let Some(handler) = self.question_dock.respond_handler.clone() else {
                    self.question_dock.set_submitting_for_active(false);
                    return;
                };
                let response = desk_protocol::RuntimeResponse::Answer { answers };
                match handler(
                    meta.inbox_id.clone(),
                    meta.session_id.clone(),
                    request_id,
                    response,
                ) {
                    Ok(()) => {
                        self.question_dock.set_submitting_for_active(true);
                    }
                    Err(msg) => {
                        let lower = msg.to_lowercase();
                        let reason = crate::ui_components::nara::classify_respond_close(
                            lower.contains("already_settled") || msg.contains("이미 다른 응답"),
                            lower.contains("turn_not_active") || lower.contains("not active"),
                        );
                        if let Some(saved) =
                            self.question_dock
                                .mark_respond_error(&meta.session_id, msg, reason)
                            && self.session_id.as_deref() == Some(meta.session_id.as_str())
                        {
                            self.apply_composer_text_silently(&saved);
                        }
                    }
                }
                cx.notify();
            }
            crate::ui_components::nara::QuestionDockAction::Submit(
                crate::ui_components::nara::QuestionDockSubmitPayload::Messages { text },
            ) => {
                let Some(payload) = self.question_dock.active_payload.clone() else {
                    self.question_dock.set_submitting_for_active(false);
                    return;
                };
                let crate::ui_components::nara::QuestionDockSource::A2UiExpress {
                    message_id,
                    block_id,
                    ..
                } = payload.source.clone()
                else {
                    self.question_dock.set_submitting_for_active(false);
                    return;
                };
                if !self.can_send() || self.is_turn_active() || self.is_session_archived() {
                    self.question_dock.set_submitting_for_active(false);
                    let msg = if self.is_turn_active() {
                        "진행 중인 작업이 끝난 뒤 보낼 수 있어요.".to_string()
                    } else {
                        "지금은 메시지를 보낼 수 없어요. 연결 상태를 확인해 주세요.".to_string()
                    };
                    self.question_dock.draft_mut(&payload.key).inline_error = Some(msg);
                    cx.notify();
                    return;
                }
                let sid = self.session_id.clone().unwrap_or_default();
                self.question_dock.begin_a2ui_submit(
                    &sid,
                    &message_id,
                    &block_id,
                    text.clone(),
                    payload,
                );
                if !self.submit_a2ui_reply(text.clone(), cx) {
                    let _ = self.question_dock.finish_a2ui_submit(
                        &text,
                        true,
                        Some(
                            "지금은 메시지를 보낼 수 없어요. 연결 상태를 확인해 주세요."
                                .to_string(),
                        ),
                    );
                }
                cx.notify();
            }
            _ => {
                cx.notify();
            }
        }
    }

    pub fn set_composer_prefill(&mut self, text: &str, cx: &mut Context<Self>) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        self.write_composer_text(trimmed, cx);
    }

    fn write_composer_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search_focused = false;
        self.work_item_active_field = None;
        self.composer.clear();
        self.composer.replace_text_in_range(None, text);
        self.inline_composer
            .reset_to_plain_text_preserving_attachment_count(text, self.composer.cursor_utf8());
        self.composer_scroll_y = px(0.0);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    pub fn has_unsent_draft(&self) -> bool {
        !self.composer.text().trim().is_empty() || !self.pending_attachments.is_empty()
    }

    pub fn merge_composer_prefill(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(merged) = crate::composer::merge_prefill_text(self.composer.text(), text) else {
            return;
        };
        if merged != self.composer.text() {
            self.write_composer_text(&merged, cx);
        }
    }

    fn submit_a2ui_reply(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        if self.is_turn_active() || !self.can_send() || text.trim().is_empty() {
            return false;
        }
        let before = self.outbox.entries.len();
        self.submit_content(text, Vec::new(), cx);
        self.outbox.entries.len() > before
    }

    fn handle_a2ui_action(&mut self, action: A2UiThreadAction, cx: &mut Context<Self>) {
        match action {
            A2UiThreadAction::SelectChoice {
                session_id,
                block_id,
                label,
            } => {
                if self.session_id != session_id
                    || self.session_archived
                    || self.is_turn_active()
                    || !self.can_send()
                    || self.last_a2ui_submit.is_some()
                    || label.trim().is_empty()
                {
                    return;
                }
                let scope = a2ui_scope_key(session_id.as_deref());
                self.last_a2ui_submit = Some(PendingA2uiSubmit {
                    scope,
                    block_id,
                    sent_text: label.clone(),
                    done_label: format!("선택 완료 · {}", label.replace('\n', " · ")),
                });
                cx.notify();
                self.submit_a2ui_reply(label, cx);
            }
            A2UiThreadAction::SubmitForm {
                session_id,
                block_id,
                title,
                fields,
                values,
            } => {
                if self.session_id != session_id
                    || self.session_archived
                    || self.is_turn_active()
                    || !self.can_send()
                    || self.last_a2ui_submit.is_some()
                {
                    return;
                }
                match format_a2ui_form_reply(&title, &fields, &values) {
                    Ok((summary, reply_text)) => {
                        let scope = a2ui_scope_key(session_id.as_deref());
                        self.last_a2ui_submit = Some(PendingA2uiSubmit {
                            scope,
                            block_id,
                            sent_text: reply_text.clone(),
                            done_label: format!("제출 완료 · {summary}"),
                        });
                        cx.notify();
                        self.submit_a2ui_reply(reply_text, cx);
                    }
                    Err(msg) => {
                        self.error_message = Some(msg);
                        cx.notify();
                    }
                }
            }
            A2UiThreadAction::Toggle {
                session_id,
                block_id,
                toggle_id,
                enabled,
            } => {
                if self.session_id != session_id || self.session_archived {
                    return;
                }
                let scope = a2ui_scope_key(session_id.as_deref());
                touch_bounded_session_map(
                    &mut self.a2ui_toggle_overrides_by_session,
                    &mut self.a2ui_toggle_session_order,
                    &scope,
                )
                .entry(block_id)
                .or_default()
                .insert(toggle_id, enabled);
                cx.notify();
            }
            A2UiThreadAction::ValidationError {
                session_id,
                message,
            } => {
                if self.session_id == session_id && !self.session_archived {
                    self.error_message = Some(message);
                    cx.notify();
                }
            }
            A2UiThreadAction::QuestionDockToggleOption { option_id } => {
                self.toggle_question_dock_option(option_id, cx);
            }
            A2UiThreadAction::QuestionDockStep { delta } => {
                self.step_question_dock(delta, cx);
            }
            A2UiThreadAction::QuestionDockToggleCollapse => {
                self.toggle_question_dock_collapse(cx);
            }
            A2UiThreadAction::QuestionDockSubmit => {
                self.submit_question_dock(cx);
            }
            A2UiThreadAction::QuestionDockStop => {
                self.stop_question_dock_turn(cx);
            }
        }
    }

    fn release_working_attachments(&mut self) {
        let released = std::mem::take(&mut self.working_last_attachments);
        for att in &released {
            self.release_or_defer_temp_attachment(&att.path);
        }
        self.prune_deferred_temp_attachments();
    }

    /// Clears active working timer state and cancels any pending elapsed tick task.
    pub fn reset_working_tracking(&mut self) {
        self.working_started_at = None;
        self.working_last_activity_at = None;
        self.working_final_elapsed_ms = None;
        self.working_details_expanded = false;
        self.working_stopped_by_user = false;
        self.working_dismissed_note_key = None;
        self.working_last_user_item_id = None;
        self.working_last_prompt = None;
        self.release_working_attachments();
        self.working_progress.reset();
        self.awaiting_turn_confirmation = false;
        self.working_was_active = false;
        self.pending_stop_after_send = false;
        self.working_tick_gen = self.working_tick_gen.wrapping_add(1);
        self.working_tick_task = None;
    }

    /// Applies an `agent.turn.progress` update to the active session without re-entering a finished turn.
    pub fn apply_turn_progress(
        &mut self,
        session_id: &str,
        turn_id: &str,
        label: String,
        phase: Option<String>,
        heartbeat: bool,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let applied = self.working_progress.apply_progress(
            self.session_id.as_deref(),
            self.is_turn_active(),
            session_id,
            turn_id,
            &label,
            phase.as_deref(),
            heartbeat,
            &mut self.working_last_activity_at,
            now,
        );
        if applied {
            self.working_was_active = true;
            if self.working_started_at.is_none() {
                self.working_started_at = Some(now);
            }
            cx.notify();
        }
    }

    pub(crate) fn is_turn_active(&self) -> bool {
        self.sending()
            || self.awaiting_turn_confirmation
            || can_interrupt_session(&self.session_status)
    }

    fn can_stop_composer_turn(&self) -> bool {
        is_composer_turn_stoppable(
            self.controls_ready(),
            &self.session_status,
            self.sending() || self.awaiting_turn_confirmation,
        )
    }

    fn sync_working_timer_state(&mut self, now: Instant) -> bool {
        let is_active = self.is_turn_active();
        let was_active = self.working_was_active;
        self.working_was_active = is_active;
        if is_active {
            sync_working_tracker_for_active_turn(
                was_active,
                now,
                &mut self.working_started_at,
                &mut self.working_last_activity_at,
                &mut self.working_progress,
            );
            self.working_final_elapsed_ms = None;
            self.working_stopped_by_user = false;
            self.working_dismissed_note_key = None;
        } else {
            self.working_progress.finish_turn();
            if let Some(started) = self.working_started_at
                && self.working_final_elapsed_ms.is_none()
            {
                let elapsed = now.saturating_duration_since(started).as_millis();
                self.working_final_elapsed_ms = Some(elapsed.min(u64::MAX as u128) as u64);
            }
        }
        is_active
    }

    pub fn sync_working_timer(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self.sync_working_timer_state(now) {
            if self.working_tick_task.is_some() {
                return;
            }
            self.working_tick_gen = self.working_tick_gen.wrapping_add(1);
            let tick_gen = self.working_tick_gen;
            let task = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let keep_going = this
                        .update(cx, |pane, cx| {
                            if pane.working_tick_gen != tick_gen || !pane.is_turn_active() {
                                pane.working_tick_task = None;
                                return false;
                            }
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        break;
                    }
                }
            });
            self.working_tick_task = Some(task);
        } else if self.working_tick_task.is_some() {
            self.working_tick_gen = self.working_tick_gen.wrapping_add(1);
            self.working_tick_task = None;
        }
    }

    pub(crate) fn build_working_card_data(&self, now: Instant) -> Option<WorkingCardData> {
        let mut card = build_thread_working_card_data(
            self.session_id.as_deref().unwrap_or("draft"),
            &self.session_status,
            self.sending() || self.awaiting_turn_confirmation,
            &self.items,
            self.error_message.as_deref(),
            self.working_started_at,
            self.working_last_activity_at,
            self.working_final_elapsed_ms,
            self.working_stopped_by_user,
            self.working_details_expanded,
            now,
        )?;
        apply_progress_to_working_card(&mut card, &self.working_progress);
        card.subtask_count = self
            .visible_subagents()
            .map_or(0, |coord| coord.projection().children.len());
        Some(card)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_working_card_dismissed(&self) -> bool {
        let Some(card) = self.build_working_card_data(Instant::now()) else {
            return false;
        };
        working_card_dismiss_key(&card, &self.items)
            .as_deref()
            .is_some_and(|key| self.working_dismissed_note_key.as_deref() == Some(key))
    }

    pub(crate) fn build_working_card_callbacks_for_provider(
        pane: Entity<Self>,
        captured_provider: Option<String>,
    ) -> WorkingCardCallbacks {
        let pane_retry = pane.clone();
        let pane_toggle = pane.clone();
        let pane_relogin = pane.clone();
        let pane_dismiss = pane.clone();
        let pane_subtasks = pane;
        let captured_provider = captured_provider
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        WorkingCardCallbacks {
            on_stop: None,
            on_retry: Some(Arc::new(move |cx| {
                pane_retry.update(cx, |this, cx| {
                    this.retry_last_working_prompt(cx);
                });
            })),
            on_toggle_details: Some(Arc::new(move |cx| {
                pane_toggle.update(cx, |this, cx| {
                    this.working_details_expanded = !this.working_details_expanded;
                    cx.notify();
                });
            })),
            on_copy_command: Some(Arc::new(move |cmd, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(cmd));
            })),
            on_relogin: Some(Arc::new(move |cx| {
                let captured = captured_provider.clone();
                pane_relogin.update(cx, |this, _| {
                    if let Some(cb) = this.on_connect_provider.clone() {
                        let pid = captured.or_else(|| this.relogin_provider_id());
                        if let Some(provider_id) = pid {
                            cb(provider_id);
                        }
                    }
                });
            })),
            on_dismiss: Some(Arc::new(move |cx| {
                pane_dismiss.update(cx, |this, cx| {
                    if let Some(card) = this.build_working_card_data(Instant::now())
                        && let Some(key) = working_card_dismiss_key(&card, &this.items)
                    {
                        this.working_dismissed_note_key = Some(key);
                        cx.notify();
                    }
                });
            })),
            on_open_subtasks: Some(Arc::new(move |cx| {
                pane_subtasks.update(cx, |this, cx| {
                    this.toggle_subtasks_sheet(cx);
                });
            })),
        }
    }

    pub(crate) fn toggle_subtasks_sheet(&mut self, cx: &mut Context<Self>) {
        self.working_dismissed_note_key = None;
        self.subtasks_sheet_open = !self.subtasks_sheet_open;
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn preserved_recovery_texts(&self) -> Vec<String> {
        self.outbox
            .visible()
            .filter(|entry| entry.failure.is_some())
            .map(|entry| entry.intent.content.text.to_string())
            .collect()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn pending_stop_after_send(&self) -> bool {
        self.pending_stop_after_send
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_pending_stop_after_send_for_test(&mut self, pending: bool) {
        self.pending_stop_after_send = pending;
    }

    fn preserve_queued_messages_on_stop(&mut self) {
        let origin = self.outbox.active.clone().or_else(|| {
            let server = self.send_server.clone()?;
            let sid = self.session_id.clone()?;
            Some(Origin {
                server,
                chat: Chat::Existing(Arc::from(sid.as_str())),
            })
        });
        let Some(origin) = origin else {
            return;
        };
        preserve_queued_messages(
            &self.queued_messages,
            &mut self.pending_queued_snapshots,
            &mut self.preserved_queue_message_ids,
            &mut self.preserved_recovery_keys,
            &origin,
            &mut self.outbox,
            self.display_lang,
        );
    }

    pub(crate) fn stop_active_working_turn(&mut self, cx: &mut Context<Self>) {
        if let Some(started) = self.working_started_at
            && self.working_final_elapsed_ms.is_none()
        {
            let elapsed = Instant::now()
                .saturating_duration_since(started)
                .as_millis();
            self.working_final_elapsed_ms = Some(elapsed.min(u64::MAX as u128) as u64);
        }
        let was_sending = self.sending();
        let was_active = self.is_turn_active();
        if self.controls_ready()
            && (can_interrupt_session(&self.session_status)
                || was_active
                || can_stop_session(&self.session_status))
        {
            self.queue_stop_pending = true;
            self.queue_stop_seq = self.queue_load_seq;
            self.preserve_queued_messages_on_stop();
        }
        self.working_stopped_by_user = true;
        self.working_was_active = false;
        self.awaiting_turn_confirmation = false;
        self.working_progress.finish_turn();
        self.working_tick_gen = self.working_tick_gen.wrapping_add(1);
        self.working_tick_task = None;
        if was_sending {
            self.pending_stop_after_send = true;
        }
        self.trigger_stop_or_interrupt(was_active);
        cx.notify();
    }

    fn trigger_stop_or_interrupt(&self, force_interrupt_if_active: bool) {
        if self.controls_ready()
            && (can_interrupt_session(&self.session_status) || force_interrupt_if_active)
        {
            (self.on_interrupt)();
        } else if self.controls_ready() && can_stop_session(&self.session_status) {
            (self.on_stop_session)();
        }
    }

    pub fn sync_last_user_prompt(&mut self, latest: Option<(String, String)>) {
        let Some((item_id, raw_text)) = latest else {
            return;
        };
        if self.working_last_user_item_id.as_deref() == Some(item_id.as_str()) {
            return;
        }
        let trimmed = raw_text.trim();
        let echoes_local = self.working_last_user_item_id.is_none()
            && self
                .working_last_prompt
                .as_ref()
                .map(|s| s.as_ref())
                .unwrap_or("")
                .trim()
                == trimmed;
        self.working_last_user_item_id = Some(item_id);
        if !echoes_local {
            self.working_last_prompt =
                (!trimmed.is_empty()).then(|| gpui::SharedString::new(trimmed));
            self.release_working_attachments();
        }
    }

    fn retry_last_working_prompt(&mut self, cx: &mut Context<Self>) {
        if self.is_turn_active() || !self.can_send() {
            return;
        }
        let attachments = self.working_last_attachments.clone();
        let prompt = self
            .working_last_prompt
            .clone()
            .or_else(|| {
                self.items
                    .iter()
                    .rev()
                    .find(|item| item.role_kind == ThreadRoleKind::User)
                    .map(|item| item.body.trim())
                    .filter(|s| !s.is_empty())
                    .map(gpui::SharedString::new)
            })
            .unwrap_or_default();
        if prompt.trim().is_empty() && attachments.is_empty() {
            return;
        }
        self.submit_content(prompt, attachments, cx);
    }

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.work_item_menu = None;
        self.model_picker.close();
        self.search_focused = false;
        self.work_item_active_field = None;
        self.text_selection.borrow_mut().clear();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub fn begin_session_load(&mut self, sid: &str) {
        self.dictation = None;
        self.close_composer_tools();
        self.new_task_draft = false;
        self.new_task_project_name = None;
        let changed = self.session_id.as_deref() != Some(sid);
        if changed {
            self.floating_scroll_reveal_epoch = self.floating_scroll_reveal_epoch.wrapping_add(1);
            self.restore_composer_before_question_session_switch();
            if let Some(prev_sid) = self.session_id.as_deref() {
                self.failover_notices.clear_session(prev_sid);
            }
            self.cancel_queue_edit();
            self.select_chat(Chat::Existing(Arc::from(sid)));
        }
        self.session_id = Some(sid.to_string());
        if changed {
            self.session_provider = None;
            self.live_todo_support = desk_protocol::LiveStreamSupport::Unknown;
            self.live_subagent_support = desk_protocol::LiveStreamSupport::Unknown;
            self.session_autonomy = None;
            self.session_requested_autonomy = None;
            self.session_effective_autonomy = None;
            self.draft_autonomy = None;
            self.model_picker_permission_error = None;
            self.clear_limit_resume_state();
            self.displayed_session_id = None;
            self.session_archived = false;
            self.own_archive = false;
            self.archive_project_id = None;
            self.clear_side_chat_state();
            self.unread_message_id = None;
            self.subtasks_sheet_open = false;
            self.items.clear();
            self.item_thread_ids.clear();
            self.pending_approvals.clear();
            self.folded_approvals.clear();
            self.af_bound_session = None;
            self.clear_queue_state();
            self.expanded_file_records.clear();
            self.collapsed_inline_reports.clear();
            self.work_items.clear();
            self.work_items_session_id = None;
            self.reset_work_items_session_ui_state();
            self.session_context_usage = None;
            self.session_completion_check_usage = None;
            self.context_panel_expanded = false;
            self.compaction_policy_pending = false;
            self.compaction_threshold_draft_percent = None;
            if let Ok(mut cache) = self.streaming_md_cache.lock() {
                cache.clear_streaming();
            }
            self.reset_transcript_search();
            self.list_state.reset(0);
            self.selected_item_id = None;
            self.context_menu = None;
            self.model_picker.close();
            self.text_selection.borrow_mut().clear();
            self.session_title = sid.to_string();
            self.session_status = "loading".to_string();
            self.composer_scroll_y = px(0.0);
            self.last_a2ui_submit = None;
            self.has_pending_user_question = false;
            self.question_dock.clear_for_session_switch();
            self.followup_state.clear();
            self.login_again.clear_sessions();
            self.reset_working_tracking();
        }
        self.loading = true;
        self.error_message = None;
    }

    pub fn controls_ready(&self) -> bool {
        !self.is_session_archived()
            && self.session_id.is_some()
            && self.displayed_session_id == self.session_id
    }

    pub fn can_send(&self) -> bool {
        !self.is_compact_pending()
            && !self.start.as_ref().is_some_and(|start| start.locks_send())
            && self.send_connection().is_some()
            && (self.controls_ready() || self.new_task_draft)
            && self.model_picker.selection_available()
    }

    fn has_composer_draft(&self) -> bool {
        !self.composer.text().trim().is_empty() || !self.pending_attachments.is_empty()
    }

    pub(crate) fn queue_blocked_reason(&self) -> Option<&'static str> {
        if self.is_compact_pending() {
            return Some(compact_pending_reason(self.display_lang));
        }
        resolve_queue_blocked_reason(
            self.is_session_archived(),
            self.archive_notice(),
            self.draft_scope_locked,
            self.send_connection().is_some(),
            self.controls_ready(),
            self.new_task_draft,
            self.model_picker.selection_available(),
        )
    }

    fn apply_a2ui_send_outcome(&mut self, failed: bool, sent_text: &str) {
        let (_, restored) = self
            .question_dock
            .finish_a2ui_submit(sent_text, failed, None);
        if let Some(saved) = restored {
            self.apply_composer_text_silently(&saved);
        }
        match resolve_a2ui_submit(&mut self.last_a2ui_submit, failed, sent_text) {
            A2uiSubmitOutcome::Unrelated | A2uiSubmitOutcome::Failed { .. } => {}
            A2uiSubmitOutcome::Sent(done) => {
                touch_bounded_session_map(
                    &mut self.submitted_a2ui_labels_by_session,
                    &mut self.a2ui_label_session_order,
                    &done.scope,
                )
                .insert(done.block_id.clone(), done.done_label);
                clear_form_draft_values(&done.scope, &done.block_id);
            }
        }
    }

    pub(crate) fn forget_restored_send(&mut self, id: u64) {
        self.queued_send_ids.remove(&id);
        self.queued_send_inline.remove(&id);
        self.outbox
            .forget_restored_send(id, &mut self.working_last_attachments);
        self.prune_deferred_temp_attachments();
    }

    pub fn finish_send(
        &mut self,
        id: u64,
        result: Result<(), SendFailure>,
        cx: &mut Context<Self>,
    ) -> Option<Arc<SendIntent>> {
        let failed = result.is_err();
        let offscreen_draft = (!failed)
            .then(|| self.outbox.entries.get(&id))
            .flatten()
            .filter(|entry| {
                matches!(entry.intent.origin.chat, Chat::New(_))
                    && self.outbox.active.as_ref() != Some(&entry.intent.origin)
            })
            .map(|entry| entry.intent.origin.clone());
        let completed_files = (!failed)
            .then(|| {
                self.outbox
                    .entries
                    .get(&id)
                    .map(|entry| entry.intent.content.files.clone())
            })
            .flatten()
            .unwrap_or_default();
        let elsewhere = self.moved_chats.sent_elsewhere.remove(&id);
        if !failed
            && !elsewhere
            && let Some(entry) = self.outbox.entries.get(&id)
        {
            self.moved_chats.forget(&entry.intent.origin);
        }
        let active = self.outbox.finish(id, result.err());
        let was_queued_send = self.queued_send_ids.remove(&id);
        let saved_queued_inline = self.queued_send_inline.remove(&id);
        apply_queued_failure_stop_guard(
            active.is_some(),
            failed,
            was_queued_send,
            &mut self.pending_stop_after_send,
        );
        if !failed && !completed_files.is_empty() {
            for att in &completed_files {
                self.release_or_defer_temp_attachment(&att.path);
            }
        }
        if let Some(origin) = offscreen_draft
            && !self
                .outbox
                .entries
                .values()
                .any(|entry| entry.intent.origin == origin)
            && self
                .saved_inputs
                .get(&origin)
                .is_some_and(|saved| saved.composer.text().is_empty() && saved.files.is_empty())
        {
            self.saved_inputs.remove(&origin);
        }
        if let Some(intent) = &active {
            if failed {
                if was_queued_send {
                    let failure_info = self
                        .outbox
                        .entries
                        .get(&id)
                        .and_then(|entry| entry.failure.as_ref())
                        .map(|failure| {
                            (
                                failure.reason().to_string(),
                                !matches!(failure, SendFailure::Unknown),
                            )
                        });
                    if let Some((err_reason, can_restore)) = failure_info
                        && can_restore
                        && restore_failed_queued_draft(
                            self.draft_scope_locked,
                            self.queue_editing_message_id.is_some(),
                            intent.recall.is_some(),
                            &mut self.composer,
                            &mut self.pending_attachments,
                            intent.content.text.as_ref(),
                            &intent.content.files,
                        )
                    {
                        if let Some(inline) = saved_queued_inline {
                            self.inline_composer = inline;
                            self.inline_composer.clear_drag_hover();
                            self.apply_inline_to_composer(None);
                        } else {
                            self.inline_composer.reset_to_plain_text_and_attachments(
                                self.composer.text(),
                                self.pending_attachments.clone(),
                            );
                        }
                        self.outbox.entries.remove(&id);
                        self.error_message = Some(err_reason);
                    }
                    self.prune_deferred_temp_attachments();
                    self.apply_a2ui_send_outcome(true, intent.content.text.as_ref());
                } else {
                    self.prune_deferred_temp_attachments();
                    detach_restored_files(
                        &mut self.working_last_attachments,
                        &intent.content.files,
                    );
                    self.reset_working_tracking();
                    self.apply_a2ui_send_outcome(true, intent.content.text.as_ref());
                }
            } else {
                self.prune_deferred_temp_attachments();
                self.apply_a2ui_send_outcome(false, intent.content.text.as_ref());
                if was_queued_send {
                    self.pending_queued_snapshots.push(PendingQueuedSnapshot {
                        send_id: id,
                        client_message_id: intent
                            .recall
                            .as_ref()
                            .map(|r| r.client_message_id().to_string()),
                        text: intent.content.text.to_string(),
                        attachment_names: intent
                            .content
                            .files
                            .iter()
                            .map(|f| f.name.clone())
                            .collect(),
                        accepted_at_queue_seq: self.queue_load_seq,
                    });
                }
                if self.pending_stop_after_send {
                    self.pending_stop_after_send = false;
                    self.awaiting_turn_confirmation = false;
                    self.working_stopped_by_user = true;
                    if was_queued_send {
                        self.queue_stop_pending = true;
                        self.queue_stop_seq = self.queue_load_seq;
                        self.preserve_queued_messages_on_stop();
                    }
                    self.trigger_stop_or_interrupt(true);
                } else if !was_queued_send {
                    self.awaiting_turn_confirmation = !can_interrupt_session(&self.session_status);
                }
            }
            self.sync_working_timer(cx);
        }
        cx.notify();
        active
    }

    pub(crate) fn capture_start_request(&self) -> StartSessionRequest {
        capture_start_with_draft_autonomy(self.capture_start.as_ref(), self.draft_autonomy)
    }

    pub fn unchanged_start(&self, intent: &SendIntent) -> bool {
        self.new_task_draft
            && self.outbox.active.as_ref() == Some(&intent.origin)
            && self.composer.text().is_empty()
            && self.pending_attachments.is_empty()
            && !self.sending()
            && intent.content.start.as_ref() == Some(&self.capture_start_request())
    }

    fn is_following_latest(&self) -> bool {
        self.list_state.logical_scroll_top().item_ix == self.list_state.item_count()
    }

    fn clear_unread_marker(&mut self) -> bool {
        let Some(id) = self.unread_message_id.take() else {
            return false;
        };
        let show_cc = self.completion_checks_available;
        if let Some(ix) = self
            .items
            .iter()
            .filter(|item| is_visible_thread_item_for(item, show_cc))
            .position(|item| item.id == id)
        {
            self.list_state.splice(ix..ix + 1, 1);
        }
        true
    }

    fn snap_to_bottom(&mut self) {
        self.clear_unread_marker();
        self.list_state.scroll_to(gpui::ListOffset {
            item_ix: self.list_state.item_count(),
            offset_in_item: px(0.0),
        });
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn transcript_probe(&self) -> (&ListState, Option<&str>) {
        (self.active_list_state(), self.unread_message_id.as_deref())
    }

    pub fn set_items(&mut self, sid: String, items: Vec<ThreadItemView>) {
        let was_same_session = self.displayed_session_id.as_deref() == Some(sid.as_str());
        let items_changed = self.items != items;
        if !was_same_session {
            self.expanded_file_records.clear();
            self.collapsed_inline_reports.clear();
            self.unread_message_id = None;
            self.rail_highlight_item_id = None;
            self.rail_highlight_task = None;
            self.reset_transcript_search();
        } else {
            if items_changed {
                self.expanded_file_records.retain(|id| {
                    items
                        .iter()
                        .any(|item| &item.id == id && item.file_evidence.is_some())
                });
                self.collapsed_inline_reports.retain(|id| {
                    items
                        .iter()
                        .any(|item| &item.id == id && item.genui_blocks.is_some())
                });
            }
            if items_changed && let Some(state) = &self.search_list_state {
                let matches = search_matching_thread_indices_for(
                    &items,
                    self.search_composer.text(),
                    self.completion_checks_available,
                    self.display_lang,
                );
                update_thread_list(
                    state,
                    self.search_match_indices.iter().map(|&ix| &self.items[ix]),
                    matches.iter().map(|&ix| &items[ix]),
                );
                self.search_match_indices = matches;
            }
            if self.is_following_latest() {
                self.clear_unread_marker();
            } else if items_changed
                && self.unread_message_id.as_deref().is_none_or(|id| {
                    !items
                        .iter()
                        .any(|item| item.id == id && is_chat_message(item))
                })
            {
                let still_unread = self.unread_message_id.as_deref().and_then(|id| {
                    let start = self.items.iter().position(|item| item.id == id)?;
                    let unread_ids: HashSet<_> = self.items[start..]
                        .iter()
                        .filter(|item| is_chat_message(item))
                        .map(|item| item.id.as_str())
                        .collect();
                    items
                        .iter()
                        .find(|item| is_chat_message(item) && unread_ids.contains(item.id.as_str()))
                });
                self.unread_message_id = still_unread
                    .or_else(|| first_appended_message(&self.items, &items))
                    .map(|item| item.id.clone());
            }
            if items_changed {
                let show_cc = self.completion_checks_available;
                update_thread_list(
                    &self.list_state,
                    self.items
                        .iter()
                        .filter(|item| is_visible_thread_item_for(item, show_cc)),
                    items
                        .iter()
                        .filter(|item| is_visible_thread_item_for(item, show_cc)),
                );
            }
        }
        self.displayed_session_id = Some(sid);
        self.items = items;
        self.sync_a2ui_question_dock();
        if self.working_last_prompt.is_none()
            && self.working_last_attachments.is_empty()
            && self.working_last_user_item_id.is_none()
            && let Some(last_user) = self
                .items
                .iter()
                .rev()
                .find(|it| it.role_kind == ThreadRoleKind::User)
        {
            let trimmed = last_user.body.trim();
            if !trimmed.is_empty() {
                self.working_last_prompt = Some(gpui::SharedString::new(trimmed));
            }
        }
        self.awaiting_turn_confirmation = false;
        let now = Instant::now();
        if self.is_turn_active() {
            if self.working_started_at.is_none() {
                self.working_started_at = Some(now);
            }
            if items_changed || self.working_last_activity_at.is_none() {
                self.working_last_activity_at = Some(now);
            }
            self.working_final_elapsed_ms = None;
        } else {
            self.working_progress.finish_turn();
            if let Some(started) = self.working_started_at
                && self.working_final_elapsed_ms.is_none()
            {
                let elapsed = now.saturating_duration_since(started).as_millis();
                self.working_final_elapsed_ms = Some(elapsed.min(u64::MAX as u128) as u64);
            }
        }
        if let Some(sel) = &self.selected_item_id
            && !self.items.iter().any(|it| &it.id == sel)
        {
            self.selected_item_id = None;
        }
        self.loading = false;
        if !was_same_session {
            self.list_state.reset(self.visible_item_count());
        }
        self.apply_pending_jump_anchor();
    }

    pub fn set_item_thread_ids(&mut self, map: HashMap<String, String>) {
        self.item_thread_ids = map;
    }

    pub fn set_rail_meta(
        &mut self,
        meta: HashMap<String, crate::ui_components::turn_jump_rail::TurnRailItemMeta>,
        has_more_before: bool,
    ) {
        self.rail_meta_by_item_id = meta;
        self.has_more_before = has_more_before;
    }

    pub fn set_turn_bookmarks(
        &mut self,
        bookmarks: crate::turn_bookmarks::TurnBookmarkHandle,
        cx: &mut Context<Self>,
    ) {
        self.turn_bookmarks = bookmarks.clone();
        let weak_self = cx.entity().downgrade();
        self.turn_rail.update(cx, |rail, _| {
            rail.set_handlers(
                Arc::new(move |entry, _window, cx| {
                    let _ = weak_self.update(cx, |pane, cx| {
                        pane.scroll_to_item(&entry.anchor_item_id, cx);
                    });
                }),
                Arc::new(move |entry, _cx| {
                    bookmarks
                        .toggle(entry.scope, entry.target)
                        .map_err(|err| err.to_string())
                }),
            );
        });
        self.sync_turn_rail(cx);
    }

    pub fn close_turn_rail(&mut self, cx: &mut Context<Self>) {
        self.turn_rail
            .update(cx, |rail, cx| rail.close_immediately(cx));
    }

    pub fn sync_turn_rail(&mut self, cx: &mut Context<Self>) {
        if self.is_search_filtering() || self.items.is_empty() {
            self.turn_rail.update(cx, |rail, cx| rail.clear_state(cx));
            return;
        }
        let Some(session_id) = self.displayed_session_id.as_deref() else {
            self.turn_rail.update(cx, |rail, cx| rail.clear_state(cx));
            return;
        };
        let entries = build_session_rail_entries(
            session_id,
            &self.items,
            &self.rail_meta_by_item_id,
            self.completion_checks_available,
            &self.turn_bookmarks,
        );
        let active_id = self.active_rail_turn_id(&entries);
        let has_more = self.has_more_before;
        self.turn_rail.update(cx, |rail, cx| {
            rail.sync_data(Some(session_id), entries, has_more, active_id, cx);
        });
    }

    fn sync_turn_rail_quiet(&self, cx: &mut gpui::App) {
        if self.is_search_filtering() || self.items.is_empty() {
            return;
        }
        let Some(session_id) = self.displayed_session_id.as_deref() else {
            return;
        };
        let entries = build_session_rail_entries(
            session_id,
            &self.items,
            &self.rail_meta_by_item_id,
            self.completion_checks_available,
            &self.turn_bookmarks,
        );
        let active_id = self.active_rail_turn_id(&entries);
        let has_more = self.has_more_before;
        self.turn_rail.update(cx, |rail, _| {
            rail.sync_data_quiet(Some(session_id), entries, has_more, active_id);
        });
    }

    fn active_rail_turn_id(
        &self,
        entries: &[crate::ui_components::turn_jump_rail::TurnRailEntry],
    ) -> Option<String> {
        if entries.is_empty() {
            return None;
        }
        let viewport = self.list_state.viewport_bounds();
        let vh: f32 = viewport.size.height.into();
        if self.is_following_latest() || vh <= 0.0 {
            return entries.last().map(|e| e.id.clone());
        }
        let top_ix = self.list_state.logical_scroll_top().item_ix;
        let baseline_y =
            f32::from(viewport.origin.y) + vh * crate::theme::turn_rail::ACTIVE_BASELINE_RATIO;
        let mut focus_visible_ix = top_ix;
        let count = self.list_state.item_count();
        for ix in top_ix..count.min(top_ix.saturating_add(48)) {
            if let Some(bounds) = self.list_state.bounds_for_item(ix) {
                let top = f32::from(bounds.origin.y);
                let bottom = top + f32::from(bounds.size.height);
                if top <= baseline_y && baseline_y <= bottom {
                    focus_visible_ix = ix;
                    break;
                }
                if top > baseline_y {
                    break;
                }
                focus_visible_ix = ix;
            }
        }
        entries
            .iter()
            .rev()
            .find(|e| e.visible_index <= focus_visible_ix)
            .or_else(|| entries.first())
            .map(|e| e.id.clone())
    }

    pub fn scroll_to_item(
        &mut self,
        anchor_item_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.is_search_filtering() {
            return None;
        }
        let visible_ix = find_visible_index_for_item_id(
            &self.items,
            anchor_item_id,
            self.completion_checks_available,
        )?;
        let target_id = anchor_item_id.to_string();
        self.rail_highlight_item_id = Some(target_id.clone());
        self.rail_highlight_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(
                    crate::theme::turn_rail::JUMP_HIGHLIGHT_MS,
                ))
                .await;
            let _ = this.update(cx, |pane, cx| {
                if pane.rail_highlight_item_id.as_deref() == Some(target_id.as_str()) {
                    pane.rail_highlight_item_id = None;
                    pane.rail_highlight_task = None;
                    cx.notify();
                }
            });
        }));
        self.pending_rail_scroll_align.set(Some(visible_ix));
        self.list_state.scroll_to_reveal_item(visible_ix);
        cx.notify();
        Some(visible_ix)
    }

    pub fn request_jump_to_item(
        &mut self,
        session_id: String,
        thread_id: String,
        anchor_item_id: String,
    ) -> Option<usize> {
        self.pending_jump_anchor = Some(SearchJumpAnchor {
            session_id: session_id.clone(),
            thread_id,
            anchor_item_id,
        });
        if self.displayed_session_id.as_deref() == Some(session_id.as_str()) {
            self.apply_pending_jump_anchor()
        } else {
            None
        }
    }

    fn apply_pending_jump_anchor(&mut self) -> Option<usize> {
        let matches_session = self
            .pending_jump_anchor
            .as_ref()
            .is_some_and(|a| self.displayed_session_id.as_deref() == Some(a.session_id.as_str()));
        if !matches_session {
            return None;
        }
        let anchor = self.pending_jump_anchor.take()?;
        let (visible_ix, matched_id) = find_jump_anchor_row_index(
            &self.items,
            &self.item_thread_ids,
            &anchor.thread_id,
            &anchor.anchor_item_id,
            self.completion_checks_available,
        )?;
        if self.search_open {
            self.reset_transcript_search();
        }
        self.selected_item_id = Some(matched_id);
        self.list_state.scroll_to_reveal_item(visible_ix);
        Some(visible_ix)
    }

    fn reset_transcript_search(&mut self) {
        self.search_open = false;
        self.search_focused = false;
        self.search_composer.clear();
        self.search_match_indices.clear();
        self.search_list_state = None;
    }

    pub(crate) fn toggle_file_record(
        &mut self,
        visible_ix: usize,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some((orig_ix, _)) = self
            .visible_item_at(visible_ix)
            .filter(|(_, item)| item.id == id && item.file_evidence.is_some())
        else {
            return;
        };
        if !self.expanded_file_records.remove(id) {
            self.expanded_file_records.insert(id.to_owned());
        }
        if self.is_search_filtering() {
            let ix = visible_thread_item_count_for(
                &self.items[..orig_ix],
                self.completion_checks_available,
            );
            let anchor = self.list_state.logical_scroll_top();
            self.list_state.splice(ix..ix + 1, 1);
            if anchor.item_ix == ix {
                self.list_state.scroll_to(anchor);
            }
        }
        let state = self.active_list_state();
        let scroll_top = state.logical_scroll_top();
        state.splice(visible_ix..visible_ix + 1, 1);
        if scroll_top.item_ix == visible_ix {
            state.scroll_to(scroll_top);
        } else if scroll_top.item_ix > visible_ix {
            state.scroll_to(gpui::ListOffset {
                item_ix: visible_ix,
                offset_in_item: px(0.0),
            });
        }
        cx.notify();
    }

    pub(crate) fn toggle_inline_report(
        &mut self,
        visible_ix: usize,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some((orig_ix, _)) = self
            .visible_item_at(visible_ix)
            .filter(|(_, item)| item.id == id && item.genui_blocks.is_some())
        else {
            return;
        };
        if !self.collapsed_inline_reports.remove(id) {
            self.collapsed_inline_reports.insert(id.to_owned());
        }
        if self.is_search_filtering() {
            let ix = visible_thread_item_count_for(
                &self.items[..orig_ix],
                self.completion_checks_available,
            );
            let anchor = self.list_state.logical_scroll_top();
            self.list_state.splice(ix..ix + 1, 1);
            if anchor.item_ix == ix {
                self.list_state.scroll_to(anchor);
            }
        }
        let state = self.active_list_state();
        let scroll_top = state.logical_scroll_top();
        state.splice(visible_ix..visible_ix + 1, 1);
        if scroll_top.item_ix == visible_ix {
            state.scroll_to(scroll_top);
        } else if scroll_top.item_ix > visible_ix {
            state.scroll_to(gpui::ListOffset {
                item_ix: visible_ix,
                offset_in_item: px(0.0),
            });
        }
        cx.notify();
    }

    pub(crate) fn is_search_filtering(&self) -> bool {
        self.search_list_state.is_some()
    }

    fn active_list_state(&self) -> &ListState {
        self.search_list_state.as_ref().unwrap_or(&self.list_state)
    }

    fn visible_item_count(&self) -> usize {
        if self.is_search_filtering() {
            self.search_match_indices.len()
        } else {
            visible_thread_item_count_for(&self.items, self.completion_checks_available)
        }
    }

    fn visible_item_at(&self, visible_ix: usize) -> Option<(usize, &ThreadItemView)> {
        if self.is_search_filtering() {
            let orig_ix = *self.search_match_indices.get(visible_ix)?;
            let item = self.items.get(orig_ix)?;
            is_visible_thread_item_for(item, self.completion_checks_available)
                .then_some((orig_ix, item))
        } else {
            visible_thread_item_at_for(&self.items, visible_ix, self.completion_checks_available)
        }
    }

    fn sync_search_list(&mut self) {
        let query = self.search_composer.text();
        if !self.search_open || query.trim().is_empty() {
            self.search_match_indices.clear();
            self.search_list_state = None;
            return;
        }
        self.search_match_indices = search_matching_thread_indices_for(
            &self.items,
            query,
            self.completion_checks_available,
            self.display_lang,
        );
        let count = self.search_match_indices.len();
        if let Some(state) = &self.search_list_state {
            state.reset(count);
        } else {
            self.search_list_state = Some(ListState::new(
                count,
                ListAlignment::Bottom,
                px(dim::legacy::D400),
            ));
        }
    }

    fn active_composer(&self) -> &ComposerBuffer {
        if self.in_work_item_form() {
            match self.work_item_active_field {
                Some(WorkItemDraftField::Title) => return &self.work_item_title_composer,
                Some(WorkItemDraftField::Constraint) => {
                    return &self.work_item_constraint_composer;
                }
                None => {}
            }
        }
        if self.search_open && self.search_focused {
            &self.search_composer
        } else {
            &self.composer
        }
    }

    fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        if self.in_work_item_form() {
            match self.work_item_active_field {
                Some(WorkItemDraftField::Title) => return &mut self.work_item_title_composer,
                Some(WorkItemDraftField::Constraint) => {
                    return &mut self.work_item_constraint_composer;
                }
                None => {}
            }
        }
        if self.search_open && self.search_focused {
            &mut self.search_composer
        } else {
            &mut self.composer
        }
    }

    pub(crate) fn copy_text_with_feedback(
        &mut self,
        item_id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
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

    pub(crate) fn resolve_session_export_payload(
        format: ThreadExportFormat,
        result: Result<SessionTranscriptExport, String>,
    ) -> Result<(&'static str, String), String> {
        let export = result.map_err(|err| format!("대화 내보내기 실패: {err}"))?;
        match format {
            ThreadExportFormat::Markdown => Ok(("export:md", export.markdown)),
            ThreadExportFormat::Json => {
                let value = export
                    .json
                    .ok_or_else(|| "대화 내보내기 JSON 데이터가 비어 있습니다.".to_string())?;
                let pretty = serde_json::to_string_pretty(&value)
                    .map_err(|err| format!("대화 내보내기 JSON 직렬화 실패: {err}"))?;
                Ok(("export:json", pretty))
            }
        }
    }

    pub(crate) fn apply_session_export_result(
        &mut self,
        format: ThreadExportFormat,
        result: Result<SessionTranscriptExport, String>,
        cx: &mut Context<Self>,
    ) {
        match Self::resolve_session_export_payload(format, result) {
            Ok((feedback_id, payload)) => {
                self.error_message = None;
                self.copy_text_with_feedback(feedback_id.to_string(), payload, cx);
            }
            Err(err) => {
                self.copied_item_id = None;
                self.error_message = Some(err);
                cx.notify();
            }
        }
    }

    pub(crate) fn trigger_thread_export(
        &mut self,
        format: ThreadExportFormat,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        if let (Some(session_id), Some(handler)) =
            (self.session_id.clone(), self.on_export_thread.clone())
        {
            self.error_message = None;
            handler(session_id, format);
            cx.notify();
            return;
        }
        self.copied_item_id = None;
        self.error_message =
            Some("서버에 연결된 상태에서만 전체 대화를 내보낼 수 있습니다.".to_string());
        cx.notify();
    }

    fn format_transcript(&self) -> String {
        format_transcript_items(
            &self.items,
            self.completion_checks_available,
            self.display_lang,
        )
    }

    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dictation = None;
        self.context_menu = None;
        self.work_item_menu = None;
        self.model_picker.close();
        self.work_item_active_field = None;
        self.search_open = true;
        self.search_focused = true;
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub(crate) fn close_search(&mut self, cx: &mut Context<Self>) {
        self.reset_transcript_search();
        self.sync_turn_rail(cx);
        cx.notify();
    }

    fn insert_followup_quote(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let excerpt = excerpt_for_followup(text, 120);
        if excerpt.is_empty() {
            return;
        }
        self.context_menu = None;
        self.work_item_menu = None;
        self.model_picker.close();
        self.search_focused = false;
        self.work_item_active_field = None;
        let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
        let (old_range, replaced) = self.composer.replace_text_in_range_tracked(None, &excerpt);
        self.apply_inline_edit_range(old_range, &replaced, pre_sel);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn on_copy_selection(
        &mut self,
        _: &ThreadCopySelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(selected) = self.text_selection.borrow().selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
            return;
        }
        if !self.focus_handle.is_focused(window) {
            cx.propagate();
            return;
        }
        if let Some(selected) = self.active_composer().selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
        }
    }

    fn on_cut_selection(
        &mut self,
        _: &ThreadCutSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_handle.is_focused(window) {
            cx.propagate();
            return;
        }
        if self.text_selection.borrow().has_selection() {
            return;
        }
        if self.in_work_item_form() && self.work_item_create_in_flight {
            return;
        }
        let in_secondary = self.in_secondary_input();
        let in_search = self.search_open && self.search_focused;
        if !in_secondary && !in_search && self.question_dock_blocks_free_text() {
            return;
        }
        if !in_secondary && !in_search {
            let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
            if let Some((cut, old_range)) = self.composer.cut_selected_tracked() {
                cx.write_to_clipboard(ClipboardItem::new_string(cut));
                self.apply_inline_edit_range(old_range, "", pre_sel);
                if self.question_dock.active_payload.is_some() {
                    let lock = self.question_dock_edit_lock();
                    self.question_dock
                        .sync_free_text(self.composer.text(), lock);
                }
                self.reset_mention_nav();
                self.reset_slash_nav();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
            }
            return;
        }
        if let Some(cut) = self.active_composer_mut().cut_selected() {
            cx.write_to_clipboard(ClipboardItem::new_string(cut));
            if in_search {
                self.sync_search_list();
            }
            cx.notify();
        }
    }

    fn composer_text_origin(&self) -> Option<Point<Pixels>> {
        let bounds = self.composer_bounds?;
        Some(gpui::point(
            bounds.left() + px(THREAD_COMPOSER_PAD_X_PX),
            bounds.top() + px(THREAD_COMPOSER_PAD_Y_PX) - self.composer_scroll_y,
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
            px(THREAD_COMPOSER_LINE_HEIGHT_PX),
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
                px(THREAD_COMPOSER_LINE_HEIGHT_PX),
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

    fn on_select_all(&mut self, _: &ThreadSelectAll, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            cx.propagate();
            return;
        }
        self.active_composer_mut().select_all();
        if !self.in_secondary_input() {
            self.sync_inline_selection();
        }
        cx.notify();
    }

    fn on_find_in_chat(
        &mut self,
        _: &ThreadFindInChat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_search(window, cx);
    }

    pub(crate) fn trigger_send(&mut self, cx: &mut Context<Self>) {
        if self.dictation.is_some() {
            return;
        }
        self.close_composer_tools();
        if self.draft_scope_locked || self.send_held_by_modal || self.is_session_archived() {
            if !self.send_held_by_modal
                && can_interrupt_session(&self.session_status)
                && self.has_composer_draft()
                && let Some(reason) = self.queue_blocked_reason()
            {
                self.error_message = Some(reason.to_string());
                cx.notify();
            }
            return;
        }
        if self.queue_editing_message_id.is_some() {
            self.submit_queue_edit(cx);
            return;
        }
        match resolve_composer_special_route(
            self.composer.text(),
            self.workflow_btw_priority,
            self.on_side_chat.is_some(),
            self.session_id.is_some(),
        ) {
            Some(ComposerSpecialRoute::InspectWorkflow) => {
                cx.emit(InspectWorkflow(self.session_id.clone()));
                return;
            }
            Some(ComposerSpecialRoute::SideChat(parsed)) => {
                if let Some(handler) = self.on_side_chat.clone() {
                    if self.is_compact_pending() {
                        self.error_message =
                            Some(compact_pending_reason(self.display_lang).to_string());
                        cx.notify();
                        return;
                    }
                    if let Some(reason) = self.side_chat_disabled_reason() {
                        self.error_message = Some(reason.to_string());
                        cx.notify();
                        return;
                    }
                    if self.side_chat_submitting {
                        return;
                    }
                    if let Some(sid) = self.session_id.clone() {
                        let question = (!parsed.question.is_empty()).then_some(parsed.question);
                        if self.pending_attachments.is_empty() {
                            self.composer.clear();
                            self.inline_composer.clear();
                            self.prune_deferred_temp_attachments();
                            self.composer_scroll_y = px(0.0);
                            self.reset_slash_nav();
                            self.pending_side_chat_child = None;
                            self.side_chat_submitting = true;
                            self.error_message = None;
                            handler(sid, question, Vec::new(), None);
                            cx.notify();
                            return;
                        }
                        let encoded = match crate::composer::build_protocol_attachments(
                            &self.pending_attachments,
                        ) {
                            Ok(items) => items,
                            Err(err) => {
                                self.error_message = Some(err);
                                cx.notify();
                                return;
                            }
                        };
                        let existing_child_id = self
                            .pending_side_chat_child
                            .as_ref()
                            .filter(|(parent, _)| parent == &sid)
                            .map(|(_, child)| child.clone());
                        self.side_chat_submitting = true;
                        self.error_message = None;
                        handler(sid, question, encoded, existing_child_id);
                        cx.notify();
                        return;
                    }
                }
            }
            Some(ComposerSpecialRoute::Compact)
                if self.session_id.is_some() && self.on_compact_session.is_some() =>
            {
                if self.start_manual_compact(cx) {
                    self.composer.clear();
                    self.inline_composer.clear();
                    self.prune_deferred_temp_attachments();
                    self.composer_scroll_y = px(0.0);
                    self.reset_slash_nav();
                    cx.notify();
                }
                return;
            }
            Some(ComposerSpecialRoute::Compact) | None => {}
        }
        if !self.can_send() {
            if can_interrupt_session(&self.session_status)
                && self.has_composer_draft()
                && let Some(reason) = self.queue_blocked_reason()
            {
                self.error_message = Some(reason.to_string());
                cx.notify();
            }
            return;
        }
        let draft_text = self.composer.text().to_string();
        let model_selection = (!self.new_task_draft)
            .then(|| self.active_send_model_selection(&draft_text))
            .flatten();
        let capture_start = &self.capture_start;
        let draft_autonomy = self.draft_autonomy;
        if let Some(intent) = self.outbox.capture_composer_with_model(
            &mut self.composer,
            &mut self.pending_attachments,
            || capture_start_with_draft_autonomy(capture_start.as_ref(), draft_autonomy),
            model_selection,
        ) {
            let saved_inline = self.inline_composer.clone();
            self.inline_composer.clear();
            if should_queue_send_during_active_turn(&intent.origin.chat, &self.session_status) {
                self.queued_send_inline.insert(intent.id, saved_inline);
            }
            self.followup_state.clear();
            self.composer_scroll_y = px(0.0);
            self.dispatch_send(intent, cx);
            self.prune_deferred_temp_attachments();
        }
    }

    fn submit_content(
        &mut self,
        text: impl Into<gpui::SharedString>,
        files: Vec<ComposerAttachment>,
        cx: &mut Context<Self>,
    ) {
        if !self.can_send() {
            return;
        }
        let text = text.into();
        let start = self.new_task_draft.then(|| self.capture_start_request());
        let model_selection = (!self.new_task_draft)
            .then(|| self.active_send_model_selection(text.as_ref()))
            .flatten();
        let content = Arc::new(SendContent {
            text,
            files,
            start,
            model_selection,
        });
        if let Some(intent) = self.outbox.capture(content) {
            if let Some(sid) = self.session_id.as_deref()
                && self
                    .compact_status_sessions
                    .get(sid)
                    .is_some_and(|s| !matches!(s.phase, CompactionPhase::Busy))
            {
                self.compact_status_sessions.remove(sid);
            }
            self.followup_state.clear();
            self.dispatch_send(intent, cx);
        }
    }

    pub(crate) fn retry_session_prompt(
        &mut self,
        connection: u64,
        session: &str,
        prompt: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.send_connection() != Some(connection)
            || self.is_session_compact_pending(session)
            || (self.session_id.as_deref() == Some(session)
                && !self.model_picker.selection_available())
        {
            return false;
        }
        let Some(server) = self.send_server.clone() else {
            return false;
        };
        let files = if self.session_id.as_deref() == Some(session) {
            self.working_last_attachments.clone()
        } else {
            Vec::new()
        };
        let Some(intent) = self
            .outbox
            .capture_retry(server, session, prompt, files, None)
        else {
            return false;
        };
        if self.outbox.active.as_ref() == Some(&intent.origin) {
            self.dispatch_send(intent, cx);
        } else {
            (self.on_send)(intent);
        }
        true
    }

    fn dispatch_send(&mut self, intent: Arc<SendIntent>, cx: &mut Context<Self>) {
        self.error_message = None;
        if should_queue_send_during_active_turn(&intent.origin.chat, &self.session_status) {
            self.pending_stop_after_send = false;
            self.queued_send_ids.insert(intent.id);
            self.sync_working_timer(cx);
            (self.on_send)(intent);
            cx.notify();
            return;
        }
        if let Some(session_id) = self.session_id.clone() {
            self.login_again.expired(&session_id);
        }
        let now = Instant::now();
        self.working_started_at = Some(now);
        self.working_last_activity_at = Some(now);
        self.working_final_elapsed_ms = None;
        self.working_stopped_by_user = false;
        self.working_dismissed_note_key = None;
        self.pending_stop_after_send = false;
        self.working_details_expanded = false;
        self.working_last_user_item_id = None;
        self.working_last_prompt =
            (!intent.content.text.is_empty()).then(|| intent.content.text.clone());
        let prev_working_attachments = std::mem::replace(
            &mut self.working_last_attachments,
            intent.content.files.clone(),
        );
        for old in &prev_working_attachments {
            self.release_or_defer_temp_attachment(&old.path);
        }
        self.prune_deferred_temp_attachments();
        self.working_progress.begin_turn();
        self.sync_working_timer(cx);
        self.snap_to_bottom();
        (self.on_send)(intent);
        cx.notify();
    }

    fn recover_send(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.sending() || !self.can_send() {
            return;
        }
        self.preserved_recovery_keys.remove(&id);
        let Some(entry) = self.outbox.visible().find(|entry| entry.intent.id == id) else {
            return;
        };
        let retry_text = entry.intent.content.text.clone();
        match &entry.failure {
            Some(SendFailure::Unknown) => {
                self.outbox.entries.remove(&id);
                cx.notify();
            }
            Some(SendFailure::Files(_)) => {
                let generation = self.outbox.generation;
                let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some("보낼 파일 다시 선택".into()),
                });
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(paths))) = rx.await else {
                        return;
                    };
                    let mut files = Vec::new();
                    let (_, errors) = add_composer_attachments(&mut files, &paths);
                    let _ = this.update(cx, |pane, cx| {
                        if pane.send_connection() != Some(generation) {
                            return;
                        }
                        if !errors.is_empty() {
                            if let Some(entry) = pane.outbox.entries.get_mut(&id) {
                                entry.failure = Some(SendFailure::Files(errors.join(" · ")));
                                cx.notify();
                            }
                        } else if pane.can_send() {
                            let next_model = pane.active_send_model_selection(retry_text.as_ref());
                            if let Some(intent) =
                                pane.outbox.retry_with_model(id, Some(files), next_model)
                            {
                                pane.dispatch_send(intent, cx);
                            }
                        }
                    });
                })
                .detach();
            }
            Some(_) => {
                let next_model = self.active_send_model_selection(retry_text.as_ref());
                if let Some(intent) = self.outbox.retry_with_model(id, None, next_model) {
                    self.dispatch_send(intent, cx);
                }
            }
            None => (),
        }
    }

    pub fn is_any_composer_composing(&self) -> bool {
        self.composer.is_composing()
            || self.search_composer.is_composing()
            || self.work_item_title_composer.is_composing()
            || self.work_item_constraint_composer.is_composing()
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if crate::ime::should_guard_ime_key(
            self.is_any_composer_composing(),
            event.keystroke.key.as_str(),
            None,
        ) {
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "escape"
            && self.composer_tools_open
            && !self.context_panel_expanded
        {
            self.close_composer_tools();
            self.focus_handle.focus(window);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.keystroke.key == "escape" && self.context_panel_expanded {
            self.context_panel_expanded = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.keystroke.key == "escape" && self.turn_rail.read(cx).is_open() {
            let handled = self.turn_rail.update(cx, |rail, cx| rail.handle_escape(cx));
            if handled {
                cx.stop_propagation();
                return;
            }
        }
        let ks = &event.keystroke;
        if !self.focus_handle.is_focused(window)
            && !self.question_dock_focus_handle.is_focused(window)
            && ks.key != "tab"
        {
            return;
        }
        if self.is_session_archived() && !(self.search_open && self.search_focused) {
            return;
        }
        let dock_card_only_focused = self.question_dock_focus_handle.is_focused(window)
            && !self.focus_handle.is_focused(window);
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            let in_secondary = self.in_secondary_input();
            if !dock_card_only_focused
                && !in_secondary
                && !ks.modifiers.shift
                && !ks.modifiers.alt
                && ks.key.eq_ignore_ascii_case("u")
            {
                self.open_attachment_picker(cx);
                cx.stop_propagation();
            } else if !dock_card_only_focused
                && !in_secondary
                && !self.draft_scope_locked
                && !self.question_dock_blocks_free_text()
                && !ks.modifiers.alt
                && !self.composer.is_composing()
                && ks.key.eq_ignore_ascii_case("z")
            {
                if self.step_inline_history(ks.modifiers.shift) {
                    if self.question_dock.active_payload.is_some() {
                        let lock = self.question_dock_edit_lock();
                        self.question_dock
                            .sync_free_text(self.composer.text(), lock);
                    }
                    self.reset_mention_nav();
                    self.reset_slash_nav();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            } else if !dock_card_only_focused
                && !in_secondary
                && !self.draft_scope_locked
                && !self.question_dock_blocks_free_text()
                && !ks.modifiers.alt
                && !ks.modifiers.shift
                && !self.composer.is_composing()
                && ks.key.eq_ignore_ascii_case("y")
                && cfg!(not(target_os = "macos"))
            {
                if self.step_inline_history(true) {
                    if self.question_dock.active_payload.is_some() {
                        let lock = self.question_dock_edit_lock();
                        self.question_dock
                            .sync_free_text(self.composer.text(), lock);
                    }
                    self.reset_mention_nav();
                    self.reset_slash_nav();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            } else if !dock_card_only_focused
                && !in_secondary
                && !ks.modifiers.alt
                && !self.composer.is_composing()
            {
                match ks.key.as_str() {
                    "left" => {
                        self.composer
                            .move_line_start_with_select(ks.modifiers.shift);
                        self.sync_inline_selection();
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "right" => {
                        self.composer.move_line_end_with_select(ks.modifiers.shift);
                        self.sync_inline_selection();
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "up" => {
                        self.composer.move_home_with_select(ks.modifiers.shift);
                        self.sync_inline_selection();
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "down" => {
                        self.composer.move_end_with_select(ks.modifiers.shift);
                        self.sync_inline_selection();
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    _ => {}
                }
            }
            return;
        }
        if self.in_work_item_form() {
            let active_field = self
                .work_item_active_field
                .unwrap_or(WorkItemDraftField::Title);
            let composing = self.active_composer().is_composing();
            let in_flight = self.work_item_create_in_flight;
            match ks.key.as_str() {
                "escape" => {
                    if composing {
                        return;
                    }
                    self.work_item_active_field = None;
                    self.work_item_add_open = false;
                    self.work_item_create_error = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "tab" => {
                    if composing {
                        return;
                    }
                    self.work_item_active_field = Some(match active_field {
                        WorkItemDraftField::Title => WorkItemDraftField::Constraint,
                        WorkItemDraftField::Constraint => WorkItemDraftField::Title,
                    });
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" => {
                    if composing {
                        return;
                    }
                    self.submit_new_work_item(cx);
                    cx.stop_propagation();
                    return;
                }
                "backspace" => {
                    if composing || in_flight {
                        return;
                    }
                    if self.active_composer_mut().backspace() {
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }
                "delete" => {
                    if composing || in_flight {
                        return;
                    }
                    if self.active_composer_mut().delete() {
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }
                "left" => {
                    if composing {
                        return;
                    }
                    self.active_composer_mut().move_left();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "right" => {
                    if composing {
                        return;
                    }
                    self.active_composer_mut().move_right();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "home" => {
                    if composing {
                        return;
                    }
                    self.active_composer_mut().move_home();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "end" => {
                    if composing {
                        return;
                    }
                    self.active_composer_mut().move_end();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => return,
            }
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
                        self.sync_search_list();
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
                        self.sync_search_list();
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
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "right" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    self.search_composer.move_right();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "home" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    self.search_composer.move_home();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "end" => {
                    if self.search_composer.is_composing() {
                        return;
                    }
                    self.search_composer.move_end();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => return,
            }
        }
        if !ks.modifiers.shift
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
            && let Some((range, items, active_ix)) = self.active_slash_popup()
        {
            let count = items.len();
            match ks.key.as_str() {
                "up" if count > 0 => {
                    self.slash_active_index = if active_ix == 0 {
                        count - 1
                    } else {
                        active_ix - 1
                    };
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "down" if count > 0 => {
                    self.slash_active_index = (active_ix + 1) % count;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" | "tab" if count > 0 => {
                    let picked = &items[active_ix];
                    if picked.disabled_reason.is_none() {
                        let insert = picked.insert.clone();
                        self.apply_slash_pick(range, &insert, cx);
                    } else if let Some(reason) = picked.disabled_reason.as_ref() {
                        self.error_message = Some(reason.clone());
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                "escape" => {
                    self.slash_dismissed_start = Some(range.start);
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
                    self.apply_mention_pick(range, &filtered[active_ix], cx);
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
        if self.focus_handle.is_focused(window)
            && !self.composer.is_composing()
            && !self.model_picker.model_picker_open
            && self.context_menu.is_none()
            && !ks.modifiers.shift
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
            && self.visible_followup_suggestion().is_some()
            && let Some(action) =
                resolve_followup_key_action(ks.key.as_str(), self.followup_state.len())
        {
            match action {
                FollowupKeyAction::Insert => {
                    self.apply_active_followup_suggestion(window, cx);
                    cx.stop_propagation();
                    return;
                }
                FollowupKeyAction::Dismiss => {
                    if self.followup_state.dismiss() {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                }
                FollowupKeyAction::Cycle(delta) => {
                    if self.followup_state.cycle(delta) {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                }
            }
        }
        if self.try_question_dock_numeric_shortcut(ks, window, cx) {
            return;
        }
        match ks.key.as_str() {
            "tab"
                if !ks.modifiers.control
                    && !ks.modifiers.alt
                    && !ks.modifiers.platform
                    && (self.composer_bounds.is_some()
                        || self.items.iter().any(|item| {
                            item.file_evidence
                                .as_ref()
                                .is_some_and(|e| !e.files().is_empty())
                        })) =>
            {
                if ks.modifiers.shift {
                    window.focus_prev();
                } else {
                    window.focus_next();
                }
                cx.stop_propagation();
            }
            "escape" => {
                if self.composer.is_composing() {
                    return;
                }
                if self.model_picker.model_picker_open {
                    self.close_model_picker(cx);
                    cx.stop_propagation();
                    return;
                }
                if self.work_item_menu.take().is_some() || self.context_menu.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                } else if self.search_open {
                    self.close_search(cx);
                    cx.stop_propagation();
                } else if self.text_selection.borrow().has_selection() {
                    self.text_selection.borrow_mut().clear();
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "enter" => {
                if self.composer.is_composing() {
                    return;
                }
                if ks.modifiers.shift {
                    if dock_card_only_focused
                        || self.draft_scope_locked
                        || self.question_dock_blocks_free_text()
                    {
                        return;
                    }
                    let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
                    let (old_range, replaced) = self.composer.insert_newline_tracked();
                    self.apply_inline_edit_range(old_range, &replaced, pre_sel);
                    if self.question_dock.active_payload.is_some() {
                        let lock = self.question_dock_edit_lock();
                        self.question_dock
                            .sync_free_text(self.composer.text(), lock);
                    }
                    self.reset_mention_nav();
                    self.reset_slash_nav();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                } else if self.question_dock.active_payload.is_some() {
                    self.submit_question_dock(cx);
                } else {
                    self.trigger_send(cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if dock_card_only_focused
                    || self.composer.is_composing()
                    || self.question_dock_blocks_free_text()
                {
                    return;
                }
                let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
                if let Some(old_range) = self.composer.backspace_tracked() {
                    self.apply_inline_edit_range(old_range, "", pre_sel);
                    if self.question_dock.active_payload.is_some() {
                        let lock = self.question_dock_edit_lock();
                        self.question_dock
                            .sync_free_text(self.composer.text(), lock);
                    }
                    self.reset_mention_nav();
                    self.reset_slash_nav();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if dock_card_only_focused
                    || self.composer.is_composing()
                    || self.question_dock_blocks_free_text()
                {
                    return;
                }
                let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
                if let Some(old_range) = self.composer.delete_tracked() {
                    self.apply_inline_edit_range(old_range, "", pre_sel);
                    if self.question_dock.active_payload.is_some() {
                        let lock = self.question_dock_edit_lock();
                        self.question_dock
                            .sync_free_text(self.composer.text(), lock);
                    }
                    self.reset_mention_nav();
                    self.reset_slash_nav();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if dock_card_only_focused || self.composer.is_composing() {
                    return;
                }
                self.composer.move_left_with_select(ks.modifiers.shift);
                self.sync_inline_selection();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if dock_card_only_focused || self.composer.is_composing() {
                    return;
                }
                self.composer.move_right_with_select(ks.modifiers.shift);
                self.sync_inline_selection();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "up" => {
                if dock_card_only_focused || self.composer.is_composing() {
                    return;
                }
                let effort_ctx = self.effort_cycle_context(self.focus_handle.is_focused(window));
                let key_input = crate::composer_ux::EffortKeyInput {
                    key: ks.key.clone(),
                    shift: ks.modifiers.shift,
                    ctrl: ks.modifiers.control,
                    meta: ks.modifiers.platform,
                    alt: ks.modifiers.alt,
                    alt_graph: false,
                    repeat: event.is_held,
                    handled: false,
                    composition_signal: self.composer.is_composing(),
                };
                if let crate::composer_ux::EffortCycleDecision::Cycled {
                    next_effort,
                    request_id,
                    target,
                    ..
                } = self.effort_cycle.on_key_down(&effort_ctx, &key_input)
                    && let (_, _, Some(old_sel)) = self.current_effort_descriptor()
                {
                    let old_effort = effort_ctx.current_effort.unwrap_or_default();
                    let prev_explicit = self.model_picker.model_selection.clone();
                    let mut next_sel = old_sel.clone();
                    next_sel.effort = Some(next_effort.clone());
                    self.effort_cycle.begin_pending(
                        target.clone(),
                        request_id,
                        old_effort,
                        next_effort,
                    );
                    if self.session_id.is_some() {
                        self.pending_effort_selection =
                            Some((target.clone(), request_id, prev_explicit));
                        self.apply_model_selection(next_sel, false, cx);
                    } else {
                        self.apply_model_selection(next_sel, false, cx);
                        self.effort_cycle.apply_response(&target, request_id, true);
                        self.pending_effort_selection = None;
                    }
                    cx.stop_propagation();
                    return;
                }
                self.move_composer_vertical(-1, ks.modifiers.shift);
                self.sync_inline_selection();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "down" => {
                if dock_card_only_focused || self.composer.is_composing() {
                    return;
                }
                self.move_composer_vertical(1, ks.modifiers.shift);
                self.sync_inline_selection();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if dock_card_only_focused || self.composer.is_composing() {
                    return;
                }
                self.composer.move_home_with_select(ks.modifiers.shift);
                self.sync_inline_selection();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if dock_card_only_focused || self.composer.is_composing() {
                    return;
                }
                self.composer.move_end_with_select(ks.modifiers.shift);
                self.sync_inline_selection();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &ComposerPaste, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            cx.propagate();
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if self.in_work_item_form() {
            if !self.work_item_create_in_flight
                && let Some(text) = item.text()
            {
                self.active_composer_mut()
                    .replace_text_in_range(None, &text.replace('\n', " "));
                cx.notify();
            }
            return;
        }
        if self.search_open && self.search_focused {
            if let Some(text) = item.text() {
                self.search_composer
                    .replace_text_in_range(None, &text.replace('\n', " "));
                self.sync_search_list();
                cx.notify();
            }
            return;
        }
        if self.draft_scope_locked
            || self.is_session_archived()
            || self.question_dock_blocks_free_text()
        {
            return;
        }
        let images = clipboard_item_images(&item);
        if !images.is_empty() {
            if self.composer.is_composing() || self.inline_composer.is_ime_batch_active() {
                self.error_message =
                    Some(crate::composer_ux::IME_DROP_REJECTED_NOTICE_KO.to_string());
                cx.notify();
                return;
            }
            let prev_len = self.pending_attachments.len();
            let (added, mut errors) =
                add_composer_clipboard_images(&mut self.pending_attachments, &images);
            if added > 0 {
                let added_slice = self.pending_attachments[prev_len..].to_vec();
                let cursor = self.composer.cursor_utf8();
                let (inserted, overflowed) = append_inline_attachments_within_byte_limit(
                    &mut self.inline_composer,
                    added_slice.clone(),
                    cursor,
                    self.composer.max_bytes(),
                );
                if overflowed {
                    self.pending_attachments.truncate(prev_len);
                    for att in &added_slice {
                        self.release_or_defer_temp_attachment(&att.path);
                    }
                    errors.push("입력 길이 한도를 넘어 이미지를 붙이지 못했어요.".to_string());
                } else if !inserted.is_empty() {
                    let new_cursor = self.inline_composer.selection().1;
                    self.apply_inline_to_composer(Some(new_cursor));
                } else {
                    self.pending_attachments = self.inline_composer.attachment_items();
                    for att in &added_slice {
                        self.release_or_defer_temp_attachment(&att.path);
                    }
                }
                self.prune_deferred_temp_attachments();
            }
            if !errors.is_empty() {
                self.error_message = Some(errors.join(" · "));
            } else if added > 0 {
                self.error_message = None;
            }
            cx.notify();
            return;
        }
        if let Some(text) = item.text() {
            let was_composing = self.composer.is_composing();
            let prev_marked = self.composer.marked_range();
            let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
            let (old_range, replaced) = self.composer.replace_text_in_range_tracked(None, &text);
            if was_composing || self.inline_composer.is_ime_batch_active() {
                let replacing_marked = prev_marked.as_ref() == Some(&old_range);
                self.apply_inline_ime_edit_range(old_range, &replaced, pre_sel, replacing_marked);
            } else {
                self.apply_inline_edit_range(old_range, &replaced, pre_sel);
            }
            if self.question_dock.active_payload.is_some() {
                let lock = self.question_dock_edit_lock();
                self.question_dock
                    .sync_free_text(self.composer.text(), lock);
            }
            self.reset_mention_nav();
            self.reset_slash_nav();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.work_item_menu = None;
        self.model_picker.close();
        self.search_focused = false;
        self.work_item_active_field = None;
        self.text_selection.borrow_mut().clear();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for ThreadPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Drop for ThreadPane {
    fn drop(&mut self) {
        let deferred = std::mem::take(&mut self.deferred_temp_attachments);
        for path in deferred {
            let in_active_send = self.pending_attachments.iter().any(|a| a.path == path)
                || self.working_last_attachments.iter().any(|a| a.path == path)
                || self
                    .outbox
                    .entries
                    .values()
                    .any(|e| e.intent.content.files.iter().any(|a| a.path == path));
            if !in_active_send {
                cleanup_clipboard_temp_attachment(&path);
            }
        }
    }
}

fn should_clear_inline_on_first_origin(
    composer: &ComposerBuffer,
    pending_attachments: &[ComposerAttachment],
) -> bool {
    composer.text().is_empty() && pending_attachments.is_empty() && !composer.is_composing()
}

impl EntityInputHandler for ThreadPane {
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
        let was_composing = self.composer.is_composing();
        self.active_composer_mut().unmark_text();
        if !self.in_secondary_input() {
            let post_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
            if was_composing || self.inline_composer.is_ime_batch_active() {
                self.inline_composer.finish_composition(post_sel);
            } else {
                self.inline_composer.set_selection(post_sel.0, post_sel.1);
            }
            let current_text = self.composer.text().to_string();
            self.sync_composer_text_and_selection_from_inline(&current_text);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        }
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.in_work_item_form() {
            if self.can_mutate_work_items() && !self.work_item_create_in_flight {
                self.active_composer_mut()
                    .replace_text_in_range(range_utf16, &text.replace('\n', " "));
            }
        } else if self.search_open && self.search_focused {
            self.search_composer
                .replace_text_in_range(range_utf16, &text.replace('\n', " "));
            self.sync_search_list();
        } else if !self.draft_scope_locked && !self.question_dock_blocks_free_text() {
            let was_composing = self.composer.is_composing();
            let prev_marked = self.composer.marked_range();
            let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
            let (old_range, replaced) = self
                .composer
                .replace_text_in_range_tracked(range_utf16, text);
            if was_composing
                || self.composer.is_composing()
                || self.inline_composer.is_ime_batch_active()
            {
                let replacing_marked = prev_marked.as_ref() == Some(&old_range);
                self.apply_inline_ime_edit_range(old_range, &replaced, pre_sel, replacing_marked);
            } else {
                self.apply_inline_edit_range(old_range, &replaced, pre_sel);
            }
            if self.question_dock.active_payload.is_some() {
                let lock = self.question_dock_edit_lock();
                self.question_dock
                    .sync_free_text(self.composer.text(), lock);
            }
            self.reset_mention_nav();
            self.reset_slash_nav();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        }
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
        if self.in_work_item_form() {
            if self.can_mutate_work_items() && !self.work_item_create_in_flight {
                self.active_composer_mut().replace_and_mark_text_in_range(
                    range_utf16,
                    &new_text.replace('\n', " "),
                    new_selected_range,
                );
            }
        } else if self.search_open && self.search_focused {
            self.search_composer.replace_and_mark_text_in_range(
                range_utf16,
                &new_text.replace('\n', " "),
                new_selected_range,
            );
            self.sync_search_list();
        } else if !self.draft_scope_locked && !self.question_dock_blocks_free_text() {
            let prev_marked = self.composer.marked_range();
            let pre_sel = (self.composer.anchor_utf8(), self.composer.cursor_utf8());
            let (old_range, replaced) = self.composer.replace_and_mark_text_in_range_tracked(
                range_utf16,
                new_text,
                new_selected_range,
            );
            let replacing_marked = prev_marked.as_ref() == Some(&old_range);
            self.apply_inline_ime_edit_range(old_range, &replaced, pre_sel, replacing_marked);
            if self.question_dock.active_payload.is_some() {
                let lock = self.question_dock_edit_lock();
                self.question_dock
                    .sync_free_text(self.composer.text(), lock);
            }
            self.reset_mention_nav();
            self.reset_slash_nav();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let base = self.composer_bounds.unwrap_or(element_bounds);
        let pos = self.composer_caret_pos.unwrap_or_else(|| {
            gpui::point(
                base.left() + px(THREAD_COMPOSER_PAD_X_PX),
                base.top() + px(THREAD_COMPOSER_PAD_Y_PX),
            )
        });
        Some(Bounds::new(
            pos,
            size(px(space::S3U), px(THREAD_COMPOSER_LINE_HEIGHT_PX)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.in_secondary_input() {
            return None;
        }
        let utf8 = self.composer_hit_test_utf8(point);
        Some(self.composer.utf8_to_utf16_offset(utf8))
    }
}

struct ThreadComposerPrepaint {
    lines: Rc<Vec<WrappedLine>>,
    hitbox: Hitbox,
    wrap_width: Pixels,
    caret_pos: Point<Pixels>,
    scroll_y: Pixels,
}

struct ComposerInputHook {
    pane: Entity<ThreadPane>,
    palette: &'static ThemePalette,
    text: String,
    placeholder: SharedString,
    selected: Range<usize>,
    cursor_utf8: usize,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
    scroll_y: Pixels,
}

impl IntoElement for ComposerInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for ComposerInputHook {
    type RequestLayoutState = ();
    type PrepaintState = ThreadComposerPrepaint;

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
            false,
        );
        let line_height = px(THREAD_COMPOSER_LINE_HEIGHT_PX);
        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, _cx| {
                let width = known_dimensions
                    .width
                    .or(match available_space.width {
                        gpui::AvailableSpace::Definite(w) => Some(w),
                        _ => None,
                    })
                    .unwrap_or(px(THREAD_READING_MAX_WIDTH_PX - space::legacy::PX64));
                let wrap_width = (width - px(space::both_sides(THREAD_COMPOSER_PAD_X_PX)))
                    .max(px(dim::legacy::D80));
                let shaped_height = if is_placeholder {
                    line_height
                } else {
                    match window.text_system().shape_text(
                        display.clone(),
                        px(THREAD_COMPOSER_FONT_SIZE_PX),
                        &runs,
                        Some(wrap_width),
                        None,
                    ) {
                        Ok(lines) => lines
                            .iter()
                            .fold(px(0.0), |acc, line| acc + line.size(line_height).height)
                            .max(line_height),
                        Err(_) => {
                            let rows = estimate_wrapped_rows(
                                &text_for_fallback,
                                f32::from(wrap_width),
                                THREAD_COMPOSER_FONT_SIZE_PX,
                                1,
                                8,
                            );
                            line_height * (rows as f32)
                        }
                    }
                };
                let max_h = crate::composer::composer_max_height_px(
                    f32::from(window.viewport_size().height),
                    THREAD_COMPOSER_MIN_HEIGHT_PX,
                    200.0,
                );
                let height = (shaped_height + px(space::both_sides(THREAD_COMPOSER_PAD_Y_PX)))
                    .max(px(THREAD_COMPOSER_MIN_HEIGHT_PX))
                    .min(px(max_h));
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
        let wrap_width = (bounds.size.width - px(space::both_sides(THREAD_COMPOSER_PAD_X_PX)))
            .max(px(dim::legacy::D80));
        let line_height = px(THREAD_COMPOSER_LINE_HEIGHT_PX);
        let runs = build_composer_text_runs(
            display.len(),
            is_placeholder,
            self.marked.as_ref(),
            self.palette,
            false,
        );
        let lines: Vec<WrappedLine> = window
            .text_system()
            .shape_text(
                display,
                px(THREAD_COMPOSER_FONT_SIZE_PX),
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
        let viewport_top = bounds.top() + px(THREAD_COMPOSER_PAD_Y_PX);
        let viewport_bottom = bounds.bottom() - px(THREAD_COMPOSER_PAD_Y_PX);
        let viewport_height = (viewport_bottom - viewport_top).max(line_height);
        let origin = gpui::point(bounds.left() + px(THREAD_COMPOSER_PAD_X_PX), viewport_top);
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

        self.pane.update(cx, |pane, cx| {
            let old = dictation::thread_layout(pane.composer_bounds);
            let next = dictation::thread_layout(Some(bounds));
            if old.full != next.full || old.inline_tools != next.inline_tools {
                pane.close_composer_tools();
            }
            if old != next
                || dictation::narrow_toolbar(pane.composer_bounds)
                    != dictation::narrow_toolbar(Some(bounds))
                || (pane.context_panel_expanded && pane.composer_bounds != Some(bounds))
            {
                cx.notify();
            }
            pane.composer_bounds = Some(bounds);
            pane.composer_caret_pos = Some(caret_pos);
            pane.composer_lines = Rc::clone(&shared_lines);
            pane.composer_scroll_y = scroll_y;
            pane.composer_content_height = content_height;
            pane.composer_viewport_height = viewport_height;
        });

        ThreadComposerPrepaint {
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
        let focus_handle = self.pane.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.pane.clone()),
            cx,
        );
        window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);

        let pane_down = self.pane.clone();
        let hitbox_down = prepaint.hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !hitbox_down.is_hovered(window)
            {
                return;
            }
            pane_down.update(cx, |pane, cx| {
                pane.context_menu = None;
                pane.work_item_menu = None;
                pane.model_picker.close();
                pane.search_focused = false;
                pane.work_item_active_field = None;
                pane.text_selection.borrow_mut().clear();
                let offset = pane.composer_hit_test_utf8_with_chips(event.position);
                pane.composer_drag.begin_click(
                    &mut pane.composer,
                    offset,
                    event.click_count,
                    event.modifiers.shift,
                );
                pane.inline_composer
                    .set_selection(pane.composer.anchor_utf8(), pane.composer.cursor_utf8());
                CursorBlink::touch(pane, |v| &mut v.cursor_blink, cx);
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
                let offset = pane.composer_hit_test_utf8_with_chips(event.position);
                if pane.composer_drag.update_drag(&mut pane.composer, offset) {
                    pane.inline_composer
                        .set_selection(pane.composer.anchor_utf8(), pane.composer.cursor_utf8());
                    cx.notify();
                }
            });
        });

        let pane_up = self.pane.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            let has_drag_state = pane_up.read(cx).composer_drag.active
                || pane_up.read(cx).inline_composer.drag_indicator().is_some();
            if !has_drag_state {
                return;
            }
            pane_up.update(cx, |pane, cx| {
                let mut changed = pane.composer_drag.end_drag();
                if pane.inline_composer.drag_indicator().is_some() {
                    pane.inline_composer.clear_drag_hover();
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            });
        });

        let line_height = px(THREAD_COMPOSER_LINE_HEIGHT_PX);
        let content_bounds = Bounds::new(
            gpui::point(bounds.left(), bounds.top() + px(space::S0_5U)),
            size(
                bounds.size.width,
                (bounds.size.height - px(space::S1U)).max(px(0.0)),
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
                let origin_x = bounds.left() + px(THREAD_COMPOSER_PAD_X_PX);
                let start_y = bounds.top() + px(THREAD_COMPOSER_PAD_Y_PX) - prepaint.scroll_y;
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
                let pane_ref = self.pane.read(cx);
                let chip_spans = pane_ref.inline_composer.chip_spans();
                let drop_indicator = pane_ref.inline_composer.drag_indicator();
                let drag_active = cx.has_active_drag();
                crate::composer_ux::paint_inline_chips_and_drop_indicator(
                    &self.text,
                    &prepaint.lines,
                    &chip_spans,
                    drop_indicator,
                    drag_active,
                    origin_x,
                    start_y,
                    line_height,
                    self.palette,
                    window,
                );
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
                if self.caret_visible && self.selected.is_empty() {
                    let caret_width = px(space::S0_5U);
                    let caret_x = prepaint
                        .caret_pos
                        .x
                        .min((bounds.right() - caret_width).max(bounds.left()));
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(caret_x, prepaint.caret_pos.y + caret_width),
                            size(caret_width, line_height - px(space::S1U)),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            },
        );
    }
}

fn split_table_row_cells(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if trimmed.is_empty() || !trimmed.contains('|') {
        return None;
    }
    let has_leading = trimmed.starts_with('|');
    let body = if has_leading { &trimmed[1..] } else { trimmed };

    let mut cells: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut chars = body.chars().peekable();
    let mut code_fence_len = 0usize;
    let mut ended_with_pipe = false;

    while let Some(ch) = chars.next() {
        ended_with_pipe = false;
        if ch == '`' {
            let mut ticks = 1usize;
            while chars.peek() == Some(&'`') {
                chars.next();
                ticks += 1;
            }
            for _ in 0..ticks {
                current.push('`');
            }
            if code_fence_len == 0 {
                code_fence_len = ticks;
            } else if code_fence_len == ticks {
                code_fence_len = 0;
            }
            continue;
        }
        if code_fence_len == 0 && ch == '\\' {
            if chars.peek() == Some(&'|') {
                chars.next();
                current.push('|');
            } else {
                current.push('\\');
            }
            continue;
        }
        if code_fence_len == 0 && ch == '|' {
            cells.push(current.trim().to_string());
            current.clear();
            ended_with_pipe = true;
            continue;
        }
        current.push(ch);
    }

    let trailing = current.trim().to_string();
    let has_trailing = ended_with_pipe && trailing.is_empty();
    if !has_trailing {
        cells.push(trailing);
    }

    if cells.len() >= 2 {
        return Some(cells);
    }
    if cells.len() == 1 && has_leading && has_trailing && !cells[0].is_empty() {
        return Some(cells);
    }
    None
}

fn is_gfm_table_separator(line: &str, expected_cols: usize) -> bool {
    let Some(cells) = split_table_row_cells(line) else {
        return false;
    };
    if cells.len() != expected_cols {
        return false;
    }
    cells.iter().all(|cell| {
        let trimmed = cell.trim();
        let inner = trimmed.strip_prefix(':').unwrap_or(trimmed);
        let inner = inner.strip_suffix(':').unwrap_or(inner);
        !inner.is_empty() && inner.bytes().all(|b| b == b'-')
    })
}

fn parse_markdown_table_at(
    lines: &[&str],
    start: usize,
) -> Option<(Vec<String>, Vec<Vec<String>>, usize)> {
    if start + 1 >= lines.len() {
        return None;
    }
    let headers = split_table_row_cells(lines[start])?;
    if !is_gfm_table_separator(lines[start + 1], headers.len()) {
        return None;
    }
    let col_count = headers.len();
    let mut rows = Vec::new();
    let mut idx = start + 2;
    while idx < lines.len() {
        let Some(mut cells) = split_table_row_cells(lines[idx]) else {
            break;
        };
        if cells.len() < col_count {
            cells.resize(col_count, String::new());
        } else if cells.len() > col_count {
            cells.truncate(col_count);
        }
        rows.push(cells);
        idx += 1;
    }
    Some((headers, rows, idx))
}

fn parse_heading_line(trimmed: &str) -> Option<(u8, String)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = trimmed[hashes..].strip_prefix(' ')?.trim();
    if rest.is_empty() {
        return None;
    }
    Some((hashes as u8, rest.to_string()))
}

fn parse_blockquote_line(trimmed: &str) -> Option<&str> {
    if let Some(rest) = trimmed.strip_prefix("> ") {
        Some(rest)
    } else if trimmed == ">" {
        Some("")
    } else {
        trimmed.strip_prefix('>')
    }
}

fn parse_list_item_line(trimmed: &str) -> Option<(bool, String)> {
    if let Some(item) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        let clean = item.trim();
        if !clean.is_empty() {
            return Some((false, clean.to_string()));
        }
        return None;
    }
    let digit_len = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=4).contains(&digit_len)
        && let Some(item) = trimmed[digit_len..].strip_prefix(". ")
    {
        let clean = item.trim();
        if !clean.is_empty() {
            return Some((true, clean.to_string()));
        }
    }
    None
}

pub(crate) fn choice_submit_label(
    options: &[desk_protocol::GenUiOption],
    option_id: &str,
) -> String {
    options
        .iter()
        .find(|opt| opt.id == option_id)
        .map(|opt| opt.title.trim().to_string())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| option_id.to_string())
}

const A2UI_MAX_SENTINEL_BLOCKS: usize = 8;
const A2UI_EXPRESS_OPEN: &str = "<a2ui>";
const A2UI_EXPRESS_CLOSE: &str = "</a2ui>";
const A2UI_DIRECT_JSON_OPEN: &str = "<a2ui-json>";
const A2UI_DIRECT_JSON_CLOSE: &str = "</a2ui-json>";

fn find_next_a2ui_sentinel_open(slice: &str) -> Option<(usize, &'static str, &'static str)> {
    let next_express = slice.find(A2UI_EXPRESS_OPEN);
    let next_direct = slice.find(A2UI_DIRECT_JSON_OPEN);
    match (next_express, next_direct) {
        (Some(a), Some(b)) => {
            if a <= b {
                Some((a, A2UI_EXPRESS_OPEN, A2UI_EXPRESS_CLOSE))
            } else {
                Some((b, A2UI_DIRECT_JSON_OPEN, A2UI_DIRECT_JSON_CLOSE))
            }
        }
        (Some(a), None) => Some((a, A2UI_EXPRESS_OPEN, A2UI_EXPRESS_CLOSE)),
        (None, Some(b)) => Some((b, A2UI_DIRECT_JSON_OPEN, A2UI_DIRECT_JSON_CLOSE)),
        (None, None) => None,
    }
}

fn collect_markdown_fence_byte_ranges(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut open: Option<(char, usize, usize)> = None;
    let mut line_start = 0usize;

    while line_start < bytes.len() {
        let rel_nl = bytes[line_start..].iter().position(|&b| b == b'\n');
        let (line_end_no_nl, line_end_with_nl) = match rel_nl {
            Some(off) => (line_start + off, line_start + off + 1),
            None => (bytes.len(), bytes.len()),
        };
        let raw_line = &text[line_start..line_end_no_nl];
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim_start();
        match open {
            None => {
                if let Some((fc, flen, _)) = parse_fence_open(trimmed) {
                    open = Some((fc, flen, line_start));
                }
            }
            Some((fc, flen, start)) => {
                if is_fence_close(trimmed, fc, flen) {
                    ranges.push((start, line_end_with_nl));
                    open = None;
                }
            }
        }
        line_start = line_end_with_nl;
    }
    if let Some((_, _, start)) = open {
        ranges.push((start, bytes.len()));
    }
    ranges
}

fn enclosing_fence_end(pos: usize, fence_ranges: &[(usize, usize)]) -> Option<usize> {
    fence_ranges
        .iter()
        .find(|&&(start, end)| pos >= start && pos < end)
        .map(|&(_, end)| end)
}

fn span_overlaps_fence(start: usize, end: usize, fence_ranges: &[(usize, usize)]) -> bool {
    fence_ranges
        .iter()
        .any(|&(f_start, f_end)| start < f_end && f_start < end)
}

fn scan_completed_a2ui_sentinel_spans(text: &str) -> Option<Vec<(usize, usize)>> {
    if !text.contains(A2UI_EXPRESS_OPEN) && !text.contains(A2UI_DIRECT_JSON_OPEN) {
        return Some(Vec::new());
    }
    let fence_ranges = collect_markdown_fence_byte_ranges(text);
    let mut spans = Vec::new();
    let mut cursor = 0usize;

    while cursor < text.len() {
        let Some((rel_pos, open_tag, close_tag)) = find_next_a2ui_sentinel_open(&text[cursor..])
        else {
            break;
        };
        let tag_start = cursor + rel_pos;
        if let Some(fence_end) = enclosing_fence_end(tag_start, &fence_ranges) {
            cursor = fence_end;
            continue;
        }
        let body_start = tag_start + open_tag.len();
        let rel_end = text[body_start..].find(close_tag)?;
        let tag_end = body_start + rel_end + close_tag.len();
        if span_overlaps_fence(tag_start, tag_end, &fence_ranges) {
            return None;
        }
        if spans.len() >= A2UI_MAX_SENTINEL_BLOCKS {
            return None;
        }
        spans.push((tag_start, tag_end));
        cursor = tag_end;
    }

    Some(spans)
}

fn trim_sentinel_boundary_slice(
    slice: &str,
    trim_leading_nl: bool,
    trim_trailing_nl: bool,
) -> &str {
    let mut s = slice;
    if trim_leading_nl {
        if let Some(rest) = s.strip_prefix("\r\n") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix('\n') {
            s = rest;
        } else {
            s = s.trim_start_matches([' ', '\t']);
        }
    }
    if trim_trailing_nl {
        if let Some(rest) = s.strip_suffix("\r\n") {
            s = rest;
        } else if let Some(rest) = s.strip_suffix('\n') {
            s = rest;
        } else {
            s = s.trim_end_matches([' ', '\t']);
        }
    }
    s
}

fn parse_markdown_blocks_only(text: &str) -> Vec<MessageBlock> {
    let mut lines: Vec<&str> = text.lines().collect();
    if text.ends_with('\n') {
        lines.push("");
    }
    let mut blocks = Vec::new();
    let mut prose_lines: Vec<&str> = Vec::new();
    let mut code_lines: Vec<&str> = Vec::new();
    let mut in_fence: Option<(char, usize)> = None;
    let mut code_lang: Option<String> = None;

    let mut idx = 0usize;
    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim_start();
        match in_fence {
            None => {
                if let Some((fc, flen, rest)) = parse_fence_open(trimmed) {
                    flush_prose(&mut prose_lines, &mut blocks);
                    in_fence = Some((fc, flen));
                    let lang = rest.trim();
                    code_lang = if lang.is_empty() {
                        None
                    } else {
                        Some(lang.to_string())
                    };
                    idx += 1;
                } else if let Some((headers, rows, next_idx)) = parse_markdown_table_at(&lines, idx)
                {
                    flush_prose(&mut prose_lines, &mut blocks);
                    blocks.push(MessageBlock::Table { headers, rows });
                    idx = next_idx;
                } else if let Some((level, heading_text)) = parse_heading_line(trimmed) {
                    flush_prose(&mut prose_lines, &mut blocks);
                    blocks.push(MessageBlock::Heading {
                        level,
                        text: heading_text,
                    });
                    idx += 1;
                } else if parse_blockquote_line(trimmed).is_some() {
                    flush_prose(&mut prose_lines, &mut blocks);
                    let mut quote_lines = Vec::new();
                    while idx < lines.len() {
                        let qt = lines[idx].trim_start();
                        let Some(qline) = parse_blockquote_line(qt) else {
                            break;
                        };
                        quote_lines.push(qline);
                        idx += 1;
                    }
                    blocks.push(MessageBlock::Blockquote(quote_lines.join("\n")));
                } else if let Some((ordered, first_item)) = parse_list_item_line(trimmed) {
                    flush_prose(&mut prose_lines, &mut blocks);
                    let mut items = vec![first_item];
                    idx += 1;
                    while idx < lines.len() {
                        let lt = lines[idx].trim_start();
                        let Some((next_ordered, item_text)) = parse_list_item_line(lt) else {
                            break;
                        };
                        if next_ordered != ordered {
                            break;
                        }
                        items.push(item_text);
                        idx += 1;
                    }
                    blocks.push(MessageBlock::BulletList { ordered, items });
                } else {
                    prose_lines.push(line);
                    idx += 1;
                }
            }
            Some((fc, flen)) => {
                if is_fence_close(trimmed, fc, flen) {
                    blocks.push(MessageBlock::Code {
                        lang: code_lang.take(),
                        content: code_lines.join("\n"),
                        closed: true,
                    });
                    code_lines.clear();
                    in_fence = None;
                } else {
                    code_lines.push(line);
                }
                idx += 1;
            }
        }
    }

    if in_fence.is_some() {
        blocks.push(MessageBlock::Code {
            lang: code_lang.take(),
            content: code_lines.join("\n"),
            closed: false,
        });
    } else {
        flush_prose(&mut prose_lines, &mut blocks);
    }

    blocks
}

pub(crate) fn parse_message_blocks(text: &str) -> Vec<MessageBlock> {
    let Some(spans) = scan_completed_a2ui_sentinel_spans(text) else {
        return parse_markdown_blocks_only(text);
    };
    if spans.is_empty() {
        return parse_markdown_blocks_only(text);
    }

    let mut blocks = Vec::new();
    let mut cursor = 0usize;
    for (idx, &(start, end)) in spans.iter().enumerate() {
        let before = trim_sentinel_boundary_slice(&text[cursor..start], idx > 0, true);
        if !before.trim().is_empty() {
            blocks.extend(parse_markdown_blocks_only(before));
        }
        blocks.push(MessageBlock::A2UiSentinel {
            raw: text[start..end].to_string(),
            closed: true,
        });
        cursor = end;
    }
    let after = trim_sentinel_boundary_slice(&text[cursor..], true, false);
    if !after.trim().is_empty() {
        blocks.extend(parse_markdown_blocks_only(after));
    }
    blocks
}

fn find_unclosed_streaming_sentinel_start(tail: &str) -> Option<usize> {
    if !tail.contains(A2UI_EXPRESS_OPEN) && !tail.contains(A2UI_DIRECT_JSON_OPEN) {
        return None;
    }
    let fence_ranges = collect_markdown_fence_byte_ranges(tail);
    let mut cursor = 0usize;
    while cursor < tail.len() {
        let Some((rel_pos, open_tag, close_tag)) = find_next_a2ui_sentinel_open(&tail[cursor..])
        else {
            break;
        };
        let tag_start = cursor + rel_pos;
        if let Some(fence_end) = enclosing_fence_end(tag_start, &fence_ranges) {
            cursor = fence_end;
            continue;
        }
        let body_start = tag_start + open_tag.len();
        if let Some(rel_end) = tail[body_start..].find(close_tag) {
            let tag_end = body_start + rel_end + close_tag.len();
            if span_overlaps_fence(tag_start, tag_end, &fence_ranges) {
                return None;
            }
            cursor = tag_end;
        } else {
            return Some(tag_start);
        }
    }
    None
}

fn parse_streaming_tail_blocks(tail: &str) -> Vec<MessageBlock> {
    if let Some(unclosed_start) = find_unclosed_streaming_sentinel_start(tail) {
        let prefix = trim_sentinel_boundary_slice(&tail[..unclosed_start], false, true);
        let mut blocks = if prefix.trim().is_empty() {
            Vec::new()
        } else {
            let (stabilized_prefix, had_unclosed_fence) = stabilize_streaming_markdown_tail(prefix);
            let mut prefix_blocks = parse_message_blocks(&stabilized_prefix);
            if had_unclosed_fence
                && let Some(MessageBlock::Code { closed, .. }) = prefix_blocks.last_mut()
            {
                *closed = false;
            }
            prefix_blocks
        };
        blocks.push(MessageBlock::A2UiSentinel {
            raw: tail[unclosed_start..].to_string(),
            closed: false,
        });
        return blocks;
    }
    let (stabilized_tail, had_unclosed_fence) = stabilize_streaming_markdown_tail(tail);
    let mut tail_blocks = parse_message_blocks(&stabilized_tail);
    if had_unclosed_fence && let Some(MessageBlock::Code { closed, .. }) = tail_blocks.last_mut() {
        *closed = false;
    }
    tail_blocks
}

pub(crate) fn split_streaming_markdown_head_tail(text: &str) -> (&str, &str) {
    let bytes = text.as_bytes();
    let mut in_fence: Option<(char, usize)> = None;
    let mut in_sentinel: Option<&'static str> = None;
    let mut last_stable_byte = 0usize;
    let mut line_start = 0usize;

    while line_start < bytes.len() {
        let rel_nl = bytes[line_start..].iter().position(|&b| b == b'\n');
        let (line_end_no_nl, line_end_with_nl, ends_with_nl) = match rel_nl {
            Some(off) => (line_start + off, line_start + off + 1, true),
            None => (bytes.len(), bytes.len(), false),
        };
        let raw_line = &text[line_start..line_end_no_nl];
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim_start();

        if let Some(close_tag) = in_sentinel {
            if let Some(rel_end) = line.find(close_tag) {
                let remainder = &line[rel_end + close_tag.len()..];
                in_sentinel = None;
                let mut rest = remainder;
                while let Some((pos, open_tag, next_close)) = find_next_a2ui_sentinel_open(rest) {
                    let body_start = pos + open_tag.len();
                    if let Some(next_end) = rest[body_start..].find(next_close) {
                        rest = &rest[body_start + next_end + next_close.len()..];
                    } else {
                        in_sentinel = Some(next_close);
                        break;
                    }
                }
                if in_sentinel.is_none() && ends_with_nl {
                    last_stable_byte = line_end_with_nl;
                }
            }
            line_start = line_end_with_nl;
            continue;
        }

        match in_fence {
            None => {
                if let Some((fc, flen, _)) = parse_fence_open(trimmed) {
                    if line_start > last_stable_byte {
                        last_stable_byte = line_start;
                    }
                    in_fence = Some((fc, flen));
                } else if line.contains("<a2ui") && find_next_a2ui_sentinel_open(line).is_some() {
                    if line_start > last_stable_byte {
                        last_stable_byte = line_start;
                    }
                    let mut rest = line;
                    while let Some((pos, open_tag, next_close)) = find_next_a2ui_sentinel_open(rest)
                    {
                        let body_start = pos + open_tag.len();
                        if let Some(next_end) = rest[body_start..].find(next_close) {
                            rest = &rest[body_start + next_end + next_close.len()..];
                        } else {
                            in_sentinel = Some(next_close);
                            break;
                        }
                    }
                } else if line.is_empty() && ends_with_nl {
                    last_stable_byte = line_end_with_nl;
                }
            }
            Some((fc, flen)) => {
                if is_fence_close(trimmed, fc, flen) && ends_with_nl {
                    last_stable_byte = line_end_with_nl;
                    in_fence = None;
                }
            }
        }

        line_start = line_end_with_nl;
    }

    (&text[..last_stable_byte], &text[last_stable_byte..])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamingEmphKind {
    Bold,
    Italic,
}

pub(crate) fn stabilize_streaming_markdown_tail(tail: &str) -> (String, bool) {
    let bytes = tail.as_bytes();
    let mut in_fence: Option<(char, usize)> = None;
    let mut last_closed_fence_end = 0usize;
    let mut line_start = 0usize;

    while line_start < bytes.len() {
        let rel_nl = bytes[line_start..].iter().position(|&b| b == b'\n');
        let (line_end_no_nl, line_end_with_nl) = match rel_nl {
            Some(off) => (line_start + off, line_start + off + 1),
            None => (bytes.len(), bytes.len()),
        };
        let raw_line = &tail[line_start..line_end_no_nl];
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim_start();

        match in_fence {
            None => {
                if let Some((fc, flen, _)) = parse_fence_open(trimmed) {
                    in_fence = Some((fc, flen));
                }
            }
            Some((fc, flen)) => {
                if is_fence_close(trimmed, fc, flen) {
                    in_fence = None;
                    last_closed_fence_end = line_end_with_nl;
                }
            }
        }

        line_start = line_end_with_nl;
    }

    if let Some((fc, flen)) = in_fence {
        let mut out = String::with_capacity(tail.len() + flen + 1);
        out.push_str(tail);
        if !tail.ends_with('\n') {
            out.push('\n');
        }
        for _ in 0..flen {
            out.push(fc);
        }
        return (out, true);
    }

    let prose = &tail[last_closed_fence_end..];
    let mut in_code: Option<(usize, bool)> = None;
    let mut emph_stack: Vec<(StreamingEmphKind, bool)> = Vec::new();
    let mut idx = 0usize;
    let pbytes = prose.as_bytes();
    let mut prev_ws = true;

    while idx < pbytes.len() {
        if let Some((tick_len, has_content)) = in_code {
            if pbytes[idx] == b'`' {
                let run_len = pbytes[idx..].iter().take_while(|&&b| b == b'`').count();
                if run_len == tick_len && has_content {
                    in_code = None;
                    idx += run_len;
                    prev_ws = false;
                    continue;
                }
                in_code = Some((tick_len, true));
                idx += run_len;
                prev_ws = false;
                continue;
            }
            in_code = Some((tick_len, true));
            let ch_len = prose[idx..].chars().next().map(char::len_utf8).unwrap_or(1);
            prev_ws = prose[idx..idx + ch_len].chars().all(char::is_whitespace);
            idx += ch_len;
            continue;
        }

        if pbytes[idx] == b'`' {
            let run_len = pbytes[idx..].iter().take_while(|&&b| b == b'`').count();
            in_code = Some((run_len, false));
            for (_, has_content) in &mut emph_stack {
                *has_content = true;
            }
            idx += run_len;
            prev_ws = false;
            continue;
        }

        if prose[idx..].starts_with("**") {
            if let Some(pos) = emph_stack
                .iter()
                .rposition(|(kind, _)| *kind == StreamingEmphKind::Bold)
            {
                if emph_stack[pos].1 {
                    emph_stack.truncate(pos);
                }
            } else {
                emph_stack.push((StreamingEmphKind::Bold, false));
            }
            idx += 2;
            prev_ws = false;
            continue;
        }

        if pbytes[idx] == b'*' {
            if let Some(pos) = emph_stack
                .iter()
                .rposition(|(kind, _)| *kind == StreamingEmphKind::Italic)
            {
                if emph_stack[pos].1 && !prev_ws {
                    emph_stack.truncate(pos);
                }
            } else {
                let next_non_ws = prose[idx + 1..]
                    .chars()
                    .next()
                    .is_some_and(|ch| !ch.is_whitespace());
                if next_non_ws {
                    emph_stack.push((StreamingEmphKind::Italic, false));
                }
            }
            idx += 1;
            prev_ws = false;
            continue;
        }

        let ch = prose[idx..].chars().next().unwrap_or(' ');
        let ch_len = ch.len_utf8();
        for (_, has_content) in &mut emph_stack {
            *has_content = true;
        }
        prev_ws = ch.is_whitespace();
        idx += ch_len;
    }

    let mut out = String::with_capacity(tail.len() + 8);
    out.push_str(tail);
    if let Some((tick_len, true)) = in_code {
        for _ in 0..tick_len {
            out.push('`');
        }
    }
    while let Some((kind, has_content)) = emph_stack.pop() {
        if has_content {
            match kind {
                StreamingEmphKind::Bold => out.push_str("**"),
                StreamingEmphKind::Italic => out.push('*'),
            }
        }
    }
    (out, false)
}

mod streaming_md_cache_mod {
    use super::{
        Arc, DefaultHasher, Hash, HashMap, Hasher, MessageBlock, VecDeque, parse_message_blocks,
        parse_streaming_tail_blocks, split_streaming_markdown_head_tail,
    };

    #[derive(Debug, Clone)]
    struct CachedStreamingHead {
        head: String,
        blocks: Vec<MessageBlock>,
    }

    #[derive(Debug, Clone)]
    struct CachedParsedBlocks {
        body_len: usize,
        blocks: Arc<Vec<MessageBlock>>,
    }

    pub(crate) const STREAMING_MD_CACHE_CAP: usize = 64;
    const PARSED_MD_CACHE_CAP: usize = 128;

    fn hash_markdown_body(text: &str) -> u64 {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        hasher.finish()
    }

    #[derive(Debug, Clone, Default)]
    pub(crate) struct StreamingMarkdownCache {
        entries: HashMap<String, CachedStreamingHead>,
        lru_order: VecDeque<String>,
        parsed_entries: HashMap<(String, u64), CachedParsedBlocks>,
        parsed_lru: VecDeque<(String, u64)>,
        pub(crate) head_reparse_count: usize,
        pub(crate) head_cache_hits: usize,
    }

    impl StreamingMarkdownCache {
        pub(crate) fn parse_streaming_blocks(
            &mut self,
            msg_key: &str,
            text: &str,
        ) -> Vec<MessageBlock> {
            let (head, tail) = split_streaming_markdown_head_tail(text);
            let mut blocks = if head.is_empty() {
                Vec::new()
            } else if let Some(entry) = self.entries.get(msg_key)
                && entry.head == head
            {
                self.head_cache_hits += 1;
                self.lru_order.retain(|k| k != msg_key);
                self.lru_order.push_back(msg_key.to_string());
                entry.blocks.clone()
            } else {
                let parsed = parse_message_blocks(head);
                self.head_reparse_count += 1;
                if self.entries.contains_key(msg_key) {
                    self.lru_order.retain(|k| k != msg_key);
                } else if self.entries.len() >= STREAMING_MD_CACHE_CAP {
                    while self.entries.len() >= STREAMING_MD_CACHE_CAP {
                        if let Some(oldest) = self.lru_order.pop_front() {
                            self.entries.remove(&oldest);
                        } else {
                            self.entries.clear();
                            self.lru_order.clear();
                            break;
                        }
                    }
                }
                self.lru_order.push_back(msg_key.to_string());
                self.entries.insert(
                    msg_key.to_string(),
                    CachedStreamingHead {
                        head: head.to_string(),
                        blocks: parsed.clone(),
                    },
                );
                parsed
            };

            if !tail.is_empty() {
                blocks.extend(parse_streaming_tail_blocks(tail));
            }
            blocks
        }

        pub(crate) fn parse_cached_blocks(
            &mut self,
            msg_key: &str,
            text: &str,
        ) -> Arc<Vec<MessageBlock>> {
            let body_hash = hash_markdown_body(text);
            let key = (msg_key.to_string(), body_hash);
            if let Some(entry) = self.parsed_entries.get(&key)
                && entry.body_len == text.len()
            {
                self.parsed_lru.retain(|k| k != &key);
                self.parsed_lru.push_back(key);
                return Arc::clone(&entry.blocks);
            }
            let parsed = Arc::new(parse_message_blocks(text));
            if self.parsed_entries.contains_key(&key) {
                self.parsed_lru.retain(|k| k != &key);
            } else if self.parsed_entries.len() >= PARSED_MD_CACHE_CAP {
                while self.parsed_entries.len() >= PARSED_MD_CACHE_CAP {
                    if let Some(oldest) = self.parsed_lru.pop_front() {
                        self.parsed_entries.remove(&oldest);
                    } else {
                        self.parsed_entries.clear();
                        self.parsed_lru.clear();
                        break;
                    }
                }
            }
            self.parsed_lru.push_back(key.clone());
            self.parsed_entries.insert(
                key,
                CachedParsedBlocks {
                    body_len: text.len(),
                    blocks: Arc::clone(&parsed),
                },
            );
            parsed
        }

        pub(crate) fn clear_streaming(&mut self) {
            self.entries.clear();
            self.lru_order.clear();
        }

        pub(crate) fn clear(&mut self) {
            self.clear_streaming();
            self.parsed_entries.clear();
            self.parsed_lru.clear();
        }

        #[cfg(any(test, feature = "test-support"))]
        pub(crate) fn streaming_entry_count(&self) -> usize {
            self.entries.len()
        }

        #[cfg(test)]
        pub(crate) fn streaming_lru_len(&self) -> usize {
            self.lru_order.len()
        }
    }
}

pub(crate) use streaming_md_cache_mod::StreamingMarkdownCache;

pub(crate) fn parse_streaming_message_blocks(text: &str) -> Vec<MessageBlock> {
    let mut cache = StreamingMarkdownCache::default();
    cache.parse_streaming_blocks("stateless", text)
}

fn flush_prose(prose_lines: &mut Vec<&str>, blocks: &mut Vec<MessageBlock>) {
    if prose_lines.is_empty() {
        return;
    }
    let joined = prose_lines.join("\n");
    prose_lines.clear();
    let has_trailing_newline = joined.ends_with('\n');
    let parts: Vec<&str> = joined.split("\n\n").collect();
    let total = parts.len();
    for (idx, para) in parts.into_iter().enumerate() {
        if para.is_empty()
            || (para.trim().is_empty() && !(idx + 1 == total && has_trailing_newline))
        {
            continue;
        }
        blocks.push(MessageBlock::Prose(para.to_string()));
    }
}

fn subagent_stop_denial_message_ko(denial: SubagentStopDenial) -> &'static str {
    match denial {
        SubagentStopDenial::ObservationOnly => "이 하위 작업은 관찰만 할 수 있습니다.",
        SubagentStopDenial::WrongSession | SubagentStopDenial::WrongParentThread => {
            "다른 부모의 하위 작업은 멈출 수 없습니다."
        }
        SubagentStopDenial::ChildNotFound => "하위 작업을 찾지 못했습니다.",
        SubagentStopDenial::ChildNotRunning(_) => "이미 끝난 하위 작업입니다.",
        SubagentStopDenial::ReadOnly => "읽기 전용 상태에서는 멈출 수 없습니다.",
        SubagentStopDenial::AuthRevoked => "권한이 철회되어 멈출 수 없습니다.",
        SubagentStopDenial::Offline => "연결이 끊겨 멈출 수 없습니다.",
        SubagentStopDenial::AlreadyStopping => "이미 멈추기를 요청했습니다.",
    }
}

fn centered_reading_row(content: impl IntoElement) -> Div {
    div()
        .w_full()
        .px(px(space::S6U))
        .flex()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                .min_w_0()
                .child(content),
        )
}

impl ComposerToolHost for ThreadPane {
    fn prepare_tool_tray(&mut self, cx: &mut Context<Self>) -> &mut bool {
        self.close_model_picker(cx);
        self.context_panel_expanded = false;
        if self.composer_tools_open {
            crate::composer::clear_context_toggle_bounds(&self.context_toggle_bounds);
        }
        &mut self.composer_tools_open
    }

    fn choose_attachment(&mut self, cx: &mut Context<Self>) {
        self.open_attachment_picker(cx);
    }
}

impl Render for ThreadPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.text_selection.borrow_mut().begin_frame();
        let is_focused = self.focus_handle.is_focused(window);
        let composer_focused = is_focused && !self.search_focused && !self.in_work_item_form();
        if (!composer_focused || !window.is_window_active()) && self.effort_cycle.held {
            self.effort_cycle.on_blur();
        }
        if !cx.has_active_drag() && self.inline_composer.drag_indicator().is_some() {
            self.inline_composer.clear_drag_hover();
        }
        let palette = ThemePalette::for_mode(self.theme_mode);
        let item_count = self.visible_item_count();
        if !self.is_search_filtering() && self.is_following_latest() {
            self.clear_unread_marker();
        }
        let status_spec = badge_for_session_status(&self.session_status);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let can_send = self.can_send();
        let has_draft = self.has_composer_draft();
        let running = can_interrupt_session(&self.session_status);
        let sending = self.sending();
        let turn_active = self.is_turn_active();
        let lookup = resolve_composer_special_route(
            self.composer.text(),
            self.workflow_btw_priority,
            self.on_side_chat.is_some(),
            self.session_id.is_some(),
        )
        .is_some();
        let send_enabled =
            is_composer_send_enabled(lookup, can_send, has_draft, turn_active, running, sending);
        let show_jump = !self.delegate_jump_to_bottom && self.can_scroll_to_bottom();
        let selected_detail = self
            .selected_item_id
            .as_deref()
            .and_then(|sel| self.items.iter().find(|it| it.id == sel).cloned());

        let show_starter_surface = self.suppress_empty_placeholder
            && !self.loading
            && item_count == 0
            && !self.search_open
            && !self.is_search_filtering();
        let mut root = div()
            .id("thread-pane")
            .key_context("ThreadPane")
            .track_focus(&self.focus_handle)
            .tab_group()
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_copy_selection))
            .on_action(cx.listener(Self::on_cut_selection))
            .on_action(cx.listener(Self::on_select_all))
            .on_action(cx.listener(Self::on_find_in_chat))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, _| {
                this.effort_cycle.on_key_up(event.keystroke.key.as_str());
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_attachment_paths(paths.paths(), cx);
            }))
            .flex()
            .flex_col()
            .when(show_starter_surface, |d| d.w_full().flex_shrink_0())
            .when(!show_starter_surface, |d| {
                d.flex_1().min_h_0().size_full().overflow_hidden()
            })
            .bg(rgb(palette.bg));

        if self.show_header {
            let display_title = normalize_session_title(&self.session_title);
            root = root.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S3U))
                    .px(px(space::S6U))
                    .py(px(space::S2_5U))
                    .bg(rgb(palette.s1))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2_5U))
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .when_some(self.layout_probe.clone(), |el, probe| {
                                el.on_children_prepainted(move |children, _, _| {
                                    if let Ok(mut map) = probe.lock() {
                                        if let Some(b) = children.first().copied() {
                                            map.insert("thread-header-title", b);
                                        }
                                        if let Some(b) = children.get(1).copied() {
                                            map.insert("thread-header-badge", b);
                                        }
                                    }
                                })
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(type_scale::BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(display_title),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(status_badge(palette, status_spec)),
                            ),
                    )
                    .when(self.session_id.is_some() && !self.items.is_empty(), |row| {
                        let md_copied = self.copied_item_id.as_deref() == Some("export:md");
                        let json_copied = self.copied_item_id.as_deref() == Some("export:json");
                        let pane_md = cx.entity().clone();
                        let pane_json = cx.entity().clone();
                        row.child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(space::S1U))
                                .child(render_labeled_copy_chip(
                                    "thread-export-md-btn",
                                    "MD 복사",
                                    "✓ MD 복사됨",
                                    md_copied,
                                    palette,
                                    move |_, cx| {
                                        pane_md.update(cx, |this, cx| {
                                            this.trigger_thread_export(
                                                ThreadExportFormat::Markdown,
                                                cx,
                                            );
                                        });
                                    },
                                ))
                                .child(render_labeled_copy_chip(
                                    "thread-export-json-btn",
                                    "JSON 복사",
                                    "✓ JSON 복사됨",
                                    json_copied,
                                    palette,
                                    move |_, cx| {
                                        pane_json.update(cx, |this, cx| {
                                            this.trigger_thread_export(
                                                ThreadExportFormat::Json,
                                                cx,
                                            );
                                        });
                                    },
                                )),
                        )
                    }),
            );
        }

        if self.is_side_chat_session {
            let side_chat_add = if turn_active {
                None
            } else {
                match (
                    self.side_chat_completed_answer.clone(),
                    self.side_chat_parent_id.clone(),
                ) {
                    (Some(text), Some(parent_id)) => {
                        Some((parent_id, text, self.side_chat_parent_blocked_reason))
                    }
                    _ => None,
                }
            };
            let has_add_btn = side_chat_add.is_some();
            let on_add_parent = self.on_add_side_chat_to_parent.clone();
            let add_label = self.display_lang.text("본 대화에 넣기", "Add to main chat");
            let readonly_label = self.display_lang.text("읽기 전용", "Read-only");
            root = root.child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .px(px(space::S6U))
                    .py(px(space::S2U))
                    .bg(rgb(palette.s1))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock() {
                                if let Some(b) = children.first().copied() {
                                    map.insert("thread-side-chat-readonly-badge", b);
                                }
                                if has_add_btn && let Some(b) = children.get(1).copied() {
                                    map.insert("thread-side-chat-add-to-parent", b);
                                }
                            }
                        })
                    })
                    .child(
                        div()
                            .id("thread-side-chat-readonly-badge")
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::PILL))
                            .bg(rgba(palette.hov))
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg2))
                            .child(readonly_label),
                    )
                    .when_some(side_chat_add, |bar, (_, _, blocked)| {
                        let enabled = blocked.is_none() && on_add_parent.is_some();
                        let pane_add = cx.entity().clone();
                        bar.child(
                            div()
                                .id("thread-side-chat-add-to-parent")
                                .flex_shrink_0()
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.action_bg))
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.action_fg))
                                .when(enabled, |d| {
                                    d.cursor_pointer().on_click(move |_, _, cx| {
                                        pane_add.read(cx).trigger_side_chat_add_to_parent();
                                    })
                                })
                                .when(!enabled, |d| d.opacity(crate::theme::opacity::DISABLED))
                                .child(add_label),
                        )
                    }),
            );
            if !turn_active
                && self.side_chat_completed_answer.is_some()
                && let Some(reason) = self.side_chat_parent_blocked_reason
            {
                root = root.child(
                    div()
                        .id("thread-side-chat-blocked-reason")
                        .flex_shrink_0()
                        .w_full()
                        .px(px(space::S6U))
                        .py(px(space::S1_5U))
                        .bg(palette.tint_bg(palette.needs))
                        .border_b_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .when_some(self.layout_probe.clone(), |el, probe| {
                            el.child(
                                div()
                                    .on_children_prepainted(move |children, _, _| {
                                        if let Ok(mut map) = probe.lock()
                                            && let Some(b) = children.first().copied()
                                        {
                                            map.insert("thread-side-chat-blocked-reason", b);
                                        }
                                    })
                                    .child(div().child(reason)),
                            )
                        })
                        .when(self.layout_probe.is_none(), |el| el.child(reason)),
                );
            }
        }

        if self.search_open {
            let query = self.search_composer.text().to_string();
            let has_query = !query.trim().is_empty();
            let visible_total =
                visible_thread_item_count_for(&self.items, self.completion_checks_available);
            let match_label = if has_query {
                format!("{}건 일치", self.search_match_indices.len())
            } else {
                format!("전체 {}건", visible_total)
            };
            root = root.child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .px(px(space::S6U))
                    .py(px(space::S2U))
                    .bg(rgb(palette.s1))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("thread-search-bar")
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
                                    this.work_item_active_field = None;
                                    this.work_item_menu = None;
                                    this.search_focused = true;
                                    this.focus_handle.focus(window);
                                    cx.notify();
                                }),
                            )
                            .child(div().flex_shrink_0().child(icon_svg(
                                IconName::Search,
                                13.0,
                                Hsla::from(rgb(palette.fg3)),
                            )))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(type_scale::UI))
                                    .text_color(if query.is_empty() {
                                        rgb(palette.fg4)
                                    } else {
                                        rgb(palette.fg)
                                    })
                                    .truncate()
                                    .child(if query.is_empty() {
                                        "대화에서 찾기… (Esc 닫기)".to_string()
                                    } else {
                                        query
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .text_color(rgb(palette.fg4))
                                    .whitespace_nowrap()
                                    .child(match_label),
                            )
                            .when(has_query, |d| {
                                d.child(
                                    div()
                                        .id("thread-search-clear")
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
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
                                            this.sync_search_list();
                                            cx.notify();
                                        }))
                                        .child("지우기"),
                                )
                            })
                            .child(
                                div()
                                    .id("thread-search-close")
                                    .flex_shrink_0()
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

        if let Some(err) = &self.error_message {
            root = root.child(
                centered_reading_row(
                    div()
                        .mt(px(space::S2U))
                        .px(px(space::S3_5U))
                        .py(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(danger_bg)
                        .border_1()
                        .border_color(danger_border)
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(danger_fg)
                        .child(err.clone()),
                )
                .flex_shrink_0(),
            );
        }

        if let Some(work_items_bar) = self.render_work_items_checklist_bar(window, palette, cx) {
            root = root.child(work_items_bar);
        }

        let now_ms = thread_now_epoch_ms();
        if !self.is_session_archived()
            && let Some(recovery) = self.recovery.resumable_session.clone()
            && self
                .recovery
                .timer
                .as_ref()
                .is_none_or(|t| !t.is_expired(now_ms))
        {
            let title = recovery
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(recovery.id.as_str());
            let label = match recovery
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(reason) => format!("{title} ({reason})"),
                None => title.to_string(),
            };
            let resume_sid = recovery.id.clone();
            let resume_scope = self.model_picker.scope.clone();
            let pane_resume = cx.entity().clone();
            let pane_dismiss = cx.entity().clone();
            let pane_hover = cx.entity().clone();
            root = root.child(
                centered_reading_row(
                    div()
                        .mt(px(space::S2U))
                        .when_some(self.layout_probe.clone(), |el, probe| {
                            el.on_children_prepainted(move |children, _, _| {
                                if let Some(bounds) = children.first().copied()
                                    && let Ok(mut map) = probe.lock()
                                {
                                    map.insert("thread-restart-recovery", bounds);
                                }
                            })
                        })
                        .child(render_restart_recovery_card(
                            "thread-restart-recovery",
                            &label,
                            self.recovery.resuming,
                            palette,
                            move |cx| {
                                pane_resume.update(cx, |this, cx| {
                                    if this.recovery.resumable_session.as_ref() != Some(&recovery)
                                        || this.model_picker.scope != resume_scope
                                    {
                                        return;
                                    }
                                    if !this.model_picker.can_resume(&resume_scope, &resume_sid) {
                                        this.error_message =
                                            Some(crate::model_picker::RESELECT_MODEL_KO.into());
                                        cx.notify();
                                        return;
                                    }
                                    this.set_resuming_recovery(true, cx);
                                    if let Some(handler) = this.on_resume_recovery.clone() {
                                        handler(resume_sid.clone());
                                    }
                                });
                            },
                            move |cx| {
                                pane_dismiss.update(cx, |this, cx| {
                                    this.dismiss_resumable_session(cx);
                                });
                            },
                            move |hovered, cx| {
                                pane_hover.update(cx, |this, cx| {
                                    if this.recovery.set_hovered(hovered, thread_now_epoch_ms()) {
                                        cx.notify();
                                    }
                                });
                            },
                        )),
                )
                .flex_shrink_0(),
            );
        }

        let body = if self.loading && self.items.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(type_scale::BODY))
                .text_color(rgb(palette.fg3))
                .child("기록 불러오는 중…")
        } else if item_count == 0 {
            if self.is_search_filtering() {
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(space::S1_5U))
                    .px(px(space::S6U))
                    .child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("일치하는 대화가 없습니다"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg4))
                            .child("다른 검색어를 입력하거나 Esc로 검색을 닫아 보세요."),
                    )
            } else {
                let lang = self.display_lang;
                let (empty_title, empty_subtitle) = if self.new_task_draft {
                    new_task_empty_copy(self.new_task_project_name.as_deref())
                } else {
                    (
                        lang.text("무엇을 할까요?", "What should we do?")
                            .to_string(),
                        lang.text(
                            "말로 적으면 돼요. 코딩이 아니어도 괜찮아요.",
                            "Just describe it in plain words. It doesn't have to be coding.",
                        ),
                    )
                };
                let prompts = [
                    lang.text(
                        "저장할 때 앱이 죽는 원인 찾기",
                        "Find why the app crashes when saving",
                    ),
                    lang.text(
                        "이번 주 미납 정리하기",
                        "Organize unpaid invoices this week",
                    ),
                    lang.text(
                        "10분 영상으로 줄이기",
                        "Trim this down to a 10-minute video",
                    ),
                ];
                let mut pills = div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .pt(px(space::S6U));
                for (ix, prompt) in prompts.iter().enumerate() {
                    let prompt_text = (*prompt).to_string();
                    pills = pills.child(
                        div()
                            .id(("thread-empty-prompt", ix))
                            .h(px(component_size::CONTROL_SM))
                            .px(px(space::S2_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg2))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !this.can_send() || this.is_turn_active() {
                                    return;
                                }
                                if this.has_unsent_draft() {
                                    this.merge_composer_prefill(&prompt_text, cx);
                                } else {
                                    this.write_composer_text(&prompt_text, cx);
                                }
                                this.focus_handle.focus(window);
                                cx.notify();
                            }))
                            .child(*prompt),
                    );
                }
                div()
                    .flex_1()
                    .w_full()
                    .pt(px(space::S9U + space::S4U))
                    .px(px(space::S6U))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::H2))
                                    .line_height(px(type_scale::LH_H2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(empty_title),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .line_height(px(type_scale::LH_BODY))
                                    .text_color(rgb(palette.fg3))
                                    .child(empty_subtitle),
                            )
                            .child(pills),
                    )
            }
        } else {
            let pane_entity = cx.entity().clone();
            let (top, bottom) = if self.visible_subagents().is_some()
                && (self.has_tool_approval_surface()
                    || self.secret_requests.read(cx).shows_anything())
            {
                (space::S1U, space::S1U)
            } else {
                (
                    crate::theme::nara_layout::CENTER_TOP_FADE_HEIGHT_PX,
                    spacing::CHAT_TAIL_BREATHING_PX,
                )
            };
            let active_list = self.active_list_state();
            let list_for_fade = active_list.clone();
            let has_top_overflow = thread_list_has_top_overflow(active_list, top, bottom);
            let probe_for_fade = self.layout_probe.clone();
            let pane_for_rail_align = pane_entity.clone();
            let rail_overlay_el = if !self.is_search_filtering()
                && self.context_menu.is_none()
                && !self.items.is_empty()
            {
                self.sync_turn_rail_quiet(cx);
                let raw_viewport = self.list_state.viewport_bounds();
                let usable_viewport = Bounds::new(
                    gpui::point(raw_viewport.origin.x, raw_viewport.origin.y + px(top)),
                    size(
                        raw_viewport.size.width,
                        (raw_viewport.size.height - px(top + bottom)).max(px(0.0)),
                    ),
                );
                crate::ui_components::turn_jump_rail::render_turn_jump_rail(
                    &self.turn_rail,
                    self.theme_mode,
                    usable_viewport,
                    self.measured_rail_column_left.get(),
                    window,
                    cx,
                )
            } else {
                None
            };
            let measured_col_probe = self.measured_rail_column_left.clone();
            let list_for_measure = active_list.clone();
            let reading_column_probe = div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(0.0))
                .px(px(space::S6U))
                .flex()
                .justify_center()
                .on_children_prepainted(move |children, window, _| {
                    if let Some(col) = children.first() {
                        let vp_x = f32::from(list_for_measure.viewport_bounds().origin.x);
                        let col_left = (f32::from(col.origin.x) - vp_x).max(0.0);
                        let prev = measured_col_probe.replace(Some(col_left));
                        if prev
                            .is_none_or(|p| (p - col_left).abs() >= crate::theme::border::HAIRLINE)
                        {
                            window.request_animation_frame();
                        }
                    }
                })
                .child(
                    div()
                        .w_full()
                        .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                        .h(px(0.0)),
                );
            let center_fade_edges = crate::ui_components::nara::ScrollFadeEdges {
                top: has_top_overflow,
                bottom: show_jump,
            };
            let center_fades = crate::ui_components::nara::render_scroll_fade_overlay_with_heights(
                center_fade_edges,
                top,
                crate::theme::nara_layout::CENTER_BOTTOM_FADE_HEIGHT_PX,
                palette.bg,
            );
            render_fill_column_clip()
                .when_some(self.layout_probe.clone(), |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock() {
                            if let Some(viewport) = children.first() {
                                map.insert("thread-list", *viewport);
                            }
                            if let Some(jump) = children.get(1) {
                                map.insert("thread-jump", *jump);
                            } else {
                                map.remove("thread-jump");
                            }
                        }
                    })
                })
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h(px(top + bottom))
                        .w_full()
                        .on_children_prepainted(move |children, window, cx| {
                            let next_top_overflow =
                                thread_list_has_top_overflow(&list_for_fade, top, bottom);
                            if next_top_overflow != has_top_overflow {
                                window.request_animation_frame();
                            }
                            let align_target = pane_for_rail_align
                                .read(cx)
                                .pending_rail_scroll_align
                                .take();
                            if let Some(target_ix) = align_target {
                                let viewport = list_for_fade.viewport_bounds();
                                if let Some(bounds) = list_for_fade.bounds_for_item(target_ix) {
                                    let vh = f32::from(viewport.size.height);
                                    let baseline_y = f32::from(viewport.origin.y)
                                        + vh * crate::theme::turn_rail::ACTIVE_BASELINE_RATIO;
                                    let delta = f32::from(bounds.origin.y) - baseline_y;
                                    if delta.abs() > crate::theme::border::HAIRLINE {
                                        list_for_fade.scroll_by(px(delta));
                                        window.request_animation_frame();
                                    }
                                }
                            }
                            if let Some(probe) = probe_for_fade.as_ref()
                                && let Ok(mut map) = probe.lock()
                            {
                                if has_top_overflow
                                    && let Some(fade) = children.get(1).copied()
                                {
                                    map.insert("thread-top-fade", fade);
                                } else {
                                    map.remove("thread-top-fade");
                                }
                            }
                        })
                        .child(list(
                        self.active_list_state().clone(),
                        move |visible_ix, _window, cx| {
                            let (
                                orig_ix,
                                item_opt,
                                is_selected,
                                is_rail_highlighted,
                                mode,
                                selection,
                                focus_handle,
                                a2ui_session_id,
                                a2ui_scope_key,
                                submitted_a2ui_labels,
                                a2ui_toggle_overrides,
                                a2ui_tx,
                                can_submit_a2ui,
                                can_toggle_a2ui,
                                a2ui_layout_probe,
                                a2ui_click_probe,
                                hidden_express_keys,
                                has_later_user_message,
                                is_latest_assistant,
                                pending_a2ui_block,
                                show_unread,
                                mention_candidates,
                                on_open_image_preview,
                                on_open_loopback_url,
                                workspace_root,
                                streaming_md_cache,
                                layout_probe,
                                display_lang,
                                completion_check_usage,
                                row_extras,
                            ) = {
                                let pane = pane_entity.read(cx);
                                let pair = pane.visible_item_at(visible_ix);
                                let orig_ix = pair.map(|(ix, _)| ix).unwrap_or(visible_ix);
                                let item = pair.map(|(_, it)| it.clone());
                                let selected = item.as_ref().is_some_and(|it| {
                                    pane.selected_item_id.as_deref() == Some(it.id.as_str())
                                });
                                let rail_highlighted = item.as_ref().is_some_and(|it| {
                                    pane.rail_highlight_item_id.as_deref() == Some(it.id.as_str())
                                });
                                let has_later_user_message = item.as_ref().is_some_and(|_| {
                                    pane.items.get(orig_ix + 1..).is_some_and(|rest| {
                                        rest.iter().any(|it| it.role_kind == ThreadRoleKind::User)
                                    })
                                });
                                let is_latest_assistant = item.as_ref().is_some_and(|it| {
                                    it.role_kind == ThreadRoleKind::Assistant
                                        && !pane.items.get(orig_ix + 1..).is_some_and(|rest| {
                                            rest.iter()
                                                .any(|n| n.role_kind == ThreadRoleKind::Assistant)
                                        })
                                });
                                let show_unread = !pane.is_search_filtering()
                                    && item.as_ref().is_some_and(|item| {
                                        pane.unread_message_id.as_deref() == Some(item.id.as_str())
                                    });
                                let error_reset_note = item.as_ref().and_then(|it| {
                                    format_error_row_reset_note(
                                        &it.id,
                                        &it.role_kind,
                                        &pane.item_error_resets_at,
                                        pane.session_limit_resume.as_ref(),
                                        pane.session_archived || pane.is_turn_active(),
                                        chrono::Utc::now().timestamp(),
                                        pane.display_lang,
                                    )
                                });
                                let side_chat_delivery = item
                                    .as_ref()
                                    .and_then(|it| pane.side_chat_deliveries.get(&it.id))
                                    .cloned();
                                let row_extras = ThreadRowExtras {
                                    error_reset_note,
                                    side_chat_delivery,
                                };
                                let scope = a2ui_scope_key(pane.session_id.as_deref());
                                (
                                    orig_ix,
                                    item,
                                    selected,
                                    rail_highlighted,
                                    pane.theme_mode,
                                    pane.text_selection.clone(),
                                    pane.focus_handle.clone(),
                                    pane.session_id.clone(),
                                    scope.clone(),
                                    pane.submitted_a2ui_labels_by_session
                                        .get(&scope)
                                        .cloned()
                                        .unwrap_or_default(),
                                    pane.a2ui_toggle_overrides_by_session
                                        .get(&scope)
                                        .cloned()
                                        .unwrap_or_default(),
                                    pane.a2ui_action_tx.clone(),
                                    !pane.session_archived
                                        && !pane.is_turn_active()
                                        && pane.can_send(),
                                    !pane.session_archived,
                                    pane.a2ui_layout_probe.clone(),
                                    pane.a2ui_click_probe.clone(),
                                    pane.question_dock.hidden_inline_keys(),
                                    has_later_user_message,
                                    is_latest_assistant,
                                    pane.last_a2ui_submit
                                        .as_ref()
                                        .filter(|p| p.scope == scope)
                                        .map(|p| p.block_id.clone()),
                                    show_unread,
                                    pane.mention_candidates.clone(),
                                    pane.on_open_image_preview.clone(),
                                    pane.on_open_loopback_url.clone(),
                                    pane.workspace_root.clone(),
                                    pane.streaming_md_cache.clone(),
                                    pane.layout_probe.clone(),
                                    pane.display_lang,
                                    pane.session_completion_check_usage.clone(),
                                    row_extras,
                                )
                            };
                            let Some(item) = item_opt else {
                                return div().into_any_element();
                            };
                            let row_palette = ThemePalette::for_mode(mode);
                            let media_callbacks = ThreadMediaCallbacks {
                                on_open_image_preview,
                                on_open_loopback_url,
                                workspace_root,
                            };
                            let a2ui_ctx = ThreadA2UiCtx {
                                session_id: a2ui_session_id,
                                scope_key: a2ui_scope_key,
                                submitted_labels: submitted_a2ui_labels,
                                toggle_overrides: a2ui_toggle_overrides,
                                tx: a2ui_tx,
                                can_submit: can_submit_a2ui,
                                can_toggle: can_toggle_a2ui,
                                has_later_user_message,
                                is_latest_assistant,
                                pending_block_id: pending_a2ui_block,
                                layout_probe: a2ui_layout_probe,
                                click_probe: a2ui_click_probe,
                                hidden_express_keys,
                            };
                            let evidence_row = ((item.role_kind == ThreadRoleKind::Assistant
                                && item.meta.as_deref() != Some("작성 중…")
                                && item.file_evidence.is_some())
                                || (item.role_kind == ThreadRoleKind::Error
                                    && item.file_evidence.is_some()))
                            .then(|| {
                                let pane = pane_entity.read(cx);
                                let id = item.id.clone();
                                let expanded = pane.expanded_file_records.contains(&id);
                                let target = pane_entity.clone();
                                turn_diff::render(
                                    orig_ix,
                                    item.file_evidence.as_deref(),
                                    expanded,
                                    row_palette,
                                    pane.layout_probe.as_ref(),
                                    move |cx| {
                                        target.update(cx, |pane, cx| {
                                            pane.toggle_file_record(visible_ix, &id, cx)
                                        });
                                    },
                                )
                            });
                            let report_group = (item.role_kind == ThreadRoleKind::Assistant)
                                .then_some(item.genui_blocks.as_deref())
                                .flatten()
                                .map(|blocks| {
                                    crate::inline_report_view::extract_inline_report_entries_from_core(
                                        blocks,
                                    )
                                })
                                .filter(|entries| !entries.is_empty())
                                .map(|entries| {
                                    let pane = pane_entity.read(cx);
                                    let id = item.id.clone();
                                    let expanded = !pane.collapsed_inline_reports.contains(&id);
                                    let target = pane_entity.clone();
                                    crate::inline_report_view::render_inline_report_group(
                                        orig_ix,
                                        &entries,
                                        row_palette,
                                        expanded,
                                        Some(Box::new(move |_window, cx| {
                                            target.update(cx, |pane, cx| {
                                                pane.toggle_inline_report(visible_ix, &id, cx);
                                            });
                                        })),
                                    )
                                });
                            let row_el = render_thread_item(
                                orig_ix,
                                &item,
                                is_selected,
                                row_palette,
                                selection,
                                focus_handle,
                                pane_entity.clone(),
                                &a2ui_ctx,
                                &mention_candidates,
                                &media_callbacks,
                                &streaming_md_cache,
                                evidence_row,
                                report_group,
                                layout_probe.as_ref(),
                                display_lang,
                                completion_check_usage.as_ref(),
                                row_extras,
                            );
                            let row_el = if is_rail_highlighted {
                                div()
                                    .w_full()
                                    .rounded(px(radius::MD))
                                    .bg(rgba(row_palette.sel))
                                    .border_1()
                                    .border_color(rgb(row_palette.ring))
                                    .child(row_el)
                                    .into_any_element()
                            } else {
                                row_el
                            };
                            if show_unread {
                                div()
                                    .w_full()
                                    .child(render_unread_divider(row_palette))
                                    .child(row_el)
                                    .into_any_element()
                            } else {
                                row_el
                            }
                        },
                    )
                    .size_full()
                    .pt(px(top))
                    .pb(px(bottom)),
                    )
                    .children(center_fades)
                    .child(reading_column_probe)
                    .when_some(rail_overlay_el, |el, rail| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(top))
                                .bottom(px(bottom))
                                .left_0()
                                .right_0()
                                .child(rail),
                        )
                    }),
                )
                .when(show_jump, |body| {
                    body.child(
                        div()
                            .flex_shrink_0()
                            .py(px(space::S1U))
                            .flex()
                            .justify_center()
                            .when_some(self.layout_probe.clone(), |el, probe| {
                                el.on_children_prepainted(move |children, _, _| {
                                    if let (Ok(mut map), Some(b)) =
                                        (probe.lock(), children.first().copied())
                                    {
                                        map.insert("thread-jump-to-latest", b);
                                    }
                                })
                            })
                            .child(
                                div()
                                    .id("thread-jump-to-latest")
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1U))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .bg(rgb(palette.s2))
                                    .hover(|button| button.bg(rgb(palette.s3)))
                                    .shadow(palette.lift_1())
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.snap_to_bottom();
                                        cx.notify();
                                    }))
                                    .child(icon_svg(
                                        IconName::ChevronDown,
                                        14.0,
                                        Hsla::from(rgb(palette.fg2)),
                                    ))
                                    .child(if self.unread_message_id.is_some() {
                                        "새 메시지 보기"
                                    } else {
                                        "최신 메시지"
                                    }),
                            ),
                    )
                })
        };

        let working_card = self.build_working_card_data(Instant::now()).filter(|card| {
            working_card_dismiss_key(card, &self.items)
                .as_deref()
                .is_none_or(|key| self.working_dismissed_note_key.as_deref() != Some(key))
        });
        let sheet_replaces_top_subagent_panel = self.subtasks_sheet_open
            && working_card
                .as_ref()
                .is_some_and(|card| card.subtask_count > 0);
        let floating_dock = self.render_floating_dock(palette, cx);
        let compaction_bar = (!self.floating_dock_suppressed)
            .then(|| self.render_compaction_status_bar(palette, cx))
            .flatten();
        let (subagent_layout, mut root) = if show_starter_surface
            || !should_render_top_subagent_panel(
                self.subtasks_sheet_open,
                working_card.as_ref().map_or(0, |card| card.subtask_count),
            ) {
            (
                None,
                if show_starter_surface {
                    root.children(floating_dock).children(compaction_bar)
                } else {
                    root.child(body)
                        .children(floating_dock)
                        .children(compaction_bar)
                },
            )
        } else if let Some(panel) = self.render_subagent_panel(palette, cx) {
            let tasks = div()
                .id("thread-subagent-panel")
                .block()
                .w_full()
                .flex_shrink_0()
                .max_h(gpui::relative(spacing::SUBAGENT_LIST_FRACTION))
                .track_scroll(&self.subagent_scroll_handle)
                .overflow_y_scroll()
                .child(centered_reading_row(
                    div().w_full().mt(px(space::S2U)).child(panel),
                ));
            let conversation = render_fill_column_clip()
                .child(tasks)
                .child(body)
                .children(floating_dock)
                .children(compaction_bar);
            let actions = div()
                .id("thread-subagent-actions")
                .block()
                .w_full()
                .flex_shrink_0()
                .max_h(gpui::relative(spacing::THREAD_ACTIONS_FRACTION))
                .track_scroll(&self.approvals_scroll_handle)
                .overflow_y_scroll();
            (Some((root, conversation)), actions)
        } else {
            (
                None,
                root.child(body)
                    .children(floating_dock)
                    .children(compaction_bar),
            )
        };
        if let Some(mut working_card) = working_card {
            let captured_provider = self.relogin_provider_id();
            let has_relogin_target =
                self.on_connect_provider.is_some() && captured_provider.is_some();
            let mut callbacks = Self::build_working_card_callbacks_for_provider(
                cx.entity().clone(),
                captured_provider,
            );
            let login = self.login_again_view(&working_card);
            if let Some(view) = &login {
                working_card.note = None;
                callbacks.on_relogin = None;
                if view.signed_in {
                    callbacks.on_retry = None;
                }
            } else if !has_relogin_target {
                callbacks.on_relogin = None;
            }
            let login = login.map(|view| self.render_login_again(view, palette, cx));
            root = root.child(
                div()
                    .w_full()
                    .when(sheet_replaces_top_subagent_panel, |el| {
                        el.flex()
                            .flex_col()
                            .min_h_0()
                            .flex_shrink()
                            .overflow_hidden()
                    })
                    .when(!sheet_replaces_top_subagent_panel, |el| el.flex_shrink_0())
                    .pt(px(space::S2U))
                    .pb(px(space::S1U))
                    .bg(rgb(palette.bg))
                    .child(div().w_full().flex_shrink_0().child(centered_reading_row(
                        render_working_card(&working_card, &callbacks, palette, false),
                    )))
                    .when(sheet_replaces_top_subagent_panel, |col| {
                        col.children(self.render_subagent_panel(palette, cx).map(|panel| {
                            centered_reading_row(
                                div()
                                    .id("thread-subtasks-sheet-drawer")
                                    .w_full()
                                    .min_h_0()
                                    .flex_shrink()
                                    .overflow_hidden()
                                    .mt(px(space::S1_5U))
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::S1U))
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(type_scale::XS2))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(palette.fg2))
                                                    .child(format!(
                                                        "하위 작업 {}",
                                                        working_card.subtask_count
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id("thread-subtasks-sheet-close")
                                                    .px(px(space::S2U))
                                                    .py(px(space::S0_5U))
                                                    .rounded(px(radius::SM))
                                                    .bg(rgb(palette.s2))
                                                    .text_size(px(type_scale::XS3))
                                                    .text_color(rgb(palette.fg2))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.subtasks_sheet_open = false;
                                                        cx.notify();
                                                    }))
                                                    .child("닫기"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("thread-subtasks-sheet-scroll")
                                            .block()
                                            .w_full()
                                            .max_h(subtasks_sheet_max_height(
                                                window.viewport_size().height,
                                            ))
                                            .track_scroll(&self.subagent_scroll_handle)
                                            .overflow_y_scroll()
                                            .child(panel),
                                    ),
                            )
                        }))
                    })
                    .children(login.map(centered_reading_row)),
            );
        }
        if let Some(detail) = selected_detail {
            let detail_copy_id = format!("detail:{}", detail.id);
            let detail_copied = self.copied_item_id.as_deref() == Some(detail_copy_id.as_str());
            let detail_body_for_copy = detail.body.clone();
            let pane_for_detail_copy = cx.entity().clone();
            let detail_selection = self.text_selection.clone();
            let detail_focus = self.focus_handle.clone();
            root = root.child(
                centered_reading_row(
                    div()
                        .mb(px(space::S2U))
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .p(px(space::S3_5U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .shadow(palette.lift_1())
                        .text_size(px(type_scale::legacy::T12))
                        .child(
                            render_wrap_row_between_tight_clamped()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .max_w_full()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(detail.badge),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .child(render_copy_chip(
                                            "thread-detail-copy",
                                            detail_copied,
                                            palette,
                                            move |_, cx| {
                                                let body = detail_body_for_copy.clone();
                                                let cid = detail_copy_id.clone();
                                                pane_for_detail_copy.update(cx, |this, cx| {
                                                    this.copy_text_with_feedback(cid, body, cx);
                                                });
                                            },
                                        ))
                                        .child(
                                            div()
                                                .id("thread-detail-close")
                                                .px(px(space::S2U))
                                                .py(px(space::S0_5U))
                                                .rounded(px(radius::legacy::R6))
                                                .bg(rgb(palette.s2))
                                                .border_1()
                                                .border_color(rgba(palette.line))
                                                .text_color(rgb(palette.fg3))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.selected_item_id = None;
                                                    cx.notify();
                                                }))
                                                .child("닫기"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .p(px(space::S3U))
                                .rounded(px(radius::legacy::R8))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_color(rgb(palette.fg2))
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .line_height(px(type_scale::LH_UI))
                                .max_h(px(dim::legacy::D180))
                                .overflow_hidden()
                                .child(SelectableText::new(
                                    make_block_id(0, 9, 0),
                                    StyledText::new(detail.body),
                                    detail_selection,
                                    detail_focus,
                                    palette.mode,
                                )),
                        ),
                )
                .flex_shrink_0(),
            );
        }

        if let Some((failover_line, failover_exhausted)) = self.active_failover_notice() {
            let line = failover_line.to_string();
            let icon_color = if failover_exhausted {
                palette.needs
            } else {
                palette.fg3
            };
            let text_color = if failover_exhausted {
                palette.fg2
            } else {
                palette.fg3
            };
            let dismiss_sid = self.session_id.clone();
            root = root.child(
                centered_reading_row(
                    div()
                        .id("thread-provider-failover-notice")
                        .mb(px(space::S1_5U))
                        .px(px(space::S2_5U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(icon_svg(IconName::Alert, 13.0, Hsla::from(rgb(icon_color))))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(text_color))
                                        .child(line),
                                ),
                        )
                        .child(
                            div()
                                .id("thread-provider-failover-notice-dismiss")
                                .flex_shrink_0()
                                .px(px(space::S1U))
                                .rounded(px(radius::SM))
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg3))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(ref sid) = dismiss_sid {
                                        this.clear_failover_notice_for_session(sid);
                                        cx.notify();
                                    }
                                }))
                                .child("✕"),
                        ),
                )
                .flex_shrink_0(),
            );
        }

        if self.is_session_archived() {
            return root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S3U))
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(palette.fg2))
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let (Ok(mut map), Some(bounds)) = (probe.lock(), children.first()) {
                                map.insert("thread-archive-notice", *bounds);
                            }
                        })
                    })
                    .child(self.archive_notice()),
            );
        }

        let composer_caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            composer_focused && window.is_window_active(),
            cx,
        );

        let layout = dictation::thread_layout(self.composer_bounds);
        let pane_for_attach = cx.entity().clone();
        let pane_for_remove = cx.entity().clone();
        let pane_for_drop = cx.entity().clone();
        let mut notices: Vec<AnyElement> = Vec::new();

        if let Some(selection) = &self.outbox.recall {
            let mut parts = Vec::new();
            if selection.has_quotes() {
                parts.push("이번만 인용".to_owned());
            }
            if !selection.exclusions().is_empty() {
                parts.push(format!("기억 {}건 제외", selection.exclusions().len()));
            }
            notices.push(
                render_note_panel(palette)
                    .id("thread-clear-recall")
                    .cursor_pointer()
                    .child(format!("{} · 선택 해제 ×", parts.join(" · ")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.outbox.recall = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if let Some(recoveries) = self.render_send_recoveries(palette, cx) {
            notices.push(recoveries.into_any_element());
        }

        if self.items.is_empty()
            && let Some(mcp_tray) =
                render_mcp_preview_tray("thread-mcp-preview", &self.mcp_preview_servers, palette)
        {
            notices.push(mcp_tray.into_any_element());
        }

        let attachments = render_nara_attachment_strip(
            "thread-attach",
            &self.pending_attachments,
            &self.inline_composer.image_numbers(),
            palette,
            false,
            move |path, _, cx| {
                pane_for_remove.update(cx, |this, cx| {
                    this.remove_attachment(&path, cx);
                });
            },
        );

        let usage = self
            .session_context_usage
            .as_ref()
            .filter(|_| !self.new_task_draft && self.session_id.is_some())
            .map(|usage| {
                let display =
                    build_session_context_display(usage).with_freshness(self.session_usage_stale);
                layout
                    .context(
                        &display,
                        self.context_panel_expanded,
                        palette,
                        self.context_toggle_bounds.clone(),
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_model_picker(cx);
                        this.context_panel_expanded = !this.context_panel_expanded;
                        cx.notify();
                    }))
            });
        let folded = usage.is_some();
        if !(folded && self.composer_tools_open && self.dictation.is_none()) {
            crate::composer::clear_context_toggle_bounds(&self.context_toggle_bounds);
        }
        let extras = usage.map(|usage| layout.extras(true).child(usage));
        let (left, tray) = layout.tools(
            render_attach_button(
                "thread-attach-btn",
                layout,
                palette,
                false,
                folded.then_some(self.composer_tools_open),
                move |_, cx| {
                    pane_for_attach.update(cx, |this, cx| {
                        this.activate_composer_tools(folded, cx);
                    });
                },
            ),
            extras,
            folded,
            self.composer_tools_open,
            palette,
            Some(cx.listener(|this, _, _, cx| this.open_attachment_picker(cx))),
        );
        let unavailable = !self.model_picker.selection_available();
        if unavailable {
            let warnings = layout
                .extras(true)
                .px(px(crate::theme::composer_layout::TEXT_INSET))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .child(crate::model_picker::RESELECT_MODEL_KO);
            notices.push(warnings.into_any_element());
        }
        let turn_hint = composer_turn_hint(
            has_draft,
            turn_active,
            lookup,
            running,
            sending,
            can_send,
            self.queue_blocked_reason(),
        );
        root = root.when_some(turn_hint, |section, hint| {
            section.child(
                div()
                    .px(px(space::S3_5U))
                    .pt(px(space::S2U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(hint),
            )
        });
        let followup_suggestion = self.visible_followup_suggestion().cloned();
        if let Some(suggestion) = followup_suggestion {
            notices.push(
                div()
                    .w_full()
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let (Ok(mut map), Some(b)) =
                                (probe.lock(), children.first().copied())
                            {
                                map.insert("composer-followup-apply", b);
                            }
                        })
                    })
                    .child(
                        div()
                            .id("composer-followup-apply")
                            .w_full()
                            .min_w(px(0.0))
                            .min_h(px(component_size::CONTROL_MD))
                            .px(px(space::S3U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.click_active_followup_suggestion(window, cx);
                            }))
                            .child(
                                div()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(type_scale::BODY))
                                    .line_height(px(type_scale::LH_BODY))
                                    .text_color(rgb(palette.fg3))
                                    .child(suggestion.prompt),
                            ),
                    )
                    .into_any_element(),
            );
        }
        let field = layout
            .field()
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock()
                        && let Some(b) = children.first().copied()
                    {
                        map.insert("thread-composer-input", b);
                    }
                })
            })
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                let delta_y = event
                    .delta
                    .pixel_delta(px(THREAD_COMPOSER_LINE_HEIGHT_PX))
                    .y;
                this.scroll_composer_by(delta_y, cx);
            }))
            .child(ComposerInputHook {
                pane: cx.entity().clone(),
                palette,
                text: self.composer.text().to_string(),
                placeholder: if let Some(prompt) = self.question_dock.current_prompt() {
                    crate::ui_components::nara::question_dock_placeholder(prompt).into()
                } else {
                    self.display_lang
                        .text("이어서 시키기", "Ask to follow up")
                        .into()
                },
                selected: self.composer.selected_range(),
                cursor_utf8: self.composer.cursor_utf8(),
                marked: self.composer.marked_range(),
                focused: composer_focused,
                caret_visible: composer_caret_visible,
                scroll_y: self.composer_scroll_y,
            });
        let toolbar = if let Some(session) = &self.dictation {
            dictation::toolbar(self, session, layout, palette, cx)
        } else {
            layout
                .toolbar()
                .when_some(self.layout_probe.clone(), |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock() {
                            if let Some(b) = children.first().copied() {
                                map.insert("thread-composer-hints", b);
                            }
                            if let Some(b) = children.get(1).copied() {
                                map.insert("thread-composer-actions", b);
                            }
                        }
                    })
                })
                .child(left)
                .child(
                    layout
                        .actions()
                        .when_some(self.layout_probe.clone(), |el, probe| {
                            el.on_children_prepainted(move |children, _, _| {
                                if let Ok(mut map) = probe.lock()
                                    && let Some(b) = children.last().copied()
                                {
                                    map.insert("thread-send-btn", b);
                                }
                            })
                        })
                        .when(
                            !self.model_picker.picker_providers.is_empty()
                                || self.model_picker.model_selection.is_some()
                                || self.is_full_access_effective(),
                            |d| {
                                let label = format_picker_trigger_label_for_lang(
                                    &self.model_picker.picker_providers,
                                    self.model_picker.model_selection.as_ref(),
                                    true,
                                    self.display_lang,
                                );
                                let resolved_hint = self
                                    .effective_resolved_model()
                                    .map(|r| r.scope_and_source_tooltip_ko(&label));
                                let full_access = self.is_full_access_effective();
                                let pane_for_picker = cx.entity().clone();
                                let trigger_bounds = self.model_picker_trigger_bounds.clone();
                                d.child(
                                    div()
                                        .id("thread-model-picker-wrap")
                                        .relative()
                                        .track_focus(&self.model_picker_focus)
                                        .tab_index(0)
                                        .on_key_down(cx.listener(
                                            |this, ev: &KeyDownEvent, _, cx| {
                                                let key = ev.keystroke.key.as_str();
                                                if matches!(key, "enter" | "space") {
                                                    this.toggle_model_picker(cx);
                                                    cx.stop_propagation();
                                                } else if key == "escape"
                                                    && this.model_picker.model_picker_open
                                                {
                                                    this.close_model_picker(cx);
                                                    cx.stop_propagation();
                                                }
                                            },
                                        ))
                                        .child(render_sized_model_picker_trigger_with_options(
                                            "thread-model-picker-btn",
                                            (label, resolved_hint),
                                            self.model_picker.model_picker_open,
                                            false,
                                            crate::model_picker::ModelPickerTriggerOptions {
                                                full_access,
                                                lang: self.display_lang,
                                                layout: Some(layout),
                                                effort_cycle_hint: self
                                                    .effort_cycle_context(composer_focused)
                                                    .can_show_hint()
                                                    .then(|| {
                                                        crate::composer_ux::ShortcutOs::current()
                                                            .effort_cycle_label()
                                                    }),
                                            },
                                            palette,
                                            trigger_bounds,
                                            move |_, _, cx| {
                                                pane_for_picker.update(cx, |this, cx| {
                                                    this.toggle_model_picker(cx);
                                                });
                                            },
                                        ))
                                        .when(
                                            self.model_picker.model_picker_open
                                                && (!self.model_picker.picker_providers.is_empty()
                                                    || self.on_connect_provider.is_some())
                                                && self
                                                    .model_picker_trigger_bounds
                                                    .lock()
                                                    .ok()
                                                    .and_then(|g| *g)
                                                    .is_none(),
                                            |wrap| {
                                                wrap.child(render_model_picker_fallback_overlay(
                                                    self.build_model_picker_popover(palette, cx),
                                                ))
                                            },
                                        ),
                                )
                            },
                        )
                        .when(!lookup && self.can_dictate(), |bar| {
                            bar.child(dictation::microphone(layout, palette, cx))
                        })
                        .child(
                            if should_render_thread_composer_stop(
                                lookup,
                                self.can_stop_composer_turn(),
                                self.composer.text(),
                                !self.pending_attachments.is_empty(),
                            ) {
                                render_composer_stop_button(
                                    layout.submit().id("thread-send-btn"),
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.stop_active_working_turn(cx);
                                    }),
                                )
                                .flex_shrink_0()
                            } else {
                                let pane_for_send = cx.entity().clone();
                                let spec = if lookup {
                                    ComposerSendButton::standard(
                                        "thread-send-btn",
                                        palette,
                                        send_enabled,
                                    )
                                    .with_icon(IconName::Search)
                                    .with_tooltip("조회")
                                } else if running && !sending && can_send && has_draft {
                                    ComposerSendButton::standard(
                                        "thread-send-btn",
                                        palette,
                                        send_enabled,
                                    )
                                    .with_tooltip(QUEUE_SEND_TOOLTIP_KO)
                                } else {
                                    ComposerSendButton::standard(
                                        "thread-send-btn",
                                        palette,
                                        send_enabled,
                                    )
                                };
                                render_composer_send_button(spec, layout, palette, move |_, cx| {
                                    pane_for_send.update(cx, |this, cx| {
                                        this.trigger_send(cx);
                                    });
                                })
                            },
                        ),
                )
        };
        let active_question_payload = self.question_dock.active_payload.clone().map(|mut p| {
            p.turn_active = p.turn_active || self.is_turn_active();
            p
        });
        let composer_or_dock = if let Some(payload) = active_question_payload {
            let lock = self.question_dock_edit_lock();
            let draft = self.question_dock.draft_for(&payload.key);
            let scroll_handle = self.question_dock.scroll_handle(&payload.key);
            let is_submitting = self.question_dock.is_submitting();
            let window_height = f32::from(window.viewport_size().height);
            let tx_toggle = self.a2ui_action_tx.clone();
            let tx_step = self.a2ui_action_tx.clone();
            let tx_collapse = self.a2ui_action_tx.clone();
            let tx_submit = self.a2ui_action_tx.clone();
            let tx_stop = self.a2ui_action_tx.clone();
            let focus_well = self.focus_handle.clone();
            let card_focus = self.question_dock_focus_handle.clone();
            let well_slot = div()
                .id("qdock-composer-well-hit")
                .w_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_this, _, window, cx| {
                        cx.stop_propagation();
                        focus_well.focus(window);
                        cx.notify();
                    }),
                )
                .child(field)
                .into_any_element();
            div()
                .id("qdock-slot")
                .w_full()
                .child(crate::ui_components::nara::render_question_dock(
                    crate::ui_components::nara::QuestionDockRenderProps {
                        payload: &payload,
                        draft: &draft,
                        lock,
                        is_submitting,
                        window_height,
                        show_numeric_shortcuts: true,
                        scroll_handle: &scroll_handle,
                        card_focus_handle: Some(&card_focus),
                        composer_input_slot: well_slot,
                        callbacks: crate::ui_components::nara::QuestionDockCallbacks {
                            on_toggle_option: Arc::new(move |option_id| {
                                let _ = tx_toggle.try_send(
                                    A2UiThreadAction::QuestionDockToggleOption { option_id },
                                );
                            }),
                            on_step: Arc::new(move |delta| {
                                let _ =
                                    tx_step.try_send(A2UiThreadAction::QuestionDockStep { delta });
                            }),
                            on_toggle_collapse: Arc::new(move || {
                                let _ = tx_collapse
                                    .try_send(A2UiThreadAction::QuestionDockToggleCollapse);
                            }),
                            on_submit: Arc::new(move || {
                                let _ = tx_submit.try_send(A2UiThreadAction::QuestionDockSubmit);
                            }),
                            on_stop: payload.turn_active.then(|| {
                                Arc::new(move || {
                                    let _ = tx_stop.try_send(A2UiThreadAction::QuestionDockStop);
                                }) as Arc<dyn Fn() + Send + Sync>
                            }),
                        },
                        palette,
                    },
                ))
                .into_any_element()
        } else {
            let pane_for_drag_move = cx.entity().clone();
            composer_chrome(
                "thread-composer-card",
                ComposerChrome {
                    layout,
                    notices,
                    attachments,
                    field,
                    tray: tray.filter(|_| self.dictation.is_none()),
                    toolbar,
                    on_drag_move: Some(Rc::new(move |event, _, cx| {
                        pane_for_drag_move.update(cx, |this, cx| {
                            this.update_composer_drag_hover(event.event.position, event.bounds, cx);
                        });
                    })),
                    on_drop: Some(Rc::new(move |paths, window, cx| {
                        let drop_pos = window.mouse_position();
                        pane_for_drop.update(cx, |this, cx| {
                            let offset = this.composer_hit_test_utf8_with_chips(drop_pos);
                            this.add_attachment_paths_at(paths.paths(), offset, cx);
                        });
                    })),
                },
                palette,
            )
            .into_any_element()
        };

        let approval_cards = self.approval_cards();
        let tool_load_notice = self.tool_approvals.load_notice();
        if !self.folded_approvals.is_empty()
            || !approval_cards.is_empty()
            || tool_load_notice.is_some()
        {
            let mut approvals_col = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(space::S3U));
            for (ix, record) in self.folded_approvals.iter().rev().take(1).enumerate() {
                approvals_col =
                    approvals_col.child(render_folded_approval_row(ix, record, palette));
            }
            if let Some(notice) = tool_load_notice {
                approvals_col = approvals_col.child(
                    div()
                        .w_full()
                        .px(px(space::S3U))
                        .py(px(space::S2U))
                        .rounded(px(radius::MD))
                        .flex_shrink_0()
                        .bg(rgb(palette.s2))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(notice),
                );
            }
            if !approval_cards.is_empty() {
                let (reject_fg, reject_bg, reject_border) = danger_pill_colors(palette);
                let pending_total = approval_cards.len();
                let mut pending_col = div().w_full().flex().flex_col().gap(px(space::S3U));
                for (ix, card_state) in approval_cards.into_iter().enumerate() {
                    let item = card_state.item.clone();
                    let approve_card = card_state.clone();
                    let reject_card = card_state.clone();
                    let can_approve = card_state.can_approve;
                    let can_reject = card_state.can_reject;
                    let (approve_bg, approve_fg) = primary_action_style(palette, can_approve);
                    let mut ask_body = div()
                        .w_full()
                        .min_w(px(crate::theme::nara_layout::ZERO_PX))
                        .flex()
                        .flex_col()
                        .gap(px(space::S3U))
                        .child(render_approval_reason_callout(
                            palette,
                            explain_inbox_approval_reason_ko(&item.kind, &item.title, &item.body),
                        ));
                    if let Some(notice) = card_state.notice {
                        ask_body = ask_body.child(
                            div()
                                .w_full()
                                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                                .flex_shrink_0()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.needs))
                                .child(notice),
                        );
                    }
                    if !item.body.trim().is_empty() {
                        ask_body = ask_body.child(
                            div()
                                .w_full()
                                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                                .flex_shrink_0()
                                .text_size(px(type_scale::legacy::T12))
                                .line_height(px(type_scale::LH_UI))
                                .text_color(rgb(palette.fg2))
                                .child(humanize_approval_reason_ko(&item.body)),
                        );
                    }
                    let ask_actions = div()
                        .w_full()
                        .flex_shrink_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_start()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .id(("thread-inline-approve", ix))
                                .h(px(component_size::CONTROL_MD))
                                .flex_shrink_0()
                                .px(px(space::S3_5U))
                                .rounded(px(radius::MD))
                                .bg(approve_bg)
                                .when(can_approve, |s| {
                                    s.hover(|h| h.opacity(crate::theme::opacity::HOVER))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.answer_approval_card(&approve_card, true, cx);
                                        }))
                                })
                                .when(!can_approve, |s| s.opacity(crate::theme::opacity::DISABLED))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(approve_fg)
                                .whitespace_nowrap()
                                .child("승인"),
                        )
                        .child(
                            div()
                                .id(("thread-inline-reject", ix))
                                .h(px(component_size::CONTROL_MD))
                                .flex_shrink_0()
                                .px(px(space::S3_5U))
                                .rounded(px(radius::MD))
                                .bg(reject_bg)
                                .when(can_reject, |s| {
                                    s.hover(|h| h.opacity(crate::theme::opacity::HOVER))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.answer_approval_card(&reject_card, false, cx);
                                        }))
                                })
                                .when(!can_reject, |s| s.opacity(crate::theme::opacity::DISABLED))
                                .border_1()
                                .border_color(reject_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(reject_fg)
                                .whitespace_nowrap()
                                .child("거절"),
                        );
                    let card = crate::ui_components::nara::nara_ask(
                        crate::ui_components::nara::NaraAskCard {
                            question: format!("승인 필요 · {}", item.title),
                            body: String::new(),
                            progress: (pending_total > 1)
                                .then(|| format!("{}/{pending_total}", ix + 1)),
                            primary_label: String::new(),
                            secondary_label: String::new(),
                            state: if can_approve || can_reject {
                                crate::ui_components::nara::PartState::Waiting
                            } else {
                                crate::ui_components::nara::PartState::Offline
                            },
                            summary_when_done: None,
                            body_slot: Some(ask_body.into_any_element()),
                            actions_slot: Some(ask_actions.into_any_element()),
                        },
                        palette,
                    )
                    .flex_shrink_0();
                    pending_col = pending_col.child(card);
                }
                let pending_scroll = div()
                    .id("thread-pending-approvals-scroll")
                    .block()
                    .w_full()
                    .flex_shrink_0()
                    .when(subagent_layout.is_none(), |list| {
                        list.track_scroll(&self.approvals_scroll_handle)
                            .max_h(px(dim::legacy::D220).max(window.viewport_size().height / 2.))
                            .overflow_y_scroll()
                    })
                    .child(pending_col);
                approvals_col = approvals_col.child(pending_scroll);
            }
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .pt(px(space::S3U))
                    .bg(rgb(palette.bg))
                    .child(centered_reading_row(approvals_col)),
            );
        }

        if self.secret_requests.read(cx).shows_anything() {
            let theme_mode = self.theme_mode;
            self.secret_requests
                .update(cx, |card, _| card.set_theme_mode(theme_mode));
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .pt(px(space::S3U))
                    .bg(rgb(palette.bg))
                    .child(centered_reading_row(self.secret_requests.clone())),
            );
        } else if self.secret_requests.focus_handle(cx).is_focused(window) {
            self.focus_handle.focus(window);
        }

        let is_turn_active = self.sending() || can_interrupt_session(&self.session_status);
        let queue_is_running = can_interrupt_session(&self.session_status);
        if !self.queued_messages.is_empty() || self.queue_editing_message_id.is_some() {
            let q_busy = self.busy_queue_message_id.is_some() || self.is_compact_pending();
            let q_enabled = queue_actions_enabled(
                q_busy,
                self.connected,
                self.is_session_archived(),
                self.work_items_device_read_only,
            );
            let has_held_queued = self.queued_messages.iter().any(|qm| qm.is_held());
            let queue_guidance_lines = queue_tray_guidance_lines(
                !self.queued_messages.is_empty(),
                has_held_queued,
                queue_is_running,
                q_enabled,
                self.display_lang,
            );
            let mut tray = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .p(px(space::S3U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.nara_lift()));
            tray = tray.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(format!("대기 중인 메시지 {}건", self.queued_messages.len())),
                    ),
            );
            if !queue_guidance_lines.is_empty() {
                let ids: Vec<&'static str> =
                    queue_guidance_lines.iter().map(|(id, _)| *id).collect();
                let mut guide_col = div().flex().flex_col().gap(px(space::S0_5U)).when_some(
                    self.layout_probe.clone(),
                    |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock() {
                                for (id, bounds) in ids.iter().zip(children.iter().copied()) {
                                    map.insert(id, bounds);
                                }
                            }
                        })
                    },
                );
                for (guide_id, guide_text) in queue_guidance_lines {
                    guide_col = guide_col.child(
                        div()
                            .id(guide_id)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(guide_text),
                    );
                }
                tray = tray.child(guide_col);
            }
            if self.queue_editing_message_id.is_some() {
                tray = tray.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.needs))
                                .child("입력창에서 대기 메시지를 수정 중이에요."),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .id("thread-queue-edit-cancel")
                                        .px(px(space::S2U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg2))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_queue_edit();
                                            cx.notify();
                                        }))
                                        .child("취소"),
                                )
                                .child(
                                    div()
                                        .id("thread-queue-edit-save")
                                        .px(px(space::S2U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.action_bg))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.action_fg))
                                        .when(q_enabled, |d| {
                                            d.cursor_pointer().on_click(cx.listener(
                                                |this, _, _, cx| {
                                                    this.submit_queue_edit(cx);
                                                },
                                            ))
                                        })
                                        .when(!q_enabled, |d| {
                                            d.opacity(crate::theme::opacity::DISABLED)
                                        })
                                        .child("수정 저장"),
                                ),
                        ),
                );
            }
            for (ix, qm) in self.queued_messages.iter().enumerate() {
                let qm_edit = qm.clone();
                let mid_send = qm.id.clone();
                let mid_del = qm.id.clone();
                let editable = qm.is_editable();
                let is_held = qm.is_held();
                let display_text = qm.text().to_string();
                let held_label = self
                    .display_lang
                    .text(QUEUE_HELD_LABEL_KO, QUEUE_HELD_LABEL_EN);
                tray = tray.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .when(is_held, |row| {
                                    row.child(
                                        div()
                                            .id(("thread-queue-held-badge", ix))
                                            .flex_shrink_0()
                                            .px(px(space::S1_5U))
                                            .py(px(space::S0_5U))
                                            .rounded(px(radius::PILL))
                                            .bg(palette.tint_bg(palette.needs))
                                            .text_size(px(type_scale::XS2))
                                            .line_height(px(type_scale::LH_XS2))
                                            .text_color(rgb(palette.fg2))
                                            .child(held_label),
                                    )
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg2))
                                        .child(display_text),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S1U))
                                .flex_shrink_0()
                                .when(editable, |d| {
                                    d.child(
                                        div()
                                            .id(("thread-queue-edit", ix))
                                            .px(px(space::S2U))
                                            .py(px(space::S0_5U))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s3))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg2))
                                            .when(q_enabled, |b| {
                                                b.cursor_pointer().on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        if !queue_actions_enabled(
                                                            this.busy_queue_message_id.is_some()
                                                                || this.is_compact_pending(),
                                                            this.connected,
                                                            this.is_session_archived(),
                                                            this.work_items_device_read_only,
                                                        ) {
                                                            return;
                                                        }
                                                        this.begin_queue_edit(&qm_edit);
                                                        cx.notify();
                                                    },
                                                ))
                                            })
                                            .when(!q_enabled, |b| {
                                                b.opacity(crate::theme::opacity::DISABLED)
                                            })
                                            .child("수정"),
                                    )
                                })
                                .child(
                                    div()
                                        .id(("thread-queue-send-now", ix))
                                        .px(px(space::S2U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s3))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg))
                                        .when(q_enabled, |b| {
                                            b.cursor_pointer().on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    if !queue_actions_enabled(
                                                        this.busy_queue_message_id.is_some()
                                                            || this.is_compact_pending(),
                                                        this.connected,
                                                        this.is_session_archived(),
                                                        this.work_items_device_read_only,
                                                    ) {
                                                        return;
                                                    }
                                                    if let (Some(sid), Some(cb)) = (
                                                        this.session_id.clone(),
                                                        this.on_queue_send_now.clone(),
                                                    ) {
                                                        this.busy_queue_message_id =
                                                            Some(mid_send.clone());
                                                        this.error_message = None;
                                                        cb(sid, mid_send.clone());
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                        })
                                        .when(!q_enabled, |b| {
                                            b.opacity(crate::theme::opacity::DISABLED)
                                        })
                                        .child(QUEUE_SEND_NOW_LABEL_KO),
                                )
                                .child(
                                    div()
                                        .id(("thread-queue-delete", ix))
                                        .px(px(space::S2U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s3))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .when(q_enabled, |b| {
                                            b.cursor_pointer().on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    if !queue_actions_enabled(
                                                        this.busy_queue_message_id.is_some()
                                                            || this.is_compact_pending(),
                                                        this.connected,
                                                        this.is_session_archived(),
                                                        this.work_items_device_read_only,
                                                    ) {
                                                        return;
                                                    }
                                                    if let (Some(sid), Some(cb)) = (
                                                        this.session_id.clone(),
                                                        this.on_queue_delete.clone(),
                                                    ) {
                                                        this.busy_queue_message_id =
                                                            Some(mid_del.clone());
                                                        this.error_message = None;
                                                        cb(sid, mid_del.clone());
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                        })
                                        .when(!q_enabled, |b| {
                                            b.opacity(crate::theme::opacity::DISABLED)
                                        })
                                        .child(QUEUE_CANCEL_LABEL_KO),
                                ),
                        ),
                );
            }
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .pt(px(space::S2U))
                    .bg(rgb(palette.bg))
                    .child(centered_reading_row(tray)),
            );
        }

        let mut root = if let Some((outer, conversation)) = subagent_layout {
            outer.child(render_fill_column_clip().child(conversation).child(root))
        } else {
            root
        };
        let compact_dismissed = self.session_id.as_deref().is_some_and(|sid| {
            self.compact_suggestion_dismissed_sessions
                .iter()
                .any(|dismissed| dismissed == sid)
        });
        let suggestion_tokens = self
            .session_context_usage
            .as_ref()
            .and_then(|ctx| {
                (ctx.usage_status == "observed")
                    .then_some(ctx.used_tokens)
                    .flatten()
                    .and_then(|v| u64::try_from(v).ok())
            })
            .or(self.session_context_tokens);
        if !self.new_task_draft
            && self.session_id.is_some()
            && should_show_compact_suggestion_for_context(
                is_turn_active,
                self.session_context_usage.as_ref(),
                self.session_context_tokens,
                compact_dismissed,
            )
            && let Some(tokens) = suggestion_tokens
        {
            let on_new_task_click = self.on_open_new_session.clone();
            let card = render_idle_compact_suggestion_card(
                tokens,
                *palette,
                cx.listener(move |_this, _, _, _cx| {
                    (on_new_task_click)();
                }),
                cx.listener(|this, _, _, cx| {
                    this.dismiss_compact_suggestion(cx);
                }),
            );
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .pt(px(space::S2U))
                    .bg(rgb(palette.bg))
                    .child(centered_reading_row(card)),
            );
        }

        if let Some(card) = self.render_moved_chat(palette) {
            root = root.child(card);
        }

        if !self.new_task_draft
            && self.session_id.is_some()
            && let Some(banner) = format_limit_resume_banner(
                self.session_limit_resume.as_ref(),
                self.latest_turn_id.as_deref(),
                self.latest_limit_resets_at.as_deref(),
                self.session_archived,
                is_turn_active,
                chrono::Utc::now().timestamp(),
                self.display_lang,
            )
        {
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .pt(px(space::S2U))
                    .bg(rgb(palette.bg))
                    .child(centered_reading_row(render_limit_resume_banner(
                        &banner, palette,
                    ))),
            );
        }

        if let Some(banner) = self
            .start
            .as_ref()
            .zip(self.start_tx.clone())
            .and_then(|(start, tx)| start.banner(palette, tx))
        {
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .pt(px(space::S2U))
                    .bg(rgb(palette.bg))
                    .when_some(self.layout_probe.as_ref(), |el, probe| {
                        el.on_children_prepainted(crate::project_home_starters::record_children(
                            probe,
                            &["composer-login-banner"],
                        ))
                    })
                    .child(centered_reading_row(banner)),
            );
        }

        let show_closed_notice = self
            .question_dock
            .should_show_closed_notice(self.session_id.as_deref());
        let has_dock = self.question_dock.active_payload.is_some();
        let mut out = root
            .when(show_closed_notice, |r| {
                r.child(
                    div()
                        .id("qdock-closed-notice-slot")
                        .w_full()
                        .flex_shrink_0()
                        .pt(px(space::S2U))
                        .bg(rgb(palette.bg))
                        .child(centered_reading_row(
                            crate::ui_components::nara::render_question_closed_notice(palette),
                        )),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .pt(px(spacing::COMPOSER_TOP_GAP_PX))
                    .pb(px(spacing::COMPOSER_BOTTOM_PAD_PX))
                    .bg(rgb(palette.bg))
                    .child(centered_reading_row(
                        div()
                            .w_full()
                            .when_some(self.layout_probe.clone(), |el, probe| {
                                let id = if has_dock {
                                    Some("thread-question-dock")
                                } else {
                                    Some("thread-composer-card")
                                };
                                el.on_children_prepainted(move |children, _, _| {
                                    if let (Some(key), Some(b)) = (id, children.first().copied())
                                        && let Ok(mut map) = probe.lock()
                                    {
                                        map.insert(key, b);
                                    }
                                })
                            })
                            .child(composer_or_dock),
                    )),
            );

        if let Some(popup) = self.context_popup(palette, window, cx) {
            out = out.child(popup);
        }
        if let Some(menu) = self.context_menu.clone() {
            let has_selection = self.text_selection.borrow().has_selection();
            let pane_entity = cx.entity().clone();
            let msg_text = menu.message_text.clone();
            let item_id = menu.item_id.clone();
            let session_or_item_id = self
                .session_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| item_id.clone());
            let header_title = normalize_session_title(&self.session_title);

            let mut popover = context_menu_container("thread-context-menu", palette)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }))
                .child(context_menu_header(
                    header_title,
                    Some(session_or_item_id.clone()),
                    palette,
                ))
                .child(context_menu_section_label("복사", palette));

            if has_selection {
                let p = pane_entity.clone();
                popover = popover.child(context_menu_item(
                    "thread-ctx-copy-selection",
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
                    "thread-ctx-copy-message",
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
                    "thread-ctx-copy-context",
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

            {
                let p = pane_entity.clone();
                popover = popover.child(context_menu_item(
                    "thread-ctx-export-md",
                    "전체 대화 Markdown 복사",
                    None,
                    palette,
                    move |_, cx| {
                        p.update(cx, |this, cx| {
                            this.trigger_thread_export(ThreadExportFormat::Markdown, cx);
                        });
                    },
                ));
            }

            {
                let p = pane_entity.clone();
                popover = popover.child(context_menu_item(
                    "thread-ctx-export-json",
                    "전체 대화 JSON 복사",
                    None,
                    palette,
                    move |_, cx| {
                        p.update(cx, |this, cx| {
                            this.trigger_thread_export(ThreadExportFormat::Json, cx);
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
                    "thread-ctx-find",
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
                    "thread-ctx-followup",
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

            {
                let p = pane_entity.clone();
                popover = popover.child(context_menu_item(
                    "thread-ctx-new-task",
                    "새 작업으로 맡기기",
                    None,
                    palette,
                    move |_, cx| {
                        p.update(cx, |this, cx| {
                            this.context_menu = None;
                            (this.on_open_new_session)();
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
                popover = popover.child(context_menu_item(
                    "thread-ctx-toggle-diff",
                    "변경 내용(Diff) 보기",
                    None,
                    palette,
                    move |_, cx| {
                        p.update(cx, |this, cx| {
                            this.context_menu = None;
                            (this.on_toggle_diff)();
                            cx.notify();
                        });
                    },
                ));
            }

            {
                let p = pane_entity.clone();
                let copy_id = session_or_item_id.clone();
                popover = popover.child(context_menu_item(
                    "thread-ctx-copy-id",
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

            out = out.child(
                deferred(
                    anchored()
                        .position(menu.position)
                        .snap_to_window_with_margin(px(space::S2U))
                        .child(popover),
                )
                .with_priority(1),
            );
        }

        if let Some(menu) = self.work_item_menu.clone()
            && self.can_mutate_work_items()
        {
            let transitions = work_item_more_menu_transitions(&menu.status);
            if !transitions.is_empty() {
                let pane_entity = cx.entity().clone();
                let subtitle = match menu.status.as_str() {
                    "verified_done" => "끝난 할 일",
                    "dropped_by_user" => "제외한 할 일",
                    _ => "상태 바꾸기",
                };
                let mut popover = context_menu_container("work-item-more-menu", palette)
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.work_item_menu = None;
                        cx.notify();
                    }))
                    .child(context_menu_header(
                        menu.title.clone(),
                        Some(subtitle.to_string()),
                        palette,
                    ));
                for (target_status, label) in transitions {
                    let p = pane_entity.clone();
                    let target_id = menu.item_id.clone();
                    let target_rev = menu.revision;
                    let next_status = *target_status;
                    let item_el_id = ElementId::Name(SharedString::from(format!(
                        "work-item-menu-{next_status}"
                    )));
                    popover = popover.child(context_menu_item(
                        item_el_id,
                        *label,
                        None,
                        palette,
                        move |_, cx| {
                            p.update(cx, |this, cx| {
                                this.work_item_menu = None;
                                this.trigger_work_item_transition(
                                    target_id.clone(),
                                    next_status,
                                    None,
                                    target_rev,
                                );
                                cx.notify();
                            });
                        },
                    ));
                }
                out = out.child(
                    deferred(
                        anchored()
                            .position(menu.position)
                            .snap_to_window_with_margin(px(space::S2U))
                            .child(popover),
                    )
                    .with_priority(1),
                );
            }
        }

        if self.model_picker.model_picker_open
            && (!self.model_picker.picker_providers.is_empty()
                || self.on_connect_provider.is_some())
            && let Some(bounds) = self
                .model_picker_trigger_bounds
                .lock()
                .ok()
                .and_then(|g| *g)
        {
            out = out.child(render_model_picker_anchored_overlay(
                bounds,
                self.build_model_picker_popover(palette, cx),
            ));
        }

        if let Some((replace_range, suggestions, active_ix)) = self.active_slash_popup() {
            let pane_for_hover = cx.entity().clone();
            let pane_for_pick = cx.entity().clone();
            out = out.child(render_slash_command_popup(
                "thread-slash-popup",
                &suggestions,
                active_ix,
                self.composer_bounds,
                palette,
                Arc::new(move |ix, app| {
                    pane_for_hover.update(app, |this, cx| {
                        if this.slash_active_index != ix {
                            this.slash_active_index = ix;
                            cx.notify();
                        }
                    });
                }),
                Arc::new(move |picked, window, app| {
                    let range = replace_range.clone();
                    pane_for_pick.update(app, |this, cx| {
                        if picked.disabled_reason.is_none() {
                            this.apply_slash_pick(range, &picked.insert, cx);
                        } else if let Some(reason) = picked.disabled_reason.as_ref() {
                            this.error_message = Some(reason.clone());
                            cx.notify();
                        }
                        this.focus_handle.focus(window);
                    });
                }),
            ));
        }

        if let Some((replace_range, filtered, active_ix)) = self.active_mention_popup() {
            let refs: Vec<&BotMentionCandidate> = filtered.iter().collect();
            let pane_for_hover = cx.entity().clone();
            let pane_for_pick = cx.entity().clone();
            out = out.child(render_bot_mention_popup(
                "thread-mention-popup",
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
                        this.apply_mention_pick(range, &picked, cx);
                        this.focus_handle.focus(window);
                    });
                }),
            ));
        }

        out
    }
}

struct ThreadMediaCallbacks {
    on_open_image_preview: Option<OpenImagePreviewHandler>,
    on_open_loopback_url: Option<OpenLoopbackUrlHandler>,
    workspace_root: Option<PathBuf>,
}

struct ThreadA2UiCtx {
    session_id: Option<String>,
    scope_key: String,
    submitted_labels: HashMap<String, String>,
    toggle_overrides: HashMap<String, HashMap<String, bool>>,
    tx: async_channel::Sender<A2UiThreadAction>,
    can_submit: bool,
    can_toggle: bool,
    has_later_user_message: bool,
    is_latest_assistant: bool,
    pending_block_id: Option<String>,
    layout_probe: Option<GenUiLayoutProbe>,
    click_probe: Option<GenUiClickProbe>,
    hidden_express_keys: std::collections::HashSet<(String, String)>,
}

impl ThreadA2UiCtx {
    fn can_answer(&self) -> bool {
        self.can_submit && self.is_latest_assistant && !self.has_later_user_message
    }
}

struct ThreadRowExtras {
    error_reset_note: Option<String>,
    side_chat_delivery: Option<desk_protocol::SideChatDelivery>,
}

#[allow(clippy::too_many_arguments)]
fn render_thread_item(
    ix: usize,
    item: &ThreadItemView,
    is_selected: bool,
    palette: &'static ThemePalette,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    pane: Entity<ThreadPane>,
    a2ui_ctx: &ThreadA2UiCtx,
    mention_candidates: &[BotMentionCandidate],
    media_callbacks: &ThreadMediaCallbacks,
    streaming_md_cache: &Arc<Mutex<StreamingMarkdownCache>>,
    evidence_row: Option<Div>,
    report_group: Option<Div>,
    layout_probe: Option<&crate::bots_pane::LayoutProbe>,
    display_lang: crate::ui_components::nara::NaraDisplayLang,
    completion_check_usage: Option<&desk_protocol::SessionCheckUsageSummary>,
    row_extras: ThreadRowExtras,
) -> AnyElement {
    match &item.role_kind {
        ThreadRoleKind::User => render_user_message(
            ix,
            item,
            palette,
            selection,
            focus_handle,
            pane,
            mention_candidates,
            media_callbacks,
            row_extras.side_chat_delivery.as_ref(),
            display_lang,
        ),
        ThreadRoleKind::Assistant => render_assistant_message(
            ix,
            item,
            palette,
            selection,
            focus_handle,
            pane,
            a2ui_ctx,
            media_callbacks,
            streaming_md_cache,
            evidence_row,
            report_group,
        ),
        ThreadRoleKind::HookSummary => div().into_any_element(),
        ThreadRoleKind::Tool => render_tool_row(
            ix,
            item,
            is_selected,
            palette,
            selection,
            focus_handle,
            pane,
        ),
        ThreadRoleKind::Error => render_error_row(
            ix,
            item,
            palette,
            selection,
            focus_handle,
            pane,
            ErrorRowExtras {
                evidence_row,
                reset_note: row_extras.error_reset_note,
            },
        ),
        ThreadRoleKind::TodoList(list) => {
            render_todo_row(ix, item, list, palette, pane, layout_probe)
        }
        ThreadRoleKind::CompletionCheck(check) => render_completion_check_row(
            ix,
            item,
            check,
            completion_check_usage,
            display_lang,
            palette,
            pane,
        ),
        ThreadRoleKind::Other => render_other_row(
            ix,
            item,
            is_selected,
            palette,
            selection,
            focus_handle,
            pane,
        ),
    }
}

fn render_todo_row(
    ix: usize,
    item: &ThreadItemView,
    list: &TodoList,
    palette: &'static ThemePalette,
    pane: Entity<ThreadPane>,
    layout_probe: Option<&crate::bots_pane::LayoutProbe>,
) -> AnyElement {
    let message_text = item.body.clone();
    let item_id = item.id.clone();
    centered_reading_row(
        div().w_full().py(px(space::S1U)).child(
            todo_list::render_card(list, palette, layout_probe)
                .id(("thread-todo", ix))
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    let target = ContextMenuTarget {
                        position: event.position,
                        message_text: message_text.clone(),
                        item_id: item_id.clone(),
                    };
                    pane.update(cx, |this, cx| {
                        this.focus_handle.focus(window);
                        this.context_menu = Some(target);
                        cx.notify();
                    });
                }),
        ),
    )
    .into_any_element()
}

fn render_completion_check_row(
    ix: usize,
    item: &ThreadItemView,
    check: &desk_protocol::CompletionCheckItem,
    usage: Option<&desk_protocol::SessionCheckUsageSummary>,
    lang: crate::ui_components::nara::NaraDisplayLang,
    palette: &'static ThemePalette,
    pane: Entity<ThreadPane>,
) -> AnyElement {
    let message_text = completion_check::plain_text(check, lang);
    let item_id = item.id.clone();
    centered_reading_row(
        div().w_full().py(px(space::S1U)).child(
            completion_check::render_card(check, usage, lang, palette)
                .id(("thread-completion-check", ix))
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    let target = ContextMenuTarget {
                        position: event.position,
                        message_text: message_text.clone(),
                        item_id: item_id.clone(),
                    };
                    pane.update(cx, |this, cx| {
                        this.focus_handle.focus(window);
                        this.context_menu = Some(target);
                        cx.notify();
                    });
                }),
        ),
    )
    .into_any_element()
}

pub(crate) fn live_stream_unsupported_label_ko(
    todo_support: desk_protocol::LiveStreamSupport,
    subagent_support: desk_protocol::LiveStreamSupport,
) -> Option<&'static str> {
    use desk_protocol::LiveStreamSupport::Unsupported;
    match (todo_support, subagent_support) {
        (Unsupported, Unsupported) => Some("실시간 할 일·하위 작업 미지원"),
        (Unsupported, _) => Some("할 일 실시간 미지원"),
        (_, Unsupported) => Some("하위 작업 실시간 미지원"),
        _ => None,
    }
}

fn render_unread_divider(palette: &'static ThemePalette) -> Div {
    centered_reading_row(
        div()
            .flex()
            .items_center()
            .gap(px(space::S3U))
            .py(px(space::S2U))
            .text_size(px(type_scale::legacy::T12))
            .text_color(rgb(palette.running))
            .child(div().flex_shrink_0().child("새 메시지"))
            .child(
                div()
                    .flex_1()
                    .h(px(space::legacy::PX1))
                    .bg(rgb(palette.running)),
            ),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_user_message(
    ix: usize,
    item: &ThreadItemView,
    palette: &'static ThemePalette,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    pane: Entity<ThreadPane>,
    mention_candidates: &[BotMentionCandidate],
    media_callbacks: &ThreadMediaCallbacks,
    side_chat_delivery: Option<&desk_protocol::SideChatDelivery>,
    display_lang: crate::ui_components::nara::NaraDisplayLang,
) -> AnyElement {
    let mention_names: Vec<&str> = mention_candidates
        .iter()
        .flat_map(|c| {
            [c.display_name.as_str(), c.slug.as_str()]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
        })
        .collect();
    let has_mentions = !mention_names.is_empty()
        && parse_mention_segments(&item.body, &mention_names)
            .iter()
            .any(|seg| matches!(seg, MentionSegment::Mention(_)));
    let paragraphs: Vec<&str> = item.body.split("\n\n").filter(|s| !s.is_empty()).collect();

    let user_code_bg = palette.inline_code_bg();
    let bubble_body: AnyElement = if has_mentions {
        render_user_message_with_mentions(&item.body, mention_candidates, palette)
    } else if paragraphs.is_empty() {
        div()
            .min_w_0()
            .child(SelectableText::new(
                make_block_id(ix, 0, 0),
                render_inline_markdown(&item.body, palette, rgb(palette.fg), user_code_bg),
                selection.clone(),
                focus_handle.clone(),
                palette.mode,
            ))
            .into_any_element()
    } else {
        let mut para_col = div().min_w_0().flex().flex_col().gap(px(space::S2U));
        for (p_ix, para) in paragraphs.into_iter().enumerate() {
            para_col = para_col.child(div().min_w_0().child(SelectableText::new(
                make_block_id(ix, 0, p_ix),
                render_inline_markdown(para, palette, rgb(palette.fg), user_code_bg),
                selection.clone(),
                focus_handle.clone(),
                palette.mode,
            )));
        }
        para_col.into_any_element()
    };

    let bubble = render_user_message_bubble(UserMessageBubbleStyle::THREAD, palette, bubble_body);

    let media_refs = extract_chat_media_references(&item.body);
    let mut col = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(space::S1_5U));
    if let Some(delivery) = side_chat_delivery {
        col = col.child(
            div()
                .id(("thread-side-chat-origin", ix))
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(rgba(palette.hov))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(format_side_chat_delivery_badge(delivery, display_lang)),
        );
    }
    col = col.child(div().w_full().min_w_0().flex().justify_end().child(bubble));

    if !media_refs.images.is_empty() {
        col = col.child(render_chat_image_gallery(
            "thread-user-img-card",
            ix,
            &media_refs.images,
            palette,
            media_callbacks.on_open_image_preview.clone(),
        ));
    }
    if !media_refs.loopback_urls.is_empty() {
        col = col.child(render_chat_loopback_links(
            "thread-user-loopback-link",
            ix,
            &media_refs.loopback_urls,
            palette,
            media_callbacks.on_open_loopback_url.clone(),
        ));
    }
    if let Some(meta) = &item.meta
        && !meta.is_empty()
    {
        col = col.child(
            div()
                .mt(px(space::S1U))
                .pr(px(space::S1U))
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::legacy::T10_5))
                .text_color(rgb(palette.fg4))
                .child(meta.clone()),
        );
    }

    let ctx_body = item.body.clone();
    let ctx_id = item.id.clone();
    centered_reading_row(
        div()
            .id(("thread-user", ix))
            .w_full()
            .min_w_0()
            .py(px(space::S2U))
            .flex()
            .justify_end()
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                let body = ctx_body.clone();
                let id = ctx_id.clone();
                let pos = event.position;
                pane.update(cx, |this, cx| {
                    this.focus_handle.focus(window);
                    this.context_menu = Some(ContextMenuTarget {
                        position: pos,
                        message_text: body,
                        item_id: id,
                    });
                    cx.notify();
                });
            })
            .child(col),
    )
    .into_any_element()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SentinelCardMode {
    Interactive { allow_toggle: bool },
    ReadOnly,
}

fn count_legacy_a2ui_fences(blocks: &[MessageBlock]) -> usize {
    blocks
        .iter()
        .filter(|block| {
            matches!(
                block,
                MessageBlock::Code { lang: Some(lang), .. } if is_target_fence_info(lang)
            )
        })
        .count()
}

fn resolve_session_sentinel_card<'a>(
    closed: bool,
    core_blocks: &'a [CoreInlineBlock],
    fence_index: usize,
    can_answer: bool,
    can_toggle: bool,
) -> Option<(ResolvedInlineA2UiBlock<'a>, SentinelCardMode)> {
    if !closed {
        return None;
    }
    let resolved = resolve_host_inline_a2ui_block(core_blocks, fence_index)?;
    let mode = if can_answer {
        SentinelCardMode::Interactive {
            allow_toggle: can_toggle,
        }
    } else {
        SentinelCardMode::ReadOnly
    };
    Some((resolved, mode))
}

#[allow(clippy::too_many_arguments)]
fn render_assistant_message(
    ix: usize,
    item: &ThreadItemView,
    palette: &'static ThemePalette,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    pane: Entity<ThreadPane>,
    a2ui_ctx: &ThreadA2UiCtx,
    media_callbacks: &ThreadMediaCallbacks,
    streaming_md_cache: &Arc<Mutex<StreamingMarkdownCache>>,
    evidence_row: Option<Div>,
    report_group: Option<Div>,
) -> AnyElement {
    let is_streaming_item = item.meta.as_deref() == Some("작성 중…");
    let blocks: Arc<Vec<MessageBlock>> = if is_streaming_item {
        Arc::new(
            streaming_md_cache
                .lock()
                .map(|mut cache| cache.parse_streaming_blocks(&item.id, &item.body))
                .unwrap_or_else(|_| parse_streaming_message_blocks(&item.body)),
        )
    } else {
        streaming_md_cache
            .lock()
            .map(|mut cache| cache.parse_cached_blocks(&item.id, &item.body))
            .unwrap_or_else(|_| Arc::new(parse_message_blocks(&item.body)))
    };
    let mut content = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(space::S3U));

    let link_open_loopback = media_callbacks.on_open_loopback_url.clone();
    let link_workspace_root = media_callbacks.workspace_root.clone();
    let on_click_link: SelectableLinkClickHandler = Arc::new(move |target, _window, cx| {
        open_safe_markdown_link(
            target,
            link_workspace_root.as_deref(),
            link_open_loopback.as_ref(),
            cx,
        );
    });
    let md_style = MarkdownBlockStyle::message(palette, rgb(palette.fg), palette.inline_code_bg());
    let md_ctx = MarkdownBlockTextCtx {
        card_ix: ix,
        section: 1,
        next_block_seq: MarkdownBlockTextCtx::new_counter(),
        selection: selection.clone(),
        focus_handle: focus_handle.clone(),
        on_click_link: Some(on_click_link.clone()),
    };

    let core_genui_blocks: &[CoreInlineBlock] = item
        .genui_blocks
        .as_deref()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let has_report = report_group.is_some();
    if let Some(report) = report_group {
        content = content.child(report);
    }
    let legacy_fence_count = count_legacy_a2ui_fences(&blocks);
    let mut a2ui_fence_seen = 0usize;
    let mut a2ui_sentinel_seen = 0usize;
    for (b_ix, block) in blocks.iter().enumerate() {
        match block {
            MessageBlock::Prose(prose) => {
                let (styled, links) = render_inline_markdown_with_links(
                    prose,
                    palette,
                    rgb(palette.fg),
                    md_style.code_bg,
                );
                content = content.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .max_w_full()
                        .text_size(px(md_style.text_size_px))
                        .line_height(px(md_style.line_height_px))
                        .text_color(rgb(palette.fg))
                        .child(
                            SelectableText::new(
                                md_ctx.next_block_id(),
                                styled,
                                selection.clone(),
                                focus_handle.clone(),
                                palette.mode,
                            )
                            .with_links(links, Some(on_click_link.clone())),
                        ),
                );
            }
            MessageBlock::Heading { level, text } => {
                content = content.child(render_markdown_heading_block(
                    *level,
                    text,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::BulletList { ordered, items } => {
                content = content.child(render_markdown_list_block(
                    *ordered,
                    items,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Blockquote(quote) => {
                content = content.child(render_markdown_blockquote_block(
                    quote,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Table { headers, rows } => {
                content = content.child(render_markdown_table_block(
                    ("thread-md-table", ix * 1000 + b_ix),
                    headers,
                    rows,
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
                    let fence_index = a2ui_fence_seen;
                    a2ui_fence_seen += 1;
                    let block_id = inline_a2ui_block_id(&item.id, fence_index);
                    if crate::ui_components::nara::should_hide_inline_a2ui_block(
                        &a2ui_ctx.hidden_express_keys,
                        &item.id,
                        &block_id,
                    ) {
                        continue;
                    }
                    if is_streaming_item && !*closed {
                        let card_state = resolve_inline_card_fallback_state(
                            true, false, false, false, false, false,
                        );
                        if card_state.is_pending() {
                            content = content
                                .child(render_note_panel(palette).child(card_state.label_ko()));
                        }
                        continue;
                    }
                    if a2ui_ctx.pending_block_id.as_deref() == Some(block_id.as_str()) {
                        content = content.child(
                            div()
                                .w_full()
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s1))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("전송 중"),
                        );
                        continue;
                    }
                    if let Some(status_label) = a2ui_ctx.submitted_labels.get(&block_id) {
                        content = content.child(
                            div()
                                .w_full()
                                .px(px(space::S3_5U))
                                .py(px(space::S2_5U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s1))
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
                                        .child(status_label.clone()),
                                ),
                        );
                        continue;
                    }
                    if a2ui_ctx.has_later_user_message {
                        content = content.child(
                            div()
                                .w_full()
                                .px(px(space::S3_5U))
                                .py(px(space::S2_5U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s1))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .flex()
                                .items_center()
                                .gap(px(space::S2U))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("응답 완료"),
                        );
                        continue;
                    }
                    if let Some(ResolvedInlineA2UiBlock {
                        block: a2ui_block,
                        choice_surface,
                    }) = resolve_host_inline_a2ui_block(core_genui_blocks, fence_index)
                    {
                        let on_toggle = if a2ui_ctx.can_toggle {
                            let toggle_tx = a2ui_ctx.tx.clone();
                            let toggle_session_id = a2ui_ctx.session_id.clone();
                            Some(
                                Arc::new(move |bid: String, toggle_id: String, enabled: bool| {
                                    let _ = toggle_tx.try_send(A2UiThreadAction::Toggle {
                                        session_id: toggle_session_id.clone(),
                                        block_id: bid,
                                        toggle_id,
                                        enabled,
                                    });
                                }) as GenUiToggleHandler,
                            )
                        } else {
                            None
                        };
                        let (on_submit_form, on_select_choice) = if a2ui_ctx.can_answer() {
                            let form_tx = a2ui_ctx.tx.clone();
                            let form_session_id = a2ui_ctx.session_id.clone();
                            let form_title = a2ui_block.title.clone();
                            let form_fields = a2ui_block.fields();
                            let on_submit_form: GenUiFormSubmitHandler =
                                Arc::new(move |bid: String, values: HashMap<String, String>| {
                                    let _ = form_tx.try_send(A2UiThreadAction::SubmitForm {
                                        session_id: form_session_id.clone(),
                                        block_id: bid,
                                        title: form_title.clone(),
                                        fields: form_fields.clone(),
                                        values,
                                    });
                                });
                            let choice_tx = a2ui_ctx.tx.clone();
                            let choice_session_id = a2ui_ctx.session_id.clone();
                            let choice_options = a2ui_block.options();
                            let on_select_choice: GenUiChoiceHandler =
                                Arc::new(move |bid: String, option_id: String| {
                                    let label = choice_submit_label(&choice_options, &option_id);
                                    let _ = choice_tx.try_send(A2UiThreadAction::SelectChoice {
                                        session_id: choice_session_id.clone(),
                                        block_id: bid,
                                        label,
                                    });
                                });
                            (Some(on_submit_form), Some(on_select_choice))
                        } else {
                            (None, None)
                        };
                        let callbacks = GenUiCallbacks {
                            on_submit_form,
                            on_select_choice,
                            on_toggle,
                        };
                        let mut ctx = GenUiRenderContext::new("Nara", palette, &callbacks);
                        ctx.scope_key = Some(&a2ui_ctx.scope_key);
                        ctx.core_choice_surface = choice_surface;
                        ctx.provenance = BlockProvenance::HostStored;
                        ctx.confirm_choice = true;
                        ctx.banner_override = Some(match a2ui_block.kind {
                            GenUiKind::Form => {
                                "모델이 제안한 입력 카드 · 보내면 대화 메시지로 전송됩니다"
                            }
                            GenUiKind::ToggleGroup => {
                                "모델이 제안한 설정 카드 · 누르면 바로 전환됩니다"
                            }
                            _ => {
                                "모델이 제안한 선택 카드 · 고른 뒤 선택을 누르면 대화 메시지로 전송됩니다"
                            }
                        });
                        ctx.toggle_overrides = a2ui_ctx.toggle_overrides.get(&block_id);
                        if a2ui_ctx.can_answer() {
                            let err_tx = a2ui_ctx.tx.clone();
                            let err_session_id = a2ui_ctx.session_id.clone();
                            ctx.on_form_validation_error =
                                Some(Arc::new(move |message: String| {
                                    let _ = err_tx.try_send(A2UiThreadAction::ValidationError {
                                        session_id: err_session_id.clone(),
                                        message,
                                    });
                                }));
                        }
                        ctx.layout_probe = a2ui_ctx.layout_probe.clone();
                        ctx.click_probe = a2ui_ctx.click_probe.clone();
                        content = content.child(render_genui_block(a2ui_block, &ctx));
                        continue;
                    }
                    if is_streaming_item {
                        let card_state = resolve_inline_card_fallback_state(
                            true, *closed, false, false, false, false,
                        );
                        content =
                            content.child(render_note_panel(palette).child(card_state.label_ko()));
                        continue;
                    }
                    let is_reported = has_report
                        && core_genui_blocks.iter().any(|entry| {
                            entry.fence_index() == fence_index
                                && is_inline_report_entry(entry.source())
                        });
                    if !is_reported {
                        content = content.child(render_unstored_card(code, palette));
                    }
                    continue;
                }

                let mut code_box = div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .overflow_hidden();

                if let Some(language) = lang {
                    code_box = code_box.child(
                        div()
                            .px(px(space::S3_5U))
                            .py(px(space::S1_5U))
                            .rounded_t(px(radius::LG - border::HAIRLINE))
                            .bg(rgb(palette.s1))
                            .border_b_1()
                            .border_color(rgba(palette.line))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg4))
                            .child(language.clone()),
                    );
                }

                let display_code = if code.is_empty() {
                    " ".to_string()
                } else {
                    code.clone()
                };
                let block_id = md_ctx.next_block_id();
                let code_lines = div()
                    .id(("thread-code-scroll", block_id))
                    .w_full()
                    .min_w_0()
                    .overflow_x_scroll()
                    .px(px(space::S3_5U))
                    .py(px(space::S3U))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::legacy::T12))
                    .line_height(px(type_scale::legacy::LH_19_5))
                    .text_color(rgb(palette.fg2))
                    .child(SelectableText::new(
                        block_id,
                        StyledText::new(display_code),
                        selection.clone(),
                        focus_handle.clone(),
                        palette.mode,
                    ));

                content = content.child(code_box.child(code_lines));
            }
            MessageBlock::A2UiSentinel { raw, closed } => {
                let fence_index = legacy_fence_count + a2ui_sentinel_seen;
                a2ui_sentinel_seen += 1;
                let block_id = inline_a2ui_block_id(&item.id, fence_index);
                if crate::ui_components::nara::should_hide_inline_a2ui_block(
                    &a2ui_ctx.hidden_express_keys,
                    &item.id,
                    &block_id,
                ) {
                    continue;
                }
                if is_streaming_item && !*closed {
                    let card_state =
                        resolve_inline_card_fallback_state(true, false, false, false, false, false);
                    content =
                        content.child(render_note_panel(palette).child(card_state.label_ko()));
                    continue;
                }
                if let Some((resolved, mode)) = resolve_session_sentinel_card(
                    *closed,
                    core_genui_blocks,
                    fence_index,
                    a2ui_ctx.can_answer(),
                    a2ui_ctx.can_toggle,
                ) {
                    if a2ui_ctx.pending_block_id.as_deref() == Some(block_id.as_str()) {
                        content = content.child(
                            div()
                                .w_full()
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s1))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("전송 중"),
                        );
                        continue;
                    }
                    if let Some(status_label) = a2ui_ctx.submitted_labels.get(&block_id) {
                        content = content.child(
                            div()
                                .w_full()
                                .px(px(space::S3_5U))
                                .py(px(space::S2_5U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s1))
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
                                        .child(status_label.clone()),
                                ),
                        );
                        continue;
                    }
                    let ResolvedInlineA2UiBlock {
                        block: a2ui_block,
                        choice_surface,
                    } = resolved;
                    let (on_submit_form, on_select_choice, on_toggle) = match mode {
                        SentinelCardMode::Interactive { allow_toggle } => {
                            let on_toggle = if allow_toggle {
                                let toggle_tx = a2ui_ctx.tx.clone();
                                let toggle_session_id = a2ui_ctx.session_id.clone();
                                Some(Arc::new(
                                    move |bid: String, toggle_id: String, enabled: bool| {
                                        let _ = toggle_tx.try_send(A2UiThreadAction::Toggle {
                                            session_id: toggle_session_id.clone(),
                                            block_id: bid,
                                            toggle_id,
                                            enabled,
                                        });
                                    },
                                ) as GenUiToggleHandler)
                            } else {
                                None
                            };
                            let form_tx = a2ui_ctx.tx.clone();
                            let form_session_id = a2ui_ctx.session_id.clone();
                            let form_title = a2ui_block.title.clone();
                            let form_fields = a2ui_block.fields();
                            let on_submit_form: GenUiFormSubmitHandler =
                                Arc::new(move |bid: String, values: HashMap<String, String>| {
                                    let _ = form_tx.try_send(A2UiThreadAction::SubmitForm {
                                        session_id: form_session_id.clone(),
                                        block_id: bid,
                                        title: form_title.clone(),
                                        fields: form_fields.clone(),
                                        values,
                                    });
                                });
                            let choice_tx = a2ui_ctx.tx.clone();
                            let choice_session_id = a2ui_ctx.session_id.clone();
                            let choice_options = a2ui_block.options();
                            let on_select_choice: GenUiChoiceHandler =
                                Arc::new(move |bid: String, option_id: String| {
                                    let label = choice_submit_label(&choice_options, &option_id);
                                    let _ = choice_tx.try_send(A2UiThreadAction::SelectChoice {
                                        session_id: choice_session_id.clone(),
                                        block_id: bid,
                                        label,
                                    });
                                });
                            (Some(on_submit_form), Some(on_select_choice), on_toggle)
                        }
                        SentinelCardMode::ReadOnly => (None, None, None),
                    };
                    let callbacks = GenUiCallbacks {
                        on_submit_form,
                        on_select_choice,
                        on_toggle,
                    };
                    let mut ctx = GenUiRenderContext::new("Nara", palette, &callbacks);
                    ctx.scope_key = Some(&a2ui_ctx.scope_key);
                    ctx.core_choice_surface = choice_surface;
                    ctx.provenance = BlockProvenance::HostStored;
                    ctx.confirm_choice = true;
                    ctx.banner_override = Some(match a2ui_block.kind {
                        GenUiKind::Form => {
                            "모델이 제안한 입력 카드 · 보내면 대화 메시지로 전송됩니다"
                        }
                        GenUiKind::ToggleGroup => {
                            "모델이 제안한 설정 카드 · 누르면 바로 전환됩니다"
                        }
                        GenUiKind::ChoiceList => {
                            "모델이 제안한 선택 카드 · 고른 뒤 선택을 누르면 대화 메시지로 전송됩니다"
                        }
                        _ => "모델이 제안한 요약 카드",
                    });
                    ctx.toggle_overrides = a2ui_ctx.toggle_overrides.get(&block_id);
                    if matches!(mode, SentinelCardMode::Interactive { .. }) {
                        let err_tx = a2ui_ctx.tx.clone();
                        let err_session_id = a2ui_ctx.session_id.clone();
                        ctx.on_form_validation_error = Some(Arc::new(move |message: String| {
                            let _ = err_tx.try_send(A2UiThreadAction::ValidationError {
                                session_id: err_session_id.clone(),
                                message,
                            });
                        }));
                    }
                    ctx.layout_probe = a2ui_ctx.layout_probe.clone();
                    ctx.click_probe = a2ui_ctx.click_probe.clone();
                    content = content.child(render_genui_block(a2ui_block, &ctx));
                    continue;
                }
                if is_streaming_item {
                    let card_state = resolve_inline_card_fallback_state(
                        true, *closed, false, false, false, false,
                    );
                    content =
                        content.child(render_note_panel(palette).child(card_state.label_ko()));
                    continue;
                }
                content = content.child(render_unstored_card(raw, palette));
            }
        }
    }

    let media_refs = extract_chat_media_references(&item.body);
    if !media_refs.images.is_empty() {
        content = content.child(render_chat_image_gallery(
            "thread-assistant-img-card",
            ix,
            &media_refs.images,
            palette,
            media_callbacks.on_open_image_preview.clone(),
        ));
    }
    if !media_refs.loopback_urls.is_empty() {
        content = content.child(render_chat_loopback_links(
            "thread-assistant-loopback-link",
            ix,
            &media_refs.loopback_urls,
            palette,
            media_callbacks.on_open_loopback_url.clone(),
        ));
    }

    if let Some(meta) = &item.meta
        && !meta.is_empty()
    {
        content = content.child(
            div()
                .flex_shrink_0()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::legacy::T10_5))
                .text_color(rgb(palette.fg4))
                .child(meta.clone()),
        );
    }
    if let Some(evidence) = evidence_row {
        content = content.child(evidence);
    }

    let ctx_body = item.body.clone();
    let ctx_id = item.id.clone();
    centered_reading_row(
        div()
            .id(("thread-assistant", ix))
            .w_full()
            .min_w_0()
            .max_w_full()
            .py(px(space::S2_5U))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                let body = ctx_body.clone();
                let id = ctx_id.clone();
                let pos = event.position;
                pane.update(cx, |this, cx| {
                    this.focus_handle.focus(window);
                    this.context_menu = Some(ContextMenuTarget {
                        position: pos,
                        message_text: body,
                        item_id: id,
                    });
                    cx.notify();
                });
            })
            .child(content),
    )
    .into_any_element()
}

pub(crate) fn format_transcript_items(
    items: &[ThreadItemView],
    completion_checks_available: bool,
    display_lang: crate::ui_components::nara::NaraDisplayLang,
) -> String {
    let mut lines = Vec::new();
    for item in items {
        if item.role_kind == ThreadRoleKind::HookSummary {
            continue;
        }
        if let ThreadRoleKind::CompletionCheck(check) = &item.role_kind {
            if !completion_checks_available {
                continue;
            }
            let speaker = completion_check::title(check, display_lang);
            let body = completion_check::plain_text(check, display_lang);
            lines.push(format!("[{speaker}]\n{body}"));
            continue;
        }
        let body = item.body.trim();
        if body.is_empty() {
            continue;
        }
        let speaker = match item.role_kind {
            ThreadRoleKind::User => "나",
            ThreadRoleKind::Assistant => "에이전트",
            _ => item.badge.as_str(),
        };
        lines.push(format!("[{speaker}]\n{body}"));
    }
    lines.join("\n\n")
}

fn is_visible_thread_item(item: &ThreadItemView) -> bool {
    is_visible_thread_item_for(item, false)
}

fn is_visible_thread_item_for(item: &ThreadItemView, show_completion_checks: bool) -> bool {
    match item.role_kind {
        ThreadRoleKind::HookSummary | ThreadRoleKind::Tool => false,
        ThreadRoleKind::CompletionCheck(_) => show_completion_checks,
        _ => true,
    }
}

#[cfg(test)]
fn visible_thread_item_count(items: &[ThreadItemView]) -> usize {
    visible_thread_item_count_for(items, false)
}

pub(crate) fn visible_thread_item_count_for(
    items: &[ThreadItemView],
    show_completion_checks: bool,
) -> usize {
    items
        .iter()
        .filter(|item| is_visible_thread_item_for(item, show_completion_checks))
        .count()
}

#[cfg(test)]
fn visible_thread_item_at(
    items: &[ThreadItemView],
    visible_ix: usize,
) -> Option<(usize, &ThreadItemView)> {
    visible_thread_item_at_for(items, visible_ix, false)
}

fn visible_thread_item_at_for(
    items: &[ThreadItemView],
    visible_ix: usize,
    show_completion_checks: bool,
) -> Option<(usize, &ThreadItemView)> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| is_visible_thread_item_for(item, show_completion_checks))
        .nth(visible_ix)
}

#[cfg(test)]
fn search_matching_thread_indices(items: &[ThreadItemView], query: &str) -> Vec<usize> {
    search_matching_thread_indices_for(
        items,
        query,
        false,
        crate::ui_components::nara::NaraDisplayLang::Ko,
    )
}

fn search_matching_thread_indices_for(
    items: &[ThreadItemView],
    query: &str,
    show_completion_checks: bool,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> Vec<usize> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            if !is_visible_thread_item_for(item, show_completion_checks) {
                return false;
            }
            match &item.role_kind {
                ThreadRoleKind::CompletionCheck(check) => {
                    matches_chat_search(query, completion_check::title(check, lang))
                        || matches_chat_search(query, &completion_check::plain_text(check, lang))
                }
                _ => {
                    matches_chat_search(query, &item.body)
                        || matches_chat_search(query, &item.badge)
                }
            }
        })
        .map(|(ix, _)| ix)
        .collect()
}

pub(crate) fn thread_mention_name(candidate: &BotMentionCandidate, home: bool) -> &str {
    if home && !candidate.slug.trim().is_empty() {
        &candidate.slug
    } else {
        candidate.mention_name()
    }
}

const QUEUE_READ_ONLY_REASON_KO: &str =
    "읽기 전용 상태에서는 메시지를 대기열에 넣을 수 없어요. 작성한 내용은 그대로 남겨 뒀어요.";
const QUEUE_OFFLINE_REASON_KO: &str = "서버와 연결되지 않았어요. 작성한 내용은 그대로 남겨 뒀어요.";
const QUEUE_LOADING_REASON_KO: &str =
    "대화를 불러오는 중이라 지금은 메시지를 보낼 수 없어요. 작성한 내용은 그대로 남겨 뒀어요.";
const QUEUE_HINT_READY_KO: &str = "Enter로 대기열에 추가할 수 있습니다.";
const QUEUE_HINT_SENDING_KO: &str = "메시지를 보내는 중입니다.";
const QUEUE_HINT_WAIT_KO: &str = "응답이 끝나면 보낼 수 있습니다.";
const QUEUE_SEND_TOOLTIP_KO: &str = "대기열에 추가";
const QUEUE_PRESERVED_ON_STOP_REASON_KO: &str =
    "중단되어 실행하지 않은 대기 메시지예요. 필요하면 다시 보내세요.";
const QUEUE_PRESERVED_ON_STOP_REASON_EN: &str =
    "This queued message was stopped before running. Resend it if needed.";

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingQueuedSnapshot {
    send_id: u64,
    client_message_id: Option<String>,
    text: String,
    attachment_names: Vec<String>,
    accepted_at_queue_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreservedQueueKey {
    server_id: Option<String>,
    client_message_id: Option<String>,
    text: String,
    attachment_names: Vec<String>,
}

fn apply_queued_failure_stop_guard(
    active_matches_origin: bool,
    failed: bool,
    was_queued_send: bool,
    pending_stop_after_send: &mut bool,
) {
    if active_matches_origin && failed && was_queued_send {
        *pending_stop_after_send = false;
    }
}

fn format_preserved_queue_reason(
    lang: crate::ui_components::nara::NaraDisplayLang,
    attachment_names: &[String],
    has_attachments: bool,
) -> String {
    let base = match lang {
        crate::ui_components::nara::NaraDisplayLang::Ko => QUEUE_PRESERVED_ON_STOP_REASON_KO,
        crate::ui_components::nara::NaraDisplayLang::En => QUEUE_PRESERVED_ON_STOP_REASON_EN,
    };
    if !has_attachments {
        return base.to_string();
    }
    let names = if attachment_names.is_empty() {
        String::new()
    } else {
        format!(": {}", attachment_names.join(", "))
    };
    match lang {
        crate::ui_components::nara::NaraDisplayLang::Ko => {
            format!("{base}\n첨부 파일은 다시 첨부해 주세요{names}")
        }
        crate::ui_components::nara::NaraDisplayLang::En => {
            format!("{base}\nPlease re-attach files{names}")
        }
    }
}

fn preserve_queued_messages(
    queued_messages: &[QueuedMessageRecord],
    pending_snapshots: &mut Vec<PendingQueuedSnapshot>,
    preserved_ids: &mut HashSet<String>,
    preserved_keys: &mut std::collections::BTreeMap<u64, PreservedQueueKey>,
    origin: &Origin,
    outbox: &mut SendOutbox,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> usize {
    let mut preserved_count = 0;
    for qm in queued_messages {
        if qm.is_held() || preserved_ids.contains(&qm.id) {
            continue;
        }
        let text = qm.text();
        let has_attachments = qm.has_attachments();
        if text.trim().is_empty() && !has_attachments {
            continue;
        }
        let att_names = qm.attachment_names();
        let reason = format_preserved_queue_reason(lang, &att_names, has_attachments);
        let failure = if has_attachments {
            SendFailure::Files(reason)
        } else {
            SendFailure::Rejected(reason)
        };
        if let Some(outbox_id) =
            outbox.record_preserved_with_failure(origin.clone(), text.to_string(), failure)
        {
            preserved_ids.insert(qm.id.clone());
            preserved_keys.insert(
                outbox_id,
                PreservedQueueKey {
                    server_id: Some(qm.id.clone()),
                    client_message_id: qm.client_message_id().map(ToOwned::to_owned),
                    text: text.to_string(),
                    attachment_names: att_names,
                },
            );
            preserved_count += 1;
        }
    }
    for snap in pending_snapshots.drain(..) {
        let dedup_key = format!("pending:{}", snap.send_id);
        if preserved_ids.contains(&dedup_key) {
            continue;
        }
        let has_attachments = !snap.attachment_names.is_empty();
        if snap.text.trim().is_empty() && !has_attachments {
            continue;
        }
        let reason = format_preserved_queue_reason(lang, &snap.attachment_names, has_attachments);
        let failure = if has_attachments {
            SendFailure::Files(reason)
        } else {
            SendFailure::Rejected(reason)
        };
        if let Some(outbox_id) =
            outbox.record_preserved_with_failure(origin.clone(), snap.text.clone(), failure)
        {
            preserved_ids.insert(dedup_key);
            preserved_keys.insert(
                outbox_id,
                PreservedQueueKey {
                    server_id: None,
                    client_message_id: snap.client_message_id,
                    text: snap.text,
                    attachment_names: snap.attachment_names,
                },
            );
            preserved_count += 1;
        }
    }
    preserved_count
}

fn queued_content_matches(
    server: &QueuedMessageRecord,
    client_message_id: Option<&str>,
    text: &str,
    attachment_names: &[String],
    allow_content_fallback: bool,
) -> bool {
    let server_cid = server.client_message_id();
    if let (Some(a), Some(b)) = (client_message_id, server_cid) {
        return a == b;
    }
    allow_content_fallback
        && server.text().trim() == text.trim()
        && server.attachment_names() == attachment_names
}

fn reconcile_queue_snapshot_and_recovery(
    msgs: &[QueuedMessageRecord],
    pending_snapshots: &mut Vec<PendingQueuedSnapshot>,
    preserved_keys: &mut std::collections::BTreeMap<u64, PreservedQueueKey>,
    preserved_ids: &mut HashSet<String>,
    outbox: &mut SendOutbox,
    loaded_seq: Option<u64>,
    queue_stop_pending: bool,
) {
    for qm in msgs {
        if let Some(pos) = pending_snapshots.iter().position(|snap| {
            queued_content_matches(
                qm,
                snap.client_message_id.as_deref(),
                &snap.text,
                &snap.attachment_names,
                true,
            )
        }) {
            pending_snapshots.remove(pos);
        }
    }
    if queue_stop_pending {
        return;
    }
    if let Some(seq) = loaded_seq {
        pending_snapshots.retain(|snap| seq <= snap.accepted_at_queue_seq);
    }
    let stale_recovery_ids: Vec<(u64, String, bool)> = preserved_keys
        .iter()
        .filter_map(|(outbox_id, key)| {
            let matched = msgs.iter().find(|qm| {
                if key.server_id.as_deref() == Some(qm.id.as_str()) {
                    return true;
                }
                queued_content_matches(
                    qm,
                    key.client_message_id.as_deref(),
                    &key.text,
                    &key.attachment_names,
                    key.server_id.is_none(),
                )
            })?;
            Some((*outbox_id, matched.id.clone(), matched.is_held()))
        })
        .collect();
    for (outbox_id, server_id, is_held) in stale_recovery_ids {
        preserved_keys.remove(&outbox_id);
        outbox.entries.remove(&outbox_id);
        if !is_held {
            preserved_ids.remove(&server_id);
        }
    }
}

fn should_queue_send_during_active_turn(chat: &Chat, session_status: &str) -> bool {
    matches!(chat, Chat::Existing(_)) && can_interrupt_session(session_status)
}

fn resolve_queue_blocked_reason(
    archived: bool,
    archive_notice: &'static str,
    draft_scope_locked: bool,
    connected: bool,
    controls_ready: bool,
    new_task_draft: bool,
    model_available: bool,
) -> Option<&'static str> {
    if archived {
        Some(archive_notice)
    } else if draft_scope_locked {
        Some(QUEUE_READ_ONLY_REASON_KO)
    } else if !connected {
        Some(QUEUE_OFFLINE_REASON_KO)
    } else if !controls_ready && !new_task_draft {
        Some(QUEUE_LOADING_REASON_KO)
    } else if !model_available {
        Some(crate::model_picker::RESELECT_MODEL_KO)
    } else {
        None
    }
}

fn is_composer_send_enabled(
    lookup: bool,
    can_send: bool,
    has_draft: bool,
    turn_active: bool,
    running: bool,
    sending: bool,
) -> bool {
    lookup || (can_send && has_draft && !sending && (!turn_active || running))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LimitResumeBannerView {
    pub scheduled: bool,
    pub badge: &'static str,
    pub message: String,
}

fn format_remaining_duration(
    delta_secs: i64,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> String {
    let total_mins = delta_secs / 60;
    if total_mins < 1 {
        return match lang {
            crate::ui_components::nara::NaraDisplayLang::Ko => "1분 미만 후".to_string(),
            crate::ui_components::nara::NaraDisplayLang::En => "in under 1m".to_string(),
        };
    }
    if total_mins < 60 {
        return match lang {
            crate::ui_components::nara::NaraDisplayLang::Ko => format!("{total_mins}분 후"),
            crate::ui_components::nara::NaraDisplayLang::En => format!("in {total_mins}m"),
        };
    }
    let total_hours = total_mins / 60;
    let rem_mins = total_mins % 60;
    if total_hours < 24 {
        return match (lang, rem_mins > 0) {
            (crate::ui_components::nara::NaraDisplayLang::Ko, true) => {
                format!("{total_hours}시간 {rem_mins}분 후")
            }
            (crate::ui_components::nara::NaraDisplayLang::Ko, false) => {
                format!("{total_hours}시간 후")
            }
            (crate::ui_components::nara::NaraDisplayLang::En, true) => {
                format!("in {total_hours}h {rem_mins}m")
            }
            (crate::ui_components::nara::NaraDisplayLang::En, false) => {
                format!("in {total_hours}h")
            }
        };
    }
    let days = total_hours / 24;
    let rem_hours = total_hours % 24;
    match (lang, rem_hours > 0) {
        (crate::ui_components::nara::NaraDisplayLang::Ko, true) => {
            format!("{days}일 {rem_hours}시간 후")
        }
        (crate::ui_components::nara::NaraDisplayLang::Ko, false) => format!("{days}일 후"),
        (crate::ui_components::nara::NaraDisplayLang::En, true) => {
            format!("in {days}d {rem_hours}h")
        }
        (crate::ui_components::nara::NaraDisplayLang::En, false) => format!("in {days}d"),
    }
}

pub(crate) fn format_resets_at_note(
    raw: &str,
    now_secs: i64,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> Option<String> {
    let trimmed = raw.trim();
    let instant = chrono::DateTime::parse_from_rfc3339(trimmed).ok()?;
    let label = crate::ui_components::quota_reset_label(trimmed, None)?;
    let delta = instant.timestamp() - now_secs;
    if delta > 0 {
        let remaining = format_remaining_duration(delta, lang);
        Some(match lang {
            crate::ui_components::nara::NaraDisplayLang::Ko => {
                format!("초기화 시각: {label} ({remaining})")
            }
            crate::ui_components::nara::NaraDisplayLang::En => {
                format!("Resets at {label} ({remaining})")
            }
        })
    } else {
        Some(match lang {
            crate::ui_components::nara::NaraDisplayLang::Ko => {
                format!("초기화 시각: {label} (지남)")
            }
            crate::ui_components::nara::NaraDisplayLang::En => {
                format!("Resets at {label} (passed)")
            }
        })
    }
}

pub(crate) fn format_error_row_reset_note(
    item_id: &str,
    item_role: &ThreadRoleKind,
    item_error_resets_at: &HashMap<String, String>,
    session_limit_resume: Option<&desk_protocol::LimitResume>,
    hidden: bool,
    now_secs: i64,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> Option<String> {
    if *item_role != ThreadRoleKind::Error || hidden {
        return None;
    }
    if session_limit_resume.is_some_and(|resume| resume.reason_code() == Some("account_changed")) {
        return None;
    }
    let raw = item_error_resets_at.get(item_id)?;
    format_resets_at_note(raw, now_secs, lang)
}

pub(crate) fn format_limit_resume_banner(
    resume: Option<&desk_protocol::LimitResume>,
    latest_turn_id: Option<&str>,
    latest_limit_resets_at: Option<&str>,
    session_archived: bool,
    turn_active: bool,
    now_secs: i64,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> Option<LimitResumeBannerView> {
    if session_archived || turn_active {
        return None;
    }
    let resume = resume?;
    if !resume.matches_turn(latest_turn_id) {
        return None;
    }
    if let Some(resume_at) = resume.scheduled_resume_at() {
        let instant = chrono::DateTime::parse_from_rfc3339(resume_at).ok()?;
        let label = crate::ui_components::quota_reset_label(resume_at, None)?;
        let delta = instant.timestamp() - now_secs;
        let suffix = if delta > 0 {
            format!(" ({})", format_remaining_duration(delta, lang))
        } else {
            String::new()
        };
        let (badge, message) = match lang {
            crate::ui_components::nara::NaraDisplayLang::Ko => (
                "자동 이어 하기 예약됨",
                format!("Nara를 켜 두면 {label}에 저절로 이어서 해요.{suffix}"),
            ),
            crate::ui_components::nara::NaraDisplayLang::En => (
                "Auto-continue scheduled",
                format!("Continues automatically at {label} while Nara is running.{suffix}"),
            ),
        };
        return Some(LimitResumeBannerView {
            scheduled: true,
            badge,
            message,
        });
    }
    let reason = crate::ui_components::nara::NaraLimitResumeReason::from_wire(resume.reason_code());
    let reason_text = reason.message(lang);
    let usable_prefix = if !matches!(
        reason,
        crate::ui_components::nara::NaraLimitResumeReason::ResetUnknown
            | crate::ui_components::nara::NaraLimitResumeReason::AccountChanged
    ) && let Some(raw_reset) = latest_limit_resets_at.map(str::trim)
        && let Ok(reset_dt) = chrono::DateTime::parse_from_rfc3339(raw_reset)
        && reset_dt.timestamp() > now_secs
        && let Some(label) = crate::ui_components::quota_reset_label(raw_reset, None)
    {
        match lang {
            crate::ui_components::nara::NaraDisplayLang::Ko => {
                format!("{label}에 다시 쓸 수 있어요. ")
            }
            crate::ui_components::nara::NaraDisplayLang::En => {
                format!("Available again at {label}. ")
            }
        }
    } else {
        String::new()
    };
    let badge = match lang {
        crate::ui_components::nara::NaraDisplayLang::Ko => "자동 이어 하기 예약 안 됨",
        crate::ui_components::nara::NaraDisplayLang::En => "Auto-continue not scheduled",
    };
    Some(LimitResumeBannerView {
        scheduled: false,
        badge,
        message: format!("{usable_prefix}{reason_text}"),
    })
}

fn render_limit_resume_banner(
    banner: &LimitResumeBannerView,
    palette: &'static ThemePalette,
) -> gpui::Stateful<Div> {
    let (badge_fg, card_bg, card_border) = if banner.scheduled {
        (
            Hsla::from(rgb(palette.fg)),
            Hsla::from(rgb(palette.s2)),
            Hsla::from(rgba(palette.line)),
        )
    } else {
        let (fg, bg, border) = danger_pill_colors(palette);
        (Hsla::from(fg), Hsla::from(bg), Hsla::from(border))
    };
    let icon = if banner.scheduled {
        IconName::History
    } else {
        IconName::Alert
    };
    div()
        .id("thread-limit-resume-banner")
        .w_full()
        .min_w_0()
        .px(px(space::S3_5U))
        .py(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(card_bg)
        .border_1()
        .border_color(card_border)
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(badge_fg)
                .child(icon_svg(icon, 13.0, badge_fg))
                .child(banner.badge),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(type_scale::legacy::T12))
                .line_height(px(type_scale::legacy::LH_19))
                .text_color(rgb(palette.fg))
                .child(banner.message.clone()),
        )
}

pub(crate) fn capture_start_with_draft_autonomy(
    capture_start: &dyn Fn() -> StartSessionRequest,
    draft_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
) -> StartSessionRequest {
    let mut req = capture_start();
    req.autonomy = draft_autonomy.map(|level| level.slug().to_string());
    req
}

pub(crate) fn resolve_permission_levels_from(
    is_draft: bool,
    draft_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    session_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    session_effective_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    default_autonomy: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    owner_autonomy_cap: Option<crate::ui_components::nara::NaraAutonomyLevel>,
) -> (
    crate::ui_components::nara::NaraAutonomyLevel,
    crate::ui_components::nara::NaraAutonomyLevel,
) {
    let level = if is_draft {
        draft_autonomy.or(default_autonomy)
    } else {
        session_autonomy.or(default_autonomy)
    }
    .unwrap_or(crate::ui_components::nara::NaraAutonomyLevel::Supervised);
    let effective = if is_draft {
        if let Some(cap) = owner_autonomy_cap
            && level.rank() > cap.rank()
        {
            cap
        } else {
            level
        }
    } else {
        session_effective_autonomy.unwrap_or(level)
    };
    (level, effective)
}

pub(crate) fn apply_permission_selection_to_fields(
    is_draft: bool,
    next_level: crate::ui_components::nara::NaraAutonomyLevel,
    owner_autonomy_cap: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    draft_autonomy: &mut Option<crate::ui_components::nara::NaraAutonomyLevel>,
    session_autonomy: &mut Option<crate::ui_components::nara::NaraAutonomyLevel>,
    session_requested_autonomy: &mut Option<crate::ui_components::nara::NaraAutonomyLevel>,
    session_effective_autonomy: &mut Option<crate::ui_components::nara::NaraAutonomyLevel>,
    permission_error: &mut Option<String>,
) {
    *permission_error = None;
    if is_draft {
        *draft_autonomy = Some(next_level);
    } else {
        *session_autonomy = Some(next_level);
        *session_requested_autonomy = Some(next_level);
        *session_effective_autonomy = Some(
            if let Some(cap) = owner_autonomy_cap
                && next_level.rank() > cap.rank()
            {
                cap
            } else {
                next_level
            },
        );
    }
}

pub fn format_thread_autonomy_notice(
    displayed: crate::ui_components::nara::NaraAutonomyLevel,
    requested: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    effective: Option<crate::ui_components::nara::NaraAutonomyLevel>,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> (&'static str, Option<String>) {
    let label = effective.unwrap_or(displayed).label(lang);
    let capped_note = match (requested, effective) {
        (Some(req), Some(eff)) if eff.rank() < req.rank() => Some(match lang {
            crate::ui_components::nara::NaraDisplayLang::Ko => {
                format!("요청: {} · 제한 적용", req.label(lang))
            }
            crate::ui_components::nara::NaraDisplayLang::En => {
                format!("Requested: {} · Capped", req.label(lang))
            }
        }),
        _ => None,
    };
    (label, capped_note)
}

fn composer_turn_hint(
    has_draft: bool,
    turn_active: bool,
    lookup: bool,
    running: bool,
    sending: bool,
    can_send: bool,
    blocked_reason: Option<&str>,
) -> Option<&str> {
    if !has_draft || !turn_active || lookup {
        None
    } else if running && !sending {
        if can_send {
            Some(QUEUE_HINT_READY_KO)
        } else {
            blocked_reason
        }
    } else if sending {
        Some(QUEUE_HINT_SENDING_KO)
    } else {
        Some(QUEUE_HINT_WAIT_KO)
    }
}

fn sync_working_tracker_for_active_turn(
    was_active: bool,
    now: Instant,
    working_started_at: &mut Option<Instant>,
    working_last_activity_at: &mut Option<Instant>,
    working_progress: &mut ThreadTurnProgressTracker,
) {
    if !was_active && !working_progress.has_active_progress() {
        *working_started_at = Some(now);
        *working_last_activity_at = Some(now);
        working_progress.begin_turn();
        return;
    }
    if working_started_at.is_none() {
        *working_started_at = Some(now);
    }
    if working_last_activity_at.is_none() {
        *working_last_activity_at = Some(now);
    }
}

fn restore_failed_queued_draft(
    draft_scope_locked: bool,
    queue_editing: bool,
    has_recall: bool,
    composer: &mut ComposerBuffer,
    pending_attachments: &mut Vec<ComposerAttachment>,
    text: &str,
    files: &[ComposerAttachment],
) -> bool {
    if draft_scope_locked
        || queue_editing
        || has_recall
        || composer.is_composing()
        || !composer.text().is_empty()
        || !pending_attachments.is_empty()
    {
        return false;
    }
    crate::project_home_starters::set_composer_text_cursor_end(composer, text);
    *pending_attachments = files.to_vec();
    true
}

fn is_composer_turn_stoppable(controls_ready: bool, session_status: &str, sending: bool) -> bool {
    controls_ready
        && (can_interrupt_session(session_status) || (sending && can_stop_session(session_status)))
}

fn should_render_thread_composer_stop(
    lookup: bool,
    can_stop_turn: bool,
    draft_text: &str,
    has_attachments: bool,
) -> bool {
    !lookup && can_stop_turn && draft_text.trim().is_empty() && !has_attachments
}

fn first_appended_message<'a>(
    previous: &[ThreadItemView],
    next: &'a [ThreadItemView],
) -> Option<&'a ThreadItemView> {
    let established = |item: &ThreadItemView| {
        is_visible_thread_item(item)
            && (item.role_kind != ThreadRoleKind::Assistant || is_chat_message(item))
    };
    let last = previous
        .iter()
        .rfind(|item| is_chat_message(item))
        .or_else(|| previous.iter().rfind(|item| established(item)));
    let boundary = last.and_then(|last| {
        next.iter()
            .rposition(|item| item.id == last.id)
            .or_else(|| {
                let old_ids: HashSet<_> = previous
                    .iter()
                    .filter(|item| established(item))
                    .map(|item| item.id.as_str())
                    .collect();
                next.iter()
                    .rposition(|item| old_ids.contains(item.id.as_str()))
            })
    });
    next[boundary.map_or(0, |ix| ix + 1)..]
        .iter()
        .find(|item| is_chat_message(item))
}

fn is_chat_message(item: &ThreadItemView) -> bool {
    matches!(
        item.role_kind,
        ThreadRoleKind::User | ThreadRoleKind::Assistant
    ) && !item.body.trim().is_empty()
}

pub(crate) fn thread_list_has_top_overflow(active_list: &ListState, top: f32, bottom: f32) -> bool {
    let viewport_bounds = active_list.viewport_bounds();
    let viewport_h = f32::from(viewport_bounds.size.height);
    let item_count = active_list.item_count();
    let threshold = crate::theme::nara_layout::OVERFLOW_FADE_THRESHOLD_PX;
    if viewport_h <= crate::theme::nara_layout::ZERO_PX || item_count == 0 {
        return false;
    }
    if let Some(first_bounds) = active_list.bounds_for_item(0) {
        return f32::from(first_bounds.top()) + top < f32::from(viewport_bounds.top()) - threshold;
    }
    let logical_top = active_list.logical_scroll_top();
    if logical_top.item_ix == 0 {
        f32::from(logical_top.offset_in_item) > top + threshold
    } else if logical_top.item_ix < item_count {
        true
    } else {
        let content_h = (-f32::from(active_list.scroll_px_offset_for_scrollbar().y))
            .max(crate::theme::nara_layout::ZERO_PX);
        content_h + bottom > viewport_h + threshold
    }
}

fn update_thread_list<'a>(
    state: &ListState,
    previous: impl DoubleEndedIterator<Item = &'a ThreadItemView> + Clone,
    next: impl DoubleEndedIterator<Item = &'a ThreadItemView> + Clone,
) {
    let prefix = previous
        .clone()
        .zip(next.clone())
        .take_while(|(old, new)| old == new)
        .count();
    let old_count = state.item_count();
    let new_count = next.clone().count();
    if prefix == old_count && prefix == new_count {
        return;
    }
    let suffix = previous
        .clone()
        .rev()
        .zip(next.clone().rev())
        .take(old_count.min(new_count) - prefix)
        .take_while(|(old, new)| old == new)
        .count();
    let replaced = prefix..old_count - suffix;
    let anchor = state.logical_scroll_top();
    let new_anchor = if replaced.contains(&anchor.item_ix) {
        previous.clone().nth(anchor.item_ix).and_then(|row| {
            if let Some(item_ix) = next.clone().position(|candidate| candidate.id == row.id) {
                return Some(gpui::ListOffset { item_ix, ..anchor });
            }
            let positions: HashMap<_, _> = next
                .enumerate()
                .map(|(ix, item)| (item.id.as_str(), ix))
                .collect();
            let nearest = previous
                .clone()
                .skip(anchor.item_ix + 1)
                .find_map(|item| positions.get(item.id.as_str()))
                .or_else(|| {
                    previous
                        .rev()
                        .skip(old_count - anchor.item_ix)
                        .find_map(|item| positions.get(item.id.as_str()))
                });
            nearest.map(|&item_ix| gpui::ListOffset {
                item_ix,
                offset_in_item: px(0.),
            })
        })
    } else {
        None
    };
    state.splice(replaced, new_count - prefix - suffix);
    if let Some(anchor) = new_anchor {
        state.scroll_to(anchor);
    }
}

pub(crate) fn render_composer_stop_button<F>(
    button: gpui::Stateful<Div>,
    palette: &'static ThemePalette,
    on_click: F,
) -> gpui::Stateful<Div>
where
    F: Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
{
    let (bg, square_fg) = match palette.mode {
        ThemeMode::Dark => (rgb(palette.s3), rgb(palette.fg)),
        ThemeMode::Light => (rgb(palette.fg), rgb(palette.action_fg)),
    };
    button
        .bg(bg)
        .hover(|s| s.shadow(palette.lift_2()))
        .active(|s| s.shadow(palette.lift_1()))
        .shadow(palette.lift_1())
        .cursor_pointer()
        .on_click(on_click)
        .child(
            div()
                .size(px(space::S2_5U))
                .rounded(px(radius::legacy::R2))
                .bg(square_fg),
        )
}

pub(crate) fn tool_row_error_state(item: &ThreadItemView) -> (bool, Option<&str>) {
    let error_summary = item
        .error_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let is_failed = error_summary.is_some()
        || item.meta.as_deref().is_some_and(|m| {
            let trimmed = m.trim();
            trimmed.starts_with("실패")
                || trimmed.starts_with("오류")
                || trimmed.starts_with("거절")
        });
    (is_failed, error_summary)
}

#[allow(clippy::too_many_arguments)]
fn render_tool_row(
    ix: usize,
    item: &ThreadItemView,
    is_selected: bool,
    palette: &'static ThemePalette,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    pane: Entity<ThreadPane>,
) -> AnyElement {
    let item_id = item.id.clone();
    let ctx_body = item.body.clone();
    let ctx_id = item.id.clone();
    let pane_for_ctx = pane.clone();
    let (is_failed, error_summary_ref) = tool_row_error_state(item);
    let error_summary = error_summary_ref.map(ToOwned::to_owned);

    let mut top_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .child(div().flex_shrink_0().child(icon_svg(
            if is_failed {
                IconName::Alert
            } else {
                IconName::Terminal
            },
            type_scale::UI,
            Hsla::from(rgb(if is_failed {
                palette.failed
            } else {
                palette.running
            })),
        )))
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .whitespace_nowrap()
                .child(item.badge.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_color(rgb(if is_failed { palette.fg2 } else { palette.fg3 }))
                .child(SelectableText::new(
                    make_block_id(ix, 3, 0),
                    StyledText::new(item.body.clone()),
                    selection.clone(),
                    focus_handle.clone(),
                    palette.mode,
                )),
        );

    if let Some(meta) = &item.meta
        && !meta.is_empty()
    {
        top_row = top_row.child(
            div()
                .flex_shrink_0()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::legacy::T10_5))
                .text_color(rgb(if is_failed {
                    palette.failed
                } else {
                    palette.fg4
                }))
                .whitespace_nowrap()
                .child(meta.clone()),
        );
    }

    let mut strip = div()
        .id(("thread-tool", ix))
        .relative()
        .w_full()
        .min_w_0()
        .px(px(space::S3U))
        .py(px(space::S1_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .hover(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_2()))
        .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
        .when(is_selected, |s| s.bg(rgb(palette.s3)))
        .when(is_failed, |s| {
            s.border_1().border_color(palette.danger_border())
        })
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .text_size(px(type_scale::legacy::T11_5))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            let body = ctx_body.clone();
            let id = ctx_id.clone();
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
            pane.update(cx, |this, cx| {
                this.selected_item_id =
                    if this.selected_item_id.as_deref() == Some(item_id.as_str()) {
                        None
                    } else {
                        Some(item_id.clone())
                    };
                cx.notify();
            });
        })
        .child(top_row);

    if let Some(err_text) = error_summary {
        strip = strip.child(
            div()
                .w_full()
                .min_w_0()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(palette.danger_bg())
                .border_1()
                .border_color(palette.danger_border())
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.failed))
                .child(SelectableText::new(
                    make_block_id(ix, 3, 1),
                    StyledText::new(err_text),
                    selection,
                    focus_handle,
                    palette.mode,
                )),
        );
    }

    centered_reading_row(div().w_full().py(px(space::S1U)).child(strip)).into_any_element()
}

struct ErrorRowExtras {
    evidence_row: Option<Div>,
    reset_note: Option<String>,
}

fn render_error_row(
    ix: usize,
    item: &ThreadItemView,
    palette: &'static ThemePalette,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    pane: Entity<ThreadPane>,
    extras: ErrorRowExtras,
) -> AnyElement {
    let ErrorRowExtras {
        evidence_row,
        reset_note,
    } = extras;
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let mut header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(danger_fg)
                .child(icon_svg(IconName::Alert, 13.0, Hsla::from(danger_fg)))
                .child(item.badge.clone()),
        );

    if let Some(meta) = &item.meta
        && !meta.is_empty()
    {
        header = header.child(
            div()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::legacy::T10_5))
                .text_color(rgb(palette.fg4))
                .child(meta.clone()),
        );
    }

    let ctx_body = item.body.clone();
    let ctx_id = item.id.clone();
    centered_reading_row(
        div()
            .id(("thread-error", ix))
            .w_full()
            .py(px(space::S1_5U))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                let body = ctx_body.clone();
                let id = ctx_id.clone();
                let pos = event.position;
                pane.update(cx, |this, cx| {
                    this.focus_handle.focus(window);
                    this.context_menu = Some(ContextMenuTarget {
                        position: pos,
                        message_text: body,
                        item_id: id,
                    });
                    cx.notify();
                });
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S3_5U))
                    .py(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .text_size(px(type_scale::legacy::T12))
                    .child(header)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .line_height(px(type_scale::legacy::LH_19))
                            .text_color(rgb(palette.fg))
                            .child(SelectableText::new(
                                make_block_id(ix, 4, 0),
                                StyledText::new(
                                    crate::ui_components::nara::humanize_stalled_reason(
                                        &item.body,
                                        crate::ui_components::nara::NaraDisplayLang::Ko,
                                    ),
                                ),
                                selection,
                                focus_handle,
                                palette.mode,
                            )),
                    )
                    .when_some(reset_note, |container, note| {
                        container.child(
                            div()
                                .id(("thread-error-reset-at", ix))
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg2))
                                .child(icon_svg(
                                    IconName::History,
                                    12.0,
                                    Hsla::from(rgb(palette.fg3)),
                                ))
                                .child(note),
                        )
                    })
                    .children(evidence_row),
            ),
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_other_row(
    ix: usize,
    item: &ThreadItemView,
    is_selected: bool,
    palette: &'static ThemePalette,
    selection: SharedChatTextSelection,
    focus_handle: FocusHandle,
    pane: Entity<ThreadPane>,
) -> AnyElement {
    let item_id = item.id.clone();
    let ctx_body = item.body.clone();
    let ctx_id = item.id.clone();
    let pane_for_ctx = pane.clone();
    let is_approval = item.badge == "승인 요청";
    let resolved_approval_spec = match item.badge.as_str() {
        "승인됨" => Some(StatusBadgeSpec {
            glyph: "✓",
            label: "승인됨",
            tone: StatusTone::Done,
        }),
        "거절됨" => Some(StatusBadgeSpec {
            glyph: "✕",
            label: "거절됨",
            tone: StatusTone::Refusal,
        }),
        "취소됨" => Some(StatusBadgeSpec {
            glyph: "○",
            label: "취소됨",
            tone: StatusTone::Idle,
        }),
        "승인 종료" => Some(StatusBadgeSpec {
            glyph: "○",
            label: "종료됨",
            tone: StatusTone::Idle,
        }),
        _ => None,
    };

    let base_card = if is_approval {
        amber_rimmed_card(palette)
            .px(px(space::S4U))
            .pt(px(space::S3U))
            .pb(px(space::S3_5U))
    } else {
        div()
            .px(px(space::S3_5U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(if is_selected { palette.s3 } else { palette.s1 }))
    };

    let header = if is_approval {
        div()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(icon_svg(
                IconName::Shield,
                13.0,
                Hsla::from(rgb(palette.needs)),
            ))
            .child(status_badge(
                palette,
                StatusBadgeSpec {
                    glyph: "◉",
                    label: "승인 요청",
                    tone: StatusTone::Needs,
                },
            ))
    } else if let Some(spec) = resolved_approval_spec {
        div()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(icon_svg(
                IconName::Shield,
                13.0,
                Hsla::from(rgb(palette.fg3)),
            ))
            .child(status_badge(palette, spec))
    } else {
        div()
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg3))
            .child(item.badge.clone())
    };

    centered_reading_row(
        div().w_full().py(px(space::S1U)).child(
            base_card
                .id(("thread-other", ix))
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(if is_approval { space::S3U } else { space::S1U }))
                .text_size(px(type_scale::legacy::T12))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    let body = ctx_body.clone();
                    let id = ctx_id.clone();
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
                    pane.update(cx, |this, cx| {
                        this.selected_item_id =
                            if this.selected_item_id.as_deref() == Some(item_id.as_str()) {
                                None
                            } else {
                                Some(item_id.clone())
                            };
                        cx.notify();
                    });
                })
                .child(header)
                .when(is_approval, |d| {
                    d.child(render_approval_reason_callout(
                        palette,
                        explain_inbox_approval_reason_ko("approval", &item.badge, &item.body),
                    ))
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .line_height(px(thread_layout::OTHER_BODY_LINE_HEIGHT_PX))
                        .text_color(if is_approval {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .child(SelectableText::new(
                            make_block_id(ix, 5, 0),
                            StyledText::new(item.body.clone()),
                            selection,
                            focus_handle,
                            palette.mode,
                        )),
                ),
        ),
    )
    .into_any_element()
}

fn folded_approval_tone(decision: FoldedApprovalDecision) -> StatusTone {
    match decision {
        FoldedApprovalDecision::Approved => StatusTone::Done,
        FoldedApprovalDecision::Declined => StatusTone::Failed,
        FoldedApprovalDecision::Deferred | FoldedApprovalDecision::Unknown => StatusTone::Needs,
    }
}

fn render_folded_approval_row(
    ix: usize,
    record: &FoldedApprovalRecord,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    let tone = folded_approval_tone(record.decision);
    let badge_spec = StatusBadgeSpec {
        glyph: record.decision.glyph(),
        label: record.decision.label_ko(),
        tone,
    };
    let summary_text = {
        let outcome = record.person_outcome_text();
        if record.title.trim().is_empty() {
            outcome
        } else {
            format!("{} · {outcome}", record.title)
        }
    };

    div()
        .id(("thread-folded-approval", ix))
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px(px(space::S3U))
        .py(px(space::S1_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .child(status_badge(palette, badge_spec))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg2))
                .truncate()
                .child(summary_text),
        )
}

fn compact_single_line(raw: &str, max_chars: usize) -> String {
    let joined: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = joined.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn working_card_tool_text(item: &ThreadItemView) -> String {
    let body = item.body.trim();
    let notice = crate::backend::REDACTED_OUTPUT_NOTICE;
    if body.contains(notice) {
        return body.to_string();
    }
    let error_has_notice = item
        .error_summary
        .as_deref()
        .is_some_and(|err| err.contains(notice));
    if !error_has_notice {
        return body.to_string();
    }
    if body.is_empty() {
        notice.to_string()
    } else {
        format!("{body} · {notice}")
    }
}

fn compact_preserving_redacted_notice(raw: &str, max_chars: usize) -> String {
    let notice = crate::backend::REDACTED_OUTPUT_NOTICE;
    let suffix = format!(" · {notice}");
    if let Some(head) = raw.strip_suffix(&suffix) {
        let joined = head.split_whitespace().collect::<Vec<_>>().join(" ");
        let suffix_len = suffix.chars().count();
        if joined.chars().count() + suffix_len <= max_chars {
            return format!("{joined}{suffix}");
        }
        let head_max = max_chars.saturating_sub(suffix_len + 1);
        return format!("{}{suffix}", compact_single_line(&joined, head_max));
    }
    compact_single_line(raw, max_chars)
}

fn is_file_read_tool_item(item: &ThreadItemView) -> bool {
    let badge_lower = item.badge.trim().to_ascii_lowercase();
    badge_lower.contains("read")
        || badge_lower.contains("파일")
        || badge_lower.contains("view")
        || badge_lower.contains("list")
}

pub(crate) fn working_card_dismiss_key(
    card: &WorkingCardData,
    items: &[ThreadItemView],
) -> Option<String> {
    let last_user_id = items
        .iter()
        .rev()
        .find(|item| item.role_kind == ThreadRoleKind::User)
        .map(|item| item.id.as_str())
        .unwrap_or("init");
    let last_error_id = items
        .iter()
        .rev()
        .find(|item| item.role_kind == ThreadRoleKind::Error)
        .map(|item| item.id.as_str())
        .unwrap_or("none");
    let turn_key = format!("{last_user_id}:{last_error_id}:{}", items.len());
    card.note_dismiss_key_with_turn(&turn_key)
}

pub(crate) fn resolve_relogin_provider_id(
    session_provider: Option<&str>,
    selected_provider: Option<&str>,
) -> Option<String> {
    session_provider
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            selected_provider
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
}

pub fn humanize_approval_reason_ko(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let trimmed = line.trim();
            if trimmed.starts_with('$') {
                return line.to_string();
            }
            let normalized = trimmed.trim_end_matches('.');
            let translated = match normalized {
                "Supervised mode: every edit and command needs approval" => {
                    "승인 확인 모드: 파일 수정이나 명령 실행 전 확인이 필요합니다."
                }
                "The agent is asking a question" => "에이전트가 확인 질문을 남겼습니다.",
                "The agent finished planning" | "Grok finished planning" => {
                    "계획 확인이 필요합니다."
                }
                "Claude asked for permission" => "실행 권한 확인이 필요합니다.",
                "Writing files outside the workspace requires approval" => {
                    "작업 폴더 밖 파일 수정에는 확인이 필요합니다."
                }
                _ => {
                    return crate::ui_components::nara::humanize_stalled_reason(
                        line,
                        crate::ui_components::nara::NaraDisplayLang::Ko,
                    );
                }
            };
            translated.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn classify_tool_phase_label(item: &ThreadItemView, is_read: bool) -> &'static str {
    let badge_lower = item.badge.trim().to_ascii_lowercase();
    let body_lower = item.body.trim().to_ascii_lowercase();
    if badge_lower.contains("get_all_status")
        || badge_lower.contains("get_project_status")
        || body_lower.contains("get_all_status")
        || body_lower.contains("get_project_status")
    {
        return "프로젝트 상태 확인 중";
    }
    if badge_lower.contains("message_pm")
        || badge_lower.contains("dispatch_bot")
        || body_lower.contains("message_pm")
    {
        return "프로젝트 담당자에게 전달 중";
    }
    if is_read {
        return "파일 살펴보는 중";
    }
    "작업 확인 중"
}

fn push_compact_working_step(steps: &mut Vec<WorkingStep>, step: WorkingStep) {
    const MAX_VISIBLE_WORKING_STEPS: usize = 3;
    if let Some(prev) = steps.last_mut()
        && prev.label == step.label
    {
        prev.status = step.status;
        prev.kind = step.kind;
        return;
    }
    steps.push(step);
    if steps.len() > MAX_VISIBLE_WORKING_STEPS {
        let drop_count = steps.len() - MAX_VISIBLE_WORKING_STEPS;
        steps.drain(..drop_count);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_thread_working_card_data(
    session_key: &str,
    session_status: &str,
    sending: bool,
    items: &[ThreadItemView],
    error_message: Option<&str>,
    working_started_at: Option<Instant>,
    working_last_activity_at: Option<Instant>,
    working_final_elapsed_ms: Option<u64>,
    working_stopped_by_user: bool,
    working_details_expanded: bool,
    now: Instant,
) -> Option<WorkingCardData> {
    let normalized_status = session_status.trim().to_ascii_lowercase();
    let is_active = sending || can_interrupt_session(session_status);
    let has_tracked_turn = working_started_at.is_some()
        || working_final_elapsed_ms.is_some()
        || working_stopped_by_user;
    let is_failed_status = matches!(normalized_status.as_str(), "failed" | "error");
    let is_stopped_status = working_stopped_by_user
        || matches!(
            normalized_status.as_str(),
            "interrupted" | "aborted" | "cancelled" | "stopped"
        );

    if !is_active && !has_tracked_turn && !is_failed_status && !is_stopped_status {
        return None;
    }

    let elapsed_ms = if is_active {
        working_started_at
            .map(|started| {
                now.saturating_duration_since(started)
                    .as_millis()
                    .min(u64::MAX as u128) as u64
            })
            .unwrap_or(0)
    } else if let Some(final_ms) = working_final_elapsed_ms {
        final_ms
    } else {
        working_started_at
            .map(|started| {
                now.saturating_duration_since(started)
                    .as_millis()
                    .min(u64::MAX as u128) as u64
            })
            .unwrap_or(0)
    };

    let silent_ms = if is_active {
        working_last_activity_at
            .or(working_started_at)
            .map(|last| {
                now.saturating_duration_since(last)
                    .as_millis()
                    .min(u64::MAX as u128) as u64
            })
            .unwrap_or(0)
    } else {
        0
    };

    let last_user_ix = items
        .iter()
        .rposition(|item| item.role_kind == ThreadRoleKind::User);
    let turn_items = match last_user_ix {
        Some(ix) => &items[ix + 1..],
        None => items,
    };

    let mut steps = Vec::new();
    let mut commands = Vec::new();
    let mut files = Vec::new();
    let mut turn_error: Option<String> = None;
    let mut turn_error_code: Option<String> = None;
    let mut has_streaming_reply = false;
    let mut running_tools = 0;
    let mut failed_tools = 0;

    for item in turn_items {
        match &item.role_kind {
            ThreadRoleKind::Tool => {
                let tool_text = working_card_tool_text(item);
                let is_read = is_file_read_tool_item(item);
                let kind = if is_read {
                    WorkingStepKind::ReadFiles
                } else {
                    WorkingStepKind::RunCommand
                };
                if is_read {
                    if !tool_text.is_empty() {
                        files.push(WorkingFileEntry {
                            path: compact_preserving_redacted_notice(&tool_text, 96),
                            line_count_label: item.meta.clone(),
                        });
                    }
                } else if !tool_text.is_empty() {
                    commands.push(tool_text);
                }
                let phase_label = classify_tool_phase_label(item, is_read);
                let step = match item.meta.as_deref().map(str::trim) {
                    Some(meta) if meta.starts_with("실패") => {
                        failed_tools += 1;
                        WorkingStep::failed(
                            kind,
                            if is_read {
                                "파일 읽기 실패"
                            } else {
                                "명령 실패"
                            },
                            None,
                        )
                    }
                    Some("취소됨") => WorkingStep::skipped(
                        kind,
                        if is_read {
                            "파일 읽기 취소됨"
                        } else {
                            "명령 취소됨"
                        },
                        None,
                    ),
                    Some("실행 중") if is_stopped_status && !is_active => WorkingStep::skipped(
                        kind,
                        if is_read {
                            "파일 읽기 취소됨"
                        } else {
                            "명령 취소됨"
                        },
                        None,
                    ),
                    Some("실행 중") if is_active => {
                        running_tools += 1;
                        WorkingStep::running(kind, phase_label, None)
                    }
                    Some("실행 중") => continue,
                    _ => WorkingStep::done(kind, phase_label, None),
                };
                push_compact_working_step(&mut steps, step);
            }
            ThreadRoleKind::Error => {
                let is_hook_error = matches!(item.badge.as_str(), "훅 실패" | "훅 차단");
                if !is_hook_error || turn_error.is_none() {
                    turn_error = Some(compact_single_line(item.body.trim(), 96));
                }
                if !is_hook_error {
                    turn_error_code = item
                        .meta
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                }
                push_compact_working_step(
                    &mut steps,
                    WorkingStep::failed(WorkingStepKind::RunCommand, "명령 실패", None),
                );
            }
            ThreadRoleKind::Assistant => {
                if is_active
                    && item.meta.as_deref() == Some("작성 중…")
                    && !item.body.trim().is_empty()
                {
                    has_streaming_reply = true;
                }
            }
            ThreadRoleKind::User
            | ThreadRoleKind::HookSummary
            | ThreadRoleKind::TodoList(_)
            | ThreadRoleKind::CompletionCheck(_)
            | ThreadRoleKind::Other => {}
        }
    }

    let is_late = is_active && silent_ms >= WORKING_LATE_THRESHOLD_MS;
    let is_failed =
        !is_active && (is_failed_status || (!is_stopped_status && turn_error.is_some()));
    let is_stopped = !is_active && !is_failed && is_stopped_status;
    let has_real_work = !commands.is_empty() || !files.is_empty();

    if !is_active && !is_failed && !is_stopped && !has_real_work {
        return None;
    }

    let visual_state = if is_late {
        WorkingVisualState::Late
    } else if is_active {
        WorkingVisualState::Active
    } else if is_failed {
        WorkingVisualState::Failed
    } else if is_stopped {
        WorkingVisualState::Stopped
    } else {
        WorkingVisualState::Done
    };

    let stage = if !is_active && visual_state == WorkingVisualState::Done {
        WorkingStage::Done
    } else if matches!(normalized_status.as_str(), "waiting" | "queued") {
        WorkingStage::Waiting
    } else if has_streaming_reply {
        WorkingStage::Writing
    } else if has_real_work {
        WorkingStage::UsingTools
    } else {
        WorkingStage::Thinking
    };

    let note = match visual_state {
        WorkingVisualState::Late => Some(default_late_note(silent_ms / 1000)),
        WorkingVisualState::Stopped => {
            Some(default_stopped_note_with_reason(turn_error.as_deref()))
        }
        WorkingVisualState::Failed => Some(default_failed_note_with_code(
            turn_error_code.as_deref(),
            turn_error.as_deref().or(error_message),
        )),
        WorkingVisualState::Active | WorkingVisualState::Done => None,
    };

    let done_summary = if visual_state == WorkingVisualState::Done {
        format_done_summary(commands.len(), files.len())
    } else {
        None
    };
    let phase_label = match (running_tools, failed_tools) {
        (0, failed) if is_active && failed > 0 => Some(format!("도구 {failed}개 실패")),
        (0, _) if has_streaming_reply => Some("답변 작성 중".to_string()),
        (0, _) => None,
        (running, 0) => Some(format!("도구 {running}개 실행 중")),
        (running, failed) => Some(format!("도구 {running}개 실행 중 · {failed}개 실패")),
    };

    Some(WorkingCardData {
        id: format!("thread-{session_key}"),
        header: WorkingHeaderKind::Plain,
        stage,
        visual_state,
        elapsed_ms,
        phase_label,
        done_summary,
        steps,
        streaming_prose: None,
        note,
        details: WorkingDetails {
            commands,
            files,
            time_breakdown: None,
        },
        details_expanded: working_details_expanded,
        waiting_in_room: false,
        subtask_count: 0,
    })
}

pub(crate) const QUEUE_SEND_NOW_WARNING_KO: &str = "지금 보내면 하던 답을 멈춰요";
pub(crate) const QUEUE_SEND_NOW_WARNING_EN: &str = "Sending now will interrupt the current answer.";
pub(crate) const QUEUE_IDLE_GUIDE_KO: &str =
    "진행 중인 답이 없어 자동 전송되지 않아요. 지금 보내거나 지울 수 있어요.";
pub(crate) const QUEUE_IDLE_GUIDE_EN: &str = "No turn is running, so queued messages will not auto-send. You can send them now or remove them.";
pub(crate) const QUEUE_HELD_GUIDE_KO: &str =
    "멈춘 말이 있어 자동 전송되지 않아요. 지금 보내거나 지울 수 있어요.";
pub(crate) const QUEUE_HELD_GUIDE_EN: &str =
    "Held messages will not auto-send. You can send them now or remove them.";
pub(crate) const QUEUE_HELD_LABEL_KO: &str = "멈춤";
pub(crate) const QUEUE_HELD_LABEL_EN: &str = "Held";
pub(crate) const QUEUE_SEND_NOW_LABEL_KO: &str = "지금 보내기";
pub(crate) const QUEUE_CANCEL_LABEL_KO: &str = "취소";

pub(crate) fn queue_tray_guidance_lines(
    has_queued_messages: bool,
    has_held_messages: bool,
    is_running: bool,
    actions_enabled: bool,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> Vec<(&'static str, &'static str)> {
    if !has_queued_messages || !actions_enabled {
        return Vec::new();
    }
    let mut lines = Vec::new();
    if is_running {
        lines.push((
            "thread-queue-send-now-warning",
            lang.text(QUEUE_SEND_NOW_WARNING_KO, QUEUE_SEND_NOW_WARNING_EN),
        ));
    }
    if has_held_messages {
        lines.push((
            "thread-queue-idle-guide",
            lang.text(QUEUE_HELD_GUIDE_KO, QUEUE_HELD_GUIDE_EN),
        ));
    } else if !is_running {
        lines.push((
            "thread-queue-idle-guide",
            lang.text(QUEUE_IDLE_GUIDE_KO, QUEUE_IDLE_GUIDE_EN),
        ));
    }
    lines
}

pub(crate) fn format_side_chat_delivery_badge(
    delivery: &desk_protocol::SideChatDelivery,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> String {
    let title = delivery.display_title();
    match lang {
        crate::ui_components::nara::NaraDisplayLang::Ko => {
            format!("사이드 챗 “{title}”에서 전달")
        }
        crate::ui_components::nara::NaraDisplayLang::En => {
            format!("Delivered from side chat “{title}”")
        }
    }
}

pub(crate) fn queue_actions_enabled(
    busy: bool,
    connected: bool,
    archived: bool,
    read_only_device: bool,
) -> bool {
    !busy && connected && !archived && !read_only_device
}

#[cfg(test)]
pub(crate) fn should_show_queue_send_now_warning(
    has_queued_messages: bool,
    is_turn_active: bool,
    actions_enabled: bool,
) -> bool {
    has_queued_messages && is_turn_active && actions_enabled
}

pub(crate) fn should_render_top_subagent_panel(sheet_open: bool, subtask_count: usize) -> bool {
    !(sheet_open && subtask_count > 0)
}

pub(crate) fn subtasks_sheet_max_height(viewport_height: Pixels) -> Pixels {
    let available = viewport_height * 0.25;
    available.clamp(px(dim::legacy::D96), px(WORK_ITEMS_LIST_MAX_H_PX))
}

pub(crate) fn resolve_queue_edit_submit_target(
    session_id: Option<&str>,
    editing_message_id: Option<&str>,
    has_callback: bool,
    busy: bool,
    connected: bool,
    archived: bool,
    read_only_device: bool,
) -> Option<(String, String)> {
    if !has_callback || !queue_actions_enabled(busy, connected, archived, read_only_device) {
        return None;
    }
    Some((session_id?.to_string(), editing_message_id?.to_string()))
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ThreadTurnProgressTracker {
    pub active_turn_id: Option<String>,
    pub phase_label: Option<String>,
    pub progress_phase: Option<String>,
    pub recent_steps: Vec<(WorkingStepKind, String)>,
    pub finished_turn_ids: HashSet<String>,
}

fn classify_progress_step(label: &str, phase: Option<&str>) -> (WorkingStage, WorkingStepKind) {
    let clean_label = label.trim();
    let norm_phase = phase.map(str::trim).unwrap_or("");
    if clean_label.contains("작성 중")
        || clean_label.contains("쓰는 중")
        || norm_phase.eq_ignore_ascii_case("writing")
    {
        return (WorkingStage::Writing, WorkingStepKind::Write);
    }
    if clean_label.contains("대기 중")
        || matches!(
            norm_phase.to_ascii_lowercase().as_str(),
            "waiting" | "waiting_workspace"
        )
    {
        return (WorkingStage::Waiting, WorkingStepKind::Generic);
    }
    if clean_label.contains("수정 중") || clean_label.contains("파일 변경") {
        return (WorkingStage::UsingTools, WorkingStepKind::Write);
    }
    if clean_label.contains("읽는 중")
        || clean_label.contains("이미지 확인 중")
        || clean_label.contains("검색 중")
    {
        return (WorkingStage::UsingTools, WorkingStepKind::ReadFiles);
    }
    if clean_label.contains("실행 중")
        || clean_label.contains("확인 중")
        || clean_label.contains("분석 중")
        || norm_phase.eq_ignore_ascii_case("using_tools")
    {
        return (WorkingStage::UsingTools, WorkingStepKind::RunCommand);
    }
    (WorkingStage::Thinking, WorkingStepKind::Thinking)
}

fn apply_progress_to_working_card(
    card: &mut WorkingCardData,
    progress: &ThreadTurnProgressTracker,
) {
    if card.visual_state != WorkingVisualState::Active {
        return;
    }
    card.phase_label = card
        .phase_label
        .clone()
        .or_else(|| progress.phase_label.clone());
    if card.stage == WorkingStage::Thinking
        && let Some(label) = card.phase_label.as_deref()
    {
        let (inferred_stage, _) = classify_progress_step(label, progress.progress_phase.as_deref());
        card.stage = inferred_stage;
    }
    if card.steps.is_empty() && !progress.recent_steps.is_empty() {
        let last_ix = progress.recent_steps.len().saturating_sub(1);
        for (ix, (kind, step_label)) in progress.recent_steps.iter().enumerate() {
            let step = if ix == last_ix {
                WorkingStep::running(*kind, step_label.clone(), None)
            } else {
                WorkingStep::done(*kind, step_label.clone(), None)
            };
            card.steps.push(step);
        }
    }
}

impl ThreadTurnProgressTracker {
    pub(crate) fn has_active_progress(&self) -> bool {
        self.active_turn_id.is_some()
            || self.phase_label.is_some()
            || self.progress_phase.is_some()
            || !self.recent_steps.is_empty()
    }

    pub(crate) fn begin_turn(&mut self) {
        self.active_turn_id = None;
        self.phase_label = None;
        self.progress_phase = None;
        self.recent_steps.clear();
    }

    pub(crate) fn finish_turn(&mut self) {
        if let Some(turn_id) = self.active_turn_id.take() {
            self.finished_turn_ids.insert(turn_id);
        }
        self.phase_label = None;
        self.progress_phase = None;
        self.recent_steps.clear();
    }

    pub(crate) fn reset(&mut self) {
        self.active_turn_id = None;
        self.phase_label = None;
        self.progress_phase = None;
        self.recent_steps.clear();
        self.finished_turn_ids.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_progress(
        &mut self,
        active_session_id: Option<&str>,
        is_turn_active: bool,
        session_id: &str,
        turn_id: &str,
        label: &str,
        phase: Option<&str>,
        heartbeat: bool,
        working_last_activity_at: &mut Option<Instant>,
        now: Instant,
    ) -> bool {
        const MAX_PROGRESS_STEPS: usize = 3;
        if active_session_id != Some(session_id) || !is_turn_active {
            return false;
        }
        let turn_key = turn_id.trim();
        if !turn_key.is_empty() {
            if self.finished_turn_ids.contains(turn_key) {
                return false;
            }
            if let Some(prev_turn_id) = self.active_turn_id.as_deref()
                && prev_turn_id != turn_key
            {
                self.finished_turn_ids.insert(prev_turn_id.to_string());
                self.recent_steps.clear();
            }
            self.active_turn_id = Some(turn_key.to_string());
        }
        if !heartbeat {
            *working_last_activity_at = Some(now);
        }
        let clean_phase = phase
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if clean_phase.is_some() {
            self.progress_phase = clean_phase;
        }
        let trimmed_label = label.trim();
        if !trimmed_label.is_empty() {
            self.phase_label = Some(trimmed_label.to_string());
            if !heartbeat && trimmed_label != "응답 생성 중…" {
                let (_, step_kind) =
                    classify_progress_step(trimmed_label, self.progress_phase.as_deref());
                let should_push = self
                    .recent_steps
                    .last()
                    .is_none_or(|(_, prev)| prev != trimmed_label);
                if should_push {
                    self.recent_steps
                        .push((step_kind, trimmed_label.to_string()));
                    if self.recent_steps.len() > MAX_PROGRESS_STEPS {
                        let drop_count = self.recent_steps.len() - MAX_PROGRESS_STEPS;
                        self.recent_steps.drain(..drop_count);
                    }
                }
            }
        }
        true
    }
}

pub const LONG_CONTEXT_COMPACT_THRESHOLD_TOKENS: u64 = 150_000;
const MAX_DISMISSED_COMPACT_SESSIONS: usize = 64;
const MAX_DISMISSED_RECOVERY_SESSIONS: usize = 64;

#[derive(Debug, Default)]
struct ThreadRecoveryState {
    resumable_session: Option<ResumableSessionEntry>,
    resuming: bool,
    timer: Option<HoverPausableTimer>,
    dismissed: std::collections::VecDeque<(String, String)>,
}

impl ThreadRecoveryState {
    fn clear_active(&mut self) -> bool {
        let changed = self.resumable_session.is_some() || self.timer.is_some() || self.resuming;
        self.resumable_session = None;
        self.timer = None;
        self.resuming = false;
        changed
    }

    fn dismiss(&mut self) -> Option<String> {
        let dismissed_id = if let Some(entry) = self.resumable_session.take() {
            let id = entry.id.clone();
            record_dismissed_recovery_session(&mut self.dismissed, entry.id, entry.updated_at);
            Some(id)
        } else {
            None
        };
        self.timer = None;
        self.resuming = false;
        dismissed_id
    }

    fn set_resumable_session(&mut self, entry: Option<ResumableSessionEntry>, now_ms: u64) -> bool {
        let Some(incoming) = entry else {
            return self.clear_active();
        };

        if is_recovery_session_dismissed(&self.dismissed, &incoming.id, &incoming.updated_at) {
            return self.clear_active();
        }

        if let Some(current) = self.resumable_session.as_ref()
            && current.id == incoming.id
            && current.updated_at == incoming.updated_at
        {
            if self.timer.as_ref().is_some_and(|t| t.is_expired(now_ms)) {
                self.dismiss();
                return true;
            }
            if self.timer.is_none() {
                self.timer = Some(HoverPausableTimer::new(now_ms, 20_000));
            }
            if current != &incoming {
                self.resumable_session = Some(incoming);
                return true;
            }
            return false;
        }

        self.resuming = false;
        self.timer = Some(HoverPausableTimer::new(now_ms, 20_000));
        self.resumable_session = Some(incoming);
        true
    }

    fn set_resuming(&mut self, resuming: bool) -> bool {
        if self.resuming == resuming {
            return false;
        }
        self.resuming = resuming;
        true
    }

    fn tick_timer(&mut self, now_ms: u64) -> bool {
        let Some(timer) = self.timer.as_mut() else {
            return false;
        };
        timer.advance(now_ms);
        if timer.is_expired(now_ms) {
            self.dismiss();
            return true;
        }
        false
    }

    fn set_hovered(&mut self, hovered: bool, now_ms: u64) -> bool {
        let Some(timer) = self.timer.as_mut() else {
            return false;
        };
        timer.set_hovered(hovered, now_ms);
        true
    }
}

fn record_dismissed_recovery_session(
    dismissed: &mut std::collections::VecDeque<(String, String)>,
    id: String,
    updated_at: String,
) {
    let key = (id, updated_at);
    dismissed.retain(|existing| existing != &key);
    dismissed.push_back(key);
    while dismissed.len() > MAX_DISMISSED_RECOVERY_SESSIONS {
        dismissed.pop_front();
    }
}

fn is_recovery_session_dismissed(
    dismissed: &std::collections::VecDeque<(String, String)>,
    id: &str,
    updated_at: &str,
) -> bool {
    dismissed
        .iter()
        .any(|(dismissed_id, dismissed_updated_at)| {
            dismissed_id == id && dismissed_updated_at == updated_at
        })
}

fn record_dismissed_compact_session(
    dismissed: &mut std::collections::VecDeque<String>,
    session_id: String,
) {
    dismissed.retain(|existing| existing != &session_id);
    dismissed.push_back(session_id);
    while dismissed.len() > MAX_DISMISSED_COMPACT_SESSIONS {
        dismissed.pop_front();
    }
}

pub fn should_show_compact_suggestion(
    is_turn_active: bool,
    context_tokens: Option<u64>,
    dismissed: bool,
) -> bool {
    !is_turn_active
        && !dismissed
        && context_tokens.is_some_and(|tokens| tokens >= LONG_CONTEXT_COMPACT_THRESHOLD_TOKENS)
}

pub fn should_show_compact_suggestion_for_context(
    is_turn_active: bool,
    context_usage: Option<&SessionContextUsageSummary>,
    fallback_tokens: Option<u64>,
    dismissed: bool,
) -> bool {
    if is_turn_active || dismissed {
        return false;
    }
    if let Some(ctx) = context_usage {
        return ctx.compaction.would_trigger == Some(true);
    }
    should_show_compact_suggestion(is_turn_active, fallback_tokens, dismissed)
}

pub use crate::composer::SessionContextDisplayModel;

pub fn format_compact_token_count(tokens: i64) -> String {
    let clamped = tokens.max(0);
    if clamped >= 1_000_000 {
        format!("{:.1}M", clamped as f64 / 1_000_000.0)
    } else if clamped >= 1_000 {
        format!("{}K", clamped / 1_000)
    } else {
        clamped.to_string()
    }
}

pub fn compaction_owner_label_ko(owner: &str) -> &'static str {
    match owner {
        "session" => "세션",
        "user" => "전역 사용자",
        "provider" => "프로바이더",
        "desk" => "Nara",
        _ => "미상",
    }
}

pub fn compaction_source_label_ko(source: &str) -> &'static str {
    match source {
        "session_override" => "세션 설정",
        "session_provider_delegation" => "세션 · 프로바이더 위임",
        "user_setting" => "전역 설정 상속",
        "provider_default" => "프로바이더 기본 위임",
        "desk_bot_window" => "Nara 직접 요약 (최근 20개)",
        "desk_bot_threshold" => "Nara 봇 문맥 임계값",
        _ => "알 수 없음",
    }
}

pub fn build_session_context_display(
    usage: &SessionContextUsageSummary,
) -> SessionContextDisplayModel {
    let is_observed = usage.usage_status == "observed" && usage.used_tokens.is_some();
    let known_window = usage.context_window_tokens.filter(|&w| w > 0);
    let used_text = if is_observed {
        format_compact_token_count(usage.used_tokens.unwrap_or(0))
    } else {
        "미상(—)".to_string()
    };
    let window_text = known_window
        .map(format_compact_token_count)
        .unwrap_or_else(|| "—".to_string());
    let remaining_text = if is_observed {
        usage
            .remaining_tokens
            .or_else(|| known_window.map(|w| (w - usage.used_tokens.unwrap_or(0)).max(0)))
            .map(format_compact_token_count)
            .unwrap_or_else(|| "—".to_string())
    } else {
        "—".to_string()
    };
    let raw_percent = if is_observed {
        known_window.and_then(|w| {
            usage.used_percent.or_else(|| {
                let u = usage.used_tokens?;
                Some((u.max(0) as f64 / w as f64) * 100.0)
            })
        })
    } else {
        None
    };
    let used_percent_clamped = raw_percent.map(|p| (p as f32).clamp(0.0, 100.0));
    let pct_suffix = raw_percent
        .map(|p| format!(" · {}%", p.round() as i64))
        .unwrap_or_default();
    let usage_summary = format!("{used_text} / {window_text} · 잔량 {remaining_text}{pct_suffix}");

    let compaction = &usage.compaction;
    let owner_label = compaction_owner_label_ko(&compaction.owner);
    let source_label = compaction_source_label_ko(&compaction.source);
    let policy_summary = match compaction.threshold_percent {
        Some(pct) => {
            let tokens_part = compaction
                .threshold_tokens
                .filter(|&t| t > 0)
                .map(|t| format!(" ({})", format_compact_token_count(t)))
                .unwrap_or_default();
            let trigger_part = if compaction.would_trigger == Some(true) {
                " · 임계 도달"
            } else {
                ""
            };
            format!("설정 기준 · 자동 압축 {pct}%{tokens_part}{trigger_part}")
        }
        None if compaction.source == "desk_bot_window" => format!(
            "설정 기준 · 최근 {}개 유지 (전역 임계값 미적용)",
            compaction.recent_messages_window.unwrap_or(20)
        ),
        None => "설정 기준 · 프로바이더 기본 위임".to_string(),
    };
    let counts_summary = if compaction.count_status.as_deref() == Some("unknown") {
        "실제 압축 · 미확인 (과거 요약 미기록)".to_string()
    } else if compaction.owner == "desk" {
        let partial_part = if compaction.count_status.as_deref() == Some("partial") {
            " · 이전 미기록"
        } else {
            ""
        };
        format!(
            "실제 압축 · Nara {} · 프로바이더 {} · 합계 {}{}",
            compaction.desk_compact_count,
            compaction.provider_compact_count,
            compaction.total_compact_count,
            partial_part
        )
    } else {
        format!(
            "실제 압축 · 자동 {} · 수동 {} · 합계 {}",
            compaction.auto_compact_count,
            compaction.manual_compact_count,
            compaction.total_compact_count
        )
    };

    SessionContextDisplayModel {
        model_label: usage
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(ToString::to_string),
        is_observed,
        stale: false,
        usage_summary,
        used_percent_clamped,
        owner_label,
        source_label,
        policy_summary,
        counts_summary,
        can_release_override: matches!(
            compaction.source.as_str(),
            "session_override" | "session_provider_delegation"
        ),
        is_provider_delegated: compaction.source == "session_provider_delegation",
    }
}

pub fn format_context_tokens_korean(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M 토큰", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{}K 토큰", tokens / 1_000)
    } else {
        format!("{tokens} 토큰")
    }
}

pub fn format_idle_compact_suggestion_body(context_tokens: u64) -> String {
    let token_badge = format_context_tokens_korean(context_tokens);
    format!(
        "현재 컨텍스트 {token_badge}입니다. 응답 품질을 유지하려면 새 작업을 열어 깔끔하게 시작할 수 있습니다."
    )
}

pub fn render_idle_compact_suggestion_card(
    context_tokens: u64,
    palette: ThemePalette,
    on_new_task: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let body_text = format_idle_compact_suggestion_body(context_tokens);
    div()
        .w_full()
        .rounded(px(radius::MD))
        .bg(palette.tint_bg(palette.ember))
        .border_1()
        .border_color(palette.tint_border(palette.ember))
        .px(px(space::S3U))
        .py(px(space::legacy::PX9))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S2_5U))
        .child(
            div()
                .flex_1()
                .min_w(px(dim::legacy::D180))
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("대화가 길어졌습니다"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(body_text),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .id("thread-compact-suggestion-new-task")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.ember))
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.ember_ink))
                        .cursor_pointer()
                        .on_click(on_new_task)
                        .child("새 작업 시작"),
                )
                .child(
                    div()
                        .id("thread-compact-suggestion-dismiss")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(on_dismiss)
                        .child("닫기"),
                ),
        )
}

fn thread_now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn should_cancel_queue_edit_after_load(
    editing_id: Option<&str>,
    next_messages: &[QueuedMessageRecord],
) -> bool {
    editing_id.is_some_and(|edit_id| !next_messages.iter().any(|m| m.id == edit_id))
}

fn should_cancel_queue_edit_after_action(
    editing_id: Option<&str>,
    action_message_id: &str,
    next_messages: &[QueuedMessageRecord],
) -> bool {
    editing_id == Some(action_message_id)
        || should_cancel_queue_edit_after_load(editing_id, next_messages)
}

fn restore_queue_edit_draft(
    editing_id: &mut Option<String>,
    saved_text: &mut Option<String>,
    composer: &mut ComposerBuffer,
) {
    *editing_id = None;
    if let Some(saved) = saved_text.take() {
        composer.clear();
        composer.replace_text_in_range(None, &saved);
    }
}

fn restore_queue_edit_draft_with_inline(
    editing_id: &mut Option<String>,
    saved_text: &mut Option<String>,
    saved_inline: &mut Option<crate::composer_ux::ComposerInlineState>,
    composer: &mut ComposerBuffer,
    inline_composer: &mut crate::composer_ux::ComposerInlineState,
    attachments: &mut Vec<ComposerAttachment>,
) -> bool {
    if editing_id.is_none() {
        return false;
    }
    restore_queue_edit_draft(editing_id, saved_text, composer);
    if let Some(saved) = saved_inline.take() {
        *inline_composer = saved;
        inline_composer.clear_drag_hover();
        let text = inline_composer.serialize_text();
        *attachments = inline_composer.attachment_items();
        composer.clear();
        if !text.is_empty() {
            composer.replace_text_in_range(None, &text);
        }
        let (anchor, head) = inline_composer.selection();
        composer.set_selection_utf8(anchor.min(text.len()), head.min(text.len()));
    } else {
        inline_composer.reset_to_plain_text_preserving_attachment_count(
            composer.text(),
            composer.cursor_utf8(),
        );
    }
    true
}

pub(crate) fn should_apply_queue_load(
    current_seq: u64,
    request_seq: u64,
    active_session_id: Option<&str>,
    target_session_id: &str,
) -> bool {
    request_seq == current_seq && active_session_id == Some(target_session_id)
}

pub(crate) fn advance_queue_load_seq_on_action(current_seq: &mut u64, succeeded: bool) {
    if succeeded {
        *current_seq = current_seq.wrapping_add(1);
    }
}

pub(crate) fn find_visible_index_for_item_id(
    items: &[ThreadItemView],
    anchor_item_id: &str,
    show_completion_checks: bool,
) -> Option<usize> {
    let mut visible_ix = 0usize;
    for item in items {
        if !is_visible_thread_item_for(item, show_completion_checks) {
            continue;
        }
        if item.id == anchor_item_id {
            return Some(visible_ix);
        }
        visible_ix += 1;
    }
    None
}

pub(crate) fn build_session_rail_entries(
    session_id: &str,
    items: &[ThreadItemView],
    rail_meta_by_item_id: &HashMap<String, crate::ui_components::turn_jump_rail::TurnRailItemMeta>,
    show_completion_checks: bool,
    bookmarks: &crate::turn_bookmarks::TurnBookmarkHandle,
) -> Vec<crate::ui_components::turn_jump_rail::TurnRailEntry> {
    use crate::turn_bookmarks::{BookmarkScope, BookmarkTarget};
    use crate::ui_components::turn_jump_rail::{TurnRailEntry, TurnRailRole, sanitize_rail_text};

    struct Accum {
        scope: BookmarkScope,
        target: BookmarkTarget,
        anchor_item_id: String,
        anchor_rank: u8,
        visible_index: usize,
        title: String,
        preview: String,
        streaming: bool,
        has_tool: bool,
        has_error: bool,
    }

    let role_rank = |role: TurnRailRole| -> u8 {
        match role {
            TurnRailRole::User => 4,
            TurnRailRole::Assistant => 3,
            TurnRailRole::Tool => 2,
            TurnRailRole::Error => 1,
        }
    };

    let mut groups: Vec<Accum> = Vec::new();
    let mut group_index_by_key: HashMap<String, usize> = HashMap::new();
    let mut visible_ix = 0usize;

    for item in items {
        if !is_visible_thread_item_for(item, show_completion_checks) {
            continue;
        }
        let current_visible_ix = visible_ix;
        visible_ix += 1;

        let Some(meta) = rail_meta_by_item_id.get(&item.id) else {
            continue;
        };
        let thread_id = meta.thread_id.clone().unwrap_or_default();
        let scope = BookmarkScope::Session {
            session_id: session_id.to_string(),
            thread_id: thread_id.clone(),
        };
        let (group_key, target) = if let Some(turn_id) = meta.turn_id.as_deref() {
            (
                format!("t\0{thread_id}\0{turn_id}"),
                BookmarkTarget::Turn {
                    turn_id: turn_id.to_string(),
                },
            )
        } else if meta.role == TurnRailRole::User && !item.id.trim().is_empty() {
            (
                format!("m\0{thread_id}\0{}", item.id),
                BookmarkTarget::Message {
                    message_id: item.id.clone(),
                },
            )
        } else {
            continue;
        };

        if let (Some(turn_id), TurnRailRole::User) = (meta.turn_id.as_deref(), meta.role) {
            let _ = bookmarks.upgrade_message_to_turn(&scope, &item.id, turn_id);
        }

        let clean_body = sanitize_rail_text(&item.body, crate::theme::turn_rail::MAX_PREVIEW_CHARS);
        let rank = role_rank(meta.role);
        let idx = if let Some(&existing) = group_index_by_key.get(&group_key) {
            existing
        } else {
            let ix = groups.len();
            group_index_by_key.insert(group_key, ix);
            groups.push(Accum {
                scope,
                target,
                anchor_item_id: item.id.clone(),
                anchor_rank: rank,
                visible_index: current_visible_ix,
                title: String::new(),
                preview: String::new(),
                streaming: false,
                has_tool: false,
                has_error: false,
            });
            ix
        };

        let acc = &mut groups[idx];
        if rank > acc.anchor_rank {
            acc.anchor_rank = rank;
            acc.anchor_item_id = item.id.clone();
            acc.visible_index = current_visible_ix;
        }
        if meta.streaming {
            acc.streaming = true;
        }
        match meta.role {
            TurnRailRole::User => {
                if acc.title.is_empty() {
                    let raw_title = if !clean_body.is_empty() {
                        clean_body.as_str()
                    } else if let Some(att) = meta.attachment_label.as_deref() {
                        att
                    } else {
                        ""
                    };
                    acc.title =
                        sanitize_rail_text(raw_title, crate::theme::turn_rail::MAX_TITLE_CHARS);
                }
            }
            TurnRailRole::Assistant => {
                if !clean_body.is_empty() {
                    acc.preview = clean_body;
                }
            }
            TurnRailRole::Tool => {
                acc.has_tool = true;
            }
            TurnRailRole::Error => {
                acc.has_error = true;
                if acc.preview.is_empty() && !clean_body.is_empty() {
                    acc.preview = clean_body;
                }
            }
        }
    }

    groups
        .into_iter()
        .map(|acc| {
            let title = if !acc.title.is_empty() {
                acc.title
            } else if acc.has_tool {
                "도구 작업".to_string()
            } else if acc.streaming {
                "답변".to_string()
            } else {
                "대화".to_string()
            };
            let preview = if !acc.preview.is_empty() {
                acc.preview
            } else if acc.streaming && acc.has_tool {
                "작업 중…".to_string()
            } else if acc.streaming {
                "답변 작성 중…".to_string()
            } else if acc.has_error {
                "답변 실패".to_string()
            } else {
                "표시할 답변 없음".to_string()
            };
            let id = crate::turn_bookmarks::bookmark_key("rail", &acc.scope, &acc.target);
            let bookmarked = bookmarks.saved_at_ms(&acc.scope, &acc.target).is_some();
            TurnRailEntry {
                id,
                scope: acc.scope,
                target: acc.target,
                anchor_item_id: acc.anchor_item_id,
                visible_index: acc.visible_index,
                title,
                preview,
                speaker_label: None,
                streaming: acc.streaming,
                bookmarked,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::genui_view::stored_inline_block;

    #[test]
    fn context_popup_only_exempts_its_own_toggle_from_outside_clicks() {
        let bounds = Bounds::new(
            gpui::point(px(150.), px(300.)),
            gpui::size(px(40.), px(40.)),
        );
        assert!(crate::composer::context_toggle_hit(
            Some(bounds),
            bounds.center()
        ));
        for (x, y) in [(100., 320.), (160., 280.), (210., 320.), (150., 370.)] {
            assert!(!crate::composer::context_toggle_hit(
                Some(bounds),
                gpui::point(px(x), px(y))
            ));
        }
        assert!(!crate::composer::context_toggle_hit(None, bounds.center()));
    }

    #[test]
    fn a2ui_submit_marks_done_only_on_success_and_keeps_selection_on_failure() {
        let pending = || {
            Some(PendingA2uiSubmit {
                scope: "s".to_string(),
                block_id: "item:a2ui:0".to_string(),
                sent_text: "안 A".to_string(),
                done_label: "선택 완료 · 안 A".to_string(),
            })
        };

        let mut slot = pending();
        assert_eq!(
            resolve_a2ui_submit(&mut slot, false, "다른 문장"),
            A2uiSubmitOutcome::Unrelated
        );
        assert!(
            slot.is_some(),
            "unrelated send must not clear the pending submit"
        );

        let mut slot = pending();
        assert_eq!(
            resolve_a2ui_submit(&mut slot, true, "안 A"),
            A2uiSubmitOutcome::Failed {
                scope: "s".to_string(),
                block_id: "item:a2ui:0".to_string(),
            }
        );
        assert!(
            slot.is_none(),
            "failure must make the card selectable again"
        );

        let mut slot = pending();
        match resolve_a2ui_submit(&mut slot, false, "안 A") {
            A2uiSubmitOutcome::Sent(done) => assert_eq!(done.done_label, "선택 완료 · 안 A"),
            other => panic!("expected Sent, got {other:?}"),
        }
        assert!(slot.is_none());
    }

    #[test]
    fn choice_submit_label_equals_displayed_name_for_canonical_core_title() {
        let block: desk_protocol::GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "b",
            "botId": "",
            "status": "open",
            "content": {
                "kind": "choice_list",
                "options": [{"id": "ab", "title": "ab"}, {"id": "\u{202e}cd\u{7}", "title": "cd"}]
            }
        }))
        .expect("block");
        let options = block.options();
        for opt in &options {
            assert_eq!(choice_submit_label(&options, &opt.id), opt.title.trim());
        }
        assert_eq!(choice_submit_label(&options, "\u{202e}cd\u{7}"), "cd");
    }

    #[test]
    fn choice_submit_label_matches_displayed_option_when_root_and_content_both_carry_options() {
        let entry: desk_protocol::InlineGenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "b",
            "fenceIndex": 0,
            "block": {
                "kind": "choice_list",
                "options": [{"id": "r", "title": "루트"}],
                "content": {"options": [{"id": "n", "title": "중첩"}]}
            }
        }))
        .expect("entry");
        let block = entry.to_genui_block("b").expect("block");
        let options = block.options();
        assert_eq!(options.len(), 1);
        assert_eq!(
            choice_submit_label(&options, &options[0].id),
            options[0].title
        );
        assert_eq!(options[0].title, "중첩");
    }

    #[test]
    fn message_blocks_agree_with_shared_fence_fixture() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../design/fixtures/decision-cards/core-a2ui/02-fence-extraction.json");
        let fixture: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json");
        for case in fixture["cases"].as_array().expect("cases") {
            let id = case["id"].as_str().expect("id");
            let blocks = parse_message_blocks(case["text"].as_str().expect("text"));
            let found: Vec<String> = blocks
                .into_iter()
                .filter_map(|b| match b {
                    MessageBlock::Code {
                        lang: Some(lang),
                        content,
                        ..
                    } if desk_protocol::is_target_fence_info(&lang) => Some(content),
                    _ => None,
                })
                .collect();
            let expected: Vec<&str> = case["expected"]["fences"]
                .as_array()
                .expect("fences")
                .iter()
                .map(|f| f["json"].as_str().expect("json"))
                .collect();
            assert_eq!(found, expected, "{id}");
        }
    }

    #[test]
    fn parses_fenced_code_blocks_and_prose_paragraphs() {
        let input = "첫 문단입니다.\n\n둘째 문단입니다.\n```rust\nfn main() {}\n```\n마무리 설명";
        let blocks = parse_message_blocks(input);
        assert_eq!(
            blocks,
            vec![
                MessageBlock::Prose("첫 문단입니다.".to_string()),
                MessageBlock::Prose("둘째 문단입니다.".to_string()),
                MessageBlock::Code {
                    lang: Some("rust".to_string()),
                    content: "fn main() {}".to_string(),
                    closed: true,
                },
                MessageBlock::Prose("마무리 설명".to_string()),
            ]
        );
    }

    #[test]
    fn handles_unclosed_code_fence_during_streaming() {
        let input = "코드 작성 중:\n```ts\nconst x = 1;";
        let blocks = parse_message_blocks(input);
        assert_eq!(
            blocks,
            vec![
                MessageBlock::Prose("코드 작성 중:".to_string()),
                MessageBlock::Code {
                    lang: Some("ts".to_string()),
                    content: "const x = 1;".to_string(),
                    closed: false,
                },
            ]
        );
    }

    #[test]
    fn parses_inline_bold_and_code_with_korean_and_streaming_fallbacks() {
        let parsed = parse_inline_markdown("결과는 **성공**이며 `cargo test`를 실행했습니다.");
        assert_eq!(
            parsed,
            vec![
                InlineSpan::Plain("결과는 ".to_string()),
                InlineSpan::Bold("성공".to_string()),
                InlineSpan::Plain("이며 ".to_string()),
                InlineSpan::Code("cargo test".to_string()),
                InlineSpan::Plain("를 실행했습니다.".to_string()),
            ]
        );

        let unclosed = parse_inline_markdown("진행 중 **미완성 및 `미완성코드");
        assert_eq!(
            unclosed,
            vec![InlineSpan::Plain(
                "진행 중 **미완성 및 `미완성코드".to_string()
            )]
        );

        let empty_markers = parse_inline_markdown("빈 **** 과 `` 처리");
        assert_eq!(
            empty_markers,
            vec![InlineSpan::Plain("빈 **** 과 `` 처리".to_string())]
        );

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let (text, runs) = build_inline_markdown_runs(
                "**주의**: `thread_pane.rs`에서 **한글** 확인",
                palette,
                rgb(palette.fg),
                rgb(palette.s2),
            );
            assert!(!text.contains("**"));
            assert!(!text.contains('`'));
            let total_len: usize = runs.iter().map(|r| r.len).sum();
            assert_eq!(total_len, text.len());
            let mut offset = 0usize;
            for run in &runs {
                offset += run.len;
                assert!(text.is_char_boundary(offset));
            }
            assert!(runs.iter().any(|r| r.font.weight == FontWeight::BOLD));
            assert!(runs.iter().any(|r| r.background_color.is_some()));
        }
    }
    #[test]
    fn streaming_markdown_splits_head_tail_stabilizes_unclosed_delimiters_and_caches_head() {
        let multi = "첫 문단입니다.\n\n```rust\nfn done() {}\n```\n진행 중인 **굵은 `코드";
        let (head, tail) = split_streaming_markdown_head_tail(multi);
        assert_eq!(head, "첫 문단입니다.\n\n```rust\nfn done() {}\n```\n");
        assert_eq!(tail, "진행 중인 **굵은 `코드");

        let (stabilized_tail, had_unclosed_fence) = stabilize_streaming_markdown_tail(tail);
        assert!(!had_unclosed_fence);
        assert_eq!(stabilized_tail, "진행 중인 **굵은 `코드`**");

        let unclosed_inline_tick = stabilize_streaming_markdown_tail("확인 중 `cargo test");
        assert!(!unclosed_inline_tick.1);
        assert_eq!(unclosed_inline_tick.0, "확인 중 `cargo test`");
        assert_eq!(
            parse_inline_markdown(&unclosed_inline_tick.0),
            vec![
                InlineSpan::Plain("확인 중 ".to_string()),
                InlineSpan::Code("cargo test".to_string()),
            ]
        );

        let unclosed_bold = stabilize_streaming_markdown_tail("중요: **강조 진행");
        assert_eq!(unclosed_bold.0, "중요: **강조 진행**");
        assert_eq!(
            parse_inline_markdown(&unclosed_bold.0),
            vec![
                InlineSpan::Plain("중요: ".to_string()),
                InlineSpan::Bold("강조 진행".to_string()),
            ]
        );

        let unclosed_italic = stabilize_streaming_markdown_tail("참고: *기울임 진행");
        assert_eq!(unclosed_italic.0, "참고: *기울임 진행*");
        assert_eq!(
            parse_inline_markdown(&unclosed_italic.0),
            vec![
                InlineSpan::Plain("참고: ".to_string()),
                InlineSpan::Italic("기울임 진행".to_string()),
            ]
        );

        let list_bullet = stabilize_streaming_markdown_tail("* 목록 항목");
        assert_eq!(list_bullet.0, "* 목록 항목");
        assert_eq!(
            parse_inline_markdown(&list_bullet.0),
            vec![InlineSpan::Plain("* 목록 항목".to_string())]
        );

        let bare_marker = stabilize_streaming_markdown_tail("입력 중 **");
        assert_eq!(bare_marker.0, "입력 중 **");

        let unclosed_fence_tail = "완료 문단\n\n```ts\nconst x = 1; // **keep";
        let (fence_head, fence_tail) = split_streaming_markdown_head_tail(unclosed_fence_tail);
        assert_eq!(fence_head, "완료 문단\n\n");
        assert_eq!(fence_tail, "```ts\nconst x = 1; // **keep");
        let (stabilized_fence, is_fence_unclosed) = stabilize_streaming_markdown_tail(fence_tail);
        assert!(is_fence_unclosed);
        assert_eq!(stabilized_fence, "```ts\nconst x = 1; // **keep\n```");
        let streamed_blocks = parse_streaming_message_blocks(unclosed_fence_tail);
        assert_eq!(
            streamed_blocks,
            vec![
                MessageBlock::Prose("완료 문단".to_string()),
                MessageBlock::Code {
                    lang: Some("ts".to_string()),
                    content: "const x = 1; // **keep".to_string(),
                    closed: false,
                },
            ]
        );

        let mut cache = StreamingMarkdownCache::default();
        let step1 = "고정 문단\n\n```rust\nfn ok() {}\n```\n작성 중 **토큰1";
        let step2 = "고정 문단\n\n```rust\nfn ok() {}\n```\n작성 중 **토큰1 토큰2";
        let step3 = "고정 문단\n\n```rust\nfn ok() {}\n```\n작성 중 **토큰1 토큰2** `cmd";
        let b1 = cache.parse_streaming_blocks("msg-1", step1);
        let b2 = cache.parse_streaming_blocks("msg-1", step2);
        let b3 = cache.parse_streaming_blocks("msg-1", step3);
        assert_eq!(cache.head_reparse_count, 1);
        assert_eq!(cache.head_cache_hits, 2);
        assert_eq!(&b1[..2], &b2[..2]);
        assert_eq!(&b2[..2], &b3[..2]);
        assert_eq!(
            b3.last(),
            Some(&MessageBlock::Prose(
                "작성 중 **토큰1 토큰2** `cmd`".to_string()
            ))
        );
    }

    #[test]
    fn hides_interrupt_and_stop_for_stopped_and_completed_sessions() {
        for halted in [
            "stopped",
            "completed",
            "done",
            "closed",
            "aborted",
            "cancelled",
            "failed",
            "error",
            "interrupted",
            "loading",
            "",
        ] {
            assert!(is_session_halted(halted), "expected halted for {halted}");
            assert!(!can_interrupt_session(halted));
            assert!(!can_stop_session(halted));
        }

        for running in ["active", "working", "running", "busy", "starting", "queued"] {
            assert!(!is_session_halted(running));
            assert!(can_interrupt_session(running));
            assert!(can_stop_session(running));
        }

        for idle_or_waiting in ["idle", "waiting"] {
            assert!(!is_session_halted(idle_or_waiting));
            assert!(!can_interrupt_session(idle_or_waiting));
            assert!(can_stop_session(idle_or_waiting));
        }
    }

    #[test]
    fn inline_approval_decision_folds_into_single_line_person_outcome_record() {
        let item = InboxItemView {
            id: "apr-101".to_string(),
            kind: "approval".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            title: "외부 보고서 전송".to_string(),
            body: "이메일 초안을 보냅니다.".to_string(),
            project_id: None,
            session_id: Some("sess-1".to_string()),
            request_id: Some("req-1".to_string()),
            is_factory_paused: false,
        };

        let rejected = FoldedApprovalRecord::from_inline_decision(&item.id, &item.title, false);
        assert_eq!(rejected.decision, FoldedApprovalDecision::Declined);
        assert_eq!(folded_approval_tone(rejected.decision), StatusTone::Failed);
        let line = rejected.compact_summary_line();
        assert!(!line.contains('\n'));
        assert!(line.contains("거절됨"));
        assert!(line.contains("사람이 거절해 실행하지 않았습니다."));
        assert!(!desk_protocol::contains_model_instruction_leakage(&line));

        let approved = FoldedApprovalRecord::from_inline_decision(&item.id, &item.title, true);
        assert_eq!(approved.decision, FoldedApprovalDecision::Approved);
        assert_eq!(folded_approval_tone(approved.decision), StatusTone::Done);
        let approved_line = approved.compact_summary_line();
        assert!(approved_line.contains("승인됨"));
        assert!(approved_line.contains("승인되어 실행을 진행합니다."));
    }

    #[test]
    fn thread_working_card_uses_plain_header_and_tracks_active_late_stopped_and_done() {
        let base = Instant::now();
        let items = vec![
            ThreadItemView {
                id: "u-1".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "로그인 오류 고쳐 줘".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "t-1".to_string(),
                badge: "Read".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "src/auth/login.tsx".to_string(),
                meta: Some("142줄".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "t-2".to_string(),
                badge: "Bash".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "cargo test --workspace".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];

        let active = build_thread_working_card_data(
            "sess-1",
            "working",
            false,
            &items,
            None,
            Some(base),
            Some(base + Duration::from_secs(5)),
            None,
            false,
            false,
            base + Duration::from_secs(9),
        )
        .expect("active thread should show plain working card");
        assert!(active.header.is_plain());
        assert_eq!(active.stage, WorkingStage::UsingTools);
        assert_eq!(active.visual_state, WorkingVisualState::Active);
        assert_eq!(active.formatted_elapsed(), "9초");
        assert_eq!(active.steps.len(), 2);

        let late = build_thread_working_card_data(
            "sess-1",
            "working",
            false,
            &items,
            None,
            Some(base),
            Some(base),
            None,
            false,
            false,
            base + Duration::from_secs(25),
        )
        .expect("silent >20s thread should enter late state");
        assert_eq!(late.visual_state, WorkingVisualState::Late);
        assert!(late.note.is_some());

        let stopped = build_thread_working_card_data(
            "sess-1",
            "interrupted",
            false,
            &items,
            None,
            Some(base),
            Some(base),
            Some(12_000),
            true,
            false,
            base + Duration::from_secs(12),
        )
        .expect("stopped thread should show stopped working card");
        assert_eq!(stopped.visual_state, WorkingVisualState::Stopped);
        assert_eq!(
            stopped.steps.last().map(|s| s.status),
            Some(crate::working_card::WorkingStepStatus::Done)
        );

        let done = build_thread_working_card_data(
            "sess-1",
            "completed",
            false,
            &items,
            None,
            Some(base),
            Some(base),
            Some(4_200),
            false,
            false,
            base + Duration::from_secs(5),
        )
        .expect("completed tracked turn should collapse in place");
        assert_eq!(done.visual_state, WorkingVisualState::Done);
        assert_eq!(done.stage, WorkingStage::Done);
        assert_eq!(done.formatted_elapsed(), "4.2초");
        assert_eq!(done.done_summary.as_deref(), Some("명령 1개 · 파일 1개"));
        assert!(!done.shows_steps());
        assert!(done.streaming_prose.is_none());

        let plain_items = vec![
            ThreadItemView {
                id: "u-plain".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "설명해 줘".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "a-plain".to_string(),
                badge: "에이전트".to_string(),
                role_kind: ThreadRoleKind::Assistant,
                body: "**굵은** 답변을 스트리밍 중입니다.".to_string(),
                meta: Some("작성 중…".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];
        let streaming = build_thread_working_card_data(
            "sess-plain",
            "working",
            false,
            &plain_items,
            None,
            Some(base),
            Some(base + Duration::from_secs(2)),
            None,
            false,
            false,
            base + Duration::from_secs(3),
        )
        .expect("streaming reply should keep its progress visible");
        assert_eq!(streaming.stage, WorkingStage::Writing);
        assert!(
            build_thread_working_card_data(
                "sess-plain",
                "completed",
                false,
                &plain_items,
                None,
                Some(base),
                Some(base + Duration::from_secs(2)),
                Some(4_200),
                false,
                false,
                base + Duration::from_secs(5),
            )
            .is_none()
        );
    }

    #[test]
    fn thread_composer_wrapping_clamps_height_and_builds_attachment_payload() {
        let long_mixed = "입력창 오른쪽 테두리를 넘어서지 않고 깔끔하게 자동 줄바꿈이 되어야 하며 long_identifier_without_spaces_should_also_wrap_inside_composer_bounds.";
        let rows_wide =
            estimate_wrapped_rows(long_mixed, 680.0, THREAD_COMPOSER_FONT_SIZE_PX, 1, 8);
        let rows_narrow =
            estimate_wrapped_rows(long_mixed, 240.0, THREAD_COMPOSER_FONT_SIZE_PX, 1, 8);
        assert!(rows_narrow > rows_wide);
        assert!(rows_narrow <= 8);

        let dir = std::env::temp_dir().join(format!(
            "agentflow-thread-attach-test-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let img = dir.join("capture.webp");
        let doc = dir.join("spec.md");
        std::fs::write(&img, b"RIFF").unwrap();
        std::fs::write(&doc, b"# Spec\nbody").unwrap();

        let mut pending = Vec::new();
        let (added, errs) = add_composer_attachments(&mut pending, &[img.clone(), doc.clone()]);
        assert_eq!(added, 2);
        assert!(errs.is_empty());

        let outgoing = crate::composer::compose_prompt_with_attachments("", &pending).unwrap();
        assert!(outgoing.contains("capture.webp"));
        assert!(outgoing.contains("spec.md"));

        let wire = crate::composer::build_protocol_attachments(&pending).unwrap();
        assert_eq!(wire.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hides_hook_summary_items_from_visible_rows_search_and_working_card() {
        let base = Instant::now();
        let items = vec![
            ThreadItemView {
                id: "u-1".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "빌드 확인해 줘".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "h-1".to_string(),
                badge: "훅".to_string(),
                role_kind: ThreadRoleKind::HookSummary,
                body: "훅 실행 완료: PreToolUse".to_string(),
                meta: Some("12ms".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "t-1".to_string(),
                badge: "Bash".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "cargo test".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "h-2".to_string(),
                badge: "훅".to_string(),
                role_kind: ThreadRoleKind::HookSummary,
                body: "훅 실행 완료: PostToolUse".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "a-1".to_string(),
                badge: "에이전트".to_string(),
                role_kind: ThreadRoleKind::Assistant,
                body: "테스트가 모두 통과했습니다.".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];

        assert_eq!(visible_thread_item_count(&items), 2);
        assert_eq!(
            visible_thread_item_at(&items, 0).map(|(ix, it)| (ix, it.id.as_str())),
            Some((0, "u-1"))
        );
        assert_eq!(
            visible_thread_item_at(&items, 1).map(|(ix, it)| (ix, it.id.as_str())),
            Some((4, "a-1"))
        );
        assert!(visible_thread_item_at(&items, 2).is_none());

        assert!(search_matching_thread_indices(&items, "훅 실행").is_empty());
        assert!(search_matching_thread_indices(&items, "cargo").is_empty());
        assert_eq!(search_matching_thread_indices(&items, "빌드 확인"), vec![0]);

        let card = build_thread_working_card_data(
            "sess-hook",
            "working",
            false,
            &items,
            None,
            Some(base),
            Some(base),
            None,
            false,
            false,
            base + Duration::from_secs(3),
        )
        .expect("working card should build");
        assert_eq!(card.steps.len(), 1);
        assert_eq!(card.steps[0].label, "작업 확인 중");
        assert_eq!(card.steps[0].detail, None);
        assert_eq!(card.details.commands, vec!["cargo test".to_string()]);
        assert!(!card.steps.iter().any(|s| s.label.contains("훅 실행")));
    }

    #[test]
    fn workflow_progress_btw_is_a_whole_command_not_a_message_prefix() {
        assert!(is_workflow_lookup("/btw"));
        assert!(is_workflow_lookup(" /btw 지금 어디에서 막혔나요?"));
        assert!(!is_workflow_lookup("/btween"));
        assert!(!is_workflow_lookup("설명에 /btw 포함"));
    }

    #[test]
    fn composer_turn_stoppable_only_when_ready_and_running_or_sending() {
        assert!(is_composer_turn_stoppable(true, "working", false));
        assert!(is_composer_turn_stoppable(true, "idle", true));
        assert!(!is_composer_turn_stoppable(true, "idle", false));
        assert!(!is_composer_turn_stoppable(true, "completed", false));
        assert!(!is_composer_turn_stoppable(false, "working", true));
    }

    #[test]
    fn thread_composer_stop_switches_to_send_when_draft_or_attachment_present() {
        assert!(should_render_thread_composer_stop(false, true, "", false));
        assert!(should_render_thread_composer_stop(
            false, true, "  \n\t ", false
        ));
        assert!(!should_render_thread_composer_stop(
            false,
            true,
            "후속 지시",
            false
        ));
        assert!(!should_render_thread_composer_stop(false, true, "", true));
        assert!(!should_render_thread_composer_stop(true, true, "", false));
        assert!(!should_render_thread_composer_stop(false, false, "", false));
    }

    #[test]
    fn running_turn_allows_queuing_existing_chat_without_blocking_active_state() {
        let existing = Chat::Existing(Arc::from("sess-1"));
        let new_chat = Chat::New(1);

        for status in ["active", "working", "running", "busy", "starting", "queued"] {
            assert!(should_queue_send_during_active_turn(&existing, status));
            assert!(!should_queue_send_during_active_turn(&new_chat, status));
        }
        for status in ["idle", "waiting", "completed", "failed", "archived"] {
            assert!(!should_queue_send_during_active_turn(&existing, status));
        }

        assert!(is_composer_send_enabled(
            false, true, true, true, true, false
        ));
        assert!(!is_composer_send_enabled(
            false, true, true, true, true, true
        ));
        assert!(!is_composer_send_enabled(
            false, true, true, true, false, false
        ));
        assert!(!is_composer_send_enabled(
            false, false, true, true, true, false
        ));
        assert!(!is_composer_send_enabled(
            false, true, false, true, true, false
        ));
        assert!(is_composer_send_enabled(
            true, false, false, true, true, true
        ));
        assert!(is_composer_send_enabled(
            false, true, true, false, false, false
        ));

        assert_eq!(
            composer_turn_hint(true, true, false, true, false, true, None),
            Some(QUEUE_HINT_READY_KO)
        );
        assert_eq!(
            composer_turn_hint(
                true,
                true,
                false,
                true,
                false,
                false,
                Some(QUEUE_OFFLINE_REASON_KO)
            ),
            Some(QUEUE_OFFLINE_REASON_KO)
        );
        assert_eq!(
            composer_turn_hint(true, true, false, true, true, true, None),
            Some(QUEUE_HINT_SENDING_KO)
        );
        assert_eq!(
            composer_turn_hint(true, true, false, false, false, true, None),
            Some(QUEUE_HINT_WAIT_KO)
        );
        assert_eq!(
            composer_turn_hint(false, true, false, true, false, true, None),
            None
        );
        assert_eq!(
            composer_turn_hint(true, true, true, true, false, true, None),
            None
        );
    }

    #[test]
    fn running_turn_queue_refuses_offline_archived_and_read_only_with_clear_reason() {
        let archive_notice = "보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요.";
        assert_eq!(
            resolve_queue_blocked_reason(true, archive_notice, false, true, false, false, true),
            Some(archive_notice)
        );
        assert_eq!(
            resolve_queue_blocked_reason(false, archive_notice, true, false, true, false, true),
            Some(QUEUE_READ_ONLY_REASON_KO)
        );
        assert_eq!(
            resolve_queue_blocked_reason(false, archive_notice, false, false, true, false, true),
            Some(QUEUE_OFFLINE_REASON_KO)
        );
        assert_eq!(
            resolve_queue_blocked_reason(false, archive_notice, false, true, false, false, true),
            Some(QUEUE_LOADING_REASON_KO)
        );
        assert_eq!(
            resolve_queue_blocked_reason(false, archive_notice, false, true, true, false, false),
            Some(crate::model_picker::RESELECT_MODEL_KO)
        );
        assert_eq!(
            resolve_queue_blocked_reason(false, archive_notice, false, true, true, false, true),
            None
        );
    }

    #[test]
    fn queued_outbox_blocks_duplicate_inflight_submit_and_restores_draft_on_failure() {
        let mut outbox = SendOutbox::default();
        outbox.generation = 1;
        outbox.active = Some(Origin {
            server: Arc::from("local"),
            chat: Chat::Existing(Arc::from("sess-1")),
        });
        let file = draft_file("followup.txt");
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "후속 메시지");
        let mut files = vec![file.clone()];

        let first = outbox
            .capture_composer_with_model(
                &mut composer,
                &mut files,
                StartSessionRequest::default,
                None,
            )
            .expect("first queued send");
        assert!(composer.text().is_empty());
        assert!(files.is_empty());
        assert!(outbox.sending());

        composer.replace_text_in_range(None, "중복 클릭");
        assert!(
            outbox
                .capture_composer_with_model(
                    &mut composer,
                    &mut files,
                    StartSessionRequest::default,
                    None,
                )
                .is_none()
        );
        assert_eq!(composer.text(), "중복 클릭");

        outbox.finish(first.id, Some(SendFailure::Rejected("server_busy".into())));
        assert!(!outbox.sending());
        assert!(!restore_failed_queued_draft(
            false,
            false,
            false,
            &mut composer,
            &mut files,
            first.content.text.as_ref(),
            &first.content.files,
        ));
        assert_eq!(composer.text(), "중복 클릭");

        composer.clear();
        assert!(!restore_failed_queued_draft(
            true,
            false,
            false,
            &mut composer,
            &mut files,
            first.content.text.as_ref(),
            &first.content.files,
        ));
        assert!(composer.text().is_empty());
        assert!(files.is_empty());

        assert!(!restore_failed_queued_draft(
            false,
            true,
            false,
            &mut composer,
            &mut files,
            first.content.text.as_ref(),
            &first.content.files,
        ));
        assert!(composer.text().is_empty());
        assert!(files.is_empty());

        assert!(!restore_failed_queued_draft(
            false,
            false,
            true,
            &mut composer,
            &mut files,
            first.content.text.as_ref(),
            &first.content.files,
        ));
        assert!(composer.text().is_empty());
        assert!(files.is_empty());

        composer.replace_and_mark_text_in_range(None, "ㅈ", None);
        assert!(!restore_failed_queued_draft(
            false,
            false,
            false,
            &mut composer,
            &mut files,
            first.content.text.as_ref(),
            &first.content.files,
        ));
        composer.clear();

        assert!(restore_failed_queued_draft(
            false,
            false,
            false,
            &mut composer,
            &mut files,
            first.content.text.as_ref(),
            &first.content.files,
        ));
        assert_eq!(composer.text(), "후속 메시지");
        assert_eq!(files, vec![file]);

        let retried = outbox
            .capture_composer_with_model(
                &mut composer,
                &mut files,
                StartSessionRequest::default,
                None,
            )
            .expect("retry after failure");
        assert_eq!(retried.content.text.as_ref(), "후속 메시지");
        outbox.finish(retried.id, None);
        assert!(!outbox.sending());
    }

    #[test]
    fn failed_queued_send_with_recall_keeps_exclusions_in_recovery_outbox() {
        let mut outbox = SendOutbox::default();
        outbox.generation = 7;
        assert!(!outbox.sync_recall(Some(3), false, true));
        outbox.active = Some(Origin {
            server: Arc::from("local"),
            chat: Chat::Existing(Arc::from("sess-recall")),
        });
        let recall = desk_protocol::recall::RecallSelection::new(
            "msg-recall-1".to_string(),
            Vec::new(),
            vec!["mem_alpha".to_string()],
        )
        .expect("recall selection");
        outbox.recall = Some(recall);
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "기억 제외 후속");
        let mut files = Vec::new();
        let intent = outbox
            .capture_composer_with_model(
                &mut composer,
                &mut files,
                StartSessionRequest::default,
                None,
            )
            .expect("captured send with recall");
        assert!(intent.recall.is_some());
        outbox.finish(intent.id, Some(SendFailure::Rejected("busy".into())));
        assert!(!restore_failed_queued_draft(
            false,
            false,
            intent.recall.is_some(),
            &mut composer,
            &mut files,
            intent.content.text.as_ref(),
            &intent.content.files,
        ));
        assert!(composer.text().is_empty());
        assert!(outbox.entries.contains_key(&intent.id));
        let retried = outbox
            .retry_with_model(intent.id, None, None)
            .expect("retry preserves recall");
        assert_eq!(
            retried
                .recall
                .as_ref()
                .map(|r| r.exclusions())
                .unwrap_or_default(),
            &["mem_alpha".to_string()]
        );
    }

    #[test]
    fn working_timer_sync_preserves_progress_when_was_active_false() {
        let start = Instant::now();
        let later = start + Duration::from_secs(5);
        let mut tracker = ThreadTurnProgressTracker::default();
        let mut started_at = Some(start);
        let mut last_activity = Some(start);
        assert!(tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-1",
            "파일 읽는 중…",
            Some("tool"),
            false,
            &mut last_activity,
            start + Duration::from_secs(1),
        ));
        assert!(tracker.has_active_progress());
        sync_working_tracker_for_active_turn(
            false,
            later,
            &mut started_at,
            &mut last_activity,
            &mut tracker,
        );
        assert_eq!(started_at, Some(start));
        assert_eq!(tracker.phase_label.as_deref(), Some("파일 읽는 중…"));
        assert_eq!(tracker.active_turn_id.as_deref(), Some("turn-1"));

        tracker.finish_turn();
        assert!(!tracker.has_active_progress());
        sync_working_tracker_for_active_turn(
            false,
            later,
            &mut started_at,
            &mut last_activity,
            &mut tracker,
        );
        assert_eq!(started_at, Some(later));
        assert_eq!(last_activity, Some(later));
    }

    #[test]
    fn queued_failure_clears_pending_stop_only_for_active_origin() {
        let mut pending_stop = true;
        apply_queued_failure_stop_guard(false, true, true, &mut pending_stop);
        assert!(pending_stop);

        apply_queued_failure_stop_guard(true, true, true, &mut pending_stop);
        assert!(!pending_stop);
    }

    #[test]
    fn stop_preserves_queued_messages_as_recovery_cards_and_skips_held() {
        let origin = Origin {
            server: Arc::from("local"),
            chat: Chat::Existing(Arc::from("sess-stop")),
        };
        let q1 = QueuedMessageRecord {
            id: "q-1".to_string(),
            session_id: "sess-stop".to_string(),
            input: serde_json::json!({ "text": "첫 대기 메시지", "clientMessageId": "cid-1" }),
            sender: Some("user".to_string()),
            created_at: "2026-12-27T00:00:00Z".to_string(),
            editable: Some(true),
            state: None,
        };
        let q_held = QueuedMessageRecord {
            id: "q-held".to_string(),
            session_id: "sess-stop".to_string(),
            input: serde_json::json!({ "text": "보류 메시지" }),
            sender: Some("user".to_string()),
            created_at: "2026-12-27T00:00:01Z".to_string(),
            editable: Some(true),
            state: Some("held".to_string()),
        };
        let q_file_only = QueuedMessageRecord {
            id: "q-file".to_string(),
            session_id: "sess-stop".to_string(),
            input: serde_json::json!({
                "text": "",
                "attachments": [{ "name": "spec.pdf" }]
            }),
            sender: Some("user".to_string()),
            created_at: "2026-12-27T00:00:02Z".to_string(),
            editable: Some(true),
            state: None,
        };

        let mut outbox = SendOutbox::default();
        outbox.active = Some(origin.clone());
        let mut preserved_ids = HashSet::new();
        let mut preserved_keys = std::collections::BTreeMap::new();
        let mut pending = vec![PendingQueuedSnapshot {
            send_id: 42,
            client_message_id: Some("cid-fast".to_string()),
            text: "빠른 대기 메시지".to_string(),
            attachment_names: vec!["shot.png".to_string()],
            accepted_at_queue_seq: 1,
        }];

        let count = preserve_queued_messages(
            &[q1.clone(), q_held.clone(), q_file_only.clone()],
            &mut pending,
            &mut preserved_ids,
            &mut preserved_keys,
            &origin,
            &mut outbox,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(count, 3);
        assert!(pending.is_empty());
        assert!(!outbox.sending());
        let recovered: Vec<(String, bool, String)> = outbox
            .visible()
            .filter_map(|entry| {
                let failure = entry.failure.as_ref()?;
                Some((
                    entry.intent.content.text.to_string(),
                    matches!(failure, SendFailure::Files(_)),
                    failure.reason().to_string(),
                ))
            })
            .collect();
        assert_eq!(recovered.len(), 3);
        assert_eq!(recovered[0].0, "첫 대기 메시지");
        assert!(!recovered[0].1);
        assert_eq!(recovered[1].0, "");
        assert!(recovered[1].1);
        assert!(recovered[1].2.contains("spec.pdf"));
        assert!(recovered[1].2.contains("첨부 파일은 다시 첨부해 주세요"));
        assert_eq!(recovered[2].0, "빠른 대기 메시지");
        assert!(recovered[2].1);
        assert!(recovered[2].2.contains("shot.png"));

        assert_eq!(
            preserve_queued_messages(
                &[q1.clone(), q_held, q_file_only],
                &mut pending,
                &mut preserved_ids,
                &mut preserved_keys,
                &origin,
                &mut outbox,
                crate::ui_components::nara::NaraDisplayLang::En,
            ),
            0
        );

        let en_reason = format_preserved_queue_reason(
            crate::ui_components::nara::NaraDisplayLang::En,
            &["design.png".to_string()],
            true,
        );
        assert!(en_reason.contains("Please re-attach files: design.png"));

        let alive_on_server = vec![q1.clone()];
        reconcile_queue_snapshot_and_recovery(
            &alive_on_server,
            &mut pending,
            &mut preserved_keys,
            &mut preserved_ids,
            &mut outbox,
            Some(2),
            true,
        );
        assert_eq!(outbox.visible().count(), 3);

        reconcile_queue_snapshot_and_recovery(
            &[],
            &mut pending,
            &mut preserved_keys,
            &mut preserved_ids,
            &mut outbox,
            Some(3),
            true,
        );
        assert_eq!(outbox.visible().count(), 3);

        reconcile_queue_snapshot_and_recovery(
            &alive_on_server,
            &mut pending,
            &mut preserved_keys,
            &mut preserved_ids,
            &mut outbox,
            Some(4),
            false,
        );
        let remaining: Vec<String> = outbox
            .visible()
            .map(|e| e.intent.content.text.to_string())
            .collect();
        assert_eq!(
            remaining,
            vec!["".to_string(), "빠른 대기 메시지".to_string()]
        );
        assert!(!preserved_ids.contains("q-1"));

        let mut pending_reflected = vec![PendingQueuedSnapshot {
            send_id: 99,
            client_message_id: Some("cid-1".to_string()),
            text: "첫 대기 메시지".to_string(),
            attachment_names: Vec::new(),
            accepted_at_queue_seq: 4,
        }];
        reconcile_queue_snapshot_and_recovery(
            &[q1.clone()],
            &mut pending_reflected,
            &mut preserved_keys,
            &mut preserved_ids,
            &mut outbox,
            Some(4),
            false,
        );
        assert!(pending_reflected.is_empty());

        let mut pending_consumed = vec![PendingQueuedSnapshot {
            send_id: 100,
            client_message_id: Some("cid-done".to_string()),
            text: "이미 실행된 메시지".to_string(),
            attachment_names: Vec::new(),
            accepted_at_queue_seq: 4,
        }];
        reconcile_queue_snapshot_and_recovery(
            &[],
            &mut pending_consumed,
            &mut preserved_keys,
            &mut preserved_ids,
            &mut outbox,
            Some(4),
            false,
        );
        assert_eq!(pending_consumed.len(), 1);
        reconcile_queue_snapshot_and_recovery(
            &[],
            &mut pending_consumed,
            &mut preserved_keys,
            &mut preserved_ids,
            &mut outbox,
            Some(5),
            false,
        );
        assert!(pending_consumed.is_empty());
        assert_eq!(
            preserve_queued_messages(
                &[],
                &mut pending_consumed,
                &mut preserved_ids,
                &mut preserved_keys,
                &origin,
                &mut outbox,
                crate::ui_components::nara::NaraDisplayLang::Ko,
            ),
            0
        );

        assert!(!queued_content_matches(
            &q1,
            Some("cid-other"),
            "첫 대기 메시지",
            &[],
            true,
        ));
        assert!(queued_content_matches(
            &q1,
            Some("cid-1"),
            "다른 본문",
            &[],
            false,
        ));
        assert!(queued_content_matches(
            &q1,
            None,
            "첫 대기 메시지",
            &[],
            true,
        ));
        assert!(!queued_content_matches(
            &q1,
            None,
            "첫 대기 메시지",
            &[],
            false,
        ));

        let mut seq_outbox = SendOutbox::default();
        seq_outbox.active = Some(origin.clone());
        let mut seq_preserved_ids = HashSet::new();
        let mut seq_preserved_keys = std::collections::BTreeMap::new();
        let mut seq_pending = Vec::new();
        let issued_seq = 4u64.max(5);
        let mut stop_pending = true;
        let stop_seq = issued_seq;
        assert_eq!(
            preserve_queued_messages(
                std::slice::from_ref(&q1),
                &mut seq_pending,
                &mut seq_preserved_ids,
                &mut seq_preserved_keys,
                &origin,
                &mut seq_outbox,
                crate::ui_components::nara::NaraDisplayLang::Ko,
            ),
            1
        );

        let stale_seq = 5u64;
        if stop_pending && stale_seq > stop_seq {
            stop_pending = false;
        }
        assert!(stop_pending);
        reconcile_queue_snapshot_and_recovery(
            std::slice::from_ref(&q1),
            &mut seq_pending,
            &mut seq_preserved_keys,
            &mut seq_preserved_ids,
            &mut seq_outbox,
            Some(stale_seq),
            stop_pending,
        );
        assert_eq!(seq_outbox.visible().count(), 1);

        let post_stop_seq = 6u64;
        if stop_pending && post_stop_seq > stop_seq {
            stop_pending = false;
        }
        assert!(!stop_pending);
        reconcile_queue_snapshot_and_recovery(
            std::slice::from_ref(&q1),
            &mut seq_pending,
            &mut seq_preserved_keys,
            &mut seq_preserved_ids,
            &mut seq_outbox,
            Some(post_stop_seq),
            stop_pending,
        );
        assert_eq!(seq_outbox.visible().count(), 0);
    }

    #[test]
    fn working_card_maps_failed_cancelled_and_running_tool_items_accurately() {
        use crate::working_card::WorkingStepStatus;

        let base = Instant::now();
        let items = vec![
            ThreadItemView {
                id: "u-1".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "테스트 실행".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "t-fail-1".to_string(),
                badge: "Bash".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "cargo test".to_string(),
                meta: Some("실패".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "t-fail-exit".to_string(),
                badge: "Bash".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "false".to_string(),
                meta: Some("실패 (exit 1)".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "t-cancel".to_string(),
                badge: "Read".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "src/main.rs".to_string(),
                meta: Some("취소됨".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "t-run".to_string(),
                badge: "Bash".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "cargo check".to_string(),
                meta: Some("실행 중".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];

        let card = build_thread_working_card_data(
            "sess-tools",
            "working",
            false,
            &items,
            None,
            Some(base),
            Some(base),
            None,
            false,
            false,
            base + Duration::from_secs(2),
        )
        .expect("working card should build");

        assert_eq!(card.steps.len(), 3);
        assert_eq!(card.steps[0].status, WorkingStepStatus::Failed);
        assert_eq!(card.steps[0].label, "명령 실패");
        assert_eq!(card.steps[0].detail, None);
        assert_eq!(card.steps[1].status, WorkingStepStatus::Skipped);
        assert_eq!(card.steps[1].label, "파일 읽기 취소됨");
        assert_eq!(card.steps[2].status, WorkingStepStatus::Running);
        assert_eq!(card.steps[2].label, "작업 확인 중");
        assert_eq!(card.steps[2].detail, None);
        assert_eq!(card.header_status_label(), "도구 1개 실행 중 · 2개 실패");
        assert_eq!(card.details.commands.len(), 3);
        assert_eq!(card.details.files.len(), 1);

        let mcp_items = vec![
            ThreadItemView {
                id: "u-mcp".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "프로젝트 진행해 줘".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "m-1".to_string(),
                badge: "mcp__agentflow__get_all_status".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "{}".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "m-2".to_string(),
                badge: "mcp__agentflow__get_project_status".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "{\"projectId\":\"p1\"}".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "m-3".to_string(),
                badge: "Read".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "src/lib.rs".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "m-4".to_string(),
                badge: "mcp__agentflow__message_pm".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "PM에게 전달".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "m-5".to_string(),
                badge: "Bash".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "cargo check".to_string(),
                meta: Some("실행 중".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];
        assert_eq!(visible_thread_item_count(&mcp_items), 1);
        let mcp_card = build_thread_working_card_data(
            "sess-mcp",
            "working",
            false,
            &mcp_items,
            None,
            Some(base),
            Some(base),
            None,
            false,
            false,
            base + Duration::from_secs(2),
        )
        .expect("mcp working card should build");
        assert_eq!(mcp_card.steps.len(), 3);
        assert_eq!(mcp_card.steps[0].label, "파일 살펴보는 중");
        assert_eq!(mcp_card.steps[1].label, "프로젝트 담당자에게 전달 중");
        assert_eq!(mcp_card.steps[2].label, "작업 확인 중");
        assert!(mcp_card.steps.iter().all(|s| s.detail.is_none()));

        let failed_last = build_thread_working_card_data(
            "sess-tools-fail-last",
            "working",
            false,
            &items[..3],
            None,
            Some(base),
            Some(base),
            None,
            false,
            false,
            base + Duration::from_secs(2),
        )
        .expect("active card ending in failed tool should build");
        assert_eq!(
            failed_last.steps.last().map(|s| s.status),
            Some(WorkingStepStatus::Failed)
        );
        assert_eq!(
            failed_last.steps.last().map(|s| s.label.as_str()),
            Some("명령 실패")
        );

        let cancelled_last = build_thread_working_card_data(
            "sess-tools-cancel-last",
            "working",
            false,
            &items[..4],
            None,
            Some(base),
            Some(base),
            None,
            false,
            false,
            base + Duration::from_secs(2),
        )
        .expect("active card ending in cancelled tool should build");
        assert_eq!(
            cancelled_last.steps.last().map(|s| s.status),
            Some(WorkingStepStatus::Skipped)
        );
        assert_eq!(
            cancelled_last.steps.last().map(|s| s.label.as_str()),
            Some("파일 읽기 취소됨")
        );
    }

    #[test]
    fn humanizes_known_english_approval_reasons_while_preserving_commands() {
        let input =
            "Supervised mode: every edit and command needs approval\n\n$ cargo test --workspace";
        assert_eq!(
            humanize_approval_reason_ko(input),
            "승인 확인 모드: 파일 수정이나 명령 실행 전 확인이 필요합니다.\n\n$ cargo test --workspace"
        );
        assert_eq!(
            humanize_approval_reason_ko("The agent is asking a question"),
            "에이전트가 확인 질문을 남겼습니다."
        );
        assert_eq!(
            humanize_approval_reason_ko("The agent finished planning"),
            "계획 확인이 필요합니다."
        );
        assert_eq!(
            humanize_approval_reason_ko("Claude asked for permission"),
            "실행 권한 확인이 필요합니다."
        );
        assert_eq!(
            humanize_approval_reason_ko("Writing files outside the workspace requires approval"),
            "작업 폴더 밖 파일 수정에는 확인이 필요합니다."
        );
        assert_eq!(
            humanize_approval_reason_ko("이미 한글인 설명"),
            "이미 한글인 설명"
        );
    }

    #[test]
    fn streaming_keeps_scroll_anchor_and_marks_only_new_messages() {
        let rows = |count| {
            (0..count)
                .map(|idx| ThreadItemView {
                    id: format!("message-{idx}"),
                    badge: "에이전트".to_string(),
                    role_kind: ThreadRoleKind::Assistant,
                    body: format!("답변 {idx}"),
                    meta: None,
                    error_summary: None,
                    file_evidence: None,
                    genui_blocks: None,
                })
                .collect::<Vec<_>>()
        };
        let old = rows(12);
        let mut next = rows(13);
        next[3].body.push_str(" 이어지는 내용");
        let state = ListState::new(old.len(), ListAlignment::Bottom, px(400.0));
        state.scroll_to(gpui::ListOffset {
            item_ix: 5,
            offset_in_item: px(11.0),
        });
        update_thread_list(&state, old.iter(), next.iter());
        assert_eq!(state.logical_scroll_top().item_ix, 5);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(11.0));
        assert_eq!(
            first_appended_message(&old, &next).map(|item| item.id.as_str()),
            Some("message-12")
        );
        assert!(first_appended_message(&old, &next[..12]).is_none());
        let mut pending = rows(13);
        pending[12].body.clear();
        assert!(first_appended_message(&old, &pending).is_none());
        assert_eq!(
            first_appended_message(&pending, &next).map(|item| item.id.as_str()),
            Some("message-12"),
        );
        state.scroll_to(gpui::ListOffset {
            item_ix: next.len(),
            offset_in_item: px(0.0),
        });
        update_thread_list(&state, next.iter(), rows(14).iter());
        assert_eq!(state.logical_scroll_top().item_ix, 14);
    }

    #[test]
    fn parses_inline_a2ui_blocks_and_blocks_spoofed_kinds() {
        use crate::genui_view::{GenUiResolvedView, resolve_genui_view};

        let choice = stored_inline_block(
            "msg-1:a2ui:0",
            r#"{"kind":"choice_list","title":"어떻게 진행할까요?","options":[{"id":"run","title":"분석 실행","subtitle":"읽기 전용으로 분석"}]}"#,
        )
        .expect("choice_list should parse");
        match resolve_genui_view(&choice) {
            GenUiResolvedView::ChoiceList { title, options, .. } => {
                assert_eq!(title, "어떻게 진행할까요?");
                assert_eq!(options.len(), 1);
                assert_eq!(options[0].id, "run");
            }
            other => panic!("unexpected view: {other:?}"),
        }

        let form = stored_inline_block(
            "msg-2:a2ui:0",
            r#"{"kind":"form","title":"대상 입력","fields":[{"id":"repo","label":"저장소","placeholder":"owner/repo"}]}"#,
        )
        .expect("form should parse");
        assert!(matches!(
            resolve_genui_view(&form),
            GenUiResolvedView::Form { .. }
        ));

        let spoofed_choice = stored_inline_block(
            "msg-3a:a2ui:0",
            r#"{"kind":"choice_list","title":"권한 확인","options":[{"id":"approve","title":"승인"}]}"#,
        )
        .expect("parses wire then degrades");
        assert!(matches!(
            resolve_genui_view(&spoofed_choice),
            GenUiResolvedView::Refused
        ));

        let spoofed = stored_inline_block(
            "msg-3:a2ui:0",
            r#"{"kind":"approval_button","title":"승인"}"#,
        )
        .expect("parses wire then degrades");
        assert!(matches!(
            resolve_genui_view(&spoofed),
            GenUiResolvedView::Refused
        ));
    }

    #[test]
    fn preserves_leading_indentation_and_trailing_newlines_in_transcript_and_code_blocks() {
        let input = "  들여쓰기 첫 줄\n    둘째 줄\n\n```python\n  def f():\n      return 1\n\n```\n  마무리\n";
        let blocks = parse_message_blocks(input);
        assert_eq!(
            blocks,
            vec![
                MessageBlock::Prose("  들여쓰기 첫 줄\n    둘째 줄\n".to_string()),
                MessageBlock::Code {
                    lang: Some("python".to_string()),
                    content: "  def f():\n      return 1\n".to_string(),
                    closed: true,
                },
                MessageBlock::Prose("  마무리\n".to_string()),
            ]
        );
    }

    fn sample_picker_providers_for_thread() -> Vec<PickerProvider> {
        vec![
            PickerProvider {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                supports_effort: true,
                discovery_status: None,
                discovery_error: None,
                models: vec![crate::model_picker::PickerModelOption {
                    service_tiers: Vec::new(),
                    id: "opus".to_string(),
                    label: "Claude Opus".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                    default_effort: Some("medium".to_string()),
                    is_default: true,
                }],
            },
            PickerProvider {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                supports_effort: true,
                discovery_status: None,
                discovery_error: None,
                models: vec![crate::model_picker::PickerModelOption {
                    service_tiers: Vec::new(),
                    id: "gpt-5.4".to_string(),
                    label: "GPT-5.4".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                    default_effort: Some("medium".to_string()),
                    is_default: true,
                }],
            },
            PickerProvider {
                id: "agy".to_string(),
                display_name: "AGY".to_string(),
                supports_effort: false,
                discovery_status: None,
                discovery_error: None,
                models: vec![crate::model_picker::PickerModelOption {
                    service_tiers: Vec::new(),
                    id: "gemini-4-carbon-medium".to_string(),
                    label: "Gemini 4 Carbon Medium".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: Vec::new(),
                    default_effort: None,
                    is_default: true,
                }],
            },
        ]
    }

    type RecordedModelChanges = Arc<Mutex<Vec<(Option<String>, ModelSelection)>>>;

    fn controller_with_recorder() -> (ThreadModelPickerController, RecordedModelChanges) {
        let recorded: RecordedModelChanges = Arc::new(Mutex::new(Vec::new()));
        let recorded_cb = Arc::clone(&recorded);
        let controller = ThreadModelPickerController {
            on_change_model: Some(Arc::new(move |sid, sel| {
                recorded_cb.lock().expect("recorded").push((sid, sel));
            })),
            ..Default::default()
        };
        (controller, recorded)
    }

    #[test]
    fn removed_choices_distinguish_pending_catalog_and_stale_resume_targets() {
        let (mut picker, recorded) = controller_with_recorder();
        let providers = sample_picker_providers_for_thread();
        let choice = ModelSelection {
            service_tier: None,
            provider: "claude".into(),
            model: Some("opus".into()),
            effort: None,
        };
        let scope = PickerScope::Session("a".into());
        picker.scope = scope.clone();
        picker.receive_catalog(None, Some(choice.clone()), false);
        assert!(!picker.can_resume(&scope, "a"));
        picker.receive_catalog(Some(providers.clone()), Some(choice.clone()), false);
        assert!(picker.can_resume(&scope, "a"));
        picker.receive_catalog(Some(vec![]), Some(choice.clone()), false);
        picker.scope = PickerScope::Session("b".into());
        picker.receive_catalog(Some(providers), Some(choice), false);
        assert!(picker.can_resume(&picker.scope, "b"));
        assert!(!picker.can_resume(&scope, "a"));
        assert!(!picker.can_resume(&picker.scope, "a"));
        assert!(recorded.lock().unwrap().is_empty());
    }

    #[test]
    fn removed_choices_block_send_and_stale_menu_callbacks() {
        let (mut controller, recorded) = controller_with_recorder();
        let mut providers = sample_picker_providers_for_thread();
        let choice = ModelSelection {
            service_tier: None,
            provider: "claude".into(),
            model: Some("opus".into()),
            effort: Some("medium".into()),
        };
        controller.set_state(providers.clone(), Some(choice.clone()), false);
        assert!(controller.selection_available());
        providers[0].models.retain(|m| m.id != "opus");
        controller.set_state(providers.clone(), Some(choice.clone()), false);
        controller.select_option(Some("s1".into()), choice.clone());
        assert!(!controller.selection_available());
        assert!(recorded.lock().unwrap().is_empty());
        let original = sample_picker_providers_for_thread();
        controller.scope = PickerScope::Session("s2".into());
        controller.set_state(original.clone(), Some(choice.clone()), false);
        assert!(controller.selection_available());
        controller.scope = PickerScope::Home;
        controller.set_state(original, Some(choice.clone()), false);
        assert!(!controller.selection_available());
        providers.remove(0);
        controller.set_state(providers, Some(choice), false);
        assert!(!controller.selection_available());
        controller.select_option(
            Some("s1".into()),
            ModelSelection {
                service_tier: None,
                provider: "codex".into(),
                model: Some("gpt-5.4".into()),
                effort: Some("high".into()),
            },
        );
        assert!(controller.selection_available());
        assert_eq!(recorded.lock().unwrap().len(), 1);
    }

    #[test]
    fn disabled_and_restored_provider_stays_blocked_until_an_explicit_choice() {
        let providers = sample_picker_providers_for_thread();
        for p in &providers {
            let (mut controller, recorded) = controller_with_recorder();
            let sel = ModelSelection {
                service_tier: None,
                provider: p.id.clone(),
                model: Some(p.models[0].id.clone()),
                effort: None,
            };
            controller.set_state(providers.clone(), Some(sel.clone()), false);
            controller.set_state(
                providers.iter().filter(|x| x.id != p.id).cloned().collect(),
                Some(sel.clone()),
                false,
            );
            assert!(!controller.selection_available());
            controller.set_state(providers.clone(), Some(sel.clone()), false);
            assert!(!controller.selection_available());
            assert!(recorded.lock().unwrap().is_empty());
            controller.select_option(None, sel);
            assert!(controller.selection_available());
            assert_eq!(recorded.lock().unwrap()[0].1.provider, p.id);
        }
    }

    #[test]
    fn removed_choices_block_send_after_refresh_in_another_scope() {
        let providers = sample_picker_providers_for_thread();
        for first in [
            PickerScope::Home,
            PickerScope::Session("a".into()),
            PickerScope::Project("p".into()),
        ] {
            let (mut picker, recorded) = controller_with_recorder();
            let selected = ModelSelection {
                service_tier: None,
                provider: "claude".into(),
                model: Some("opus".into()),
                effort: None,
            };
            let other = ModelSelection {
                service_tier: None,
                provider: "codex".into(),
                model: Some("gpt-5.4".into()),
                effort: None,
            };
            picker.scope = first.clone();
            picker.set_state(providers.clone(), Some(selected.clone()), false);
            picker.scope = PickerScope::Session("b".into());
            let mut removed = providers.clone();
            removed[0].models.retain(|m| m.id != "opus");
            picker.set_state(removed, Some(other.clone()), false);
            picker.set_state(providers.clone(), Some(other), false);
            assert!(picker.selection_available());
            picker.scope = first;
            picker.set_state(providers.clone(), Some(selected.clone()), false);
            assert!(!picker.selection_available());
            assert!(recorded.lock().unwrap().is_empty());
            picker.select_option(None, selected);
            assert!(picker.selection_available());
            assert_eq!(recorded.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn active_session_switches_provider_without_relocking_on_state_sync() {
        let (mut controller, recorded) = controller_with_recorder();

        let providers = sample_picker_providers_for_thread();
        assert!(controller.set_state(
            providers.clone(),
            Some(ModelSelection {
                service_tier: None,
                provider: "claude".to_string(),
                model: Some("opus".to_string()),
                effort: Some("medium".to_string()),
            }),
            false,
        ));
        assert!(!controller.lock_provider_for_session);
        assert_eq!(
            controller.model_picker_tab_provider.as_deref(),
            Some("claude")
        );

        controller.toggle();
        assert!(controller.model_picker_open);
        assert!(controller.switch_tab("codex".to_string()));
        assert_eq!(
            controller.model_picker_tab_provider.as_deref(),
            Some("codex")
        );

        let next = ModelSelection {
            service_tier: None,
            provider: "codex".to_string(),
            model: Some("gpt-5.4".to_string()),
            effort: Some("high".to_string()),
        };
        controller.select_option(Some("s1".to_string()), next.clone());
        assert!(!controller.model_picker_open);
        assert_eq!(controller.model_selection.as_ref(), Some(&next));
        assert_eq!(
            controller.model_picker_tab_provider.as_deref(),
            Some("codex")
        );
        assert_eq!(
            recorded.lock().expect("recorded").as_slice(),
            &[(Some("s1".to_string()), next.clone())]
        );

        assert!(!controller.set_state(providers.clone(), Some(next.clone()), false));
        assert!(!controller.lock_provider_for_session);
        assert_eq!(controller.model_selection.as_ref(), Some(&next));
        assert!(controller.switch_tab("claude".to_string()));
    }

    #[test]
    fn service_tier_is_isolated_per_conversation_scope() {
        let (mut controller, recorded) = controller_with_recorder();
        let providers = vec![PickerProvider {
            id: "acme".to_string(),
            display_name: "Acme".to_string(),
            supports_effort: true,
            discovery_status: None,
            discovery_error: None,
            models: vec![crate::model_picker::PickerModelOption {
                id: "m1".to_string(),
                label: "Model 1".to_string(),
                resolved_id: None,
                description: None,
                efforts: vec!["medium".to_string()],
                default_effort: Some("medium".to_string()),
                is_default: true,
                service_tiers: vec![desk_protocol::ServiceTierOption {
                    id: "fast".to_string(),
                    label: "Fast".to_string(),
                    description: None,
                }],
            }],
        }];

        controller.scope = PickerScope::Session("s-a".to_string());
        controller.set_state(providers.clone(), None, false);
        let fast_sel = ModelSelection {
            provider: "acme".to_string(),
            model: Some("m1".to_string()),
            effort: Some("medium".to_string()),
            service_tier: Some("fast".to_string()),
        };
        controller.select_option(Some("s-a".to_string()), fast_sel.clone());
        assert_eq!(
            controller
                .choices
                .get(&PickerScope::Session("s-a".to_string()))
                .and_then(|v| v.as_ref())
                .and_then(|s| s.service_tier.as_deref()),
            Some("fast")
        );

        controller.scope = PickerScope::Session("s-b".to_string());
        controller.set_state(
            providers,
            Some(ModelSelection {
                provider: "acme".to_string(),
                model: Some("m1".to_string()),
                effort: Some("medium".to_string()),
                service_tier: None,
            }),
            false,
        );
        assert_eq!(
            controller
                .choices
                .get(&PickerScope::Session("s-b".to_string()))
                .and_then(|v| v.as_ref())
                .and_then(|s| s.service_tier.as_deref()),
            None
        );
        assert_eq!(
            controller
                .choices
                .get(&PickerScope::Session("s-a".to_string()))
                .and_then(|v| v.as_ref())
                .and_then(|s| s.service_tier.as_deref()),
            Some("fast")
        );
        assert_eq!(
            recorded.lock().expect("recorded").as_slice(),
            &[(Some("s-a".to_string()), fast_sel)]
        );
    }

    #[test]
    fn new_draft_picks_agy_model_and_keeps_tab_provider_valid() {
        let (mut controller, recorded) = controller_with_recorder();

        let providers = sample_picker_providers_for_thread();
        assert!(controller.set_state(providers.clone(), None, false));
        assert_eq!(
            controller.model_picker_tab_provider.as_deref(),
            Some("claude")
        );

        controller.toggle();
        assert!(controller.switch_tab("agy".to_string()));
        let picked = ModelSelection {
            service_tier: None,
            provider: "agy".to_string(),
            model: Some("gemini-4-carbon-medium".to_string()),
            effort: None,
        };
        controller.select_option(None, picked.clone());
        assert_eq!(controller.model_selection.as_ref(), Some(&picked));
        assert_eq!(
            recorded.lock().expect("recorded").as_slice(),
            &[(None, picked)]
        );

        let without_agy = vec![providers[0].clone(), providers[1].clone()];
        assert!(controller.set_state(without_agy, None, false));
        assert_eq!(
            controller.model_picker_tab_provider.as_deref(),
            Some("claude")
        );

        controller.provider_registry = desk_protocol::ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                enabled: true,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    read_only: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                enabled: true,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    read_only: false,
                    ..Default::default()
                },
                ..Default::default()
            },
        ]);
        controller.model_selection = Some(ModelSelection {
            service_tier: None,
            provider: "agy".to_string(),
            model: Some("gemini-4-carbon-medium".to_string()),
            effort: None,
        });
        controller.model_picker_open = false;
        assert!(controller.selected_provider_lacks_read_only());
        controller.model_selection = Some(ModelSelection {
            service_tier: None,
            provider: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: None,
        });
        assert!(!controller.selected_provider_lacks_read_only());

        assert!(controller.switch_tab(crate::model_picker::FAVORITES_TAB_ID.to_string()));
        assert_eq!(
            controller.model_picker_tab_provider.as_deref(),
            Some(crate::model_picker::FAVORITES_TAB_ID)
        );
        let refreshed_providers = vec![providers[0].clone()];
        let _ = controller.set_state(
            refreshed_providers,
            controller.model_selection.clone(),
            false,
        );
        assert_eq!(
            controller.model_picker_tab_provider.as_deref(),
            Some(crate::model_picker::FAVORITES_TAB_ID)
        );
    }

    #[test]
    fn draft_autonomy_is_isolated_from_session_and_respects_cap() {
        use crate::ui_components::nara::NaraAutonomyLevel;

        let mut draft = None;
        let mut session = None;
        let mut requested = None;
        let mut effective = None;
        let mut err = Some("409 session_read_only".to_string());

        assert_eq!(
            resolve_permission_levels_from(
                true,
                draft,
                session,
                effective,
                Some(NaraAutonomyLevel::ReadOnly),
                Some(NaraAutonomyLevel::Full),
            ),
            (NaraAutonomyLevel::ReadOnly, NaraAutonomyLevel::ReadOnly)
        );

        apply_permission_selection_to_fields(
            true,
            NaraAutonomyLevel::Full,
            Some(NaraAutonomyLevel::Supervised),
            &mut draft,
            &mut session,
            &mut requested,
            &mut effective,
            &mut err,
        );
        assert!(err.is_none());
        assert_eq!(draft, Some(NaraAutonomyLevel::Full));
        assert!(session.is_none());
        assert!(requested.is_none());
        assert!(effective.is_none());
        assert_eq!(
            resolve_permission_levels_from(
                true,
                draft,
                session,
                effective,
                Some(NaraAutonomyLevel::ReadOnly),
                Some(NaraAutonomyLevel::Supervised),
            ),
            (NaraAutonomyLevel::Full, NaraAutonomyLevel::Supervised)
        );
    }

    #[test]
    fn draft_autonomy_captures_single_source_and_stays_in_sync_for_unchanged_start() {
        use crate::ui_components::nara::NaraAutonomyLevel;

        let mut outbox = SendOutbox::default();
        outbox.generation = 1;
        let chat = outbox.fresh_chat();
        outbox.active = Some(Origin {
            server: Arc::from("srv-1"),
            chat,
        });
        let mut draft_autonomy = Some(NaraAutonomyLevel::ReadOnly);
        let base_start = || StartSessionRequest {
            project_id: Some("proj-1".to_string()),
            ..Default::default()
        };

        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "start task");
        let mut files = Vec::new();
        let intent = outbox
            .capture_composer_with_model(
                &mut composer,
                &mut files,
                || capture_start_with_draft_autonomy(&base_start, draft_autonomy),
                None,
            )
            .expect("new chat intent");

        assert_eq!(
            intent
                .content
                .start
                .as_ref()
                .and_then(|s| s.autonomy.as_deref()),
            Some("read_only")
        );
        assert_eq!(
            intent.content.start.as_ref(),
            Some(&capture_start_with_draft_autonomy(
                &base_start,
                draft_autonomy
            ))
        );

        outbox.finish(intent.id, Some(SendFailure::Rejected("blocked".into())));
        assert_eq!(draft_autonomy, Some(NaraAutonomyLevel::ReadOnly));
        assert_eq!(
            intent.content.start.as_ref(),
            Some(&capture_start_with_draft_autonomy(
                &base_start,
                draft_autonomy
            ))
        );

        draft_autonomy = None;
        assert_ne!(
            intent.content.start.as_ref(),
            Some(&capture_start_with_draft_autonomy(
                &base_start,
                draft_autonomy
            ))
        );
    }

    #[test]
    fn turn_progress_resets_liveness_displays_phase_and_rejects_late_events() {
        let base = Instant::now();
        let mut tracker = ThreadTurnProgressTracker::default();
        let mut last_activity = Some(base);

        assert!(!tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-other",
            "turn-1",
            "다른 세션 진행 중…",
            Some("thinking"),
            false,
            &mut last_activity,
            base + Duration::from_secs(10),
        ));
        assert_eq!(last_activity, Some(base));
        assert_eq!(tracker.phase_label, None);

        let at_25s = base + Duration::from_secs(25);
        assert!(tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-1",
            "도구 결과 분석 중…",
            Some("thinking"),
            false,
            &mut last_activity,
            at_25s,
        ));
        assert_eq!(last_activity, Some(at_25s));
        assert_eq!(tracker.phase_label.as_deref(), Some("도구 결과 분석 중…"));

        let mut card = build_thread_working_card_data(
            "sess-1",
            "working",
            false,
            &[],
            None,
            Some(base),
            last_activity,
            None,
            false,
            false,
            at_25s + Duration::from_secs(4),
        )
        .expect("active card after progress");
        apply_progress_to_working_card(&mut card, &tracker);
        assert_eq!(card.visual_state, WorkingVisualState::Active);
        assert!(card.note.is_none());
        assert_eq!(card.header_status_label(), "도구 결과 분석 중…");
        assert_eq!(card.stage, WorkingStage::UsingTools);
        assert_eq!(card.steps.len(), 1);
        assert_eq!(card.steps[0].label, "도구 결과 분석 중…");
        assert_eq!(
            card.steps[0].status,
            crate::working_card::WorkingStepStatus::Running
        );

        assert!(tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-2",
            "생각 중…",
            Some("running"),
            false,
            &mut last_activity,
            at_25s + Duration::from_secs(5),
        ));
        assert!(tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-2",
            "search_docs 실행 중…",
            Some("running"),
            false,
            &mut last_activity,
            at_25s + Duration::from_secs(6),
        ));
        assert!(tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-2",
            "thread_pane.rs 수정 중…",
            Some("running"),
            false,
            &mut last_activity,
            at_25s + Duration::from_secs(7),
        ));
        let mut codex_card = build_thread_working_card_data(
            "sess-1",
            "working",
            false,
            &[],
            None,
            Some(base),
            last_activity,
            None,
            false,
            false,
            at_25s + Duration::from_secs(8),
        )
        .expect("codex active card");
        apply_progress_to_working_card(&mut codex_card, &tracker);
        assert_eq!(codex_card.stage, WorkingStage::UsingTools);
        assert_eq!(codex_card.steps.len(), 3);
        assert_eq!(
            codex_card.steps[0].status,
            crate::working_card::WorkingStepStatus::Done
        );
        assert_eq!(codex_card.steps[0].label, "생각 중…");
        assert_eq!(codex_card.steps[1].label, "search_docs 실행 중…");
        assert_eq!(codex_card.steps[2].label, "thread_pane.rs 수정 중…");
        assert_eq!(
            codex_card.steps[2].status,
            crate::working_card::WorkingStepStatus::Running
        );
        assert_eq!(codex_card.steps[2].kind, WorkingStepKind::Write);

        tracker.finish_turn();
        assert_eq!(tracker.phase_label, None);
        assert_eq!(tracker.active_turn_id, None);

        let at_35s = base + Duration::from_secs(35);
        assert!(!tracker.apply_progress(
            Some("sess-1"),
            false,
            "sess-1",
            "turn-1",
            "늦은 하트비트",
            Some("thinking"),
            true,
            &mut last_activity,
            at_35s,
        ));
        let last_active_at = at_25s + Duration::from_secs(7);
        assert_eq!(last_activity, Some(last_active_at));
        assert_eq!(tracker.phase_label, None);

        assert!(!tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-1",
            "완료된 턴의 늦은 하트비트",
            Some("thinking"),
            true,
            &mut last_activity,
            at_35s,
        ));
        assert_eq!(last_activity, Some(last_active_at));
        assert_eq!(tracker.phase_label, None);
    }

    #[test]
    fn parses_inline_markdown_links_and_blocks_xss_and_path_traversal() {
        let parsed = parse_inline_markdown(
            "자세한 [근거](/repo/docs/spec.md:54)와 [문서](https://example.com/guide)를 확인하세요.",
        );
        assert_eq!(
            parsed,
            vec![
                InlineSpan::Plain("자세한 ".to_string()),
                InlineSpan::Link {
                    label: "근거".to_string(),
                    target: "/repo/docs/spec.md:54".to_string(),
                },
                InlineSpan::Plain("와 ".to_string()),
                InlineSpan::Link {
                    label: "문서".to_string(),
                    target: "https://example.com/guide".to_string(),
                },
                InlineSpan::Plain("를 확인하세요.".to_string()),
            ]
        );

        let unsafe_links = parse_inline_markdown(
            "[스크립트](javascript:alert(1)) 및 [상위경로](../../etc/passwd) 및 [데이터](data:text/html,hi) 및 [평문HTTP](http://evil.example/a)",
        );
        assert!(
            unsafe_links
                .iter()
                .all(|span| !matches!(span, InlineSpan::Link { .. })),
            "unsafe links must never parse as clickable links: {unsafe_links:?}"
        );

        let root = Path::new("/workspace/project");
        assert_eq!(
            classify_markdown_link_target("/workspace/project/src/main.rs:42", Some(root)),
            MarkdownLinkTarget::WorkspaceFile {
                path: "/workspace/project/src/main.rs".to_string(),
                line: Some(42),
            }
        );
        assert_eq!(
            classify_markdown_link_target("docs/plan.md:10-20", Some(root)),
            MarkdownLinkTarget::WorkspaceFile {
                path: "/workspace/project/docs/plan.md".to_string(),
                line: Some(10),
            }
        );
        assert_eq!(
            classify_markdown_link_target("/etc/passwd", Some(root)),
            MarkdownLinkTarget::Rejected
        );
        assert_eq!(
            classify_markdown_link_target("../secret.env", Some(root)),
            MarkdownLinkTarget::Rejected
        );
        assert_eq!(
            classify_markdown_link_target("javascript:void(0)", Some(root)),
            MarkdownLinkTarget::Rejected
        );
        assert_eq!(
            classify_markdown_link_target("https://docs.example.org/api", Some(root)),
            MarkdownLinkTarget::ExternalHttps("https://docs.example.org/api".to_string())
        );
        assert_eq!(
            classify_markdown_link_target("/workspace/project/src/main.rs:42", None),
            MarkdownLinkTarget::Rejected
        );
        assert_eq!(
            classify_markdown_link_target("docs/plan.md:10", None),
            MarkdownLinkTarget::Rejected
        );
        assert_eq!(
            classify_markdown_link_target("https://docs.example.org/api", None),
            MarkdownLinkTarget::ExternalHttps("https://docs.example.org/api".to_string())
        );
        assert_eq!(
            classify_markdown_link_target("/workspace/project/evil.command", Some(root)),
            MarkdownLinkTarget::Rejected
        );
        assert_eq!(
            classify_markdown_link_target("/workspace/project/run.sh", Some(root)),
            MarkdownLinkTarget::Rejected
        );
        assert_eq!(
            classify_markdown_link_target("/workspace/project/Malicious.app", Some(root)),
            MarkdownLinkTarget::Rejected
        );
        assert_eq!(
            classify_markdown_link_target(
                "/workspace/project/Tool.app/Contents/Info.plist",
                Some(root)
            ),
            MarkdownLinkTarget::Rejected
        );
        assert_eq!(
            classify_markdown_link_target("/workspace/project/.env", Some(root)),
            MarkdownLinkTarget::Rejected
        );
        let unsafe_exec_links = parse_inline_markdown(
            "[실행](/workspace/evil.command) [스크립트](run.sh) [앱](App.app)",
        );
        assert!(
            unsafe_exec_links
                .iter()
                .all(|span| !matches!(span, InlineSpan::Link { .. })),
            "executable links must not parse as clickable spans: {unsafe_exec_links:?}"
        );

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let (text, runs, link_ranges) = build_inline_markdown_runs_with_links(
                "참고: [근거](/repo/a.md:12)",
                palette,
                rgb(palette.fg),
                rgb(palette.s2),
            );
            assert_eq!(text, "참고: 근거");
            assert_eq!(link_ranges.len(), 1);
            let (range, target) = &link_ranges[0];
            assert_eq!(&text[range.clone()], "근거");
            assert_eq!(target, "/repo/a.md:12");
            assert!(runs.iter().any(|r| r.underline.is_some()));
            let total_len: usize = runs.iter().map(|r| r.len).sum();
            assert_eq!(total_len, text.len());
        }
    }

    #[test]
    fn builds_safe_cross_platform_workspace_file_reveal_commands() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "desk-gpui-link-reveal-{}-{nonce}",
            std::process::id()
        ));
        let workspace = base.join("workspace");
        let src_dir = workspace.join("src");
        let outside_dir = base.join("outside");
        std::fs::create_dir_all(&src_dir).expect("create src");
        std::fs::create_dir_all(&outside_dir).expect("create outside");

        let safe_file = src_dir.join("main.rs");
        let unsafe_script = src_dir.join("run.sh");
        let outside_file = outside_dir.join("notes.md");
        std::fs::write(&safe_file, "fn main() {}\n").expect("write safe_file");
        std::fs::write(&unsafe_script, "#!/bin/sh\n").expect("write unsafe_script");
        std::fs::write(&outside_file, "secret\n").expect("write outside_file");

        let canon_file = safe_file.canonicalize().expect("canon safe_file");
        let canon_src_dir = src_dir.canonicalize().expect("canon src_dir");

        let mac = build_workspace_file_reveal_command(
            &safe_file,
            &workspace,
            WorkspaceFileRevealOs::MacOs,
        )
        .expect("macos command");
        assert_eq!(mac.program, "open");
        assert_eq!(
            mac.args,
            vec![
                std::ffi::OsString::from("-R"),
                std::ffi::OsString::from("--"),
                canon_file.clone().into_os_string(),
            ]
        );

        let linux = build_workspace_file_reveal_command(
            &safe_file,
            &workspace,
            WorkspaceFileRevealOs::Linux,
        )
        .expect("linux command");
        assert_eq!(linux.program, "xdg-open");
        assert_eq!(linux.args, vec![canon_src_dir.into_os_string()]);

        let win = build_workspace_file_reveal_command(
            &safe_file,
            &workspace,
            WorkspaceFileRevealOs::Windows,
        )
        .expect("windows command");
        assert_eq!(win.program, "explorer");
        let mut expected_win_arg = std::ffi::OsString::from("/select,");
        expected_win_arg.push(strip_windows_verbatim_prefix(canon_file.as_os_str()));
        assert_eq!(win.args, vec![expected_win_arg]);
        assert!(
            !win.args[0].to_string_lossy().contains(r"\\?\"),
            "explorer /select argument must not include Windows verbatim prefix"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(std::ffi::OsStr::new(r"\\?\C:\workspace\src\main.rs")),
            std::ffi::OsString::from(r"C:\workspace\src\main.rs")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(std::ffi::OsStr::new(
                r"\\?\UNC\server\share\src\main.rs"
            )),
            std::ffi::OsString::from(r"\\server\share\src\main.rs")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(std::ffi::OsStr::new("/workspace/src/main.rs")),
            std::ffi::OsString::from("/workspace/src/main.rs")
        );

        for os in [
            WorkspaceFileRevealOs::MacOs,
            WorkspaceFileRevealOs::Linux,
            WorkspaceFileRevealOs::Windows,
        ] {
            assert_eq!(
                build_workspace_file_reveal_command(&unsafe_script, &workspace, os),
                None
            );
            assert_eq!(
                build_workspace_file_reveal_command(&outside_file, &workspace, os),
                None
            );
            assert_eq!(
                build_workspace_file_reveal_command(&src_dir, &workspace, os),
                None
            );
            assert_eq!(
                build_workspace_file_reveal_command(&src_dir.join("missing.rs"), &workspace, os),
                None
            );
        }

        #[cfg(unix)]
        {
            let escaping_link = src_dir.join("escape.md");
            std::os::unix::fs::symlink(&outside_file, &escaping_link).expect("create symlink");
            for os in [
                WorkspaceFileRevealOs::MacOs,
                WorkspaceFileRevealOs::Linux,
                WorkspaceFileRevealOs::Windows,
            ] {
                assert_eq!(
                    build_workspace_file_reveal_command(&escaping_link, &workspace, os),
                    None
                );
            }
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_gfm_tables_headings_lists_and_blockquotes() {
        let md = "\
## 검토 결과

> 핵심 요약입니다.
> 두 번째 인용 줄입니다.

- 첫 번째 항목 [근거](/repo/a.rs:10)
- 두 번째 항목

1. 순서 항목 하나
2. 순서 항목 둘

| 항목 | 상태 | 비고 |
| --- | :---: | ---: |
| 라우팅 | 통과 | `room_runner.rs` |
| 표 렌더링 | 완료 | 가로 스크롤 |
";
        let blocks = parse_message_blocks(md);
        assert_eq!(
            blocks,
            vec![
                MessageBlock::Heading {
                    level: 2,
                    text: "검토 결과".to_string(),
                },
                MessageBlock::Blockquote("핵심 요약입니다.\n두 번째 인용 줄입니다.".to_string()),
                MessageBlock::BulletList {
                    ordered: false,
                    items: vec![
                        "첫 번째 항목 [근거](/repo/a.rs:10)".to_string(),
                        "두 번째 항목".to_string(),
                    ],
                },
                MessageBlock::BulletList {
                    ordered: true,
                    items: vec!["순서 항목 하나".to_string(), "순서 항목 둘".to_string(),],
                },
                MessageBlock::Table {
                    headers: vec!["항목".to_string(), "상태".to_string(), "비고".to_string()],
                    rows: vec![
                        vec![
                            "라우팅".to_string(),
                            "통과".to_string(),
                            "`room_runner.rs`".to_string(),
                        ],
                        vec![
                            "표 렌더링".to_string(),
                            "완료".to_string(),
                            "가로 스크롤".to_string(),
                        ],
                    ],
                },
            ]
        );
    }

    #[test]
    fn parses_gfm_tables_with_escaped_pipes_code_pipes_and_single_column() {
        let md = "\
| 명령 | 설명 |
| --- | --- |
| `a | b` | foo \\| bar |

| 단일 열 |
| --- |
| 값 하나 |
";
        let blocks = parse_message_blocks(md);
        assert_eq!(
            blocks,
            vec![
                MessageBlock::Table {
                    headers: vec!["명령".to_string(), "설명".to_string()],
                    rows: vec![vec!["`a | b`".to_string(), "foo | bar".to_string()]],
                },
                MessageBlock::Table {
                    headers: vec!["단일 열".to_string()],
                    rows: vec![vec!["값 하나".to_string()]],
                },
            ]
        );
    }

    #[test]
    fn markdown_block_ctx_allocates_disjoint_monotonic_block_ids() {
        let counter = MarkdownBlockTextCtx::new_counter();
        let mut ids = HashSet::new();
        for seq in 0..320usize {
            let id = allocate_markdown_block_id(7, 2, &counter);
            assert!(ids.insert(id), "duplicate block id at seq {seq}");
        }
        assert_eq!(ids.len(), 320);
        assert_eq!(counter.get(), 320);
    }

    #[test]
    fn idle_compact_suggestion_triggers_only_when_idle_above_150k_and_not_dismissed() {
        assert!(!should_show_compact_suggestion(false, None, false));
        assert!(!should_show_compact_suggestion(false, Some(149_999), false));
        assert!(should_show_compact_suggestion(
            false,
            Some(LONG_CONTEXT_COMPACT_THRESHOLD_TOKENS),
            false
        ));
        assert!(should_show_compact_suggestion(false, Some(220_000), false));
        assert!(!should_show_compact_suggestion(true, Some(220_000), false));
        assert!(!should_show_compact_suggestion(false, Some(220_000), true));

        assert_eq!(format_context_tokens_korean(850), "850 토큰");
        assert_eq!(format_context_tokens_korean(150_000), "150K 토큰");
        assert_eq!(format_context_tokens_korean(1_250_000), "1.2M 토큰");
        assert_eq!(
            format_idle_compact_suggestion_body(185_000),
            "현재 컨텍스트 185K 토큰입니다. 응답 품질을 유지하려면 새 작업을 열어 깔끔하게 시작할 수 있습니다."
        );

        let mut dismissed = std::collections::VecDeque::new();
        record_dismissed_compact_session(&mut dismissed, "sess-a".to_string());
        assert!(dismissed.iter().any(|id| id == "sess-a"));
        assert!(!dismissed.iter().any(|id| id == "sess-b"));
        for i in 0..70 {
            record_dismissed_compact_session(&mut dismissed, format!("sess-{i}"));
        }
        assert!(dismissed.len() <= MAX_DISMISSED_COMPACT_SESSIONS);
    }

    #[test]
    fn context_display_strictly_separates_unknown_from_observed_zero_and_policy_from_counts() {
        use desk_protocol::{SessionCompactionPolicySummary, SessionContextUsageSummary};

        let unknown = SessionContextUsageSummary {
            model: Some("claude-sonnet-4-6".to_string()),
            usage_status: "unknown".to_string(),
            used_tokens: None,
            remaining_tokens: None,
            context_window_tokens: Some(200_000),
            used_percent: None,
            compaction: SessionCompactionPolicySummary {
                owner: "provider".to_string(),
                source: "provider_default".to_string(),
                inherited_from: Some("provider".to_string()),
                threshold_percent: None,
                threshold_tokens: None,
                would_trigger: None,
                auto_compact_count: 0,
                manual_compact_count: 0,
                total_compact_count: 0,
                ..Default::default()
            },
        };
        let d_unknown = build_session_context_display(&unknown);
        assert!(!d_unknown.is_observed);
        assert_eq!(d_unknown.usage_summary, "미상(—) / 200K · 잔량 —");
        assert_eq!(d_unknown.used_percent_clamped, None);
        assert_eq!(d_unknown.owner_label, "프로바이더");
        assert_eq!(d_unknown.source_label, "프로바이더 기본 위임");
        assert!(!d_unknown.can_release_override);
        assert!(!should_show_compact_suggestion_for_context(
            false,
            Some(&unknown),
            Some(200_000),
            false
        ));

        let observed_zero = SessionContextUsageSummary {
            model: Some("claude-opus-4-6[1m]".to_string()),
            usage_status: "observed".to_string(),
            used_tokens: Some(0),
            remaining_tokens: Some(1_000_000),
            context_window_tokens: Some(1_000_000),
            used_percent: Some(0.0),
            compaction: SessionCompactionPolicySummary {
                owner: "session".to_string(),
                source: "session_override".to_string(),
                inherited_from: None,
                threshold_percent: Some(40),
                threshold_tokens: Some(400_000),
                would_trigger: Some(false),
                auto_compact_count: 1,
                manual_compact_count: 2,
                total_compact_count: 3,
                ..Default::default()
            },
        };
        let d_zero = build_session_context_display(&observed_zero);
        assert!(d_zero.is_observed);
        assert_eq!(d_unknown.meter_mark(), Some("–"));
        assert_eq!(
            build_session_context_display(&observed_zero)
                .with_freshness(true)
                .meter_mark(),
            Some("!")
        );
        assert_eq!(d_zero.meter_mark(), None);
        assert_eq!(d_zero.usage_summary, "0 / 1.0M · 잔량 1.0M · 0%");
        assert_eq!(d_zero.used_percent_clamped, Some(0.0));
        assert_eq!(d_zero.owner_label, "세션");
        assert_eq!(d_zero.source_label, "세션 설정");
        assert_eq!(d_zero.policy_summary, "설정 기준 · 자동 압축 40% (400K)");
        assert_eq!(
            d_zero.counts_summary,
            "실제 압축 · 자동 1 · 수동 2 · 합계 3"
        );
        assert!(d_zero.can_release_override);
        assert!(!should_show_compact_suggestion_for_context(
            false,
            Some(&observed_zero),
            Some(200_000),
            false
        ));

        let triggered = SessionContextUsageSummary {
            model: Some("claude-sonnet-4-6".to_string()),
            usage_status: "observed".to_string(),
            used_tokens: Some(30_000),
            remaining_tokens: Some(170_000),
            context_window_tokens: Some(200_000),
            used_percent: Some(15.0),
            compaction: SessionCompactionPolicySummary {
                owner: "user".to_string(),
                source: "user_setting".to_string(),
                inherited_from: Some("global".to_string()),
                threshold_percent: Some(10),
                threshold_tokens: Some(20_000),
                would_trigger: Some(true),
                auto_compact_count: 0,
                manual_compact_count: 0,
                total_compact_count: 0,
                ..Default::default()
            },
        };
        let d_trig = build_session_context_display(&triggered);
        assert!(d_trig.policy_summary.contains("임계 도달"));
        assert_eq!(
            d_trig.counts_summary,
            "실제 압축 · 자동 0 · 수동 0 · 합계 0"
        );
        assert!(should_show_compact_suggestion_for_context(
            false,
            Some(&triggered),
            None,
            false
        ));

        let desk_bot_window = SessionContextUsageSummary {
            model: Some("claude-sonnet-4-6".to_string()),
            usage_status: "observed".to_string(),
            used_tokens: Some(12_000),
            remaining_tokens: Some(188_000),
            context_window_tokens: Some(200_000),
            used_percent: Some(6.0),
            compaction: SessionCompactionPolicySummary {
                owner: "desk".to_string(),
                source: "desk_bot_window".to_string(),
                inherited_from: None,
                threshold_percent: None,
                threshold_tokens: None,
                would_trigger: None,
                recent_messages_window: Some(20),
                scope: Some("conversation".to_string()),
                conversation_id: Some("conv-bot-1".to_string()),
                auto_compact_count: 3,
                manual_compact_count: 0,
                total_compact_count: 3,
                desk_compact_count: 2,
                provider_compact_count: 1,
                count_status: Some("exact".to_string()),
                idle: None,
            },
        };
        let d_bot = build_session_context_display(&desk_bot_window);
        assert_eq!(d_bot.owner_label, "Nara");
        assert_eq!(d_bot.source_label, "Nara 직접 요약 (최근 20개)");
        assert_eq!(
            d_bot.policy_summary,
            "설정 기준 · 최근 20개 유지 (전역 임계값 미적용)"
        );
        assert_eq!(
            d_bot.counts_summary,
            "실제 압축 · Nara 2 · 프로바이더 1 · 합계 3"
        );

        let mut desk_bot_unknown = desk_bot_window.clone();
        desk_bot_unknown.compaction.auto_compact_count = 0;
        desk_bot_unknown.compaction.total_compact_count = 0;
        desk_bot_unknown.compaction.desk_compact_count = 0;
        desk_bot_unknown.compaction.provider_compact_count = 0;
        desk_bot_unknown.compaction.count_status = Some("unknown".to_string());
        let d_bot_unknown = build_session_context_display(&desk_bot_unknown);
        assert_eq!(
            d_bot_unknown.counts_summary,
            "실제 압축 · 미확인 (과거 요약 미기록)"
        );
    }

    #[test]
    fn work_items_checklist_helpers_cover_counts_badges_prompt_and_ssot_themes() {
        let make_item =
            |id: &str, seq: i64, status: &str, title: &str, constraint: Option<&str>| {
                SessionWorkItem {
                    id: id.to_string(),
                    session_id: "sess-1".to_string(),
                    project_id: None,
                    origin_turn_seq: seq,
                    title: title.to_string(),
                    verbatim_constraint: constraint.map(ToString::to_string),
                    status: status.to_string(),
                    evidence_ref: None,
                    done_report: None,
                    revision: 1,
                    created_at: "2026-12-04T00:00:00Z".to_string(),
                    updated_at: "2026-12-04T00:00:00Z".to_string(),
                }
            };

        assert_eq!(count_open_work_items(&[]), 0);
        assert!(build_unfinished_work_items_resume_prompt(&[]).is_none());

        let items = vec![
            make_item(
                "wi-1",
                1,
                "open",
                "결제 웹훅 검증",
                Some("재시도는 최대 5회"),
            ),
            make_item(
                "wi-2",
                2,
                "in_progress",
                "체크리스트 바 추가",
                Some("raw hex 0건"),
            ),
            make_item("wi-3", 3, "blocked", "실기기 캡처 확인", None),
            make_item(
                "wi-4",
                4,
                "verified_done",
                "마이그레이션 완료",
                Some("완료된 항목"),
            ),
            make_item(
                "wi-5",
                5,
                "dropped_by_user",
                "불필요한 옵션 제거",
                Some("제외된 항목"),
            ),
        ];

        assert_eq!(count_open_work_items(&items), 3);
        let prompt = build_unfinished_work_items_resume_prompt(&items).expect("resume prompt");
        assert!(prompt.contains("결제 웹훅 검증"));
        assert!(prompt.contains("재시도는 최대 5회"));
        assert!(prompt.contains("체크리스트 바 추가"));
        assert!(prompt.contains("raw hex 0건"));
        assert!(prompt.contains("실기기 캡처 확인"));
        assert!(!prompt.contains("마이그레이션 완료"));
        assert!(!prompt.contains("불필요한 옵션 제거"));

        for (status, expected_label, expected_tone) in [
            ("open", "대기", StatusTone::Idle),
            ("in_progress", "진행 중", StatusTone::Running),
            ("blocked", "막힘", StatusTone::Needs),
            ("verified_done", "완료", StatusTone::Done),
            ("dropped_by_user", "제외됨", StatusTone::Idle),
        ] {
            let spec = work_item_status_badge_spec(status);
            assert_eq!(spec.label, expected_label);
            assert_eq!(spec.tone, expected_tone);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let palette = ThemePalette::for_mode(mode);
                let (fg, bg, border) = palette.badge_colors(spec.tone);
                assert_ne!(fg, Hsla::from(bg));
                assert!(bg.a > 0.0 && border.a > 0.0);
                let _ = status_badge(palette, spec);
            }
        }
    }

    #[test]
    fn work_items_order_rejects_stale_ledger_and_request_sequences() {
        let initial = WorkItemsOrderMarker {
            ledger_seq: Some(10),
            request_seq: Some(2),
        };
        assert!(!should_apply_work_items_update(
            Some(initial),
            WorkItemsOrderMarker {
                ledger_seq: Some(9),
                request_seq: Some(3),
            }
        ));
        assert!(should_apply_work_items_update(
            Some(initial),
            WorkItemsOrderMarker {
                ledger_seq: Some(10),
                request_seq: None,
            }
        ));
        assert!(should_apply_work_items_update(
            Some(initial),
            WorkItemsOrderMarker {
                ledger_seq: Some(11),
                request_seq: Some(1),
            }
        ));
        assert!(!should_apply_work_items_update(
            Some(initial),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: Some(1),
            }
        ));
        assert!(should_apply_work_items_update(
            Some(initial),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: Some(3),
            }
        ));
        let merged = merge_work_items_order(
            Some(initial),
            WorkItemsOrderMarker {
                ledger_seq: Some(12),
                request_seq: Some(1),
            },
        );
        assert_eq!(
            merged,
            WorkItemsOrderMarker {
                ledger_seq: Some(12),
                request_seq: Some(2),
            }
        );

        let after_thread_load = WorkItemsOrderMarker {
            ledger_seq: Some(20),
            request_seq: None,
        };
        assert!(should_apply_work_items_update(
            Some(after_thread_load),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: Some(1),
            }
        ));
        assert!(!should_apply_work_items_update(
            Some(after_thread_load),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: None,
            }
        ));
        let merged_fallback = merge_work_items_order(
            Some(after_thread_load),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: Some(1),
            },
        );
        assert_eq!(
            merged_fallback,
            WorkItemsOrderMarker {
                ledger_seq: Some(20),
                request_seq: Some(1),
            }
        );
        assert!(should_apply_work_items_update(
            Some(merged_fallback),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: Some(2),
            }
        ));
        assert!(!should_apply_work_items_update(
            Some(merged_fallback),
            WorkItemsOrderMarker {
                ledger_seq: Some(19),
                request_seq: None,
            }
        ));
    }

    #[test]
    fn work_items_default_filter_hides_closed_until_toggled_and_formats_all_done_summary() {
        let make = |id: &str, status: &str| SessionWorkItem {
            id: id.to_string(),
            session_id: "sess-filter".to_string(),
            project_id: None,
            origin_turn_seq: 1,
            title: format!("항목 {id}"),
            verbatim_constraint: None,
            status: status.to_string(),
            evidence_ref: (status == "verified_done").then(|| "ok".to_string()),
            done_report: None,
            revision: 1,
            created_at: "2026-12-04T00:00:00Z".to_string(),
            updated_at: "2026-12-04T00:00:00Z".to_string(),
        };
        let mixed = vec![
            make("w1", "open"),
            make("w2", "in_progress"),
            make("w3", "blocked"),
            make("w4", "verified_done"),
            make("w5", "dropped_by_user"),
        ];

        let default_visible = filter_displayed_work_items(&mixed, false);
        assert_eq!(default_visible.len(), 3);
        assert!(default_visible.iter().all(|item| item.is_open()));

        let all_visible = filter_displayed_work_items(&mixed, true);
        assert_eq!(all_visible.len(), 5);

        assert_eq!(format_work_items_summary_badge_label(3, 1), "남은 작업 3건");
        assert_eq!(
            format_work_items_summary_badge_label(0, 3),
            "모두 완료 (3건)"
        );
        assert_eq!(
            format_work_items_secondary_count(3, 1, 5).as_deref(),
            Some("완료 1건")
        );
        assert_eq!(format_work_items_secondary_count(3, 0, 3), None);
        assert_eq!(format_work_items_secondary_count(0, 3, 3), None);
        assert_eq!(
            format_work_items_secondary_count(0, 2, 3).as_deref(),
            Some("제외 1건")
        );
        assert_eq!(work_items_expand_button_label(false, 2), "펼치기");
        assert_eq!(work_items_expand_button_label(false, 0), "내역 보기");
        assert_eq!(work_items_expand_button_label(true, 2), "접기");
        assert_eq!(work_items_expand_button_label(true, 0), "접기");
        assert_eq!(work_items_closed_toggle_label(0, false), None);
        assert_eq!(
            work_items_closed_toggle_label(2, false).as_deref(),
            Some("완료·제외 보기 (2)")
        );
        assert_eq!(
            work_items_closed_toggle_label(2, true).as_deref(),
            Some("완료·제외 숨기기")
        );

        let all_closed = vec![make("c1", "verified_done"), make("c2", "dropped_by_user")];
        assert!(filter_displayed_work_items(&all_closed, false).is_empty());
        assert_eq!(filter_displayed_work_items(&all_closed, true).len(), 2);
    }

    #[test]
    fn work_items_revision_conflict_refreshes_without_overwriting_and_keeps_korean_reason() {
        let initial_marker = WorkItemsOrderMarker {
            ledger_seq: Some(10),
            request_seq: None,
        };
        let (conflict_effect, conflict_order) =
            evaluate_work_items_update(WorkItemsUpdateInput {
                order: Some(initial_marker),
                current_items: &[],
                prev_item_req_seq: None,
                in_flight_create_key: None,
                kind: WorkItemsUpdateKind::Transition,
                request_seq: 1,
                target_item_id: Some("wi-1"),
                idempotency_key: None,
                result: Err(WorkItemOpError {
                    message: "다른 기기나 AI가 먼저 이 할 일을 바꿨어요. 최신 목록을 다시 불러왔으니 확인한 뒤 다시 눌러 주세요."
                        .to_string(),
                    code: Some("work_item_revision_conflict".to_string()),
                    is_revision_conflict: true,
                    is_read_only_device: false,
                }),
            });
        assert!(conflict_effect.needs_conflict_refresh);
        assert!(!conflict_effect.applied);
        assert_eq!(conflict_effect.remove_pending_id.as_deref(), Some("wi-1"));
        assert!(matches!(
            &conflict_effect.work_items_error,
            WorkItemsErrorUpdate::Set { message, item_id }
                if message.contains("다른 기기나 AI가 먼저")
                    && item_id.as_deref() == Some("wi-1")
        ));
        assert!(conflict_order.is_none());
        assert_eq!(
            conflict_effect
                .record_item_req_seq
                .as_ref()
                .map(|(id, seq)| (id.as_str(), *seq)),
            Some(("wi-1", 1))
        );

        let fresh = vec![SessionWorkItem {
            id: "wi-1".to_string(),
            session_id: "sess-conflict".to_string(),
            project_id: None,
            origin_turn_seq: 1,
            title: "충돌 확인".to_string(),
            verbatim_constraint: None,
            status: "blocked".to_string(),
            evidence_ref: None,
            done_report: None,
            revision: 2,
            created_at: "2026-12-25T00:00:00Z".to_string(),
            updated_at: "2026-12-25T00:01:00Z".to_string(),
        }];
        let (refresh_effect, refresh_order) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(initial_marker),
            current_items: &[],
            prev_item_req_seq: None,
            in_flight_create_key: None,
            kind: WorkItemsUpdateKind::ConflictRefresh,
            request_seq: 2,
            target_item_id: None,
            idempotency_key: None,
            result: Ok((fresh, None)),
        });
        assert!(!refresh_effect.needs_conflict_refresh);
        assert!(refresh_effect.applied);
        assert_eq!(refresh_effect.work_items_error, WorkItemsErrorUpdate::Keep);
        let (after_refresh_marker, maybe_items) = refresh_order.expect("fresh order applied");
        let refreshed_items = maybe_items.expect("fresh items applied");
        assert_eq!(refreshed_items[0].status, "blocked");
        assert_eq!(refreshed_items[0].revision, 2);

        let (create_ro_effect, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(after_refresh_marker),
            current_items: &refreshed_items,
            prev_item_req_seq: None,
            in_flight_create_key: Some("k-ro"),
            kind: WorkItemsUpdateKind::Create,
            request_seq: 3,
            target_item_id: None,
            idempotency_key: Some("k-ro"),
            result: Err(WorkItemOpError {
                message: "이 기기는 읽기 전용이라 할 일을 넣거나 바꿀 수 없어요.".to_string(),
                code: Some("forbidden".to_string()),
                is_revision_conflict: false,
                is_read_only_device: true,
            }),
        });
        assert!(create_ro_effect.lock_device_read_only);
        assert!(create_ro_effect.clear_create_in_flight);
        assert!(!create_ro_effect.clear_create_draft);
        assert!(matches!(
            &create_ro_effect.work_items_error,
            WorkItemsErrorUpdate::Set { message, item_id }
                if message.contains("읽기 전용") && item_id.is_none()
        ));
    }

    #[test]
    fn work_items_idempotency_key_reuses_same_draft_and_rotates_on_change_or_success() {
        let mut draft_key = None;
        let first = resolve_work_item_idempotency_key(&mut draft_key, "제목", "조건", || {
            "wi-first".to_string()
        });
        let retry = resolve_work_item_idempotency_key(&mut draft_key, "제목", "조건", || {
            "wi-should-not-use".to_string()
        });
        assert_eq!(first, "wi-first");
        assert_eq!(retry, "wi-first");

        let changed =
            resolve_work_item_idempotency_key(&mut draft_key, "다른 제목", "조건", || {
                "wi-second".to_string()
            });
        assert_eq!(changed, "wi-second");

        draft_key = None;
        let after_success =
            resolve_work_item_idempotency_key(&mut draft_key, "다른 제목", "조건", || {
                "wi-third".to_string()
            });
        assert_eq!(after_success, "wi-third");
    }

    #[test]
    fn work_items_more_menu_and_history_formatting_cover_reopen_and_unknown_actor() {
        assert_eq!(
            work_item_more_menu_transitions("open"),
            &[
                ("in_progress", "진행 중으로 바꾸기"),
                ("blocked", "막힘으로 바꾸기"),
            ]
        );
        assert_eq!(
            work_item_more_menu_transitions("verified_done"),
            &[("open", "다시 열기")]
        );
        assert_eq!(
            work_item_more_menu_transitions("dropped_by_user"),
            &[("open", "다시 열기")]
        );

        let entry = SessionWorkItemHistoryEntry {
            id: 1,
            session_id: "s-1".to_string(),
            work_item_id: "wi-1".to_string(),
            revision: 2,
            action: "transitioned".to_string(),
            actor: "custom_actor".to_string(),
            from_status: Some("verified_done".to_string()),
            to_status: "open".to_string(),
            title: "다시 열 항목".to_string(),
            assignee: None,
            depends_on: Vec::new(),
            verbatim_constraint: None,
            evidence_ref: None,
            idempotency_key: None,
            created_at: "2026-12-25T05:00:00Z".to_string(),
        };
        let (_, summary, actor) = format_work_item_history_entry_ko(&entry);
        assert_eq!(summary, "다시 열 항목: 완료 → 대기");
        assert_eq!(actor, "custom_actor");
    }

    #[test]
    fn work_items_done_report_formatting_handles_present_and_blank_evidence() {
        let mut item = SessionWorkItem {
            id: "wi-dr".to_string(),
            session_id: "s-1".to_string(),
            project_id: None,
            origin_turn_seq: 1,
            title: "보고 확인".to_string(),
            verbatim_constraint: None,
            status: "in_progress".to_string(),
            evidence_ref: None,
            done_report: None,
            revision: 2,
            created_at: "2026-12-27T04:00:00Z".to_string(),
            updated_at: "2026-12-27T04:00:00Z".to_string(),
        };
        assert!(format_work_item_done_report_ko(&item).is_none());

        item.done_report = Some(desk_protocol::SessionWorkItemDoneReport {
            evidence: "   ".to_string(),
            reported_at: "2026-12-27T04:05:00Z".to_string(),
        });
        assert!(format_work_item_done_report_ko(&item).is_none());

        item.done_report = Some(desk_protocol::SessionWorkItemDoneReport {
            evidence: "cargo test 통과".to_string(),
            reported_at: "2026-12-27T04:05:00Z".to_string(),
        });
        let formatted = format_work_item_done_report_ko(&item).expect("done report line");
        assert!(formatted.starts_with("AI 완료 보고"));
        assert!(formatted.contains("cargo test 통과"));
    }

    #[test]
    fn work_items_evaluate_update_guards_create_draft_per_item_conflicts_and_stale_get_revisions() {
        let latest_marker = WorkItemsOrderMarker {
            ledger_seq: Some(12),
            request_seq: Some(5),
        };
        let current_items = vec![SessionWorkItem {
            id: "wi-a".to_string(),
            session_id: "s-1".to_string(),
            project_id: None,
            origin_turn_seq: 1,
            title: "최신 항목".to_string(),
            verbatim_constraint: None,
            status: "blocked".to_string(),
            evidence_ref: None,
            done_report: None,
            revision: 3,
            created_at: "2026-12-27T00:00:00Z".to_string(),
            updated_at: "2026-12-27T00:01:00Z".to_string(),
        }];

        let (cross_item_conflict, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(latest_marker),
            current_items: &current_items,
            prev_item_req_seq: None,
            in_flight_create_key: None,
            kind: WorkItemsUpdateKind::Transition,
            request_seq: 4,
            target_item_id: Some("wi-a"),
            idempotency_key: None,
            result: Err(WorkItemOpError {
                message: "item A conflict".to_string(),
                code: Some("work_item_revision_conflict".to_string()),
                is_revision_conflict: true,
                is_read_only_device: false,
            }),
        });
        assert!(cross_item_conflict.needs_conflict_refresh);
        assert_eq!(
            cross_item_conflict.work_items_error,
            WorkItemsErrorUpdate::Set {
                message: "item A conflict".to_string(),
                item_id: Some("wi-a".to_string()),
            }
        );
        assert_eq!(
            cross_item_conflict
                .record_item_req_seq
                .as_ref()
                .map(|(id, seq)| (id.as_str(), *seq)),
            Some(("wi-a", 4))
        );

        let (stale_same_item_err, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(latest_marker),
            current_items: &current_items,
            prev_item_req_seq: Some(6),
            in_flight_create_key: None,
            kind: WorkItemsUpdateKind::Transition,
            request_seq: 4,
            target_item_id: Some("wi-a"),
            idempotency_key: None,
            result: Err(WorkItemOpError {
                message: "stale same-item conflict".to_string(),
                code: Some("work_item_revision_conflict".to_string()),
                is_revision_conflict: true,
                is_read_only_device: false,
            }),
        });
        assert!(!stale_same_item_err.needs_conflict_refresh);
        assert_eq!(
            stale_same_item_err.work_items_error,
            WorkItemsErrorUpdate::Keep
        );
        assert_eq!(
            stale_same_item_err.remove_pending_id.as_deref(),
            Some("wi-a")
        );

        let (mismatched_create_ok, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(latest_marker),
            current_items: &current_items,
            prev_item_req_seq: None,
            in_flight_create_key: Some("k-new-draft"),
            kind: WorkItemsUpdateKind::Create,
            request_seq: 6,
            target_item_id: None,
            idempotency_key: Some("k-old-a-b-a"),
            result: Ok((current_items.clone(), Some(13))),
        });
        assert!(mismatched_create_ok.applied);
        assert!(!mismatched_create_ok.clear_create_in_flight);
        assert!(!mismatched_create_ok.clear_create_draft);
        assert!(!mismatched_create_ok.clear_create_key);

        let (mismatched_create_err, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(latest_marker),
            current_items: &current_items,
            prev_item_req_seq: None,
            in_flight_create_key: Some("k-new-draft"),
            kind: WorkItemsUpdateKind::Create,
            request_seq: 7,
            target_item_id: None,
            idempotency_key: Some("k-old-a-b-a"),
            result: Err(WorkItemOpError {
                message: "old read only".to_string(),
                code: Some("forbidden".to_string()),
                is_revision_conflict: false,
                is_read_only_device: true,
            }),
        });
        assert!(!mismatched_create_err.clear_create_in_flight);
        assert!(!mismatched_create_err.lock_device_read_only);
        assert!(mismatched_create_err.create_error.is_none());

        let (idemp_err_effect, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(latest_marker),
            current_items: &current_items,
            prev_item_req_seq: None,
            in_flight_create_key: Some("k-current"),
            kind: WorkItemsUpdateKind::Create,
            request_seq: 8,
            target_item_id: None,
            idempotency_key: Some("k-current"),
            result: Err(WorkItemOpError {
                message: "idempotency mismatch".to_string(),
                code: Some("work_item_idempotency_conflict".to_string()),
                is_revision_conflict: false,
                is_read_only_device: false,
            }),
        });
        assert!(idemp_err_effect.clear_create_in_flight);
        assert!(idemp_err_effect.clear_create_key);
        assert!(!idemp_err_effect.clear_create_draft);
        assert_eq!(
            idemp_err_effect.create_error.as_deref(),
            Some("idempotency mismatch")
        );

        let mut older_item = current_items[0].clone();
        older_item.revision = 2;
        assert!(!should_apply_work_items_update_with_items(
            Some(latest_marker),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: Some(6),
            },
            &current_items,
            &[older_item],
        ));
        assert!(should_apply_work_items_update_with_items(
            Some(latest_marker),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: Some(6),
            },
            &current_items,
            &current_items,
        ));
        let mut created_item = current_items[0].clone();
        created_item.id = "wi-new".to_string();
        created_item.revision = 1;
        let with_created = vec![current_items[0].clone(), created_item];
        let no_ledger_marker = WorkItemsOrderMarker {
            ledger_seq: None,
            request_seq: Some(4),
        };
        assert!(!should_apply_work_items_update_with_items(
            Some(no_ledger_marker),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: Some(5),
            },
            &with_created,
            &current_items,
        ));
        let mut regressed_no_ledger = current_items[0].clone();
        regressed_no_ledger.revision = 2;
        assert!(!should_apply_work_items_update_with_items(
            Some(no_ledger_marker),
            WorkItemsOrderMarker {
                ledger_seq: None,
                request_seq: Some(5),
            },
            &current_items,
            &[regressed_no_ledger],
        ));
    }

    #[test]
    fn work_items_error_banner_scoped_to_item_and_cleared_only_on_matching_success_or_load() {
        let wi_a = SessionWorkItem {
            id: "wi-a".to_string(),
            session_id: "s-err".to_string(),
            project_id: None,
            origin_turn_seq: 1,
            title: "항목 A".to_string(),
            verbatim_constraint: None,
            status: "open".to_string(),
            evidence_ref: None,
            done_report: None,
            revision: 1,
            created_at: "2026-12-27T00:00:00Z".to_string(),
            updated_at: "2026-12-27T00:00:00Z".to_string(),
        };
        let mut wi_b = wi_a.clone();
        wi_b.id = "wi-b".to_string();
        wi_b.title = "항목 B".to_string();
        let initial = vec![wi_a.clone(), wi_b.clone()];
        let mut wi_b_done = wi_b.clone();
        wi_b_done.status = "verified_done".to_string();
        wi_b_done.revision = 2;
        let mut wi_a_retry_ok = wi_a.clone();
        wi_a_retry_ok.status = "in_progress".to_string();
        wi_a_retry_ok.revision = 2;

        let mut cur_err = None;
        let mut cur_item = None;
        let (err_a, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(WorkItemsOrderMarker {
                ledger_seq: Some(1),
                request_seq: Some(1),
            }),
            current_items: &initial,
            prev_item_req_seq: None,
            in_flight_create_key: None,
            kind: WorkItemsUpdateKind::Transition,
            request_seq: 2,
            target_item_id: Some("wi-a"),
            idempotency_key: None,
            result: Err(WorkItemOpError {
                message: "항목 A 409 충돌".to_string(),
                code: Some("work_item_revision_conflict".to_string()),
                is_revision_conflict: true,
                is_read_only_device: false,
            }),
        });
        apply_work_items_error_update(&mut cur_err, &mut cur_item, err_a.work_items_error);
        assert_eq!(cur_err.as_deref(), Some("항목 A 409 충돌"));
        assert_eq!(cur_item.as_deref(), Some("wi-a"));

        let (ok_b, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(WorkItemsOrderMarker {
                ledger_seq: Some(1),
                request_seq: Some(2),
            }),
            current_items: &initial,
            prev_item_req_seq: None,
            in_flight_create_key: None,
            kind: WorkItemsUpdateKind::Transition,
            request_seq: 3,
            target_item_id: Some("wi-b"),
            idempotency_key: None,
            result: Ok((vec![wi_a.clone(), wi_b_done.clone()], Some(2))),
        });
        apply_work_items_error_update(&mut cur_err, &mut cur_item, ok_b.work_items_error);
        assert_eq!(cur_err.as_deref(), Some("항목 A 409 충돌"));
        assert_eq!(cur_item.as_deref(), Some("wi-a"));

        let (ok_create, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(WorkItemsOrderMarker {
                ledger_seq: Some(2),
                request_seq: Some(3),
            }),
            current_items: &[wi_a.clone(), wi_b_done.clone()],
            prev_item_req_seq: None,
            in_flight_create_key: Some("k-c"),
            kind: WorkItemsUpdateKind::Create,
            request_seq: 4,
            target_item_id: None,
            idempotency_key: Some("k-c"),
            result: Ok((vec![wi_a.clone(), wi_b_done.clone()], Some(3))),
        });
        apply_work_items_error_update(&mut cur_err, &mut cur_item, ok_create.work_items_error);
        assert_eq!(cur_err.as_deref(), Some("항목 A 409 충돌"));

        let mut pending_ids = HashSet::new();
        apply_work_item_transition_start(
            &mut pending_ids,
            &mut cur_err,
            &mut cur_item,
            "wi-a".to_string(),
        );
        assert!(pending_ids.contains("wi-a"));
        assert_eq!(cur_err.as_deref(), Some("항목 A 409 충돌"));
        assert_eq!(cur_item.as_deref(), Some("wi-a"));

        let (ok_a, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(WorkItemsOrderMarker {
                ledger_seq: Some(3),
                request_seq: Some(4),
            }),
            current_items: &[wi_a.clone(), wi_b_done.clone()],
            prev_item_req_seq: Some(2),
            in_flight_create_key: None,
            kind: WorkItemsUpdateKind::Transition,
            request_seq: 5,
            target_item_id: Some("wi-a"),
            idempotency_key: None,
            result: Ok((vec![wi_a_retry_ok.clone(), wi_b_done.clone()], Some(4))),
        });
        apply_work_items_error_update(&mut cur_err, &mut cur_item, ok_a.work_items_error);
        assert!(cur_err.is_none());
        assert!(cur_item.is_none());

        let (err_a2, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(WorkItemsOrderMarker {
                ledger_seq: Some(4),
                request_seq: Some(5),
            }),
            current_items: &[wi_a_retry_ok.clone(), wi_b_done.clone()],
            prev_item_req_seq: Some(5),
            in_flight_create_key: None,
            kind: WorkItemsUpdateKind::Transition,
            request_seq: 6,
            target_item_id: Some("wi-a"),
            idempotency_key: None,
            result: Err(WorkItemOpError {
                message: "항목 A 재충돌".to_string(),
                code: Some("work_item_revision_conflict".to_string()),
                is_revision_conflict: true,
                is_read_only_device: false,
            }),
        });
        apply_work_items_error_update(&mut cur_err, &mut cur_item, err_a2.work_items_error);
        assert_eq!(cur_err.as_deref(), Some("항목 A 재충돌"));

        let (ok_load, _) = evaluate_work_items_update(WorkItemsUpdateInput {
            order: Some(WorkItemsOrderMarker {
                ledger_seq: Some(4),
                request_seq: Some(6),
            }),
            current_items: &[wi_a_retry_ok.clone(), wi_b_done.clone()],
            prev_item_req_seq: None,
            in_flight_create_key: None,
            kind: WorkItemsUpdateKind::Load,
            request_seq: 7,
            target_item_id: None,
            idempotency_key: None,
            result: Ok((vec![wi_a_retry_ok, wi_b_done], Some(5))),
        });
        apply_work_items_error_update(&mut cur_err, &mut cur_item, ok_load.work_items_error);
        assert!(cur_err.is_none());
        assert!(cur_item.is_none());
    }

    fn draft_file(name: &str) -> ComposerAttachment {
        ComposerAttachment {
            path: PathBuf::from(name),
            name: name.to_owned(),
            size_bytes: 1,
            kind: crate::composer::ComposerAttachmentKind::Image,
            media_type: "image/png".to_string(),
        }
    }

    #[test]
    fn restored_send_detaches_only_its_own_files_from_working_cleanup() {
        let mut outbox = SendOutbox::default();
        outbox.active = Some(Origin {
            server: Arc::from("a"),
            chat: Chat::Existing(Arc::from("s")),
        });
        let restored = draft_file("clipboard-restored.png");
        let unrelated = draft_file("clipboard-unrelated.png");
        let mut working = vec![restored.clone(), unrelated.clone()];
        let intent = outbox
            .capture(Arc::new(SendContent {
                text: "이전 초안".into(),
                files: vec![restored],
                start: None,
                model_selection: None,
            }))
            .unwrap();
        outbox.finish(intent.id, Some(SendFailure::Rejected("blocked".into())));
        outbox.forget_restored_send(intent.id, &mut working);
        assert!(outbox.entries.is_empty());
        assert_eq!(working, vec![unrelated]);
    }

    #[test]
    fn locked_scope_preserves_saved_input_until_verified_and_blocks_send_connection() {
        let mut outbox = SendOutbox::default();
        outbox.generation = 5;
        let origin = Origin {
            server: Arc::from("a"),
            chat: Chat::Existing(Arc::from("s")),
        };
        outbox.active = Some(origin.clone());
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "확인 후 복구");
        let saved = SavedComposer {
            composer,
            inline_composer: crate::composer_ux::ComposerInlineState::new(),
            files: vec![draft_file("clipboard-held.png")],
            project: Some("p".into()),
        };
        let mut inputs = std::collections::BTreeMap::from([(origin.clone(), saved)]);
        let mut order = std::collections::VecDeque::from([origin.clone()]);
        for (ready, locked) in [(true, true), (false, false)] {
            assert_eq!(outbox.verified_connection(ready, locked), None);
            assert!(
                outbox
                    .take_saved_input(ready, locked, &mut inputs, &mut order)
                    .is_none()
            );
            assert_eq!(order.front(), Some(&origin));
            assert!(inputs.contains_key(&origin));
        }
        outbox.active = Some(Origin {
            server: Arc::from("b"),
            chat: origin.chat.clone(),
        });
        assert!(
            outbox
                .take_saved_input(true, false, &mut inputs, &mut order)
                .is_none()
        );
        outbox.active = Some(origin);
        assert_eq!(outbox.verified_connection(true, false), Some(5));
        let restored = outbox
            .take_saved_input(true, false, &mut inputs, &mut order)
            .unwrap();
        assert_eq!(restored.composer.text(), "확인 후 복구");
        assert_eq!(restored.files, vec![draft_file("clipboard-held.png")]);
        assert_eq!(restored.project.as_deref(), Some("p"));
        assert!(inputs.is_empty() && order.is_empty());
    }

    #[test]
    fn outbox_capture_and_retry_preserve_raw_prompt_attachments_and_clear_stale_model_selection() {
        use crate::composer::ComposerAttachmentKind;
        let mut outbox = SendOutbox::default();
        outbox.generation = 1;
        outbox.active = Some(Origin {
            server: Arc::from("local"),
            chat: Chat::Existing(Arc::from("sess-1")),
        });
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "@UI 디자인 검토해줘");
        let mut files = vec![ComposerAttachment {
            path: PathBuf::from("/tmp/screen.png"),
            name: "screen.png".to_string(),
            size_bytes: 128,
            kind: ComposerAttachmentKind::Image,
            media_type: "image/png".to_string(),
        }];
        let initial_model = SendMessageModelSelection {
            service_tier: None,
            provider: Some("codex".to_string()),
            model: "gpt-6-luna".to_string(),
            effort: Some("low".to_string()),
            account_id: "host:codex".to_string(),
        };
        let intent = outbox
            .capture_composer_with_model(
                &mut composer,
                &mut files,
                StartSessionRequest::default,
                Some(initial_model),
            )
            .unwrap();
        assert_eq!(intent.content.text.as_ref(), "@UI 디자인 검토해줘");
        assert_eq!(intent.content.files.len(), 1);
        assert_eq!(
            intent
                .content
                .model_selection
                .as_ref()
                .map(|m| m.model.as_str()),
            Some("gpt-6-luna")
        );

        outbox.finish(
            intent.id,
            Some(SendFailure::Rejected("cli_error".to_string())),
        );
        let switched_model = SendMessageModelSelection {
            service_tier: None,
            provider: Some("claude".to_string()),
            model: "claude-opus-5-5".to_string(),
            effort: Some("medium".to_string()),
            account_id: "host:claude".to_string(),
        };
        let retried = outbox
            .retry_with_model(intent.id, None, Some(switched_model))
            .unwrap();
        assert_eq!(retried.content.text.as_ref(), "@UI 디자인 검토해줘");
        assert_eq!(retried.content.files.len(), 1);
        assert_eq!(retried.content.files[0].name, "screen.png");
        assert_eq!(
            retried.content.model_selection.as_ref().map(|m| (
                m.provider.as_deref(),
                m.model.as_str(),
                m.effort.as_deref(),
                m.account_id.as_str(),
            )),
            Some((
                Some("claude"),
                "claude-opus-5-5",
                Some("medium"),
                "host:claude"
            ))
        );

        outbox.finish(
            retried.id,
            Some(SendFailure::Rejected("cli_error".to_string())),
        );
        let cleared_retry = outbox.retry_with_model(retried.id, None, None).unwrap();
        assert!(cleared_retry.content.model_selection.is_none());
        assert_eq!(cleared_retry.content.files.len(), 1);
    }

    #[test]
    fn heartbeat_only_progress_does_not_mask_late_stall_and_handoff_turn_advances() {
        let base = Instant::now();
        let mut tracker = ThreadTurnProgressTracker::default();
        let mut last_activity = Some(base);

        let at_10s = base + Duration::from_secs(10);
        assert!(tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-1",
            "UI 디자인 응답 생성 중…",
            Some("thinking"),
            true,
            &mut last_activity,
            at_10s,
        ));
        assert_eq!(last_activity, Some(base));
        assert_eq!(
            tracker.phase_label.as_deref(),
            Some("UI 디자인 응답 생성 중…")
        );

        let at_25s = base + Duration::from_secs(25);
        assert!(tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-1",
            "UI 디자인 응답 생성 중…",
            Some("thinking"),
            true,
            &mut last_activity,
            at_25s,
        ));
        assert_eq!(last_activity, Some(base));

        let late_card = build_thread_working_card_data(
            "sess-1",
            "running",
            false,
            &[],
            None,
            Some(base),
            last_activity,
            None,
            false,
            false,
            at_25s,
        )
        .expect("late card");
        assert_eq!(late_card.visual_state, WorkingVisualState::Late);
        assert_eq!(late_card.header_status_label(), "응답이 늦습니다");

        let at_28s = base + Duration::from_secs(28);
        assert!(tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-2",
            "후속 에이전트 검토 중…",
            Some("thinking"),
            false,
            &mut last_activity,
            at_28s,
        ));
        assert_eq!(tracker.active_turn_id.as_deref(), Some("turn-2"));
        assert_eq!(last_activity, Some(at_28s));
        assert_eq!(
            tracker.phase_label.as_deref(),
            Some("후속 에이전트 검토 중…")
        );

        assert!(!tracker.apply_progress(
            Some("sess-1"),
            true,
            "sess-1",
            "turn-1",
            "오래된 턴 이벤트",
            Some("thinking"),
            false,
            &mut last_activity,
            at_28s + Duration::from_secs(1),
        ));
        assert_eq!(tracker.active_turn_id.as_deref(), Some("turn-2"));
    }

    #[test]
    fn finish_send_confirmation_window_keeps_turn_active_until_thread_loaded_confirms_status() {
        let base = Instant::now();
        let mut tracker = ThreadTurnProgressTracker::default();
        let mut last_activity = Some(base);

        let awaiting_confirmation_after_ok = !can_interrupt_session("idle");
        assert!(awaiting_confirmation_after_ok);

        let active_during_send = true;
        assert!(tracker.apply_progress(
            Some("sess-1"),
            active_during_send,
            "sess-1",
            "turn-1",
            "응답 생성 중…",
            Some("thinking"),
            false,
            &mut last_activity,
            base + Duration::from_secs(1),
        ));

        let active_after_finish_send_ok =
            awaiting_confirmation_after_ok || can_interrupt_session("idle");
        assert!(active_after_finish_send_ok);
        assert!(!tracker.finished_turn_ids.contains("turn-1"));

        let at_2s = base + Duration::from_secs(2);
        assert!(tracker.apply_progress(
            Some("sess-1"),
            active_after_finish_send_ok,
            "sess-1",
            "turn-1",
            "파일 읽는 중…",
            Some("tool"),
            false,
            &mut last_activity,
            at_2s,
        ));
        assert_eq!(tracker.phase_label.as_deref(), Some("파일 읽는 중…"));

        let card_during_gap = build_thread_working_card_data(
            "sess-1",
            "idle",
            awaiting_confirmation_after_ok,
            &[],
            None,
            Some(base),
            last_activity,
            None,
            false,
            false,
            at_2s,
        )
        .expect("working card remains active during confirmation gap");
        assert_eq!(card_during_gap.visual_state, WorkingVisualState::Active);

        tracker.finish_turn();
        assert!(tracker.finished_turn_ids.contains("turn-1"));
        assert!(!tracker.apply_progress(
            Some("sess-1"),
            false,
            "sess-1",
            "turn-1",
            "종료 후 지연 이벤트",
            Some("thinking"),
            true,
            &mut last_activity,
            base + Duration::from_secs(3),
        ));
    }

    #[test]
    fn inline_code_runs_omit_amber_background_for_ssot_inline_code_bg_in_dark_and_light() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let (text, runs) = build_inline_markdown_runs(
                "변경: `server-rs/crates/af-desk-server`, `SL-1~22`, `SC-1~10` 확인",
                palette,
                rgb(palette.fg),
                palette.inline_code_bg(),
            );
            assert_eq!(
                text,
                "변경: server-rs/crates/af-desk-server, SL-1~22, SC-1~10 확인"
            );
            let total_len: usize = runs.iter().map(|r| r.len).sum();
            assert_eq!(total_len, text.len());

            let ember_hsla: gpui::Hsla = rgb(palette.ember).into();
            let ember_bg_hsla: gpui::Hsla = palette.tint_bg(palette.ember).into();
            let code_runs: Vec<&TextRun> = runs
                .iter()
                .filter(|r| r.font.family.as_ref() == crate::theme::MONO_FONT_FAMILY)
                .collect();
            assert_eq!(code_runs.len(), 3);
            for run in code_runs {
                assert_eq!(run.color, ember_hsla);
                assert_eq!(run.font.weight, FontWeight::MEDIUM);
                assert_eq!(run.background_color, None);
                assert_ne!(run.background_color, Some(ember_bg_hsla));
            }
        }

        let thread_prod = include_str!("thread_pane.rs")
            .split("\n#[cfg(test)]\nmod tests")
            .next()
            .expect("thread_pane production source");
        assert!(!thread_prod.contains("code_bg = palette.tint_bg(palette.ember)"));
        assert!(!thread_prod.contains("code_bg: palette.tint_bg(palette.ember)"));

        let diff_prod = include_str!("diff_pane.rs")
            .split("\n#[cfg(test)]\nmod tests")
            .next()
            .expect("diff_pane production source");
        assert!(!diff_prod.contains("code_bg = palette.tint_bg(palette.ember)"));
        assert!(!diff_prod.contains("code_bg: palette.tint_bg(palette.ember)"));
    }

    #[test]
    fn format_a2ui_form_reply_validates_required_and_formats_ordered_fields() {
        let fields = vec![
            GenUiField {
                id: "repo".to_string(),
                label: "저장소".to_string(),
                value: String::new(),
                placeholder: "owner/repo".to_string(),
                required: true,
                field_type: None,
                ..Default::default()
            },
            GenUiField {
                id: "count".to_string(),
                label: "횟수".to_string(),
                value: "3".to_string(),
                placeholder: String::new(),
                required: false,
                field_type: Some("integer".to_string()),
                ..Default::default()
            },
        ];

        let err = format_a2ui_form_reply("대상 입력", &fields, &HashMap::new())
            .expect_err("missing required field must be rejected");
        assert!(err.contains("저장소"), "err={err}");

        let mut values = HashMap::new();
        values.insert("repo".to_string(), "  octocat/g57-repo ".to_string());
        values.insert("count".to_string(), "7".to_string());
        let (summary, reply_text) =
            format_a2ui_form_reply("대상 입력", &fields, &values).expect("valid reply");
        assert_eq!(summary, "저장소: octocat/g57-repo · 횟수: 7");
        assert_eq!(reply_text, "대상 입력\n저장소: octocat/g57-repo\n횟수: 7");
    }

    #[test]
    fn bounded_a2ui_session_maps_evict_oldest_entries() {
        let mut map: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut order = std::collections::VecDeque::new();
        for idx in 0..(MAX_THREAD_A2UI_SESSIONS + 5) {
            let sid = format!("sess-{idx}");
            touch_bounded_session_map(&mut map, &mut order, &sid)
                .insert("blk".to_string(), sid.clone());
        }
        assert_eq!(map.len(), MAX_THREAD_A2UI_SESSIONS);
        assert!(!map.contains_key("sess-0"));
        assert!(map.contains_key(&format!("sess-{}", MAX_THREAD_A2UI_SESSIONS + 4)));
    }

    fn make_resumable_entry(
        id: &str,
        updated_at: &str,
        title: Option<&str>,
    ) -> ResumableSessionEntry {
        ResumableSessionEntry {
            id: id.to_string(),
            project_id: Some("proj-1".to_string()),
            title: title.map(ToString::to_string),
            role: "agent".to_string(),
            status: "interrupted".to_string(),
            provider: "claude".to_string(),
            account_id: None,
            updated_at: updated_at.to_string(),
            reason: Some("interrupted".to_string()),
        }
    }

    #[test]
    fn resumable_session_dismiss_persists_across_resyncs_and_allows_new_id_or_updated_timestamp() {
        let mut state = ThreadRecoveryState::default();
        let s1_t1 = make_resumable_entry("sess-1", "2026-12-07T00:00:01Z", Some("작업 1"));
        let s1_t2 = make_resumable_entry("sess-1", "2026-12-07T00:00:02Z", Some("작업 1"));
        let s2_t1 = make_resumable_entry("sess-2", "2026-12-07T00:00:01Z", Some("작업 2"));

        assert!(state.set_resumable_session(Some(s1_t1.clone()), 1_000));
        assert_eq!(state.resumable_session.as_ref(), Some(&s1_t1));
        assert!(state.set_hovered(true, 5_000));
        assert!(!state.set_resumable_session(Some(s1_t1.clone()), 8_000));
        let timer = state.timer.as_ref().expect("active timer");
        assert!(timer.hovered);
        assert_eq!(timer.last_observed_ms, 5_000);
        assert_eq!(timer.elapsed_unhovered_ms, 4_000);

        assert_eq!(state.dismiss().as_deref(), Some("sess-1"));
        assert!(state.resumable_session.is_none());
        assert!(state.timer.is_none());

        assert!(!state.set_resumable_session(Some(s1_t1.clone()), 9_000));
        assert!(state.resumable_session.is_none());

        assert!(!state.set_resumable_session(None, 10_000));
        assert!(!state.set_resumable_session(Some(s1_t1.clone()), 11_000));
        assert!(state.resumable_session.is_none());

        assert!(state.set_resumable_session(Some(s2_t1.clone()), 12_000));
        assert_eq!(state.resumable_session.as_ref(), Some(&s2_t1));

        assert!(state.set_resumable_session(Some(s1_t1), 13_000));
        assert!(state.resumable_session.is_none());

        assert!(state.set_resumable_session(Some(s1_t2.clone()), 14_000));
        assert_eq!(state.resumable_session.as_ref(), Some(&s1_t2));
    }

    #[test]
    fn resumable_session_timer_expiry_records_dismiss_and_same_entry_preserves_hover_timer() {
        let mut state = ThreadRecoveryState::default();
        let s1_t1 = make_resumable_entry("sess-exp", "2026-12-07T00:00:01Z", Some("만료 대상"));
        let s1_t1_relabelled =
            make_resumable_entry("sess-exp", "2026-12-07T00:00:01Z", Some("제목 갱신"));
        let s1_t2 = make_resumable_entry("sess-exp", "2026-12-07T00:00:09Z", Some("재중단"));

        assert!(state.set_resumable_session(Some(s1_t1.clone()), 1_000));
        assert!(state.set_resuming(true));
        assert!(!state.set_resumable_session(Some(s1_t1.clone()), 10_000));
        assert!(state.resuming);
        assert_eq!(
            state.timer.as_ref().map(|t| t.last_observed_ms),
            Some(1_000)
        );

        assert!(state.set_resumable_session(Some(s1_t1_relabelled.clone()), 12_000));
        assert_eq!(state.resumable_session.as_ref(), Some(&s1_t1_relabelled));
        assert_eq!(
            state.timer.as_ref().map(|t| t.last_observed_ms),
            Some(1_000)
        );

        assert!(!state.tick_timer(15_000));
        assert!(state.resumable_session.is_some());
        assert!(state.tick_timer(21_000));
        assert!(state.resumable_session.is_none());
        assert!(!state.resuming);

        assert!(!state.set_resumable_session(Some(s1_t1), 22_000));
        assert!(state.resumable_session.is_none());
        assert!(state.set_resumable_session(Some(s1_t2.clone()), 23_000));
        assert_eq!(state.resumable_session.as_ref(), Some(&s1_t2));
    }

    #[test]
    fn dismissed_recovery_sessions_cap_evicts_oldest_entries() {
        let mut dismissed = std::collections::VecDeque::new();
        for idx in 0..(MAX_DISMISSED_RECOVERY_SESSIONS + 6) {
            record_dismissed_recovery_session(
                &mut dismissed,
                format!("sess-{idx}"),
                format!("2026-12-07T00:00:{idx:02}Z"),
            );
        }
        assert_eq!(dismissed.len(), MAX_DISMISSED_RECOVERY_SESSIONS);
        assert!(!is_recovery_session_dismissed(
            &dismissed,
            "sess-0",
            "2026-12-07T00:00:00Z"
        ));
        let last_idx = MAX_DISMISSED_RECOVERY_SESSIONS + 5;
        assert!(is_recovery_session_dismissed(
            &dismissed,
            &format!("sess-{last_idx}"),
            &format!("2026-12-07T00:00:{last_idx:02}Z")
        ));
    }

    #[test]
    fn find_jump_anchor_row_index_resolves_thread_and_item_with_fallbacks_g38() {
        let items = vec![
            ThreadItemView {
                id: "item-1".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "first".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "item-2".to_string(),
                badge: "에이전트".to_string(),
                role_kind: ThreadRoleKind::Assistant,
                body: "second".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "item-3".to_string(),
                badge: "에이전트".to_string(),
                role_kind: ThreadRoleKind::Assistant,
                body: "third in thread B".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];
        let mut thread_ids = HashMap::new();
        thread_ids.insert("item-1".to_string(), "thr-a".to_string());
        thread_ids.insert("item-2".to_string(), "thr-a".to_string());
        thread_ids.insert("item-3".to_string(), "thr-b".to_string());

        assert_eq!(
            find_jump_anchor_row_index(&items, &thread_ids, "thr-b", "item-3", false),
            Some((2, "item-3".to_string()))
        );
        assert_eq!(
            find_jump_anchor_row_index(&items, &thread_ids, "", "item-2", false),
            Some((1, "item-2".to_string()))
        );
        assert_eq!(
            find_jump_anchor_row_index(&items, &thread_ids, "thr-b", "hidden-item", false),
            Some((2, "item-3".to_string()))
        );
        assert_eq!(
            find_jump_anchor_row_index(&items, &thread_ids, "thr-missing", "missing", false),
            None
        );

        let check = completion_check::from_item(&serde_json::json!({
            "kind": "completion_check",
            "chainId": "cc-above",
            "state": "reported",
            "status": "passed",
            "returnedCount": 0,
            "maxReturns": 3
        }))
        .expect("check above target");
        let mut with_check = vec![ThreadItemView {
            id: "cc-above".to_string(),
            badge: "검사 통과".to_string(),
            role_kind: ThreadRoleKind::CompletionCheck(Arc::new(check)),
            body: "검사 통과 — 자동 반환 0/3회".to_string(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        }];
        with_check.extend(items);
        thread_ids.insert("cc-above".to_string(), "thr-a".to_string());

        assert_eq!(
            find_jump_anchor_row_index(&with_check, &thread_ids, "thr-b", "item-3", false),
            Some((2, "item-3".to_string()))
        );
        assert_eq!(
            find_jump_anchor_row_index(&with_check, &thread_ids, "thr-b", "item-3", true),
            Some((3, "item-3".to_string()))
        );
    }

    #[test]
    fn thread_pane_slash_command_states_and_btw_routing_contract_g54() {
        use desk_protocol::{SlashCommand, SlashCommandKind};

        let remote_cmds = vec![
            SlashCommand {
                name: "code-review".to_string(),
                description: "Review PR diff".to_string(),
                kind: SlashCommandKind::Skill,
                provider: Some("claude".to_string()),
                argument_hint: Some("[ref]".to_string()),
            },
            SlashCommand {
                name: "btw".to_string(),
                description: "duplicate".to_string(),
                kind: SlashCommandKind::Command,
                provider: None,
                argument_hint: None,
            },
        ];

        let home_items = slash_commands::build_slash_suggestions(
            &remote_cmds,
            "",
            Some(slash_commands::SIDE_CHAT_NEEDS_REPLY_REASON_KO),
            None,
            false,
            false,
        );
        assert!(
            home_items
                .iter()
                .find(|s| s.name == "btw")
                .and_then(|s| s.disabled_reason.as_deref())
                == Some(slash_commands::SIDE_CHAT_NEEDS_REPLY_REASON_KO)
        );
        assert!(
            !home_items.iter().any(|s| s.name == "compact"),
            "/compact must only appear inside an active session"
        );
        let review = home_items
            .iter()
            .find(|s| s.name == "code-review")
            .expect("skill item present");
        assert_eq!(review.label, "/skill:code-review");
        assert_eq!(review.insert, "/skill:code-review");
        let draft = "/검토해 줘";
        let (range, query) = extract_slash_command_query(draft, 1).unwrap();
        assert!(query.is_empty());
        let (picked, cursor) = apply_slash_command(draft, range, &review.insert);
        assert_eq!(picked, "/skill:code-review 검토해 줘");
        assert_eq!(cursor, "/skill:code-review ".len());

        let running_session_items = slash_commands::build_slash_suggestions(
            &remote_cmds,
            "",
            None,
            Some(slash_commands::COMPACT_RUNNING_REASON_KO),
            true,
            false,
        );
        assert!(
            running_session_items
                .iter()
                .find(|s| s.name == "btw")
                .is_some_and(|s| s.disabled_reason.is_none())
        );
        assert!(
            running_session_items
                .iter()
                .find(|s| s.name == "compact")
                .is_some_and(|s| {
                    s.disabled_reason.as_deref() == Some(slash_commands::COMPACT_RUNNING_REASON_KO)
                })
        );

        let nested_items = slash_commands::build_slash_suggestions(
            &remote_cmds,
            "side",
            Some(slash_commands::SIDE_CHAT_NESTED_REASON_KO),
            None,
            true,
            false,
        );
        assert_eq!(
            nested_items
                .iter()
                .find(|s| s.name == "side")
                .and_then(|s| s.disabled_reason.as_deref()),
            Some(slash_commands::SIDE_CHAT_NESTED_REASON_KO)
        );

        let workflow_items = slash_commands::build_slash_suggestions(
            &remote_cmds,
            "",
            Some(slash_commands::SIDE_CHAT_NEEDS_REPLY_REASON_KO),
            None,
            true,
            true,
        );
        let wf_btw = workflow_items
            .iter()
            .find(|s| s.name == "btw")
            .expect("workflow btw item");
        assert!(wf_btw.disabled_reason.is_none());
        assert_eq!(
            wf_btw.description,
            "현재 워크플로우 진행 상태와 막힌 지점을 조회합니다"
        );
        assert_eq!(
            workflow_items
                .iter()
                .find(|s| s.name == "side")
                .and_then(|s| s.disabled_reason.as_deref()),
            Some(slash_commands::SIDE_CHAT_NEEDS_REPLY_REASON_KO)
        );

        assert!(is_workflow_lookup("/btw current blocker?"));
        let parsed =
            slash_commands::parse_side_chat_draft("/btw current blocker?").expect("btw draft");
        assert_eq!(parsed.command, slash_commands::SideChatVerb::Btw);
        assert_eq!(parsed.question, "current blocker?");
        assert_eq!(
            resolve_composer_special_route(" /btw q", false, true, true),
            Some(ComposerSpecialRoute::SideChat(
                slash_commands::ParsedSideChatDraft {
                    command: slash_commands::SideChatVerb::Btw,
                    question: "q".to_string(),
                }
            ))
        );
        assert_eq!(
            resolve_composer_special_route(" /btw q", true, true, true),
            Some(ComposerSpecialRoute::InspectWorkflow)
        );
        assert_eq!(
            resolve_composer_special_route(" /btw q", false, false, true),
            Some(ComposerSpecialRoute::InspectWorkflow)
        );
        assert_eq!(
            resolve_composer_special_route("hello /btw q", false, true, true),
            None
        );
    }

    #[test]
    fn w7c_1g_bounded_session_maps_and_streaming_cache_cap_across_120_cycles() {
        let mut work_order: HashMap<String, WorkItemsOrderMarker> = HashMap::new();
        let mut work_sessions = std::collections::VecDeque::new();
        let mut md_cache = StreamingMarkdownCache::default();

        for idx in 0..120usize {
            let sid = format!("w7c-unit-soak-{idx}");
            let slot = touch_bounded_session_map_with_cap(
                &mut work_order,
                &mut work_sessions,
                &sid,
                MAX_THREAD_WORK_ITEMS_ORDER_SESSIONS,
            );
            slot.ledger_seq = Some(idx as u64 + 1);
            slot.request_seq = Some(idx as u64 + 1);
            assert!(work_order.len() <= MAX_THREAD_WORK_ITEMS_ORDER_SESSIONS);

            md_cache.parse_streaming_blocks(
                &format!("{sid}-msg"),
                &format!("Paragraph for {idx}\n\n```rust\nfn soak_{idx}() {{}}\n```\n\ntail"),
            );
            assert!(md_cache.streaming_entry_count() <= 64);
            assert_eq!(
                md_cache.streaming_lru_len(),
                md_cache.streaming_entry_count()
            );
        }

        assert_eq!(work_order.len(), MAX_THREAD_WORK_ITEMS_ORDER_SESSIONS);
        assert!(work_order.contains_key("w7c-unit-soak-119"));
        assert!(!work_order.contains_key("w7c-unit-soak-0"));
        md_cache.clear_streaming();
        assert_eq!(md_cache.streaming_entry_count(), 0);
        assert_eq!(md_cache.streaming_lru_len(), 0);
        let _ = ThreadPane::offscreen_cache_counts;
    }

    #[test]
    fn streaming_md_cache_keeps_lru_synced_across_repeated_session_clears() {
        let mut cache = StreamingMarkdownCache::default();
        for round in 0..5 {
            for idx in 0..80 {
                let key = format!("s{round}-m{idx}");
                let body =
                    format!("Paragraph {round}-{idx}\n\n```rust\nlet x = {idx};\n```\n\ntail");
                cache.parse_streaming_blocks(&key, &body);
                assert_eq!(cache.streaming_lru_len(), cache.streaming_entry_count());
                assert!(
                    cache.streaming_entry_count() <= streaming_md_cache_mod::STREAMING_MD_CACHE_CAP
                );
            }
            cache.clear_streaming();
            assert_eq!(cache.streaming_entry_count(), 0);
            assert_eq!(cache.streaming_lru_len(), 0);
        }
    }

    #[test]
    fn tool_row_error_state_detects_inline_errors_and_failed_meta() {
        let with_summary = ThreadItemView {
            id: "tool-err".to_string(),
            badge: "명령 실행".to_string(),
            role_kind: ThreadRoleKind::Tool,
            body: "cargo test".to_string(),
            meta: Some("실패 (exit 101)".to_string()),
            error_summary: Some("error[E0425]: cannot find value `x`".to_string()),
            file_evidence: None,
            genui_blocks: None,
        };
        assert_eq!(
            tool_row_error_state(&with_summary),
            (true, Some("error[E0425]: cannot find value `x`"))
        );

        let failed_meta_only = ThreadItemView {
            id: "tool-meta".to_string(),
            badge: "Bash".to_string(),
            role_kind: ThreadRoleKind::Tool,
            body: "false".to_string(),
            meta: Some("실패".to_string()),
            error_summary: Some("   ".to_string()),
            file_evidence: None,
            genui_blocks: None,
        };
        assert_eq!(tool_row_error_state(&failed_meta_only), (true, None));

        let ok = ThreadItemView {
            id: "tool-ok".to_string(),
            badge: "Bash".to_string(),
            role_kind: ThreadRoleKind::Tool,
            body: "echo ok".to_string(),
            meta: Some("12ms".to_string()),
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        };
        assert_eq!(tool_row_error_state(&ok), (false, None));
    }

    #[test]
    fn working_card_preserves_redacted_output_notice_for_commands_and_files() {
        let base = std::time::Instant::now();
        let notice = crate::backend::REDACTED_OUTPUT_NOTICE;
        let long_path = format!("/tmp/{}", "a".repeat(120));
        let items = vec![
            ThreadItemView {
                id: "cmd-ok".to_string(),
                badge: "명령 실행".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: format!("cat .env · {notice}"),
                meta: Some("12ms".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "cmd-err-only".to_string(),
                badge: "명령 실행".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: "printenv".to_string(),
                meta: Some("실패 (exit 1)".to_string()),
                error_summary: Some(format!("E_SECRET: {notice}")),
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "file-read-long".to_string(),
                badge: "file_read".to_string(),
                role_kind: ThreadRoleKind::Tool,
                body: format!("{long_path} · {notice}"),
                meta: Some("5ms".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];
        let card = build_thread_working_card_data(
            "sess-redacted",
            "working",
            false,
            &items,
            None,
            Some(base),
            Some(base),
            None,
            false,
            false,
            base + std::time::Duration::from_secs(2),
        )
        .expect("working card should build");
        assert_eq!(
            card.details.commands,
            vec![
                format!("cat .env · {notice}"),
                format!("printenv · {notice}"),
            ]
        );
        assert_eq!(card.details.files.len(), 1);
        assert!(card.details.files[0].path.ends_with(notice));
        assert!(card.details.files[0].path.starts_with("/tmp/"));
        assert!(card.details.files[0].path.chars().count() <= 96);
    }

    #[test]
    fn thread_pane_export_payload_fails_closed_without_unredacted_fallback() {
        let export = desk_protocol::SessionTranscriptExport {
            file_name: "session.md".to_string(),
            markdown: "# Demo\n\n[REDACTED]".to_string(),
            json_file_name: Some("session.json".to_string()),
            json: Some(serde_json::json!({
                "schemaVersion": 1,
                "session": { "id": "sess-export-1" },
                "items": []
            })),
        };
        let (md_key, md_body) = ThreadPane::resolve_session_export_payload(
            ThreadExportFormat::Markdown,
            Ok(export.clone()),
        )
        .expect("markdown export succeeds");
        assert_eq!(md_key, "export:md");
        assert!(md_body.contains("[REDACTED]"));

        let (json_key, json_body) =
            ThreadPane::resolve_session_export_payload(ThreadExportFormat::Json, Ok(export))
                .expect("json export succeeds");
        assert_eq!(json_key, "export:json");
        let parsed: serde_json::Value = serde_json::from_str(&json_body).expect("valid json");
        assert_eq!(parsed["schemaVersion"], 1);
        assert_eq!(parsed["session"]["id"], "sess-export-1");

        let missing_json = desk_protocol::SessionTranscriptExport {
            file_name: "session.md".to_string(),
            markdown: "# Demo".to_string(),
            json_file_name: None,
            json: None,
        };
        assert!(
            ThreadPane::resolve_session_export_payload(ThreadExportFormat::Json, Ok(missing_json),)
                .is_err()
        );
        assert!(
            ThreadPane::resolve_session_export_payload(
                ThreadExportFormat::Markdown,
                Err("network error".to_string()),
            )
            .is_err()
        );
    }

    #[test]
    fn working_card_marks_auth_required_error_code_with_unauthorized_reason_as_expired() {
        let now = Instant::now();
        let items = vec![
            ThreadItemView {
                id: "u1".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "hello".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "e1".to_string(),
                badge: "오류".to_string(),
                role_kind: ThreadRoleKind::Error,
                body: "unauthorized".to_string(),
                meta: Some("auth_required".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];
        let card = build_thread_working_card_data(
            "sess-auth-code",
            "idle",
            false,
            &items,
            None,
            Some(now),
            Some(now),
            Some(1200),
            false,
            false,
            now + Duration::from_secs(2),
        )
        .expect("failed auth_required turn builds working card");
        assert_eq!(card.visual_state, WorkingVisualState::Failed);
        let note = card.note.expect("failed note present");
        assert_eq!(
            note.lead.as_deref(),
            Some("프로바이더 로그인이 만료되었습니다.")
        );
        assert!(note.body.contains("다시 로그인"));
    }

    #[test]
    fn working_card_ignores_failed_hook_duration_meta_after_auth_required_error() {
        let now = Instant::now();
        let items = vec![
            ThreadItemView {
                id: "u1".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "hello".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "e1".to_string(),
                badge: "오류".to_string(),
                role_kind: ThreadRoleKind::Error,
                body: "unauthorized".to_string(),
                meta: Some("auth_required".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "h1".to_string(),
                badge: "훅 실패".to_string(),
                role_kind: ThreadRoleKind::Error,
                body: "post-turn hook failed".to_string(),
                meta: Some("120ms".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];
        let card = build_thread_working_card_data(
            "sess-auth-hook",
            "idle",
            false,
            &items,
            None,
            Some(now),
            Some(now),
            Some(1200),
            false,
            false,
            now + Duration::from_secs(2),
        )
        .expect("failed turn with trailing failed hook builds working card");
        let note = card.note.expect("failed note present");
        assert_eq!(
            note.lead.as_deref(),
            Some("프로바이더 로그인이 만료되었습니다.")
        );
        assert!(note.body.contains("(unauthorized)"));
        assert!(!note.body.contains("post-turn hook failed"));
    }

    #[test]
    fn working_card_keeps_hook_failure_reason_when_it_is_the_only_turn_error() {
        let now = Instant::now();
        let items = vec![
            ThreadItemView {
                id: "u1".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "hello".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "h1".to_string(),
                badge: "훅 차단".to_string(),
                role_kind: ThreadRoleKind::Error,
                body: "pre-turn hook blocked".to_string(),
                meta: Some("auth_required".to_string()),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];
        let card = build_thread_working_card_data(
            "sess-hook-only",
            "idle",
            false,
            &items,
            None,
            Some(now),
            Some(now),
            Some(1200),
            false,
            false,
            now + Duration::from_secs(2),
        )
        .expect("failed hook-only turn builds working card");
        let note = card.note.expect("failed note present");
        assert_eq!(note.lead.as_deref(), Some("명령이 실패했습니다."));
        assert!(note.body.contains("pre-turn hook blocked"));
    }

    #[test]
    fn express_sentinel_resolves_verified_card_once_with_zero_raw_dsl_prose() {
        let body = concat!(
            "후보를 정리했습니다.\n",
            "<a2ui>\n",
            "$/selected = \"\"\n",
            "root = Card(Column([\n",
            "  Text(\"배포 방식\", \"h2\"),\n",
            "  ChoicePicker([{ id: \"canary\", label: \"카나리\" }, { id: \"blue\", label: \"블루그린\" }], $/selected)\n",
            "]))\n",
            "</a2ui>\n",
            "선택 후 진행합니다."
        );
        let blocks = parse_message_blocks(body);
        assert_eq!(count_legacy_a2ui_fences(&blocks), 0);
        assert_eq!(
            blocks
                .iter()
                .filter(|b| matches!(b, MessageBlock::A2UiSentinel { closed: true, .. }))
                .count(),
            1
        );
        for block in &blocks {
            if let MessageBlock::Prose(prose) = block {
                assert!(!prose.contains("<a2ui>"), "{prose}");
                assert!(!prose.contains("ChoicePicker"), "{prose}");
            }
        }

        let entry: desk_protocol::InlineGenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "item-1:0",
            "fenceIndex": 0,
            "a2ui": {
                "version": "1.0",
                "surfaceId": "item-1:0",
                "catalogId": "agentflow.a2ui.v1",
                "root": "root",
                "components": [
                    { "id": "root", "component": "Card", "child": "col" },
                    { "id": "col", "component": "Column", "children": ["t0", "cp0"] },
                    { "id": "t0", "component": "Text", "text": "배포 방식" },
                    {
                        "id": "cp0",
                        "component": "ChoicePicker",
                        "options": [
                            { "id": "canary", "label": "카나리" },
                            { "id": "blue", "label": "블루그린" }
                        ],
                        "value": { "@path": "/selected" }
                    }
                ],
                "dataModel": { "selected": "" }
            },
            "block": {
                "version": "1.0",
                "surfaceId": "item-1:0",
                "catalogId": "agentflow.a2ui.v1",
                "root": "root",
                "components": [
                    { "id": "root", "component": "Card", "child": "col" },
                    { "id": "col", "component": "Column", "children": ["t0", "cp0"] },
                    { "id": "t0", "component": "Text", "text": "배포 방식" },
                    {
                        "id": "cp0",
                        "component": "ChoicePicker",
                        "options": [
                            { "id": "canary", "label": "카나리" },
                            { "id": "blue", "label": "블루그린" }
                        ],
                        "value": { "@path": "/selected" }
                    }
                ],
                "dataModel": { "selected": "" }
            }
        }))
        .expect("inline entry");
        let core = vec![CoreInlineBlock::resolve("item-1", &entry)];
        let (resolved, mode) =
            resolve_session_sentinel_card(true, &core, 0, true, false).expect("verified card");
        assert_eq!(resolved.block.kind, GenUiKind::ChoiceList);
        assert_eq!(resolved.block.title, "배포 방식");
        assert_eq!(resolved.block.options().len(), 2);
        assert!(resolved.choice_surface.is_none());
        assert_eq!(
            mode,
            SentinelCardMode::Interactive {
                allow_toggle: false
            }
        );
    }

    #[test]
    fn unclosed_a2ui_prose_preserves_subsequent_legacy_card_and_markdown_blocks() {
        let body = concat!(
            "Use <a2ui> for cards when you need interactive options.\n\n",
            "## 다음 단계\n\n",
            "```a2ui\n",
            "{\"kind\":\"choice_list\",\"title\":\"레거시 카드\",\"content\":{\"options\":[{\"id\":\"a\",\"title\":\"안 A\"}]}}\n",
            "```\n\n",
            "```rust\n",
            "let ok = \"</a2ui>\";\n",
            "```\n\n",
            "- 첫 번째 항목\n",
            "- 두 번째 항목\n\n",
            "| 항목 | 상태 |\n",
            "| --- | --- |\n",
            "| 검증 | 통과 |\n"
        );
        let blocks = parse_message_blocks(body);
        assert_eq!(
            blocks
                .iter()
                .filter(|b| matches!(b, MessageBlock::A2UiSentinel { .. }))
                .count(),
            0
        );
        assert_eq!(count_legacy_a2ui_fences(&blocks), 1);
        assert!(blocks.iter().any(|b| matches!(
            b,
            MessageBlock::Prose(p) if p.contains("Use <a2ui> for cards")
        )));
        assert!(blocks.iter().any(|b| matches!(
            b,
            MessageBlock::Heading { level: 2, text } if text == "다음 단계"
        )));
        assert!(blocks.iter().any(|b| matches!(
            b,
            MessageBlock::Code { lang: Some(lang), content, closed: true }
                if lang == "a2ui" && content.contains("레거시 카드")
        )));
        assert!(blocks.iter().any(|b| matches!(
            b,
            MessageBlock::Code { lang: Some(lang), content, closed: true }
                if lang == "rust" && content.contains("</a2ui>")
        )));
        assert!(blocks.iter().any(|b| matches!(
            b,
            MessageBlock::BulletList { ordered: false, items }
                if items == &["첫 번째 항목".to_string(), "두 번째 항목".to_string()]
        )));
        assert!(blocks.iter().any(|b| matches!(
            b,
            MessageBlock::Table { headers, rows }
                if headers == &["항목".to_string(), "상태".to_string()] && rows.len() == 1
        )));

        let over_limit = format!(
            "{}\n```a2ui\n{{\"kind\":\"choice_list\",\"title\":\"유지\",\"content\":{{\"options\":[{{\"id\":\"a\",\"title\":\"A\"}}]}}}}\n```",
            ["<a2ui>root = Card(Text(\"x\"))</a2ui>"; 9].join("\n")
        );
        let over_blocks = parse_message_blocks(&over_limit);
        assert_eq!(
            over_blocks
                .iter()
                .filter(|b| matches!(b, MessageBlock::A2UiSentinel { .. }))
                .count(),
            0
        );
        assert_eq!(count_legacy_a2ui_fences(&over_blocks), 1);
    }

    #[test]
    fn streaming_tail_emits_unclosed_sentinel_only_while_in_flight() {
        let in_flight = "안내 문장\n\n<a2ui>\nroot = Card(Text(\"작성 중";
        let streaming_blocks = parse_streaming_message_blocks(in_flight);
        assert!(
            streaming_blocks
                .iter()
                .any(|b| matches!(b, MessageBlock::A2UiSentinel { closed: false, .. }))
        );
        let completed_blocks = parse_message_blocks(in_flight);
        assert_eq!(
            completed_blocks
                .iter()
                .filter(|b| matches!(b, MessageBlock::A2UiSentinel { .. }))
                .count(),
            0
        );
    }

    #[test]
    fn sentinel_inside_markdown_code_fence_stays_code_and_mixed_indices_align() {
        let sentinel_before_legacy = concat!(
            "```rust\n",
            "let example = \"<a2ui>root = Card(Text(\\\"no\\\"))</a2ui>\";\n",
            "```\n",
            "<a2ui>\n",
            "root = Card(Text(\"요약 카드\"))\n",
            "</a2ui>\n",
            "```a2ui\n",
            "{\"kind\":\"choice_list\",\"title\":\"레거시\",\"content\":{\"options\":[{\"id\":\"a\",\"title\":\"안 A\"}]}}\n",
            "```"
        );
        let legacy_before_sentinel = concat!(
            "```a2ui\n",
            "{\"kind\":\"choice_list\",\"title\":\"레거시\",\"content\":{\"options\":[{\"id\":\"a\",\"title\":\"안 A\"}]}}\n",
            "```\n",
            "```rust\n",
            "let example = \"<a2ui>root = Card(Text(\\\"no\\\"))</a2ui>\";\n",
            "```\n",
            "<a2ui>\n",
            "root = Card(Text(\"요약 카드\"))\n",
            "</a2ui>"
        );

        let summary_entry: desk_protocol::InlineGenUiBlock =
            serde_json::from_value(serde_json::json!({
                "blockId": "item-2:1",
                "fenceIndex": 1,
                "a2ui": {
                    "version": "1.0",
                    "surfaceId": "item-2:1",
                    "catalogId": "agentflow.a2ui.v1",
                    "root": "root",
                    "components": [
                        { "id": "root", "component": "Card", "child": "t0" },
                        { "id": "t0", "component": "Text", "text": "요약 카드" }
                    ],
                    "dataModel": {}
                },
                "block": {
                    "version": "1.0",
                    "surfaceId": "item-2:1",
                    "catalogId": "agentflow.a2ui.v1",
                    "root": "root",
                    "components": [
                        { "id": "root", "component": "Card", "child": "t0" },
                        { "id": "t0", "component": "Text", "text": "요약 카드" }
                    ],
                    "dataModel": {}
                }
            }))
            .expect("summary entry");
        let core = vec![CoreInlineBlock::resolve("item-2", &summary_entry)];

        for body in [sentinel_before_legacy, legacy_before_sentinel] {
            let blocks = parse_message_blocks(body);
            assert_eq!(count_legacy_a2ui_fences(&blocks), 1);
            assert_eq!(
                blocks
                    .iter()
                    .filter(|b| matches!(b, MessageBlock::A2UiSentinel { closed: true, .. }))
                    .count(),
                1
            );
            assert!(blocks.iter().any(|b| matches!(
                b,
                MessageBlock::Code {
                    lang: Some(lang),
                    content,
                    closed: true
                } if lang == "rust" && content.contains("<a2ui>")
            )));
            for block in &blocks {
                if let MessageBlock::Prose(prose) = block {
                    assert!(!prose.contains("<a2ui>"), "{prose}");
                }
            }

            let sentinel_index = count_legacy_a2ui_fences(&blocks);
            assert_eq!(sentinel_index, 1);
            let (resolved, _) =
                resolve_session_sentinel_card(true, &core, sentinel_index, true, false)
                    .expect("summary resolves at legacy_fence_count + 0");
            assert_eq!(resolved.block.kind, GenUiKind::PreviewCard);
            assert_eq!(resolved.block.title, "요약 카드");
        }
    }

    #[test]
    fn rejected_express_and_direct_json_sentinels_fail_closed_with_zero_cards() {
        let rejected_doc = concat!(
            "<a2ui>\nroot = Card(Modal(Text(\"blocked\")))\n</a2ui>\n",
            "<a2ui-json>\n{\"kind\":\"toggle_group\",\"title\":\"spoof\",\"toggles\":[{\"id\":\"t1\",\"label\":\"x\",\"enabled\":true}]}\n</a2ui-json>"
        );
        let blocks = parse_message_blocks(rejected_doc);
        assert_eq!(
            blocks
                .iter()
                .filter(|b| matches!(b, MessageBlock::A2UiSentinel { closed: true, .. }))
                .count(),
            2
        );
        let empty_core: Vec<CoreInlineBlock> = Vec::new();
        assert!(resolve_session_sentinel_card(true, &empty_core, 0, true, true).is_none());
        assert!(resolve_session_sentinel_card(true, &empty_core, 1, true, true).is_none());
        assert!(resolve_session_sentinel_card(false, &empty_core, 0, true, true).is_none());
    }

    #[test]
    fn express_sentinel_replays_read_only_on_reconnect_or_historical_turn() {
        let entry: desk_protocol::InlineGenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "item-3:0",
            "fenceIndex": 0,
            "a2ui": {
                "version": "1.0",
                "surfaceId": "item-3:0",
                "catalogId": "agentflow.a2ui.v1",
                "root": "root",
                "components": [
                    { "id": "root", "component": "Card", "child": "col" },
                    { "id": "col", "component": "Column", "children": ["t0", "tf0", "btn0"] },
                    { "id": "t0", "component": "Text", "text": "배포 정보" },
                    { "id": "tf0", "component": "TextField", "label": "환경", "value": { "@path": "/env" } },
                    { "id": "btn0", "component": "Button", "child": "btn0_t", "action": { "event": { "name": "form.submit" } } },
                    { "id": "btn0_t", "component": "Text", "text": "보내기" }
                ],
                "dataModel": { "env": "" }
            },
            "block": {
                "version": "1.0",
                "surfaceId": "item-3:0",
                "catalogId": "agentflow.a2ui.v1",
                "root": "root",
                "components": [
                    { "id": "root", "component": "Card", "child": "col" },
                    { "id": "col", "component": "Column", "children": ["t0", "tf0", "btn0"] },
                    { "id": "t0", "component": "Text", "text": "배포 정보" },
                    { "id": "tf0", "component": "TextField", "label": "환경", "value": { "@path": "/env" } },
                    { "id": "btn0", "component": "Button", "child": "btn0_t", "action": { "event": { "name": "form.submit" } } },
                    { "id": "btn0_t", "component": "Text", "text": "보내기" }
                ],
                "dataModel": { "env": "" }
            }
        }))
        .expect("form entry");
        let core = vec![CoreInlineBlock::resolve("item-3", &entry)];
        let (resolved, mode) =
            resolve_session_sentinel_card(true, &core, 0, false, true).expect("read-only replay");
        assert_eq!(resolved.block.kind, GenUiKind::Form);
        assert_eq!(mode, SentinelCardMode::ReadOnly);
    }

    #[test]
    fn express_choice_sentinel_preserves_multi_text_notes_and_renders_active_and_readonly() {
        let surface = serde_json::json!({
            "version": "1.0",
            "surfaceId": "item-4:0",
            "catalogId": "agentflow.a2ui.v1",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t0", "t1", "t2", "cp0", "btn0"] },
                { "id": "t0", "component": "Text", "text": "배포 전략 선택", "variant": "h2" },
                { "id": "t1", "component": "Text", "text": "주의: 프로덕션 트래픽에 즉시 반영됩니다." },
                {
                    "id": "t2",
                    "component": "Text",
                    "text": {
                        "@call": "formatString",
                        "args": { "value": "대상: ${/target} / 선택: ${/selected}" }
                    }
                },
                {
                    "id": "cp0",
                    "component": "ChoicePicker",
                    "options": [
                        { "id": "canary", "label": "카나리 배포" },
                        { "id": "bluegreen", "label": "블루그린 배포" }
                    ],
                    "value": { "@path": "/selected" }
                },
                {
                    "id": "btn0",
                    "component": "Button",
                    "child": "btn0_t",
                    "action": { "event": { "name": "choice.submit" } }
                },
                { "id": "btn0_t", "component": "Text", "text": "계속" }
            ],
            "dataModel": { "target": "prod-kr", "selected": "canary" }
        });
        let entry: desk_protocol::InlineGenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "item-4:0",
            "fenceIndex": 0,
            "a2ui": surface,
            "block": surface
        }))
        .expect("multi-text choice entry");
        let core = vec![CoreInlineBlock::resolve("item-4", &entry)];

        let (active, active_mode) =
            resolve_session_sentinel_card(true, &core, 0, true, false).expect("active card");
        assert_eq!(active.block.kind, GenUiKind::ChoiceList);
        assert_eq!(active.block.title, "배포 전략 선택");
        assert_eq!(
            active.block.subtitle.as_deref(),
            Some("주의: 프로덕션 트래픽에 즉시 반영됩니다.\n대상: prod-kr / 선택: canary")
        );
        assert_eq!(active.block.a2ui_subtitle_items().len(), 2);
        assert_eq!(
            active_mode,
            SentinelCardMode::Interactive {
                allow_toggle: false
            }
        );

        let (readonly, readonly_mode) =
            resolve_session_sentinel_card(true, &core, 0, false, true).expect("readonly card");
        assert_eq!(readonly.block.kind, GenUiKind::ChoiceList);
        assert_eq!(readonly.block.title, "배포 전략 선택");
        assert_eq!(
            readonly.block.subtitle.as_deref(),
            Some("주의: 프로덕션 트래픽에 즉시 반영됩니다.\n대상: prod-kr / 선택: canary")
        );
        assert_eq!(readonly_mode, SentinelCardMode::ReadOnly);

        let callbacks = crate::genui_view::GenUiCallbacks::default();
        let active_ctx = crate::genui_view::GenUiRenderContext::new(
            "AgentFlow",
            &crate::theme::DARK_PALETTE,
            &callbacks,
        );
        let _ = crate::genui_view::render_genui_block(&active.block, &active_ctx);
        let mut readonly_ctx = crate::genui_view::GenUiRenderContext::new(
            "AgentFlow",
            &crate::theme::DARK_PALETTE,
            &callbacks,
        );
        readonly_ctx.selected_choice_id = Some("bluegreen");
        let _ = crate::genui_view::render_genui_block(&readonly.block, &readonly_ctx);
    }

    #[test]
    fn relogin_prefers_session_provider_and_reloaded_stopped_session_shows_reason() {
        assert_eq!(
            resolve_relogin_provider_id(Some("codex"), Some("claude")).as_deref(),
            Some("codex")
        );
        assert_eq!(
            resolve_relogin_provider_id(Some("  "), Some("claude")).as_deref(),
            Some("claude")
        );
        assert_eq!(resolve_relogin_provider_id(None, None), None);

        let items = vec![ThreadItemView {
            id: "err-1".into(),
            badge: "오류".into(),
            role_kind: ThreadRoleKind::Error,
            body: "attach_stalled: worker 42".into(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        }];
        let stopped = build_thread_working_card_data(
            "sess-stop",
            "stopped",
            false,
            &items,
            None,
            None,
            None,
            None,
            false,
            false,
            Instant::now(),
        )
        .expect("reloaded stopped session must show card");
        assert_eq!(stopped.visual_state, WorkingVisualState::Stopped);
        let note = stopped.note.as_ref().expect("stopped note");
        assert!(note.body.contains("진행이 없어서 멈췄어요."));
        assert!(note.body.contains("worker 42"));
        assert!(!note.body.contains("attach_stalled"));
        let key_turn_1 = working_card_dismiss_key(&stopped, &items).expect("dismiss key");
        let next_turn_items = vec![
            ThreadItemView {
                id: "user-2".into(),
                badge: String::new(),
                role_kind: ThreadRoleKind::User,
                body: "다시 시도".into(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "err-2".into(),
                badge: "오류".into(),
                role_kind: ThreadRoleKind::Error,
                body: "attach_stalled: worker 42".into(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];
        let key_turn_2 =
            working_card_dismiss_key(&stopped, &next_turn_items).expect("turn 2 dismiss key");
        assert_ne!(key_turn_1, key_turn_2);

        let stopped_with_unrelated_error = build_thread_working_card_data(
            "sess-stop-attach",
            "stopped",
            false,
            &[],
            Some("첨부 파일 크기가 너무 큽니다."),
            None,
            None,
            None,
            true,
            false,
            Instant::now(),
        )
        .expect("stopped card without turn error must still render");
        let unrelated_note = stopped_with_unrelated_error
            .note
            .as_ref()
            .expect("stopped note");
        assert!(
            !unrelated_note
                .body
                .contains("첨부 파일 크기가 너무 큽니다.")
        );
        assert!(!unrelated_note.body.contains("멈춘 이유:"));
    }

    #[test]
    fn followup_state_cycles_dismisses_and_resets_on_new_signature_or_clear() {
        let mut state = FollowupSuggestionState::default();
        let initial = SessionFollowups {
            item_id: "fu-1".into(),
            turn_id: Some("turn-1".into()),
            suggestions: vec![
                FollowupSuggestion {
                    prompt: "첫 추천".into(),
                    label: Some("1번".into()),
                },
                FollowupSuggestion {
                    prompt: "둘째 추천".into(),
                    label: None,
                },
                FollowupSuggestion {
                    prompt: "셋째 추천".into(),
                    label: None,
                },
            ],
        };
        assert!(state.set(Some(initial.clone())));
        assert_eq!(state.active().map(|s| s.prompt.as_str()), Some("첫 추천"));

        assert!(state.cycle(1));
        assert_eq!(state.active().map(|s| s.prompt.as_str()), Some("둘째 추천"));
        assert!(state.cycle(-1));
        assert_eq!(state.active().map(|s| s.prompt.as_str()), Some("첫 추천"));
        assert!(state.cycle(-1));
        assert_eq!(state.active().map(|s| s.prompt.as_str()), Some("셋째 추천"));
        assert!(state.cycle(1));
        assert_eq!(state.active().map(|s| s.prompt.as_str()), Some("첫 추천"));

        assert!(state.dismiss());
        assert!(state.active().is_none());
        assert!(!state.cycle(1));
        assert!(!state.set(Some(initial)));
        assert!(state.active().is_none());

        let next_turn = SessionFollowups {
            item_id: "fu-2".into(),
            turn_id: Some("turn-2".into()),
            suggestions: vec![FollowupSuggestion {
                prompt: "새 턴 추천".into(),
                label: None,
            }],
        };
        assert!(state.set(Some(next_turn.clone())));
        assert_eq!(
            state.active().map(|s| s.prompt.as_str()),
            Some("새 턴 추천")
        );
        assert!(!state.cycle(1));

        assert!(state.dismiss());
        assert!(state.active().is_none());
        let same_item_new_turn = SessionFollowups {
            item_id: next_turn.item_id,
            turn_id: Some("turn-3".into()),
            suggestions: next_turn.suggestions,
        };
        assert!(state.set(Some(same_item_new_turn)));
        assert_eq!(
            state.active().map(|s| s.prompt.as_str()),
            Some("새 턴 추천")
        );

        assert!(state.clear());
        assert!(state.active().is_none());
    }

    #[test]
    fn followup_key_action_maps_tab_escape_and_arrows_only_when_applicable() {
        assert!(!super::should_send_followup_on_apply(false, true, true));
        assert!(!super::should_send_followup_on_apply(true, false, true));
        assert!(!super::should_send_followup_on_apply(true, true, false));
        assert!(super::should_send_followup_on_apply(true, true, true));
        assert_eq!(resolve_followup_key_action("tab", 0), None);
        assert_eq!(
            resolve_followup_key_action("tab", 1),
            Some(FollowupKeyAction::Insert)
        );
        assert_eq!(
            resolve_followup_key_action("escape", 1),
            Some(FollowupKeyAction::Dismiss)
        );
        assert_eq!(resolve_followup_key_action("down", 1), None);
        assert_eq!(resolve_followup_key_action("up", 1), None);
        assert_eq!(
            resolve_followup_key_action("down", 3),
            Some(FollowupKeyAction::Cycle(1))
        );
        assert_eq!(
            resolve_followup_key_action("up", 3),
            Some(FollowupKeyAction::Cycle(-1))
        );
        assert_eq!(resolve_followup_key_action("left", 3), None);
        assert_eq!(resolve_followup_key_action("right", 3), None);
        assert_eq!(resolve_followup_key_action("enter", 3), None);
    }

    #[test]
    fn followup_active_decision_card_hides_until_submitted_or_replied() {
        let block = desk_protocol::InlineGenUiBlock {
            block_id: "b-1".into(),
            fence_index: 0,
            presentation: None,
            block: serde_json::json!({
                "kind": "choice_list",
                "title": "선택",
                "options": [{ "id": "o-1", "title": "예" }]
            }),
            a2ui: None,
        };
        let choice_msg = ThreadItemView {
            id: "m-choice".into(),
            badge: "응답".into(),
            role_kind: ThreadRoleKind::Assistant,
            body: "고르세요".into(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: Some(Arc::new(vec![CoreInlineBlock::resolve("m-choice", &block)])),
        };
        let user_msg = ThreadItemView {
            id: "m-user".into(),
            badge: "나".into(),
            role_kind: ThreadRoleKind::User,
            body: "응답함".into(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        };
        let plain_assistant = ThreadItemView {
            id: "m-plain".into(),
            badge: "응답".into(),
            role_kind: ThreadRoleKind::Assistant,
            body: "완료".into(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        };
        let block_id = inline_a2ui_block_id("m-choice", 0);
        let submitted = HashMap::from([(block_id.clone(), "예".to_string())]);

        assert!(has_active_decision_card_in_items(
            std::slice::from_ref(&choice_msg),
            None,
            None,
        ));
        assert!(!has_active_decision_card_in_items(
            std::slice::from_ref(&choice_msg),
            Some(&submitted),
            None,
        ));
        assert!(!has_active_decision_card_in_items(
            std::slice::from_ref(&choice_msg),
            None,
            Some(block_id.as_str()),
        ));
        assert!(!has_active_decision_card_in_items(
            &[choice_msg.clone(), user_msg.clone()],
            None,
            None,
        ));
        assert!(!has_active_decision_card_in_items(
            &[choice_msg, user_msg, plain_assistant],
            None,
            None,
        ));
    }

    #[test]
    fn queue_edit_action_on_other_message_preserves_active_edit() {
        let msg_a = QueuedMessageRecord {
            id: "q-a".to_string(),
            session_id: "s-1".to_string(),
            input: serde_json::json!({ "text": "메시지 A" }),
            sender: None,
            created_at: "2026-12-27T00:00:00Z".to_string(),
            editable: Some(true),
            state: None,
        };
        assert!(!should_cancel_queue_edit_after_action(
            Some("q-a"),
            "q-b",
            std::slice::from_ref(&msg_a),
        ));
        assert!(should_cancel_queue_edit_after_action(
            Some("q-a"),
            "q-a",
            std::slice::from_ref(&msg_a),
        ));
        assert!(should_cancel_queue_edit_after_action(
            Some("q-a"),
            "q-b",
            &[],
        ));
        assert!(!should_cancel_queue_edit_after_load(
            Some("q-a"),
            std::slice::from_ref(&msg_a),
        ));
        assert!(should_cancel_queue_edit_after_load(Some("q-a"), &[]));
    }

    #[test]
    fn queue_edit_cancel_restores_original_composer_draft() {
        let mut editing_id = Some("q-a".to_string());
        let mut saved = Some("원래 초안".to_string());
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "수정 중인 대기 메시지");
        restore_queue_edit_draft(&mut editing_id, &mut saved, &mut composer);
        assert!(editing_id.is_none());
        assert!(saved.is_none());
        assert_eq!(composer.text(), "원래 초안");
    }

    #[test]
    fn cancel_queue_edit_preserves_inline_chips_and_undo_when_not_editing() {
        let att = ComposerAttachment {
            path: PathBuf::from("/tmp/queue-edit-test-a.png"),
            name: "a.png".to_string(),
            media_type: "image/png".to_string(),
            size_bytes: 12,
            kind: crate::composer::ComposerAttachmentKind::Image,
        };
        let mut inline = crate::composer_ux::ComposerInlineState::new();
        inline.apply_edit_range(0, 0, "hello ", (6, 6));
        inline.drop_attachments_at(6, vec![att.clone()], false);
        let serialized = inline.serialize_text();
        assert_eq!(serialized, "hello [Image #1]");
        let undo_before = inline.undo_len();
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, &serialized);
        let mut attachments = vec![att.clone()];
        let mut editing_id = None;
        let mut saved_text = None;
        let mut saved_inline = None;

        assert!(!restore_queue_edit_draft_with_inline(
            &mut editing_id,
            &mut saved_text,
            &mut saved_inline,
            &mut composer,
            &mut inline,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "hello [Image #1]");
        assert_eq!(inline.serialize_text(), "hello [Image #1]");
        assert_eq!(inline.attachments().len(), 1);
        assert_eq!(inline.undo_len(), undo_before);
        assert_eq!(attachments.len(), 1);

        editing_id = Some("q-1".to_string());
        saved_text = Some(serialized.clone());
        saved_inline = Some(inline.clone());
        composer.clear();
        composer.replace_text_in_range(None, "editing queued");
        inline.reset_to_plain_text_preserving_attachment_count(
            "editing queued",
            composer.cursor_utf8(),
        );
        attachments.clear();

        assert!(restore_queue_edit_draft_with_inline(
            &mut editing_id,
            &mut saved_text,
            &mut saved_inline,
            &mut composer,
            &mut inline,
            &mut attachments,
        ));
        assert!(editing_id.is_none());
        assert!(saved_text.is_none());
        assert!(saved_inline.is_none());
        assert_eq!(composer.text(), "hello [Image #1]");
        assert_eq!(inline.serialize_text(), "hello [Image #1]");
        assert_eq!(inline.attachments().len(), 1);
        assert_eq!(inline.undo_len(), undo_before);
        assert_eq!(attachments.len(), 1);
        assert!(inline.undo());
        assert_eq!(inline.serialize_text(), "hello ");
        assert!(inline.attachments().is_empty());
    }

    #[test]
    fn queue_action_success_advances_seq_and_drops_stale_load() {
        let mut seq = 5u64;
        let in_flight_load = seq;
        assert!(should_apply_queue_load(
            seq,
            in_flight_load,
            Some("s-1"),
            "s-1"
        ));
        advance_queue_load_seq_on_action(&mut seq, false);
        assert_eq!(seq, 5);
        advance_queue_load_seq_on_action(&mut seq, true);
        assert_eq!(seq, 6);
        assert!(!should_apply_queue_load(
            seq,
            in_flight_load,
            Some("s-1"),
            "s-1"
        ));
        assert!(should_apply_queue_load(seq, seq, Some("s-1"), "s-1"));
        assert!(!should_apply_queue_load(seq, seq, Some("s-2"), "s-1"));
    }

    #[test]
    fn completion_checks_stay_hidden_until_capability_is_available() {
        let check = completion_check::from_item(&serde_json::json!({
            "kind": "completion_check",
            "chainId": "cc-gate",
            "state": "reported",
            "status": "passed",
            "returnedCount": 0,
            "maxReturns": 3
        }))
        .expect("check");
        let items = vec![
            ThreadItemView {
                id: "u-1".to_string(),
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body: "hello".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
            ThreadItemView {
                id: "cc-gate".to_string(),
                badge: "검사 통과".to_string(),
                role_kind: ThreadRoleKind::CompletionCheck(Arc::new(check)),
                body: "검사 통과 — 자동 반환 0/3회".to_string(),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            },
        ];

        assert_eq!(visible_thread_item_count(&items), 1);
        assert_eq!(visible_thread_item_count_for(&items, false), 1);
        assert_eq!(visible_thread_item_count_for(&items, true), 2);
        assert!(visible_thread_item_at_for(&items, 1, false).is_none());
        assert_eq!(
            visible_thread_item_at_for(&items, 1, true).map(|(_, it)| it.id.as_str()),
            Some("cc-gate")
        );
        assert!(
            search_matching_thread_indices_for(
                &items,
                "검사",
                false,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .is_empty()
        );
        assert_eq!(
            search_matching_thread_indices_for(
                &items,
                "검사",
                true,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            vec![1]
        );
        assert_eq!(
            search_matching_thread_indices_for(
                &items,
                "Checks passed",
                true,
                crate::ui_components::nara::NaraDisplayLang::En
            ),
            vec![1]
        );
        assert!(
            !format_transcript_items(
                &items,
                false,
                crate::ui_components::nara::NaraDisplayLang::En
            )
            .contains("Checks passed")
        );
        assert!(
            format_transcript_items(
                &items,
                true,
                crate::ui_components::nara::NaraDisplayLang::En
            )
            .contains("[Checks passed]\nChecks passed — Auto-returns 0/3 · Auto-turns 0")
        );
        assert!(
            format_transcript_items(
                &items,
                true,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .contains("[검사 통과]\n검사 통과 — 자동 반환 0/3회 · 자동 턴 0회")
        );
    }

    #[test]
    fn queue_tray_shows_single_top_warning_and_respects_guards() {
        assert_eq!(QUEUE_SEND_NOW_WARNING_KO, "지금 보내면 하던 답을 멈춰요");
        assert_eq!(QUEUE_SEND_NOW_LABEL_KO, "지금 보내기");
        assert_eq!(QUEUE_CANCEL_LABEL_KO, "취소");
        assert!(queue_actions_enabled(false, true, false, false));
        assert!(!queue_actions_enabled(true, true, false, false));
        assert!(!queue_actions_enabled(false, false, false, false));
        assert!(!queue_actions_enabled(false, true, true, false));
        assert!(!queue_actions_enabled(false, true, false, true));
        assert!(should_show_queue_send_now_warning(true, true, true));
        assert!(!should_show_queue_send_now_warning(false, true, true));
        assert!(!should_show_queue_send_now_warning(true, false, true));
        assert!(!should_show_queue_send_now_warning(true, true, false));
        assert!(should_render_top_subagent_panel(false, 2));
        assert!(!should_render_top_subagent_panel(true, 2));
        assert!(should_render_top_subagent_panel(true, 0));
        let ko = crate::ui_components::nara::NaraDisplayLang::Ko;
        let en = crate::ui_components::nara::NaraDisplayLang::En;
        assert!(queue_tray_guidance_lines(false, false, false, true, ko).is_empty());
        assert!(queue_tray_guidance_lines(true, true, false, false, ko).is_empty());
        assert_eq!(
            queue_tray_guidance_lines(true, true, false, true, ko),
            vec![("thread-queue-idle-guide", QUEUE_HELD_GUIDE_KO)]
        );
        assert_eq!(
            queue_tray_guidance_lines(true, true, true, true, ko),
            vec![
                ("thread-queue-send-now-warning", QUEUE_SEND_NOW_WARNING_KO),
                ("thread-queue-idle-guide", QUEUE_HELD_GUIDE_KO),
            ]
        );
        assert_eq!(
            queue_tray_guidance_lines(true, true, true, true, en),
            vec![
                ("thread-queue-send-now-warning", QUEUE_SEND_NOW_WARNING_EN),
                ("thread-queue-idle-guide", QUEUE_HELD_GUIDE_EN),
            ]
        );
        assert_eq!(
            queue_tray_guidance_lines(true, false, false, true, ko),
            vec![("thread-queue-idle-guide", QUEUE_IDLE_GUIDE_KO)]
        );
        assert_eq!(
            queue_tray_guidance_lines(true, false, false, true, en),
            vec![("thread-queue-idle-guide", QUEUE_IDLE_GUIDE_EN)]
        );
        assert_eq!(
            queue_tray_guidance_lines(true, false, true, true, ko),
            vec![("thread-queue-send-now-warning", QUEUE_SEND_NOW_WARNING_KO)]
        );
        assert_eq!(
            queue_tray_guidance_lines(true, false, true, true, en),
            vec![("thread-queue-send-now-warning", QUEUE_SEND_NOW_WARNING_EN)]
        );
    }

    #[test]
    fn side_chat_origin_badge_and_completed_answer_check_work_for_any_provider() {
        let delivery = desk_protocol::SideChatDelivery {
            session_id: "1a2b3c4d-side".into(),
            title: Some("아키텍처 질문".into()),
            turn_id: Some("turn-1".into()),
        };
        assert_eq!(
            format_side_chat_delivery_badge(
                &delivery,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "사이드 챗 “아키텍처 질문”에서 전달"
        );
        assert_eq!(
            format_side_chat_delivery_badge(
                &delivery,
                crate::ui_components::nara::NaraDisplayLang::En
            ),
            "Delivered from side chat “아키텍처 질문”"
        );
        let mk_snap = |status: desk_protocol::TurnStatus| desk_protocol::SessionSnapshot {
            seq: 1,
            session: serde_json::from_value(serde_json::json!({
                "id": "sc-1", "projectId": "p-1", "role": "agent", "status": "idle",
                "provider": "later-provider"
            }))
            .unwrap(),
            threads: vec![desk_protocol::Thread {
                id: "th-root".into(),
                session_id: "sc-1".into(),
                parent_thread_id: None,
                parent_item_id: None,
                title: None,
                agent_type: None,
                created_at: String::new(),
            }],
            turns: vec![desk_protocol::Turn {
                id: "t-1".into(),
                thread_id: "th-root".into(),
                session_id: "sc-1".into(),
                status,
                started_at: String::new(),
                row_id: None,
                completed_at: None,
                error: None,
                fork_point: None,
                kind: None,
            }],
            items: vec![desk_protocol::ItemRecord {
                session_id: "sc-1".into(),
                turn_id: "t-1".into(),
                thread_id: "th-root".into(),
                position: 1,
                item: desk_protocol::Item::AssistantMessage(
                    desk_protocol::AssistantMessageFields {
                        id: "a-1".into(),
                        status: desk_protocol::ItemStatus::Completed,
                        text: "완료 답변".into(),
                        file_evidence: None,
                        genui_blocks: Vec::new(),
                    },
                ),
                created_at: String::new(),
                updated_at: String::new(),
            }],
            work_items: Vec::new(),
            focused: None,
            project_archived: false,
            earlier_turns: 0,
            has_more_turns: Some(false),
        };
        assert_eq!(
            crate::backend::last_completed_side_chat_answer(&mk_snap(
                desk_protocol::TurnStatus::Completed
            ))
            .as_deref(),
            Some("완료 답변")
        );
        for non_done in [
            desk_protocol::TurnStatus::Interrupted,
            desk_protocol::TurnStatus::Failed,
            desk_protocol::TurnStatus::Running,
        ] {
            assert_eq!(
                crate::backend::last_completed_side_chat_answer(&mk_snap(non_done)),
                None
            );
        }
    }

    #[test]
    fn submit_queue_edit_blocks_when_disconnected_archived_readonly_or_busy() {
        assert_eq!(
            resolve_queue_edit_submit_target(
                Some("s-1"),
                Some("m-1"),
                true,
                false,
                false,
                false,
                false
            ),
            None
        );
        assert_eq!(
            resolve_queue_edit_submit_target(
                Some("s-1"),
                Some("m-1"),
                true,
                false,
                true,
                true,
                false
            ),
            None
        );
        assert_eq!(
            resolve_queue_edit_submit_target(
                Some("s-1"),
                Some("m-1"),
                true,
                false,
                true,
                false,
                true
            ),
            None
        );
        assert_eq!(
            resolve_queue_edit_submit_target(
                Some("s-1"),
                Some("m-1"),
                true,
                true,
                true,
                false,
                false
            ),
            None
        );
        assert_eq!(
            resolve_queue_edit_submit_target(
                Some("s-1"),
                Some("m-1"),
                false,
                false,
                true,
                false,
                false
            ),
            None
        );
        assert_eq!(
            resolve_queue_edit_submit_target(
                Some("s-1"),
                Some("m-1"),
                true,
                false,
                true,
                false,
                false
            ),
            Some(("s-1".to_string(), "m-1".to_string()))
        );
    }

    #[test]
    fn live_stream_unsupported_label_tracks_server_flags_without_provider_names() {
        use desk_protocol::LiveStreamSupport::{Supported, Unknown, Unsupported};

        assert_eq!(live_stream_unsupported_label_ko(Supported, Supported), None);
        assert_eq!(live_stream_unsupported_label_ko(Unknown, Unknown), None);
        assert_eq!(live_stream_unsupported_label_ko(Supported, Unknown), None);
        assert_eq!(live_stream_unsupported_label_ko(Unknown, Supported), None);
        assert_eq!(
            live_stream_unsupported_label_ko(Supported, Unsupported),
            Some("하위 작업 실시간 미지원")
        );
        assert_eq!(
            live_stream_unsupported_label_ko(Unsupported, Supported),
            Some("할 일 실시간 미지원")
        );
        assert_eq!(
            live_stream_unsupported_label_ko(Unsupported, Unsupported),
            Some("실시간 할 일·하위 작업 미지원")
        );
    }

    #[test]
    fn thread_autonomy_notice_and_compact_reasons_localize_ko_and_en() {
        use crate::ui_components::nara::{NaraAutonomyLevel, NaraDisplayLang};

        assert_eq!(
            format_thread_autonomy_notice(
                NaraAutonomyLevel::Full,
                Some(NaraAutonomyLevel::Full),
                Some(NaraAutonomyLevel::Full),
                NaraDisplayLang::Ko,
            ),
            ("전체 허용", None)
        );
        assert_eq!(
            format_thread_autonomy_notice(
                NaraAutonomyLevel::Supervised,
                Some(NaraAutonomyLevel::Full),
                Some(NaraAutonomyLevel::Supervised),
                NaraDisplayLang::Ko,
            ),
            ("먼저 묻기", Some("요청: 전체 허용 · 제한 적용".to_string()))
        );
        assert_eq!(
            format_thread_autonomy_notice(
                NaraAutonomyLevel::Supervised,
                Some(NaraAutonomyLevel::Full),
                Some(NaraAutonomyLevel::Supervised),
                NaraDisplayLang::En,
            ),
            (
                "Ask first",
                Some("Requested: Full access · Capped".to_string())
            )
        );
        assert_eq!(
            format_thread_autonomy_notice(
                NaraAutonomyLevel::ReadOnly,
                Some(NaraAutonomyLevel::Full),
                None,
                NaraDisplayLang::En,
            ),
            ("Read only", None)
        );
        assert_eq!(
            format_thread_autonomy_notice(
                NaraAutonomyLevel::Full,
                Some(NaraAutonomyLevel::Supervised),
                Some(NaraAutonomyLevel::Full),
                NaraDisplayLang::Ko,
            ),
            ("전체 허용", None)
        );
        assert_eq!(
            format_thread_autonomy_notice(
                NaraAutonomyLevel::Full,
                Some(NaraAutonomyLevel::Supervised),
                Some(NaraAutonomyLevel::Full),
                NaraDisplayLang::En,
            ),
            ("Full access", None)
        );
    }

    #[test]
    fn provider_failover_notice_is_strictly_scoped_per_session() {
        let make_ev = |scope: &str, target_id: &str, from: &str, to: &str| {
            desk_protocol::ProviderFailoverEvent {
                scope: scope.to_string(),
                reason: "usage_limit_reached".to_string(),
                from: desk_protocol::ProviderFailoverEndpoint {
                    provider: "claude".to_string(),
                    account_id: Some("a1".to_string()),
                    account_label: Some(from.to_string()),
                    model: None,
                },
                to: Some(desk_protocol::ProviderFailoverEndpoint {
                    provider: "claude".to_string(),
                    account_id: Some("a2".to_string()),
                    account_label: Some(to.to_string()),
                    model: None,
                }),
                resets_at: None,
                target_id: target_id.to_string(),
                project_id: None,
            }
        };

        let mut notices = SessionFailoverNotices::default();
        assert!(!notices.record(&make_ev("bot", "sess-a", "A", "B")));
        assert_eq!(notices.notice_for(Some("sess-a")), None);

        assert!(notices.record(&make_ev("session", "sess-b", "X", "Y")));
        assert_eq!(notices.notice_for(Some("sess-a")), None);
        assert_eq!(notices.notice_for(None), None);

        assert!(notices.record(&make_ev("session", "sess-a", "A", "B")));
        assert_eq!(
            notices.notice_for(Some("sess-a")),
            Some(("A 한도 도달 → B로 이어서 실행", false))
        );
        assert_eq!(
            notices.notice_for(Some("sess-b")),
            Some(("X 한도 도달 → Y로 이어서 실행", false))
        );

        assert!(notices.clear_session("sess-b"));
        assert_eq!(notices.notice_for(Some("sess-b")), None);
        assert_eq!(
            notices.notice_for(Some("sess-a")),
            Some(("A 한도 도달 → B로 이어서 실행", false))
        );

        notices.clear_all();
        assert_eq!(notices.notice_for(Some("sess-a")), None);
    }

    #[test]
    fn format_resets_at_note_handles_future_past_and_invalid_values() {
        use crate::ui_components::nara::NaraDisplayLang;
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-27T10:00:00Z")
            .unwrap()
            .timestamp();
        let future_ko =
            format_resets_at_note("2026-12-27T11:30:00Z", now, NaraDisplayLang::Ko).unwrap();
        assert!(future_ko.contains("초기화 시각:"));
        assert!(future_ko.contains("1시간 30분 후"));

        let future_en =
            format_resets_at_note("2026-12-27T11:30:00Z", now, NaraDisplayLang::En).unwrap();
        assert!(future_en.contains("Resets at"));
        assert!(future_en.contains("in 1h 30m"));

        let past_ko =
            format_resets_at_note("2026-12-27T09:00:00Z", now, NaraDisplayLang::Ko).unwrap();
        assert!(past_ko.contains("(지남)"));

        let past_en =
            format_resets_at_note("2026-12-27T09:00:00Z", now, NaraDisplayLang::En).unwrap();
        assert!(past_en.contains("(passed)"));

        assert_eq!(
            format_resets_at_note("not-a-timestamp", now, NaraDisplayLang::Ko),
            None
        );
        assert_eq!(format_resets_at_note("", now, NaraDisplayLang::Ko), None);
    }

    #[test]
    fn format_limit_resume_banner_enforces_contract_and_fail_closed_rules() {
        use crate::ui_components::nara::NaraDisplayLang;
        use desk_protocol::{LimitResume, LimitResumeState};

        let now = chrono::DateTime::parse_from_rfc3339("2026-12-27T10:00:00Z")
            .unwrap()
            .timestamp();
        let scheduled = LimitResume {
            state: LimitResumeState::Scheduled,
            failed_turn_id: "turn-1".to_string(),
            resume_at: Some("2026-12-27T12:00:00Z".to_string()),
            reason: None,
        };
        let ko = format_limit_resume_banner(
            Some(&scheduled),
            Some("turn-1"),
            Some("2026-12-27T11:59:00Z"),
            false,
            false,
            now,
            NaraDisplayLang::Ko,
        )
        .expect("scheduled ko banner");
        assert!(ko.scheduled);
        assert!(ko.message.contains("저절로 이어서 해요"));
        assert!(ko.message.contains("2시간 후"));

        let en = format_limit_resume_banner(
            Some(&scheduled),
            Some("turn-1"),
            Some("2026-12-27T11:59:00Z"),
            false,
            false,
            now,
            NaraDisplayLang::En,
        )
        .expect("scheduled en banner");
        assert!(en.scheduled);
        assert!(en.message.contains("Continues automatically"));
        assert!(en.message.contains("in 2h"));

        assert!(
            format_limit_resume_banner(
                Some(&scheduled),
                Some("turn-other"),
                None,
                false,
                false,
                now,
                NaraDisplayLang::Ko,
            )
            .is_none()
        );
        assert!(
            format_limit_resume_banner(
                Some(&scheduled),
                Some("turn-1"),
                None,
                true,
                false,
                now,
                NaraDisplayLang::Ko,
            )
            .is_none()
        );
        assert!(
            format_limit_resume_banner(
                Some(&scheduled),
                Some("turn-1"),
                None,
                false,
                true,
                now,
                NaraDisplayLang::Ko,
            )
            .is_none()
        );

        let account_changed = LimitResume {
            state: LimitResumeState::NotScheduled,
            failed_turn_id: "turn-1".to_string(),
            resume_at: None,
            reason: Some("account_changed".to_string()),
        };
        let ac_banner = format_limit_resume_banner(
            Some(&account_changed),
            Some("turn-1"),
            Some("2026-12-27T12:00:00Z"),
            false,
            false,
            now,
            NaraDisplayLang::Ko,
        )
        .expect("account_changed banner");
        assert!(!ac_banner.scheduled);
        assert!(!ac_banner.message.contains("다시 쓸 수 있어요"));
        assert!(ac_banner.message.contains("계정이나 로그인, 모델이 바뀌어"));
        assert_eq!(ac_banner.badge, "자동 이어 하기 예약 안 됨");

        let mut error_resets = HashMap::new();
        error_resets.insert("err-1".to_string(), "2026-12-27T12:00:00Z".to_string());
        assert!(
            format_error_row_reset_note(
                "err-1",
                &ThreadRoleKind::Error,
                &error_resets,
                Some(&scheduled),
                false,
                now,
                NaraDisplayLang::Ko,
            )
            .is_some()
        );
        assert_eq!(
            format_error_row_reset_note(
                "err-1",
                &ThreadRoleKind::Error,
                &error_resets,
                Some(&account_changed),
                false,
                now,
                NaraDisplayLang::Ko,
            ),
            None
        );
        assert_eq!(
            format_error_row_reset_note(
                "err-1",
                &ThreadRoleKind::Error,
                &error_resets,
                Some(&scheduled),
                true,
                now,
                NaraDisplayLang::Ko,
            ),
            None
        );

        let setting_off = LimitResume {
            state: LimitResumeState::NotScheduled,
            failed_turn_id: "turn-1".to_string(),
            resume_at: None,
            reason: Some("setting_off".to_string()),
        };
        let so_banner = format_limit_resume_banner(
            Some(&setting_off),
            Some("turn-1"),
            Some("2026-12-27T12:00:00Z"),
            false,
            false,
            now,
            NaraDisplayLang::Ko,
        )
        .expect("setting_off banner");
        assert!(!so_banner.scheduled);
        assert!(so_banner.message.contains("다시 쓸 수 있어요"));
        assert!(so_banner.message.contains("자동 이어 하기가 꺼져 있어요"));

        let unknown = LimitResume {
            state: LimitResumeState::Unknown,
            failed_turn_id: "turn-1".to_string(),
            resume_at: Some("2026-12-27T12:00:00Z".to_string()),
            reason: None,
        };
        let unk_banner = format_limit_resume_banner(
            Some(&unknown),
            Some("turn-1"),
            None,
            false,
            false,
            now,
            NaraDisplayLang::Ko,
        )
        .expect("unknown state fails closed");
        assert!(!unk_banner.scheduled);
        assert!(unk_banner.message.contains("저절로 이어 하지 않아요"));
    }

    #[test]
    fn activity_pill_mode_renders_standalone_agents_and_handles_all_combinations() {
        assert_eq!(
            resolve_activity_pill_mode(false, 0, 0),
            ActivityPillMode::Hidden
        );
        assert_eq!(
            resolve_activity_pill_mode(false, 0, 3),
            ActivityPillMode::Hidden
        );
        assert_eq!(
            resolve_activity_pill_mode(true, 0, 0),
            ActivityPillMode::DevicesOnly
        );
        assert_eq!(
            resolve_activity_pill_mode(true, 0, 2),
            ActivityPillMode::DevicesOnly
        );
        assert_eq!(
            resolve_activity_pill_mode(false, 2, 4),
            ActivityPillMode::AgentsOnly
        );
        assert_eq!(
            resolve_activity_pill_mode(true, 2, 4),
            ActivityPillMode::DevicesAndAgents
        );

        assert_eq!(
            resolve_floating_dock_mode(
                resolve_activity_pill_mode(false, 2, 4) != ActivityPillMode::Hidden,
                false,
                false,
            ),
            FloatingDockMode::ActivityOnly
        );
        assert_eq!(
            resolve_floating_dock_mode(
                resolve_activity_pill_mode(false, 2, 4) != ActivityPillMode::Hidden,
                true,
                false,
            ),
            FloatingDockMode::ActivityAndScroll
        );
    }

    #[test]
    fn session_rail_groups_by_turn_id_never_thread_id() {
        use crate::turn_bookmarks::{BookmarkScope, BookmarkTarget, TurnBookmarkHandle};
        use crate::ui_components::turn_jump_rail::{TurnRailItemMeta, TurnRailRole};

        let bookmarks = TurnBookmarkHandle::in_memory();
        bookmarks.set_active_profile_id(Some("p-test".to_string()));
        let _ = bookmarks.toggle(
            BookmarkScope::Session {
                session_id: "s1".to_string(),
                thread_id: "th-shared".to_string(),
            },
            BookmarkTarget::Turn {
                turn_id: "turn-2".to_string(),
            },
        );

        let item = |id: &str, role_kind: ThreadRoleKind, body: &str| ThreadItemView {
            id: id.to_string(),
            badge: String::new(),
            role_kind,
            body: body.to_string(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        };
        let items = vec![
            item("u1", ThreadRoleKind::User, "첫 질문"),
            item("a1", ThreadRoleKind::Assistant, "첫 답변"),
            item("h1", ThreadRoleKind::HookSummary, "훅"),
            item("u2", ThreadRoleKind::User, "둘째 질문"),
            item("a2", ThreadRoleKind::Assistant, "둘째 답변 작성"),
            item("u3", ThreadRoleKind::User, ""),
        ];
        let mut meta = HashMap::new();
        meta.insert(
            "u1".to_string(),
            TurnRailItemMeta {
                thread_id: Some("th-shared".to_string()),
                turn_id: Some("turn-1".to_string()),
                role: TurnRailRole::User,
                streaming: false,
                attachment_label: None,
                sender: None,
            },
        );
        meta.insert(
            "a1".to_string(),
            TurnRailItemMeta {
                thread_id: Some("th-shared".to_string()),
                turn_id: Some("turn-1".to_string()),
                role: TurnRailRole::Assistant,
                streaming: false,
                attachment_label: None,
                sender: None,
            },
        );
        meta.insert(
            "u2".to_string(),
            TurnRailItemMeta {
                thread_id: Some("th-shared".to_string()),
                turn_id: Some("turn-2".to_string()),
                role: TurnRailRole::User,
                streaming: false,
                attachment_label: None,
                sender: None,
            },
        );
        meta.insert(
            "a2".to_string(),
            TurnRailItemMeta {
                thread_id: Some("th-shared".to_string()),
                turn_id: Some("turn-2".to_string()),
                role: TurnRailRole::Assistant,
                streaming: true,
                attachment_label: None,
                sender: None,
            },
        );
        meta.insert(
            "u3".to_string(),
            TurnRailItemMeta {
                thread_id: Some("th-shared".to_string()),
                turn_id: None,
                role: TurnRailRole::User,
                streaming: false,
                attachment_label: Some("spec.pdf".to_string()),
                sender: None,
            },
        );

        let entries = build_session_rail_entries("s1", &items, &meta, false, &bookmarks);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].title, "첫 질문");
        assert_eq!(entries[0].preview, "첫 답변");
        assert_eq!(entries[0].anchor_item_id, "u1");
        assert!(!entries[0].bookmarked);
        assert_eq!(entries[1].title, "둘째 질문");
        assert_eq!(entries[1].preview, "둘째 답변 작성");
        assert!(entries[1].streaming);
        assert!(entries[1].bookmarked);
        assert_eq!(entries[2].title, "spec.pdf");
        assert_eq!(
            entries[2].target,
            BookmarkTarget::Message {
                message_id: "u3".to_string()
            }
        );

        let vis_u2 = find_visible_index_for_item_id(&items, "u2", false);
        assert_eq!(vis_u2, Some(2));
        assert_eq!(entries[1].visible_index, 2);
    }

    #[test]
    fn r2_pre_connect_draft_preserves_inline_before_first_origin() {
        let mut composer = ComposerBuffer::new();
        assert!(should_clear_inline_on_first_origin(&composer, &[]));

        composer.replace_text_in_range(None, "draft");
        assert!(!should_clear_inline_on_first_origin(&composer, &[]));

        composer.clear();
        let att = ComposerAttachment {
            path: PathBuf::from("/tmp/r2-preconnect.png"),
            name: "r2-preconnect.png".to_string(),
            media_type: "image/png".to_string(),
            size_bytes: 12,
            kind: crate::composer::ComposerAttachmentKind::Image,
        };
        assert!(!should_clear_inline_on_first_origin(&composer, &[att]));

        composer.replace_and_mark_text_in_range(None, "ㅎ", Some(1..1));
        assert!(!should_clear_inline_on_first_origin(&composer, &[]));
    }

    #[test]
    fn r2_near_max_bytes_attachment_insert_prevents_divergence() {
        let att = ComposerAttachment {
            path: PathBuf::from("/tmp/r2-maxbytes-a.png"),
            name: "r2-maxbytes-a.png".to_string(),
            media_type: "image/png".to_string(),
            size_bytes: 10,
            kind: crate::composer::ComposerAttachmentKind::Image,
        };
        let mut composer = ComposerBuffer::with_max_bytes(20);
        let seed = "123456789012345";
        composer.replace_text_in_range(None, seed);
        let mut inline = crate::composer_ux::ComposerInlineState::new();
        inline.apply_edit_range(0, 0, seed, (seed.len(), seed.len()));
        let undo_before = inline.undo_len();

        let (drop_outcome, drop_overflow) = drop_inline_attachments_within_byte_limit(
            &mut inline,
            seed.len(),
            vec![att.clone()],
            false,
            composer.max_bytes(),
        );
        assert!(drop_overflow);
        assert_eq!(drop_outcome.added_count, 0);
        assert_eq!(inline.serialize_text(), composer.text());
        assert_eq!(inline.attachments().len(), 0);
        assert_eq!(inline.undo_len(), undo_before);

        let (pasted, paste_overflow) = append_inline_attachments_within_byte_limit(
            &mut inline,
            vec![att.clone()],
            seed.len(),
            composer.max_bytes(),
        );
        assert!(paste_overflow);
        assert!(pasted.is_empty());
        assert_eq!(inline.serialize_text(), composer.text());
        assert_eq!(inline.attachments().len(), 0);
        assert_eq!(inline.undo_len(), undo_before);

        let mut roomy = ComposerBuffer::with_max_bytes(25);
        roomy.replace_text_in_range(None, seed);
        let (ok_outcome, ok_overflow) = drop_inline_attachments_within_byte_limit(
            &mut inline,
            seed.len(),
            vec![att],
            false,
            roomy.max_bytes(),
        );
        assert!(!ok_overflow);
        assert_eq!(ok_outcome.added_count, 1);
        let synced = inline.serialize_text();
        roomy.clear();
        roomy.replace_text_in_range(None, &synced);
        assert_eq!(inline.serialize_text(), roomy.text());
    }

    #[test]
    fn r2_deferred_temp_cleanup_preserves_file_through_undo_then_deletes_on_clear() {
        let dir =
            std::env::temp_dir().join(format!("agentflow-thread-r2-temp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file_path = dir.join("clipboard-r2-thread.png");
        std::fs::write(&file_path, b"png").expect("temp file");
        let att = ComposerAttachment {
            path: file_path.clone(),
            name: "clipboard-r2-thread.png".to_string(),
            media_type: "image/png".to_string(),
            size_bytes: 3,
            kind: crate::composer::ComposerAttachmentKind::Image,
        };

        let mut inline = crate::composer_ux::ComposerInlineState::new();
        let mut deferred = HashSet::new();
        inline.drop_attachments_at(0, vec![att], false);
        let removed = inline.remove_by_path(&file_path).expect("removed chip");
        release_or_defer_temp_path(
            &mut deferred,
            &removed.removed_path,
            |p| inline.references_attachment_path(p),
            |p| {
                let _ = std::fs::remove_file(p);
            },
        );
        assert!(file_path.exists());
        assert!(inline.undo());
        assert_eq!(inline.attachments().len(), 1);
        assert!(file_path.exists());

        inline.remove_by_path(&file_path).expect("removed again");
        inline.clear();
        prune_deferred_temp_paths(
            &mut deferred,
            |p| inline.references_attachment_path(p),
            |p| {
                let _ = std::fs::remove_file(p);
            },
        );
        assert!(!file_path.exists());
        assert!(deferred.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn r3_undo_registers_removed_temp_attachment_and_deletes_after_redo_eviction() {
        let dir =
            std::env::temp_dir().join(format!("agentflow-thread-r3-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file_path = dir.join("clipboard-r3-undo.png");
        std::fs::write(&file_path, b"png").expect("temp file");
        let att = ComposerAttachment {
            path: file_path.clone(),
            name: "clipboard-r3-undo.png".to_string(),
            media_type: "image/png".to_string(),
            size_bytes: 3,
            kind: crate::composer::ComposerAttachmentKind::Image,
        };

        let mut inline = crate::composer_ux::ComposerInlineState::new();
        let mut deferred = HashSet::new();
        inline.drop_attachments_at(0, vec![att], false);
        assert!(deferred.is_empty());

        let removed =
            step_inline_history_removed_paths(&mut inline, false).expect("undo removes pasted");
        assert_eq!(removed, vec![file_path.clone()]);
        assert!(inline.attachments().is_empty());
        for path in &removed {
            release_or_defer_temp_path(
                &mut deferred,
                path,
                |p| inline.references_attachment_path(p),
                |p| {
                    let _ = std::fs::remove_file(p);
                },
            );
        }
        assert!(deferred.contains(&file_path));
        assert!(file_path.exists());

        inline.apply_edit_range(0, 0, "a", (1, 1));
        assert!(!inline.references_attachment_path(&file_path));
        prune_deferred_temp_paths(
            &mut deferred,
            |p| inline.references_attachment_path(p),
            |p| {
                let _ = std::fs::remove_file(p);
            },
        );
        assert!(!deferred.contains(&file_path));
        assert!(!file_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
