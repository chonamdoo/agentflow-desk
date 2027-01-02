use crate::theme::{component_size, nara_layout};
use crate::ui_components::nara::{
    ConversationFilter, ConversationFilterFlags, FilterCapsuleCounts, NaraDisplayLang, UiCopyKey,
};
use crate::ui_components::render_fill_column_clip;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{Capabilities, CapabilityId, is_capability_available};
use gpui::{
    AnyElement, App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, ScrollStrategy,
    SharedString, Styled, TextRun, UTF16Selection, UnderlineStyle, UniformListScrollHandle, Window,
    actions, canvas, div, point, prelude::*, px, rgb, rgba, size, uniform_list,
};

use crate::bot_avatars::{
    ResolvedBotAvatar, render_composite_group_avatar, render_resolved_bot_avatar,
    resolve_bot_avatar,
};
use crate::composer::{ComposerBuffer, CursorBlink};
use crate::features::qa::state::OverallQaVerdict;
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, badge_for_card_state,
    badge_for_session_status, border, danger_pill_colors, radius, sidebar_scroll, space,
    type_scale,
};

mod project_window;

actions!(desk_tasks, [TaskFilterPaste]);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SidebarSelection {
    None,
    Home,
    Confirm,
    Connections,
    Schedule,
    HealthStudio,
    Project(String),
    Bot(String),
    Room(String),
    Settings,
}

pub const SIDEBAR_TASK_PREVIEW_LIMIT: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTaskSidebarItem {
    pub id: String,
    pub project_id: String,
    pub session_id: Option<String>,
    pub title: String,
    pub status_key: String,
    pub is_card_state: bool,
    pub is_draft: bool,
    pub pinned_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSidebarItem {
    pub id: String,
    pub name: String,
    pub branch: Option<String>,
    pub working_count: usize,
    pub merge_ready_count: usize,
    pub pending_confirm_count: usize,
    pub held: bool,
    pub tasks: Vec<ProjectTaskSidebarItem>,
}

pub fn project_task_status_spec(task: &ProjectTaskSidebarItem) -> StatusBadgeSpec {
    if task.is_draft {
        return StatusBadgeSpec {
            glyph: "●",
            label: "초안",
            tone: StatusTone::Needs,
        };
    }
    if task.is_card_state {
        badge_for_card_state(&task.status_key)
    } else {
        badge_for_session_status(&task.status_key)
    }
}

pub fn project_task_status_tag(
    task: &ProjectTaskSidebarItem,
) -> Option<(&'static str, StatusTone)> {
    if task.is_draft {
        return Some(("초안", StatusTone::Needs));
    }
    if task.is_card_state {
        if task.status_key.trim().eq_ignore_ascii_case("NEEDS_YOU") {
            return Some(("승인", StatusTone::Needs));
        }
    } else if matches!(
        task.status_key.trim().to_ascii_lowercase().as_str(),
        "needs_you" | "waiting" | "approval"
    ) {
        return Some(("승인", StatusTone::Needs));
    }
    None
}

pub fn is_project_task_active(
    task: &ProjectTaskSidebarItem,
    active_session_id: Option<&str>,
    active_draft_project_id: Option<&str>,
) -> bool {
    if task.is_draft {
        return active_draft_project_id == Some(task.project_id.as_str());
    }
    if active_draft_project_id.is_some() {
        return false;
    }
    task.session_id
        .as_deref()
        .is_some_and(|sid| active_session_id == Some(sid))
}

pub fn visible_project_tasks(
    tasks: &[ProjectTaskSidebarItem],
    overflow_expanded: bool,
) -> (&[ProjectTaskSidebarItem], usize) {
    if overflow_expanded || tasks.len() <= SIDEBAR_TASK_PREVIEW_LIMIT {
        (tasks, 0)
    } else {
        (
            &tasks[..SIDEBAR_TASK_PREVIEW_LIMIT],
            tasks.len() - SIDEBAR_TASK_PREVIEW_LIMIT,
        )
    }
}

pub fn toggle_project_collapsed(collapsed: &mut BTreeSet<String>, project_id: &str) -> bool {
    if collapsed.contains(project_id) {
        collapsed.remove(project_id);
        false
    } else {
        collapsed.insert(project_id.to_string());
        true
    }
}

pub fn ensure_project_expanded(collapsed: &mut BTreeSet<String>, project_id: &str) -> bool {
    collapsed.remove(project_id)
}

pub fn toggle_project_overflow(expanded_overflow: &mut BTreeSet<String>, project_id: &str) -> bool {
    if expanded_overflow.contains(project_id) {
        expanded_overflow.remove(project_id);
        false
    } else {
        expanded_overflow.insert(project_id.to_string());
        true
    }
}

pub fn toggle_sidebar_section_collapsed(collapsed: &mut bool) -> bool {
    *collapsed = !*collapsed;
    *collapsed
}

pub fn sidebar_section_collapsed_count_label(collapsed: bool, count: usize) -> Option<String> {
    collapsed.then(|| count.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidebarDensityMetrics {
    pub compact_height: bool,
    pub folded_footer: bool,
    pub section_top_margin_px: f32,
    pub row_vertical_pad_px: f32,
    pub bot_preview_limit: usize,
    pub room_preview_limit: usize,
}

pub fn sidebar_density_for_viewport(viewport_height: f32) -> SidebarDensityMetrics {
    if viewport_height < 640.0 {
        SidebarDensityMetrics {
            compact_height: true,
            folded_footer: false,
            section_top_margin_px: 10.0,
            row_vertical_pad_px: 5.0,
            bot_preview_limit: usize::MAX,
            room_preview_limit: 3,
        }
    } else if viewport_height < 820.0 {
        SidebarDensityMetrics {
            compact_height: false,
            folded_footer: false,
            section_top_margin_px: 14.0,
            row_vertical_pad_px: 6.0,
            bot_preview_limit: usize::MAX,
            room_preview_limit: 4,
        }
    } else {
        SidebarDensityMetrics {
            compact_height: false,
            folded_footer: false,
            section_top_margin_px: 16.0,
            row_vertical_pad_px: 7.0,
            bot_preview_limit: usize::MAX,
            room_preview_limit: usize::MAX,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarBodyLayout {
    SplitScroll,
    SingleScroll,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidebarBodyMeasure {
    pub body_height: f32,
    pub nav_height: f32,
}

pub fn sidebar_body_layout(measure: Option<SidebarBodyMeasure>) -> SidebarBodyLayout {
    let Some(measure) = measure else {
        return SidebarBodyLayout::SplitScroll;
    };
    if measure.body_height < measure.nav_height + sidebar_scroll::LIST_MIN_HEIGHT_PX {
        SidebarBodyLayout::SingleScroll
    } else {
        SidebarBodyLayout::SplitScroll
    }
}

pub fn sidebar_scrollbar_thumb(
    track: Bounds<Pixels>,
    viewport_height: Pixels,
    max_offset: Pixels,
    offset_y: Pixels,
) -> Option<Bounds<Pixels>> {
    if max_offset <= Pixels::ZERO
        || viewport_height <= Pixels::ZERO
        || track.size.height <= Pixels::ZERO
    {
        return None;
    }
    let proportional = track.size.height * (viewport_height / (viewport_height + max_offset));
    let thumb_height = proportional
        .max(px(sidebar_scroll::SCROLLBAR_THUMB_MIN_PX))
        .min(track.size.height);
    let progress = (-offset_y / max_offset).clamp(0.0, 1.0);
    let top = track.top() + (track.size.height - thumb_height) * progress;
    Some(Bounds::new(
        point(track.left(), top),
        size(track.size.width, thumb_height),
    ))
}

pub fn sidebar_reveal_delta(viewport: Bounds<Pixels>, row: Bounds<Pixels>) -> Pixels {
    if row.top() < viewport.top() {
        return viewport.top() - row.top();
    }
    if row.bottom() > viewport.bottom() {
        return (viewport.bottom() - row.bottom()).max(viewport.top() - row.top());
    }
    Pixels::ZERO
}

struct ShownSession {
    id: String,
    scrolled: bool,
}

type SidebarRevealKey = (SidebarSelection, Option<String>, Option<String>);

struct SidebarReveal {
    needed: bool,
    fallback_needed: bool,
    scroll: ScrollHandle,
    painted_offset_y: Rc<Cell<Option<Pixels>>>,
    emitted: Cell<bool>,
    fallback_emitted: Cell<bool>,
}

impl SidebarReveal {
    fn wrap_if(&self, active: bool, row: impl IntoElement) -> AnyElement {
        if !(self.needed && active) {
            return row.into_any_element();
        }
        self.emitted.set(true);
        self.reveal_wrapper(row)
    }

    fn wrap_fallback_if(&self, active: bool, row: impl IntoElement) -> AnyElement {
        if !(self.needed && self.fallback_needed && active) {
            return row.into_any_element();
        }
        self.fallback_emitted.set(true);
        self.reveal_wrapper(row)
    }

    fn reveal_wrapper(&self, row: impl IntoElement) -> AnyElement {
        self.reveal_wrapper_styled(row, div().w_full().flex_shrink_0())
    }

    fn wrap_if_flex(&self, active: bool, row: impl IntoElement) -> AnyElement {
        if !(self.needed && active) {
            return div().flex_1().min_w_0().child(row).into_any_element();
        }
        self.emitted.set(true);
        self.reveal_wrapper_styled(row, div().flex_1().min_w_0())
    }

    fn reveal_wrapper_styled(&self, row: impl IntoElement, wrapper: gpui::Div) -> AnyElement {
        let scroll = self.scroll.clone();
        let painted_offset_y = Rc::clone(&self.painted_offset_y);
        wrapper
            .on_children_prepainted(move |children, window, _| {
                let Some(row_bounds) = children.first().copied() else {
                    return;
                };
                let delta = sidebar_reveal_delta(scroll.bounds(), row_bounds);
                if delta == Pixels::ZERO {
                    return;
                }
                let offset = scroll.offset();
                painted_offset_y.set(Some(offset.y));
                scroll.set_offset(point(offset.x, offset.y + delta));
                window.request_animation_frame();
            })
            .child(row)
            .into_any_element()
    }
}

const SIDEBAR_NAV_PROBE_KEYS: [&str; 3] = [
    "sidebar-nav-new",
    "sidebar-nav-search",
    "sidebar-nav-confirm",
];

const SIDEBAR_FOOTER_PROBE_KEYS: [&str; 3] = [
    "sidebar-footer-tools",
    "sidebar-footer-usage",
    "sidebar-footer-settings",
];

pub fn visible_sidebar_section_items<T>(
    items: &[T],
    preview_limit: usize,
    overflow_expanded: bool,
) -> (&[T], usize) {
    if overflow_expanded || items.len() <= preview_limit {
        (items, 0)
    } else {
        (&items[..preview_limit], items.len() - preview_limit)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarTaskDeleteAction {
    DiscardDraft {
        project_id: String,
    },
    DeleteTask {
        project_id: String,
        session_id: String,
    },
    None,
}

pub fn resolve_task_delete_action(task: &ProjectTaskSidebarItem) -> SidebarTaskDeleteAction {
    if task.is_draft {
        SidebarTaskDeleteAction::DiscardDraft {
            project_id: task.project_id.clone(),
        }
    } else if let Some(session_id) = &task.session_id {
        SidebarTaskDeleteAction::DeleteTask {
            project_id: task.project_id.clone(),
            session_id: session_id.clone(),
        }
    } else {
        SidebarTaskDeleteAction::None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotSidebarItem {
    pub bot_id: String,
    pub title: String,
    pub working: bool,
    pub needs_confirm: bool,
    pub paused: bool,
    pub estopped: bool,
    pub is_primary: bool,
    pub permission_hint: Option<String>,
    pub avatar_seed: Option<String>,
    pub approval_mode: Option<String>,
    pub autonomy_level: u8,
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotMenuAction {
    OpenSettings(String),
    SetApprovalMode {
        bot_id: String,
        approval_mode: String,
        autonomy_level: u8,
    },
    RequestPause(String),
    Resume(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLiveBadge {
    pub label: String,
    pub tone: StatusTone,
}

pub(crate) fn sidebar_row_motion_enabled(connected: bool) -> bool {
    connected
}

pub(crate) fn sidebar_row_status_presentation(
    connected: bool,
    tone: StatusTone,
    label: &str,
) -> (bool, StatusTone, String) {
    if !connected && tone == StatusTone::Running {
        return (
            false,
            StatusTone::Idle,
            label.strip_prefix("● ").unwrap_or(label).trim().to_string(),
        );
    }
    (
        sidebar_row_motion_enabled(connected) && tone == StatusTone::Running,
        tone,
        label.to_string(),
    )
}

fn calm_badge_when_disconnected(mut badge: ProjectLiveBadge, connected: bool) -> ProjectLiveBadge {
    let (_, next_tone, next_label) =
        sidebar_row_status_presentation(connected, badge.tone, &badge.label);
    badge.tone = next_tone;
    badge.label = next_label;
    badge
}

pub fn project_live_status_badge(project: &ProjectSidebarItem) -> Option<ProjectLiveBadge> {
    if project.held {
        return Some(ProjectLiveBadge {
            label: "잠김".to_string(),
            tone: StatusTone::Failed,
        });
    }
    if project.working_count > 0 {
        return Some(ProjectLiveBadge {
            label: format!("● {}", project.working_count),
            tone: StatusTone::Running,
        });
    }
    if project.pending_confirm_count > 0 {
        return Some(ProjectLiveBadge {
            label: format!("⚠ 확인 {}", project.pending_confirm_count),
            tone: StatusTone::Needs,
        });
    }
    if project.merge_ready_count > 0 {
        return Some(ProjectLiveBadge {
            label: "✓ 머지 준비".to_string(),
            tone: StatusTone::Done,
        });
    }
    None
}

pub fn bot_live_status_badge(bot: &BotSidebarItem) -> Option<ProjectLiveBadge> {
    let suffix = bot
        .permission_hint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let with_perm = |base: &str| match suffix {
        Some(p) => format!("{base} · {p}"),
        None => base.to_string(),
    };
    if bot.estopped {
        return Some(ProjectLiveBadge {
            label: with_perm("전체 정지"),
            tone: StatusTone::Failed,
        });
    }
    if bot.working {
        return Some(ProjectLiveBadge {
            label: with_perm("● 작업 중"),
            tone: StatusTone::Running,
        });
    }
    if bot.needs_confirm {
        return Some(ProjectLiveBadge {
            label: with_perm("⚠ 확인"),
            tone: StatusTone::Needs,
        });
    }
    if bot.paused {
        return Some(ProjectLiveBadge {
            label: with_perm("멈춤"),
            tone: StatusTone::Failed,
        });
    }
    suffix.map(|p| ProjectLiveBadge {
        label: p.to_string(),
        tone: StatusTone::Done,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRunItem {
    pub run_id: String,
    pub card_state: String,
    pub desired: String,
    pub worktree: String,
    pub qa_verdict: Option<OverallQaVerdict>,
    pub review: Option<desk_protocol::AfBoardRunReview>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSessionItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub project_id: Option<String>,
    pub updated_at: String,
    pub pinned_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SidebarContextMenu {
    Session {
        session_id: String,
        pinned: bool,
        position: Point<Pixels>,
    },
    Bot {
        bot_id: String,
        position: Point<Pixels>,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct SessionPinEligibilityInput<'a> {
    pub archived_at: Option<&'a str>,
    pub status: &'a str,
    pub project_id: Option<&'a str>,
    pub role: Option<&'a str>,
    pub purpose: Option<&'a str>,
    pub is_side_chat: bool,
    pub is_pending_archive: bool,
    pub project_archived: bool,
}

pub fn is_session_pin_eligible(input: SessionPinEligibilityInput<'_>) -> bool {
    if input.archived_at.is_some_and(|v| !v.trim().is_empty())
        || input.status.trim().eq_ignore_ascii_case("archived")
        || input.is_pending_archive
        || input.is_side_chat
    {
        return false;
    }
    if input.project_id.is_some_and(|pid| !pid.trim().is_empty()) && input.project_archived {
        return false;
    }
    if input
        .role
        .is_some_and(|r| r.trim().eq_ignore_ascii_case("orchestrator"))
    {
        return false;
    }
    if input
        .purpose
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("work_task"))
    {
        return false;
    }
    true
}

pub fn is_session_pinned(pinned_at: Option<&str>) -> bool {
    pinned_at.is_some_and(|v| !v.trim().is_empty())
}

pub fn compare_pinned_at_desc_id_asc(
    a_pinned_at: Option<&str>,
    a_id: &str,
    b_pinned_at: Option<&str>,
    b_id: &str,
) -> std::cmp::Ordering {
    let a_raw = a_pinned_at.map(str::trim).filter(|s| !s.is_empty());
    let b_raw = b_pinned_at.map(str::trim).filter(|s| !s.is_empty());
    match (a_raw, b_raw) {
        (Some(a_ts), Some(b_ts)) => {
            let a_dt = chrono::DateTime::parse_from_rfc3339(a_ts)
                .ok()
                .map(|dt| dt.to_utc());
            let b_dt = chrono::DateTime::parse_from_rfc3339(b_ts)
                .ok()
                .map(|dt| dt.to_utc());
            match (a_dt, b_dt) {
                (Some(la), Some(rb)) => rb.cmp(&la).then_with(|| a_id.cmp(b_id)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => b_ts.cmp(a_ts).then_with(|| a_id.cmp(b_id)),
            }
        }
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

#[cfg(test)]
pub fn collect_pinned_sidebar_sessions<'a>(
    sessions: &'a [TaskSessionItem],
    side_chat_session_ids: &BTreeSet<String>,
) -> Vec<&'a TaskSessionItem> {
    collect_pinned_sidebar_sessions_with_eligibility(sessions, |s| {
        is_session_pin_eligible(SessionPinEligibilityInput {
            archived_at: None,
            status: &s.status,
            project_id: s.project_id.as_deref(),
            role: None,
            purpose: None,
            is_side_chat: side_chat_session_ids.contains(&s.id),
            is_pending_archive: false,
            project_archived: false,
        })
    })
}

fn collect_pinned_sidebar_sessions_with_eligibility<'a>(
    sessions: &'a [TaskSessionItem],
    is_eligible: impl Fn(&TaskSessionItem) -> bool,
) -> Vec<&'a TaskSessionItem> {
    let mut seen = BTreeSet::new();
    let mut pinned: Vec<&TaskSessionItem> = sessions
        .iter()
        .filter(|s| {
            is_session_pinned(s.pinned_at.as_deref())
                && is_eligible(s)
                && seen.insert(s.id.as_str())
        })
        .collect();
    pinned.sort_by(|a, b| {
        compare_pinned_at_desc_id_asc(a.pinned_at.as_deref(), &a.id, b.pinned_at.as_deref(), &b.id)
    });
    pinned
}

pub const PINNED_COLLAPSE_THRESHOLD: usize = 5;

pub fn pinned_section_collapsible(count: usize) -> bool {
    count >= PINNED_COLLAPSE_THRESHOLD
}

pub fn session_filter_flags_for(
    session: &TaskSessionItem,
    unread_session_ids: &BTreeSet<String>,
    active_session_id: Option<&str>,
) -> ConversationFilterFlags {
    let status = session.status.trim().to_ascii_lowercase();
    ConversationFilterFlags {
        running: matches!(
            status.as_str(),
            "active" | "working" | "running" | "busy" | "queued" | "starting"
        ),
        waiting: matches!(status.as_str(), "waiting" | "needs_you" | "approval"),
        unread: unread_session_ids.contains(&session.id) && active_session_id != Some(&session.id),
    }
}

pub fn sync_session_unread_state(
    sessions: &[TaskSessionItem],
    active_session_id: Option<&str>,
    last_seen_updated_at: &mut BTreeMap<String, String>,
    unread_session_ids: &mut BTreeSet<String>,
) {
    let mut live_ids = BTreeSet::new();
    for session in sessions {
        live_ids.insert(session.id.as_str());
        if active_session_id == Some(session.id.as_str()) {
            unread_session_ids.remove(&session.id);
        } else if let Some(prev) = last_seen_updated_at.get(&session.id)
            && !session.updated_at.is_empty()
            && session.updated_at > *prev
        {
            unread_session_ids.insert(session.id.clone());
        }
        if !session.updated_at.is_empty() {
            last_seen_updated_at.insert(session.id.clone(), session.updated_at.clone());
        } else {
            last_seen_updated_at.entry(session.id.clone()).or_default();
        }
    }
    last_seen_updated_at.retain(|id, _| live_ids.contains(id.as_str()));
    unread_session_ids.retain(|id| live_ids.contains(id.as_str()));
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskEntry {
    Run(TaskRunItem),
    Session(TaskSessionItem),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomSidebarItem {
    pub room_id: String,
    pub name: String,
    pub mode: String,
    pub state: String,
    pub hop_count: u32,
    pub max_hops: u32,
    pub member_count: usize,
    pub standup_next_index: u32,
    pub member_avatars: Vec<(String, Option<String>)>,
}

#[cfg(test)]
pub fn should_show_sidebar_rooms(_rooms: &[RoomSidebarItem]) -> bool {
    true
}

pub fn should_show_create_group_room_button(_bots: &[BotSidebarItem]) -> bool {
    true
}

pub fn room_live_status_badge(room: &RoomSidebarItem) -> ProjectLiveBadge {
    let state_upper = room.state.trim().to_ascii_uppercase();
    if state_upper == "HALTED_LOOP" {
        return ProjectLiveBadge {
            label: "반복 중단".to_string(),
            tone: StatusTone::Failed,
        };
    }
    if state_upper == "HALTED_BUDGET" {
        return ProjectLiveBadge {
            label: "한도 도달로 중단".to_string(),
            tone: StatusTone::Failed,
        };
    }
    if state_upper == "ESTOPPED" {
        return ProjectLiveBadge {
            label: "전체 정지".to_string(),
            tone: StatusTone::Failed,
        };
    }
    if state_upper == "PAUSED" {
        return ProjectLiveBadge {
            label: "일시정지".to_string(),
            tone: StatusTone::Failed,
        };
    }
    if matches!(state_upper.as_str(), "HALTED" | "STOPPED") {
        return ProjectLiveBadge {
            label: "중단됨".to_string(),
            tone: StatusTone::Failed,
        };
    }
    if state_upper == "ARCHIVED" {
        return ProjectLiveBadge {
            label: "보관됨".to_string(),
            tone: StatusTone::Idle,
        };
    }
    if state_upper == "AWAITING_OWNER" {
        return ProjectLiveBadge {
            label: "확인 대기".to_string(),
            tone: StatusTone::Needs,
        };
    }
    if state_upper == "COMPLETED" {
        return ProjectLiveBadge {
            label: "✓ 완료".to_string(),
            tone: StatusTone::Done,
        };
    }
    if room.mode.trim().eq_ignore_ascii_case("standup") {
        let done = (room.standup_next_index as usize).min(room.member_count);
        return ProjectLiveBadge {
            label: format!("{done}/{}", room.member_count),
            tone: StatusTone::Done,
        };
    }
    let cap = if room.max_hops == 0 { 6 } else { room.max_hops };
    ProjectLiveBadge {
        label: format!("{}/{cap}", room.hop_count),
        tone: StatusTone::Done,
    }
}

pub type SessionSelectHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type NewSessionHandler = Arc<dyn Fn() + Send + Sync>;
pub type ProjectSelectHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type ProjectTaskSelectHandler = Arc<dyn Fn(String, Option<String>) + Send + Sync>;
pub type ProjectTaskDeleteHandler = Arc<dyn Fn(String, String) + Send + Sync>;
pub type BotSelectHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type RoomSelectHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type NavClickHandler = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct SidebarCallbacks {
    pub on_select_session: SessionSelectHandler,
    pub on_new_session: NewSessionHandler,
    pub on_select_project: ProjectSelectHandler,
    pub on_select_project_task: ProjectTaskSelectHandler,
    pub on_new_task_for_project: ProjectSelectHandler,
    pub on_delete_project: ProjectSelectHandler,
    pub on_delete_project_task: ProjectTaskDeleteHandler,
    pub on_discard_draft: ProjectSelectHandler,
    pub on_add_project: NavClickHandler,
    pub on_select_bot: BotSelectHandler,
    pub on_delete_bot: BotSelectHandler,
    pub on_select_room: RoomSelectHandler,
    pub on_create_room: NavClickHandler,
    pub on_add_bot: NavClickHandler,
    pub on_select_home: NavClickHandler,
    pub on_select_confirm: NavClickHandler,
    pub on_select_connections: NavClickHandler,
    pub on_open_workflows: NavClickHandler,
    pub on_select_schedule: NavClickHandler,
    pub on_select_settings: NavClickHandler,
    pub on_open_web: NavClickHandler,
    pub on_toggle_theme: NavClickHandler,
    pub on_open_task_qa: Arc<dyn Fn(String) + Send + Sync>,
}

pub struct TaskListPane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub active_selection: SidebarSelection,
    pub confirm_count: usize,
    pub projects: Vec<ProjectSidebarItem>,
    pub collapsed_projects: BTreeSet<String>,
    pub expanded_overflow_projects: BTreeSet<String>,
    pub bots: Vec<BotSidebarItem>,
    pub rooms: Vec<RoomSidebarItem>,
    pub bots_section_collapsed: bool,
    pub rooms_section_collapsed: bool,
    pub pinned_section_collapsed: bool,
    pub general_sessions_section_collapsed: bool,
    pub projects_section_collapsed: bool,
    pub bots_overflow_expanded: bool,
    pub rooms_overflow_expanded: bool,
    pub runs: Vec<TaskRunItem>,
    pub sessions: Vec<TaskSessionItem>,
    pub side_chat_session_ids: BTreeSet<String>,
    pub archived_project_ids: BTreeSet<String>,
    pub pending_archiving_session_ids: BTreeSet<String>,
    pub session_pin_roles: BTreeMap<String, String>,
    pub session_pin_purposes: BTreeMap<String, String>,
    known_pinned_session_ids: BTreeSet<String>,
    sidebar_context_menu: Option<SidebarContextMenu>,
    pub external_context_menu: bool,
    pub(crate) return_focus_held: bool,
    row_focus_kept: bool,
    sidebar_context_menu_focus: FocusHandle,
    sidebar_context_menu_return_focus: Option<FocusHandle>,
    sidebar_context_menu_scroll: ScrollHandle,
    bot_menu_index: Option<usize>,
    bot_cell_bounds: Rc<std::cell::RefCell<BTreeMap<String, Bounds<Pixels>>>>,
    on_toggle_session_pin: Option<Arc<dyn Fn(String, bool) + Send + Sync>>,
    on_bot_menu_action: Option<Arc<dyn Fn(BotMenuAction, &mut App) + Send + Sync>>,
    pub can_mutate_bots: bool,
    pub can_resume_bots: bool,
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) bot_menu_bounds_probe:
        Option<Arc<std::sync::Mutex<Option<(Bounds<Pixels>, Bounds<Pixels>)>>>>,
    pub conversation_filter: ConversationFilter,
    pub unread_session_ids: BTreeSet<String>,
    pub session_last_seen_updated_at: BTreeMap<String, String>,
    pub display_lang: NaraDisplayLang,
    pub selected_index: usize,
    pub active_session_id: Option<String>,
    pub active_draft_project_id: Option<String>,
    pub seq: u64,
    pub ws_state: String,
    pub resync_count: u64,
    pub error_message: Option<String>,
    pub filter_composer: ComposerBuffer,
    pub filter_focused: bool,
    cursor_blink: CursorBlink,
    filter_bounds: Option<Bounds<Pixels>>,
    filter_caret_x: Option<Pixels>,
    scroll_handle: UniformListScrollHandle,
    pub sidebar_scroll: ScrollHandle,
    pub(crate) project_window: project_window::ProjectWindow,
    sidebar_nav_height: Rc<Cell<Option<f32>>>,
    sidebar_body_measure: Rc<Cell<Option<SidebarBodyMeasure>>>,
    sidebar_painted_offset_y: Rc<Cell<Option<Pixels>>>,
    sidebar_revealed_for: Option<SidebarRevealKey>,
    sidebar_fallback_revealed_for: Option<SidebarRevealKey>,
    sidebar_rendered_layout: Option<SidebarBodyLayout>,
    shown_session: Option<ShownSession>,
    callbacks: SidebarCallbacks,
    on_select_health_studio: Option<NavClickHandler>,
    on_open_search: Option<NavClickHandler>,
    on_start_fresh_home: Option<Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>>,
    on_toggle_sidebar: Option<Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>>,
    on_open_projects: Option<NavClickHandler>,
    search_nav_active: bool,
    on_toggle_stop: Option<NavClickHandler>,
    pub all_stopped: bool,
    on_open_update_notice: Option<NavClickHandler>,
    pub update_notice_version: Option<String>,
    pub capabilities: Option<Capabilities>,
    pub connected: bool,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
}

impl TaskListPane {
    pub fn new(cx: &mut Context<Self>, callbacks: SidebarCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            active_selection: SidebarSelection::Home,
            confirm_count: 0,
            projects: Vec::new(),
            collapsed_projects: BTreeSet::new(),
            expanded_overflow_projects: BTreeSet::new(),
            bots: Vec::new(),
            rooms: Vec::new(),
            bots_section_collapsed: false,
            rooms_section_collapsed: false,
            pinned_section_collapsed: false,
            general_sessions_section_collapsed: false,
            projects_section_collapsed: false,
            bots_overflow_expanded: false,
            rooms_overflow_expanded: false,
            runs: Vec::new(),
            sessions: Vec::new(),
            side_chat_session_ids: BTreeSet::new(),
            archived_project_ids: BTreeSet::new(),
            pending_archiving_session_ids: BTreeSet::new(),
            session_pin_roles: BTreeMap::new(),
            session_pin_purposes: BTreeMap::new(),
            known_pinned_session_ids: BTreeSet::new(),
            sidebar_context_menu: None,
            external_context_menu: false,
            return_focus_held: false,
            row_focus_kept: false,
            sidebar_context_menu_focus: cx.focus_handle(),
            sidebar_context_menu_return_focus: None,
            sidebar_context_menu_scroll: ScrollHandle::new(),
            bot_menu_index: None,
            bot_cell_bounds: Rc::new(std::cell::RefCell::new(BTreeMap::new())),
            on_toggle_session_pin: None,
            on_bot_menu_action: None,
            can_mutate_bots: true,
            can_resume_bots: true,
            #[cfg(any(test, feature = "test-support"))]
            bot_menu_bounds_probe: None,
            conversation_filter: ConversationFilter::All,
            unread_session_ids: BTreeSet::new(),
            session_last_seen_updated_at: BTreeMap::new(),
            display_lang: NaraDisplayLang::Ko,
            selected_index: 0,
            active_session_id: None,
            active_draft_project_id: None,
            seq: 0,
            ws_state: "disconnected".to_string(),
            resync_count: 0,
            error_message: None,
            connected: true,
            filter_composer: ComposerBuffer::new(),
            filter_focused: false,
            cursor_blink: CursorBlink::default(),
            filter_bounds: None,
            filter_caret_x: None,
            scroll_handle: UniformListScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            project_window: Default::default(),
            sidebar_nav_height: Rc::new(Cell::new(None)),
            sidebar_body_measure: Rc::new(Cell::new(None)),
            sidebar_painted_offset_y: Rc::new(Cell::new(None)),
            sidebar_revealed_for: None,
            sidebar_fallback_revealed_for: None,
            sidebar_rendered_layout: None,
            shown_session: None,
            callbacks,
            on_select_health_studio: None,
            on_open_search: None,
            on_start_fresh_home: None,
            on_toggle_sidebar: None,
            on_open_projects: None,
            search_nav_active: false,
            on_toggle_stop: None,
            all_stopped: false,
            on_open_update_notice: None,
            update_notice_version: None,
            capabilities: None,
            layout_probe: None,
        }
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if self.capabilities != capabilities {
            self.capabilities = capabilities;
            cx.notify();
        }
    }

    pub fn set_on_select_health_studio(&mut self, handler: NavClickHandler) {
        self.on_select_health_studio = Some(handler);
    }

    pub fn set_on_toggle_stop(&mut self, handler: NavClickHandler) {
        self.on_toggle_stop = Some(handler);
    }

    pub fn set_on_open_search(&mut self, handler: NavClickHandler) {
        self.on_open_search = Some(handler);
    }

    pub fn set_on_start_fresh_home(
        &mut self,
        handler: Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>,
    ) {
        self.on_start_fresh_home = Some(handler);
    }

    pub fn set_on_toggle_sidebar(
        &mut self,
        handler: Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>,
    ) {
        self.on_toggle_sidebar = Some(handler);
    }

    pub fn set_on_open_projects(&mut self, handler: NavClickHandler) {
        self.on_open_projects = Some(handler);
    }

    pub fn set_search_nav_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.search_nav_active != active {
            self.search_nav_active = active;
            cx.notify();
        }
    }

    pub fn set_on_toggle_session_pin(&mut self, handler: Arc<dyn Fn(String, bool) + Send + Sync>) {
        self.on_toggle_session_pin = Some(handler);
    }

    pub fn set_on_bot_menu_action(
        &mut self,
        handler: Arc<dyn Fn(BotMenuAction, &mut App) + Send + Sync>,
    ) {
        self.on_bot_menu_action = Some(handler);
    }

    pub fn set_can_mutate_bots(&mut self, can_mutate: bool, cx: &mut Context<Self>) {
        if self.can_mutate_bots != can_mutate {
            self.can_mutate_bots = can_mutate;
            cx.notify();
        }
    }

    pub fn set_can_resume_bots(&mut self, can_resume: bool, cx: &mut Context<Self>) {
        if self.can_resume_bots != can_resume {
            self.can_resume_bots = can_resume;
            cx.notify();
        }
    }

    fn build_bot_menu_items(
        &self,
        bot: &BotSidebarItem,
        cx: &Context<Self>,
    ) -> Vec<crate::ui_components::choice_menu::MenuItem> {
        use crate::bots_pane::BotApprovalMode;
        use crate::ui_components::choice_menu::MenuItem;
        let lang = self.display_lang;
        let can_mutate = self.connected && self.can_mutate_bots && !bot.archived;
        let can_resume = can_mutate && self.can_resume_bots && !bot.estopped && !self.all_stopped;
        let current_mode =
            BotApprovalMode::from_bot(bot.approval_mode.as_deref(), bot.autonomy_level);
        let pane_open = cx.weak_entity();
        let bid_open = bot.bot_id.clone();
        let bid_copy = bot.bot_id.clone();
        let mut items = vec![
            MenuItem::Action {
                id: "sidebar-bot-menu-open",
                label: lang.text("대화 열기", "Open chat").to_string(),
                checked: false,
                disabled: false,
                destructive: false,
                action: Rc::new(move |_, cx| {
                    let _ = pane_open.update(cx, |this, cx| {
                        this.sidebar_context_menu = None;
                        this.bot_menu_index = None;
                        (this.callbacks.on_select_bot)(bid_open.clone());
                        cx.notify();
                    });
                }),
            },
            MenuItem::Action {
                id: "sidebar-bot-menu-copy-id",
                label: lang.text("봇 ID 복사", "Copy bot ID").to_string(),
                checked: false,
                disabled: false,
                destructive: false,
                action: Rc::new(move |_, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(bid_copy.clone()));
                }),
            },
            MenuItem::Separator,
            MenuItem::Header(lang.text("확인 기준", "Approval mode")),
        ];
        for mode in BotApprovalMode::ALL {
            let item_id = match mode {
                BotApprovalMode::AskEveryTime => "sidebar-bot-menu-approval-ask",
                BotApprovalMode::DraftOnly => "sidebar-bot-menu-approval-draft",
                BotApprovalMode::AllowListed => "sidebar-bot-menu-approval-allow",
                BotApprovalMode::AskDangerousOnly => "sidebar-bot-menu-approval-dangerous",
            };
            let bid = bot.bot_id.clone();
            let pane_mode = cx.weak_entity();
            items.push(MenuItem::Action {
                id: item_id,
                label: mode.label().to_string(),
                checked: current_mode == mode,
                disabled: !can_mutate,
                destructive: false,
                action: Rc::new(move |_, cx| {
                    let _ = pane_mode.update(cx, |this, cx| {
                        if let Some(handler) = this.on_bot_menu_action.clone() {
                            handler(
                                BotMenuAction::SetApprovalMode {
                                    bot_id: bid.clone(),
                                    approval_mode: mode.wire_value().to_string(),
                                    autonomy_level: mode.autonomy_level(),
                                },
                                cx,
                            );
                        }
                        cx.notify();
                    });
                }),
            });
        }
        items.push(MenuItem::Separator);
        let bid_settings = bot.bot_id.clone();
        let pane_settings = cx.weak_entity();
        items.push(MenuItem::Action {
            id: "sidebar-bot-menu-settings",
            label: lang.text("봇 설정", "Bot settings").to_string(),
            checked: false,
            disabled: false,
            destructive: false,
            action: Rc::new(move |_, cx| {
                let _ = pane_settings.update(cx, |this, cx| {
                    if let Some(handler) = this.on_bot_menu_action.clone() {
                        handler(BotMenuAction::OpenSettings(bid_settings.clone()), cx);
                    } else {
                        (this.callbacks.on_select_bot)(bid_settings.clone());
                    }
                    cx.notify();
                });
            }),
        });
        let bid_toggle = bot.bot_id.clone();
        let stopped = bot.paused || bot.estopped || bot.archived;
        let pane_toggle = cx.weak_entity();
        items.push(MenuItem::Action {
            id: "sidebar-bot-menu-toggle-state",
            label: if stopped {
                lang.text("봇 재개", "Resume bot").to_string()
            } else {
                lang.text("봇 일시 정지", "Pause bot").to_string()
            },
            checked: false,
            disabled: if stopped { !can_resume } else { !can_mutate },
            destructive: false,
            action: Rc::new(move |_, cx| {
                let _ = pane_toggle.update(cx, |this, cx| {
                    if let Some(handler) = this.on_bot_menu_action.clone() {
                        if stopped {
                            handler(BotMenuAction::Resume(bid_toggle.clone()), cx);
                        } else {
                            handler(BotMenuAction::RequestPause(bid_toggle.clone()), cx);
                        }
                    }
                    cx.notify();
                });
            }),
        });
        items.push(MenuItem::Separator);
        let bid_del = bot.bot_id.clone();
        let pane_del = cx.weak_entity();
        items.push(MenuItem::Action {
            id: "sidebar-bot-menu-delete",
            label: lang.text("봇 삭제", "Delete bot").to_string(),
            checked: false,
            disabled: !can_mutate,
            destructive: true,
            action: Rc::new(move |_, cx| {
                let _ = pane_del.update(cx, |this, cx| {
                    this.handle_bot_delete_click(&bid_del, cx);
                });
            }),
        });
        items
    }

    fn toggle_pinned_section_collapse(&mut self, cx: &mut Context<Self>) {
        self.pinned_section_collapsed = !self.pinned_section_collapsed;
        cx.notify();
    }

    fn request_toggle_pin(&mut self, session_id: String, pinned: bool, cx: &mut Context<Self>) {
        self.sidebar_context_menu = None;
        if let Some(handler) = self.on_toggle_session_pin.clone() {
            handler(session_id, pinned);
        }
        cx.notify();
    }

    fn open_session_context_menu(
        &mut self,
        session_id: String,
        pinned: bool,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_context_menu.is_none() {
            self.sidebar_context_menu_return_focus = window.focused(cx);
        }
        self.sidebar_context_menu_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
        self.bot_menu_index = None;
        self.sidebar_context_menu = Some(SidebarContextMenu::Session {
            session_id,
            pinned,
            position,
        });
        self.sidebar_context_menu_focus.focus(window);
        cx.notify();
    }

    pub(crate) fn open_bot_context_menu(
        &mut self,
        bot_id: String,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first_idx = self
            .bots
            .iter()
            .find(|b| b.bot_id == bot_id)
            .and_then(|bot| {
                let items = self.build_bot_menu_items(bot, cx);
                crate::ui_components::choice_menu::enabled_menu_indices(&items)
                    .first()
                    .copied()
            });
        if self.sidebar_context_menu.is_none() {
            self.sidebar_context_menu_return_focus = window.focused(cx);
        }
        self.sidebar_context_menu_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
        self.sidebar_context_menu = Some(SidebarContextMenu::Bot { bot_id, position });
        self.bot_menu_index = first_idx;
        self.sidebar_context_menu_focus.focus(window);
        cx.notify();
    }

    fn close_sidebar_context_menu(
        &mut self,
        window: &mut Window,
        restore_focus: bool,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_context_menu = None;
        self.bot_menu_index = None;
        self.sidebar_context_menu_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
        let ret = self.sidebar_context_menu_return_focus.take();
        if restore_focus {
            if let Some(handle) = ret {
                handle.focus(window);
            } else {
                self.focus_handle.focus(window);
            }
        }
        cx.notify();
    }

    pub fn set_on_open_update_notice(&mut self, handler: NavClickHandler) {
        self.on_open_update_notice = Some(handler);
    }

    pub fn set_update_notice_version(&mut self, version: Option<String>, cx: &mut Context<Self>) {
        if self.update_notice_version != version {
            self.update_notice_version = version;
            cx.notify();
        }
    }

    fn sidebar_reveal_key(&self) -> Option<SidebarRevealKey> {
        match &self.active_selection {
            SidebarSelection::Project(_) => Some((
                self.active_selection.clone(),
                self.active_session_id.clone(),
                self.active_draft_project_id.clone(),
            )),
            SidebarSelection::Bot(_) | SidebarSelection::Room(_) => {
                Some((self.active_selection.clone(), None, None))
            }
            _ => None,
        }
    }

    fn sidebar_reveal_needed(&self, recorded: Option<&SidebarRevealKey>) -> bool {
        let Some((selection, session_id, draft_project_id)) = recorded else {
            return self.sidebar_reveal_key_applies();
        };
        match &self.active_selection {
            SidebarSelection::Project(_) => {
                selection != &self.active_selection
                    || session_id != &self.active_session_id
                    || draft_project_id != &self.active_draft_project_id
            }
            SidebarSelection::Bot(_) | SidebarSelection::Room(_) => {
                selection != &self.active_selection
            }
            _ => false,
        }
    }

    fn sidebar_reveal_key_applies(&self) -> bool {
        matches!(
            self.active_selection,
            SidebarSelection::Project(_) | SidebarSelection::Bot(_) | SidebarSelection::Room(_)
        )
    }

    fn handle_project_delete_click(&mut self, project_id: &str, cx: &mut Context<Self>) {
        (self.callbacks.on_delete_project)(project_id.to_string());
        cx.notify();
    }

    fn handle_task_delete_click(
        &mut self,
        project_id: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        (self.callbacks.on_delete_project_task)(project_id.to_string(), session_id.to_string());
        cx.notify();
    }

    fn handle_bot_delete_click(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        (self.callbacks.on_delete_bot)(bot_id.to_string());
        cx.notify();
    }

    pub fn toggle_project_collapse(&mut self, project_id: &str, cx: &mut Context<Self>) {
        toggle_project_collapsed(&mut self.collapsed_projects, project_id);
        cx.notify();
    }

    pub fn expand_project(&mut self, project_id: &str, cx: &mut Context<Self>) {
        if ensure_project_expanded(&mut self.collapsed_projects, project_id) {
            cx.notify();
        }
    }

    pub(crate) fn show_session(&mut self, session_id: &str, cx: &mut Context<Self>) -> bool {
        let is_pinned = self
            .sessions
            .iter()
            .any(|s| s.id == session_id && is_session_pinned(s.pinned_at.as_deref()));
        let project_loc = self.projects.iter().find_map(|project| {
            let place = project
                .tasks
                .iter()
                .position(|task| task.session_id.as_deref() == Some(session_id))?;
            Some((project.id.clone(), place))
        });
        if is_pinned {
            self.pinned_section_collapsed = false;
        }
        if let Some((project_id, place)) = project_loc {
            ensure_project_expanded(&mut self.collapsed_projects, &project_id);
            if place >= SIDEBAR_TASK_PREVIEW_LIMIT {
                self.expanded_overflow_projects.insert(project_id);
            }
            self.shown_session = Some(ShownSession {
                id: session_id.to_string(),
                scrolled: false,
            });
            cx.notify();
            return true;
        }
        if is_pinned && self.is_session_pin_eligible(session_id) {
            self.shown_session = Some(ShownSession {
                id: session_id.to_string(),
                scrolled: false,
            });
            cx.notify();
            return true;
        }
        false
    }

    pub fn toggle_project_overflow(&mut self, project_id: &str, cx: &mut Context<Self>) {
        toggle_project_overflow(&mut self.expanded_overflow_projects, project_id);
        cx.notify();
    }

    pub fn toggle_rooms_section_collapse(&mut self, cx: &mut Context<Self>) {
        toggle_sidebar_section_collapsed(&mut self.rooms_section_collapsed);
        cx.notify();
    }

    pub fn toggle_general_sessions_section_collapse(&mut self, cx: &mut Context<Self>) {
        toggle_sidebar_section_collapsed(&mut self.general_sessions_section_collapsed);
        cx.notify();
    }

    pub fn toggle_rooms_overflow(&mut self, cx: &mut Context<Self>) {
        toggle_sidebar_section_collapsed(&mut self.rooms_overflow_expanded);
        cx.notify();
    }

    pub fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_focused = true;
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub fn session_filter_flags(&self, session: &TaskSessionItem) -> ConversationFilterFlags {
        session_filter_flags_for(
            session,
            &self.unread_session_ids,
            self.active_session_id.as_deref(),
        )
    }

    pub fn set_pin_eligibility_context(
        &mut self,
        archived_project_ids: BTreeSet<String>,
        pending_archiving_session_ids: BTreeSet<String>,
        session_pin_roles: BTreeMap<String, String>,
        session_pin_purposes: BTreeMap<String, String>,
    ) {
        self.archived_project_ids = archived_project_ids;
        self.pending_archiving_session_ids = pending_archiving_session_ids;
        self.session_pin_roles = session_pin_roles;
        self.session_pin_purposes = session_pin_purposes;
    }

    pub fn is_session_pin_eligible(&self, session_id: &str) -> bool {
        let Some(session) = self.sessions.iter().find(|s| s.id == session_id) else {
            return false;
        };
        self.is_session_item_pin_eligible(session)
    }

    pub(crate) fn is_session_item_pin_eligible(&self, session: &TaskSessionItem) -> bool {
        let project_archived = session
            .project_id
            .as_deref()
            .is_some_and(|pid| self.archived_project_ids.contains(pid));
        is_session_pin_eligible(SessionPinEligibilityInput {
            archived_at: None,
            status: &session.status,
            project_id: session.project_id.as_deref(),
            role: self
                .session_pin_roles
                .get(session.id.as_str())
                .map(String::as_str),
            purpose: self
                .session_pin_purposes
                .get(session.id.as_str())
                .map(String::as_str),
            is_side_chat: self.side_chat_session_ids.contains(session.id.as_str()),
            is_pending_archive: self
                .pending_archiving_session_ids
                .contains(session.id.as_str()),
            project_archived,
        })
    }

    fn can_pin_task(
        &self,
        task: &ProjectTaskSidebarItem,
        session_by_id: &HashMap<&str, &TaskSessionItem>,
    ) -> bool {
        !task.is_draft
            && task
                .session_id
                .as_deref()
                .and_then(|sid| session_by_id.get(sid))
                .is_some_and(|session| self.is_session_item_pin_eligible(session))
    }

    fn pinned_project_name(&self, session: &TaskSessionItem) -> Option<&str> {
        let project_id = session.project_id.as_deref()?;
        let project = self.projects.iter().find(|p| p.id == project_id)?;
        Some(&project.name)
    }

    fn active_room_past_limit(&self, room_preview_limit: usize) -> Option<bool> {
        let SidebarSelection::Room(id) = &self.active_selection else {
            return None;
        };
        let place = self.rooms.iter().position(|r| &r.room_id == id)?;
        Some(place >= room_preview_limit)
    }

    fn project_geometry_key(
        &self,
        waiting_targets: impl Hash,
        pinned_sessions: &[TaskSessionItem],
        pinned_session_ids: &HashSet<String>,
        session_by_id: &HashMap<&str, &TaskSessionItem>,
        projectless_count: usize,
        window: &Window,
    ) -> u64 {
        let mut key = DefaultHasher::new();
        let density = sidebar_density_for_viewport(window.viewport_size().height.into());
        let pinned_project_names = pinned_sessions
            .iter()
            .filter(|s| self.pinned_project_name(s).is_some())
            .count();
        (
            window.scale_factor().to_bits(),
            f32::from(window.rem_size()).to_bits(),
            f32::from(self.sidebar_scroll.bounds().size.width).to_bits(),
            density.section_top_margin_px.to_bits(),
            self.sidebar_rendered_layout == Some(SidebarBodyLayout::SingleScroll),
            self.filter_focused,
        )
            .hash(&mut key);
        (
            waiting_targets,
            (pinned_sessions.len(), self.pinned_section_collapsed),
            pinned_project_names,
            self.bots.len(),
            (self.rooms.len(), self.rooms_section_collapsed),
            self.rooms_overflow_expanded,
            self.active_room_past_limit(density.room_preview_limit),
            (projectless_count, self.general_sessions_section_collapsed),
        )
            .hash(&mut key);
        for project in &self.projects {
            let collapsed = self.collapsed_projects.contains(&project.id);
            let expanded = self.expanded_overflow_projects.contains(&project.id);
            (&project.id, &project.name, collapsed, expanded).hash(&mut key);
            let mut shown = 0;
            for task in &project.tasks {
                let session_id = task.session_id.as_deref();
                (session_id, task.is_draft).hash(&mut key);
                if session_id.is_some_and(|sid| pinned_session_ids.contains(sid)) {
                    continue;
                }
                shown += 1;
                if !collapsed && (expanded || shown <= SIDEBAR_TASK_PREVIEW_LIMIT) {
                    (&task.title, self.can_pin_task(task, session_by_id)).hash(&mut key);
                }
            }
            shown.hash(&mut key);
        }
        key.finish()
    }

    pub fn sync_sessions(
        &mut self,
        sessions: Vec<TaskSessionItem>,
        active_session_id: Option<String>,
    ) {
        sync_session_unread_state(
            &sessions,
            active_session_id.as_deref(),
            &mut self.session_last_seen_updated_at,
            &mut self.unread_session_ids,
        );
        let next_pinned: BTreeSet<String> = sessions
            .iter()
            .filter(|s| {
                let project_archived = s
                    .project_id
                    .as_deref()
                    .is_some_and(|pid| self.archived_project_ids.contains(pid));
                is_session_pinned(s.pinned_at.as_deref())
                    && is_session_pin_eligible(SessionPinEligibilityInput {
                        archived_at: None,
                        status: &s.status,
                        project_id: s.project_id.as_deref(),
                        role: self.session_pin_roles.get(&s.id).map(String::as_str),
                        purpose: self.session_pin_purposes.get(&s.id).map(String::as_str),
                        is_side_chat: self.side_chat_session_ids.contains(&s.id),
                        is_pending_archive: self.pending_archiving_session_ids.contains(&s.id),
                        project_archived,
                    })
            })
            .map(|s| s.id.clone())
            .collect();
        if !self.known_pinned_session_ids.is_empty()
            && next_pinned
                .iter()
                .any(|id| !self.known_pinned_session_ids.contains(id))
        {
            self.pinned_section_collapsed = false;
        } else if next_pinned.len() > self.known_pinned_session_ids.len() {
            self.pinned_section_collapsed = false;
        }
        if !pinned_section_collapsible(next_pinned.len()) {
            self.pinned_section_collapsed = false;
        }
        self.known_pinned_session_ids = next_pinned;
        self.sessions = sessions;
        self.active_session_id = active_session_id;
    }

    pub fn set_side_chat_sessions(&mut self, ids: BTreeSet<String>, cx: &mut Context<Self>) {
        if self.side_chat_session_ids != ids {
            self.side_chat_session_ids = ids;
            cx.notify();
        }
    }

    pub fn mark_session_read(&mut self, session_id: &str) {
        self.unread_session_ids.remove(session_id);
    }

    pub fn filter_capsule_counts(&self) -> FilterCapsuleCounts {
        FilterCapsuleCounts::from_flags(
            self.sessions
                .iter()
                .map(|session| self.session_filter_flags(session)),
        )
    }

    pub fn set_conversation_filter(&mut self, filter: ConversationFilter, cx: &mut Context<Self>) {
        if self.conversation_filter != filter {
            self.conversation_filter = filter;
            self.clamp_selection();
            cx.notify();
        }
    }

    pub fn filtered_entries(&self) -> Vec<TaskEntry> {
        let query = self.filter_composer.text().trim().to_ascii_lowercase();
        let mut out = Vec::with_capacity(self.runs.len() + self.sessions.len());
        if self.conversation_filter == ConversationFilter::All {
            for run in &self.runs {
                if query.is_empty()
                    || run.run_id.to_ascii_lowercase().contains(&query)
                    || run.card_state.to_ascii_lowercase().contains(&query)
                    || run.desired.to_ascii_lowercase().contains(&query)
                    || run.worktree.to_ascii_lowercase().contains(&query)
                {
                    out.push(TaskEntry::Run(run.clone()));
                }
            }
        }
        let matching_sessions: Vec<TaskSessionItem> = self
            .sessions
            .iter()
            .filter(|session| {
                if !self
                    .session_filter_flags(session)
                    .matches(self.conversation_filter)
                {
                    return false;
                }
                let status_label = session_status_spec(&session.status).label;
                query.is_empty()
                    || session.id.to_ascii_lowercase().contains(&query)
                    || session.title.to_ascii_lowercase().contains(&query)
                    || session.status.to_ascii_lowercase().contains(&query)
                    || status_label.contains(&query)
            })
            .cloned()
            .collect();
        if query.is_empty() && self.conversation_filter != ConversationFilter::All {
            let matching_session_by_id: HashMap<&str, &TaskSessionItem> = matching_sessions
                .iter()
                .map(|s| (s.id.as_str(), s))
                .collect();
            let pinned =
                collect_pinned_sidebar_sessions_with_eligibility(&matching_sessions, |s| {
                    self.is_session_item_pin_eligible(s)
                });
            let pinned_session_ids: HashSet<String> = pinned.iter().map(|s| s.id.clone()).collect();
            let mut seen = HashSet::new();
            let pinned_collapsed =
                pinned_section_collapsible(pinned.len()) && self.pinned_section_collapsed;
            if !pinned_collapsed {
                for s in pinned {
                    if seen.insert(s.id.clone()) {
                        out.push(TaskEntry::Session(s.clone()));
                    }
                }
            }
            if !self.projects_section_collapsed && !self.projects.is_empty() {
                for project in &self.projects {
                    if self.collapsed_projects.contains(&project.id) {
                        continue;
                    }
                    let overflow_expanded = self.expanded_overflow_projects.contains(&project.id);
                    let unpinned_project_tasks: Vec<ProjectTaskSidebarItem> = project
                        .tasks
                        .iter()
                        .filter(|t| {
                            let not_pinned = t
                                .session_id
                                .as_deref()
                                .is_none_or(|sid| !pinned_session_ids.contains(sid));
                            let matches_filter = t
                                .session_id
                                .as_deref()
                                .is_some_and(|sid| matching_session_by_id.contains_key(sid));
                            not_pinned && matches_filter
                        })
                        .cloned()
                        .collect();
                    let (visible_tasks, _) =
                        visible_project_tasks(&unpinned_project_tasks, overflow_expanded);
                    for task in visible_tasks {
                        if let Some(sid) = task.session_id.as_deref()
                            && !pinned_session_ids.contains(sid)
                            && !seen.contains(sid)
                            && let Some(session) = matching_session_by_id.get(sid).copied()
                        {
                            seen.insert(sid.to_string());
                            out.push(TaskEntry::Session(session.clone()));
                        }
                    }
                }
            }
            if !self.general_sessions_section_collapsed {
                for session in matching_sessions {
                    let is_projectless = session
                        .project_id
                        .as_deref()
                        .is_none_or(|pid| pid.trim().is_empty())
                        && !session.status.trim().eq_ignore_ascii_case("archived")
                        && !self.side_chat_session_ids.contains(&session.id)
                        && !pinned_session_ids.contains(&session.id);
                    if is_projectless && seen.insert(session.id.clone()) {
                        out.push(TaskEntry::Session(session));
                    }
                }
            }
        } else {
            for session in matching_sessions {
                out.push(TaskEntry::Session(session));
            }
        }
        out
    }

    pub fn entry_count(&self) -> usize {
        self.filtered_entries().len()
    }

    pub fn entry_at(&self, ix: usize) -> Option<TaskEntry> {
        self.filtered_entries().into_iter().nth(ix)
    }

    pub fn clamp_selection(&mut self) {
        let count = self.entry_count();
        if count == 0 {
            self.selected_index = 0;
        } else if self.selected_index >= count {
            self.selected_index = count - 1;
        }
    }

    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        self.filter_composer = ComposerBuffer::new();
        self.clamp_selection();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn activate_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected_index = ix;
        match self.entry_at(ix) {
            Some(TaskEntry::Session(session)) => {
                self.unread_session_ids.remove(&session.id);
                self.active_session_id = Some(session.id.clone());
                (self.callbacks.on_select_session)(session.id);
            }
            Some(TaskEntry::Run(run)) => {
                (self.callbacks.on_open_task_qa)(run.run_id);
            }
            None => {}
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if self.sidebar_context_menu.is_some() && ks.key.as_str() == "escape" {
            self.close_sidebar_context_menu(window, true, cx);
            cx.stop_propagation();
            return;
        }
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
        if self.filter_focused {
            match ks.key.as_str() {
                "escape" => {
                    if self.filter_composer.is_composing() {
                        return;
                    }
                    self.filter_composer.unmark_text();
                    if !self.filter_composer.text().is_empty() {
                        self.filter_composer = ComposerBuffer::new();
                        self.clamp_selection();
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    } else {
                        self.filter_focused = false;
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" => {
                    if self.filter_composer.is_composing() {
                        return;
                    }
                }
                "backspace" => {
                    if self.filter_composer.is_composing() {
                        return;
                    }
                    if self.filter_composer.backspace() {
                        self.clamp_selection();
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }
                "delete" => {
                    if self.filter_composer.is_composing() {
                        return;
                    }
                    if self.filter_composer.delete() {
                        self.clamp_selection();
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }
                "left" => {
                    if self.filter_composer.is_composing() {
                        return;
                    }
                    self.filter_composer.move_left();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "right" => {
                    if self.filter_composer.is_composing() {
                        return;
                    }
                    self.filter_composer.move_right();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "home" => {
                    if self.filter_composer.is_composing() {
                        return;
                    }
                    self.filter_composer.move_home();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "end" => {
                    if self.filter_composer.is_composing() {
                        return;
                    }
                    self.filter_composer.move_end();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

        let count = self.entry_count();
        if count == 0 {
            return;
        }
        match ks.key.as_str() {
            "up" => {
                self.selected_index = self.selected_index.saturating_sub(1);
                self.scroll_handle
                    .scroll_to_item(self.selected_index, ScrollStrategy::Center);
                cx.stop_propagation();
                cx.notify();
            }
            "down" => {
                self.selected_index = (self.selected_index + 1).min(count - 1);
                self.scroll_handle
                    .scroll_to_item(self.selected_index, ScrollStrategy::Center);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                self.filter_focused = false;
                self.activate_index(self.selected_index, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &TaskFilterPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_focused
            && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
        {
            self.filter_composer
                .replace_text_in_range(None, &text.replace('\n', " "));
            self.clamp_selection();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_focused = false;
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for TaskListPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TaskListPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.filter_composer
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.filter_composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.filter_composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.filter_composer.unmark_text();
        if self.filter_focused {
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
        if !self.filter_focused {
            return;
        }
        self.filter_composer
            .replace_text_in_range(range_utf16, &text.replace('\n', " "));
        self.clamp_selection();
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
        if !self.filter_focused {
            return;
        }
        self.filter_composer.replace_and_mark_text_in_range(
            range_utf16,
            &new_text.replace('\n', " "),
            new_selected_range,
        );
        self.clamp_selection();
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
        let base = self.filter_bounds.unwrap_or(element_bounds);
        let x = self
            .filter_caret_x
            .unwrap_or_else(|| base.left() + px(space::S1_5U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S1_5U)),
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

struct SidebarFilterHook {
    pane: Entity<TaskListPane>,
    palette: &'static ThemePalette,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
}

impl IntoElement for SidebarFilterHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for SidebarFilterHook {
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
        style.size.height = px(space::legacy::PX28).into();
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
            "목록 필터".into()
        } else {
            self.text.clone().into()
        };
        let color = if self.text.is_empty() {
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
        let shaped =
            window
                .text_system()
                .shape_line(display, px(type_scale::legacy::T12), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(space::S1U) + shaped.x_for_index(cursor_utf8);
        self.pane.update(cx, |pane, _| {
            pane.filter_bounds = Some(bounds);
            pane.filter_caret_x = Some(caret_x);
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
        if let Some(line) = prepaint.take() {
            let origin = gpui::point(
                bounds.left() + px(space::S1U),
                bounds.top() + px(space::S1_5U),
            );
            let _ = line.paint(origin, px(type_scale::legacy::LH_16), window, cx);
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

fn is_uuid_like(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.len() != 36 {
        return false;
    }
    trimmed.bytes().enumerate().all(|(ix, b)| match ix {
        8 | 13 | 18 | 23 => b == b'-',
        _ => b.is_ascii_hexdigit(),
    })
}

fn strip_pm_prefix(trimmed: &str) -> Option<&str> {
    let bytes = trimmed.as_bytes();
    if bytes.len() < 2 || !bytes[..2].eq_ignore_ascii_case(b"pm") {
        return None;
    }
    let after_pm = &trimmed[2..];
    let after_ws = after_pm.trim_start();
    if after_ws.is_empty() {
        return Some("");
    }
    let rest = after_ws
        .strip_prefix('·')
        .or_else(|| after_ws.strip_prefix(':'))
        .or_else(|| after_ws.strip_prefix('-'))
        .or_else(|| after_ws.strip_prefix('|'))
        .or_else(|| after_ws.strip_prefix('/'))?;
    Some(rest.trim())
}

pub fn normalize_session_title(raw: &str) -> String {
    let trimmed = raw.trim();
    let only_punctuation = !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| c == '.' || c == '…' || c == '·' || c == '-' || c == '_' || c.is_whitespace());
    if trimmed.is_empty()
        || only_punctuation
        || is_uuid_like(trimmed)
        || trimmed.starts_with('/')
        || trimmed.contains("(pid ")
        || trimmed == "선택된 세션 없음"
    {
        return "새 작업".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "orchestrator"
        || lower == "home orchestrator"
        || lower.starts_with("orchestrator ")
        || lower.starts_with("orchestrator·")
        || lower.starts_with("orchestrator:")
        || lower.starts_with("orchestrator-")
    {
        return "새 일반 대화".to_string();
    }
    if let Some(rest) = strip_pm_prefix(trimmed) {
        if !rest.is_empty() {
            return format!("{rest} 대화");
        }
        return "프로젝트 대화".to_string();
    }
    trimmed.to_string()
}

fn display_session_title(title: &str) -> String {
    display_session_title_for_kind(title, false)
}

fn display_session_title_for_kind(title: &str, has_project: bool) -> String {
    let normalized = normalize_session_title(title);
    if normalized == "새 작업" {
        if has_project {
            "프로젝트 대화".to_string()
        } else {
            "새 일반 대화".to_string()
        }
    } else {
        normalized
    }
}

fn clean_run_subtitle(run: &TaskRunItem) -> Option<String> {
    let wt = run.worktree.trim();
    if !wt.is_empty() && wt != "-" {
        return Some(wt.to_string());
    }
    let desired = run.desired.trim();
    if !desired.is_empty() && desired != "-" {
        return Some(desired.to_string());
    }
    None
}

pub(crate) fn session_status_label(status: &str) -> &'static str {
    session_status_spec(status).label
}

pub(crate) fn session_status_tone(status: &str) -> StatusTone {
    session_status_spec(status).tone
}

fn session_status_spec(status: &str) -> StatusBadgeSpec {
    match status.trim().to_ascii_lowercase().as_str() {
        "active" | "working" | "running" | "busy" => StatusBadgeSpec {
            glyph: "●",
            label: "작업 중",
            tone: StatusTone::Running,
        },
        "waiting" | "needs_you" | "approval" => StatusBadgeSpec {
            glyph: "●",
            label: "확인 필요",
            tone: StatusTone::Needs,
        },
        "done" | "completed" | "ready" => StatusBadgeSpec {
            glyph: "✓",
            label: "완료",
            tone: StatusTone::Done,
        },
        "failed" | "error" | "blocked" => StatusBadgeSpec {
            glyph: "⊘",
            label: "오류",
            tone: StatusTone::Failed,
        },
        "paused" => StatusBadgeSpec {
            glyph: "⏸",
            label: "멈춤",
            tone: StatusTone::Failed,
        },
        "stopped" | "closed" | "aborted" | "cancelled" | "interrupted" => StatusBadgeSpec {
            glyph: "✕",
            label: "종료됨",
            tone: StatusTone::Failed,
        },
        _ => StatusBadgeSpec {
            glyph: "●",
            label: "대기",
            tone: StatusTone::Idle,
        },
    }
}

impl Render for TaskListPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_sidebar(window, cx, None)
    }
}

impl TaskListPane {
    pub(crate) fn sidebar_shell(&self) -> gpui::Div {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let brand_header_pad_left = if crate::theme::TRAFFIC_LIGHT_INSET_PX > nara_layout::ZERO_PX {
            crate::theme::TRAFFIC_LIGHT_INSET_PX + space::S3_5U
        } else {
            space::S2U
        };
        let on_toggle_sidebar = self.on_toggle_sidebar.clone();
        let collapse_label = UiCopyKey::ShellSidebarCollapse.text(self.display_lang);
        let collapse_btn = div()
            .id("sidebar-collapse-btn")
            .tab_index(0)
            .size(px(component_size::CONTROL_MD))
            .flex_shrink_0()
            .rounded(px(radius::MD))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgba(palette.hov)))
            .focus(|s| s.bg(rgba(palette.sel)))
            .tooltip(crate::ui_components::build_room_hint_tooltip(
                collapse_label,
                palette,
            ))
            .on_click(move |_, window, cx| {
                if let Some(handler) = on_toggle_sidebar.as_ref() {
                    handler(window, cx);
                }
            })
            .child(icon_svg(
                IconName::PanelLeft,
                component_size::ICON_MD,
                Hsla::from(rgb(palette.fg3)),
            ));
        let brand_header = div()
            .id("sidebar-brand-header")
            .h(px(nara_layout::HEADER_HEIGHT_PX))
            .pt(px(nara_layout::SIDEBAR_TOP_INSET_PX))
            .pb(px(nara_layout::SIDEBAR_TOP_INSET_PX))
            .w_full()
            .flex_shrink_0()
            .bg(palette.sidebar_bg())
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(nara_layout::SIDEBAR_HEADER_HEIGHT_PX))
                    .w_full()
                    .pl(px(brand_header_pad_left))
                    .pr(px(space::S3U))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("sidebar-brand")
                            .rounded(px(radius::SM))
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                crate::icons::brand_logo_with_ring(
                                    nara_layout::BRAND_ICON_PX,
                                    palette,
                                )
                                .id("sidebar-brand-logo"),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::TITLE))
                                    .line_height(px(type_scale::LH_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .whitespace_nowrap()
                                    .child("Nara"),
                            ),
                    )
                    .child(collapse_btn),
            );

        div()
            .flex()
            .flex_col()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(palette.sidebar_bg())
            .border_r_1()
            .border_color(rgba(palette.line))
            .child(brand_header)
    }

    pub(crate) fn render_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        subscription: Option<crate::subscription_rail::SubscriptionFooter>,
    ) -> impl IntoElement + use<> {
        let is_focused = self.focus_handle.is_focused(window);
        let return_focus_held = self.return_focus_held || self.sidebar_context_menu.is_some();
        self.row_focus_kept = (self.row_focus_kept && return_focus_held)
            || (!is_focused && self.focus_handle.contains_focused(window, cx));
        let palette = ThemePalette::for_mode(self.theme_mode);
        let query = self.filter_composer.text().trim().to_ascii_lowercase();
        let has_query = !query.is_empty();
        let filter_active = is_focused && self.filter_focused;
        let filter_caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            filter_active && window.is_window_active(),
            cx,
        );

        let filter_box =
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S2U))
                .pt(px(space::S1_5U))
                .pb(px(space::S1_5U))
                .child(
                    div()
                        .when_some(self.layout_probe.clone(), |el, probe| {
                            el.on_children_prepainted(move |children, _, _| {
                                if let Ok(mut map) = probe.lock() {
                                    if let Some(b) = children.first().copied() {
                                        map.insert("tasks-filter-icon", b);
                                    }
                                    if let Some(b) = children.get(1).copied() {
                                        map.insert("tasks-filter-input", b);
                                    }
                                    if let Some(b) = children.get(2).copied() {
                                        map.insert("tasks-filter-trail", b);
                                    }
                                }
                            })
                        })
                        .id("tasks-filter-box")
                        .relative()
                        .h(px(space::legacy::PX33))
                        .min_w_0()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX7))
                        .px(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(rgba(if filter_active {
                            palette.sel
                        } else {
                            palette.hov
                        }))
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.focus_filter(window, cx);
                            }),
                        )
                        .child(div().flex_shrink_0().child(icon_svg(
                            IconName::Search,
                            13.5,
                            Hsla::from(rgb(palette.fg4)),
                        )))
                        .child(div().flex_1().min_w_0().overflow_hidden().child(
                            SidebarFilterHook {
                                pane: cx.entity().clone(),
                                palette,
                                text: self.filter_composer.text().to_string(),
                                selected: self.filter_composer.selected_range(),
                                marked: self.filter_composer.marked_range(),
                                focused: filter_active,
                                caret_visible: filter_caret_visible,
                            },
                        ))
                        .when(has_query, |row| {
                            row.child(
                                div()
                                    .id("tasks-filter-clear")
                                    .flex_shrink_0()
                                    .size(px(component_size::ICON_MD + border::THICK))
                                    .rounded(px(radius::XS))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(rgba(palette.sel)))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.clear_filter(cx);
                                        }),
                                    )
                                    .child(icon_svg(
                                        IconName::Close,
                                        11.0,
                                        Hsla::from(rgb(palette.fg3)),
                                    )),
                            )
                        }),
                );

        let settings_active = self.active_selection == SidebarSelection::Settings;
        let on_settings = self.callbacks.on_select_settings.clone();
        let on_open_web = self.callbacks.on_open_web.clone();
        let on_toggle_theme = self.callbacks.on_toggle_theme.clone();
        let lang = self.display_lang;
        let theme_label = match self.theme_mode {
            ThemeMode::Dark => UiCopyKey::SidebarThemeLight.text(lang),
            ThemeMode::Light => UiCopyKey::SidebarThemeDark.text(lang),
        };
        let viewport_height: f32 = window.viewport_size().height.into();
        let density = sidebar_density_for_viewport(viewport_height);
        let entry = |label: &'static str, action: NavClickHandler| {
            crate::ui_components::choice_menu::Entry {
                label: label.into(),
                action: Rc::new(move |_, _| action()),
            }
        };
        let mut tool_items = vec![
            entry(
                UiCopyKey::SidebarProjectlessChat.text(lang),
                self.callbacks.on_select_home.clone(),
            ),
            entry(
                UiCopyKey::ShellConnections.text(lang),
                self.callbacks.on_select_connections.clone(),
            ),
            entry(
                UiCopyKey::ProjectWorkflows.text(lang),
                self.callbacks.on_open_workflows.clone(),
            ),
            entry(
                UiCopyKey::ShellSchedule.text(lang),
                self.callbacks.on_select_schedule.clone(),
            ),
        ];
        if let Some(on_fresh) = self.on_start_fresh_home.clone() {
            tool_items.push(crate::ui_components::choice_menu::Entry {
                label: UiCopyKey::ShellStartFreshHome.text(lang).into(),
                action: Rc::new(move |window, cx| on_fresh(window, cx)),
            });
        }
        if let Some(on_health) = self.on_select_health_studio.clone() {
            tool_items.push(entry(UiCopyKey::ShellHealthStudio.text(lang), on_health));
        }
        tool_items.push(entry(UiCopyKey::SidebarOpenInWeb.text(lang), on_open_web));
        tool_items.push(entry(theme_label, on_toggle_theme));
        let tools_active = matches!(
            self.active_selection,
            SidebarSelection::Connections
                | SidebarSelection::Schedule
                | SidebarSelection::HealthStudio
        );
        let tools = crate::ui_components::choice_menu::ChoiceMenu {
            id: "sidebar-utilities",
            trigger: render_primary_sidebar_row(
                "sidebar-footer-tools",
                IconName::Sessions,
                UiCopyKey::SidebarTools.text(lang),
                tools_active,
                None,
                palette,
            ),
            items: tool_items,
            current: None,
            palette,
        };
        let settings_probe = self.layout_probe.clone();
        let settings = render_primary_sidebar_row_with_shortcut(
            "sidebar-footer-settings",
            IconName::Settings,
            UiCopyKey::ShellSettings.text(lang),
            settings_active,
            None,
            Some("⌘ ,"),
            palette,
        )
        .when_some(self.update_notice_version.as_deref(), |el, version| {
            let dot =
                crate::app_updates::render_update_notice_dot("sidebar-update-notice", palette);
            let show_cli_tag = version.starts_with("cli:") || version.contains("cli");
            el.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S1U))
                    .when(show_cli_tag, |wrap| {
                        wrap.child(
                            div()
                                .id("sidebar-update-cli-tag")
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.amb))
                                .child("CLI"),
                        )
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .when_some(settings_probe, |wrap, probe| {
                                wrap.on_children_prepainted(move |children, _, _| {
                                    if let Ok(mut map) = probe.lock()
                                        && let Some(bounds) = children.first().copied()
                                    {
                                        map.insert("sidebar-update-notice", bounds);
                                    }
                                })
                            })
                            .child(dot),
                    ),
            )
        })
        .tab_index(0)
        .on_click(move |_, _, _| on_settings());
        let usage = subscription.map(|footer| footer.usage);
        let footer_cell = |lead: bool, row: AnyElement| {
            div()
                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                .w(gpui::relative(match (density.folded_footer, lead) {
                    (false, _) => 1.0,
                    (true, true) => nara_layout::SIDEBAR_FOOTER_COMPACT_LEAD,
                    (true, false) => 1.0 - nara_layout::SIDEBAR_FOOTER_COMPACT_LEAD,
                }))
                .child(row)
        };
        let has_usage = usage.is_some();
        let footer_probe = self.layout_probe.clone();
        let footer = div()
            .w_full()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgba(palette.line))
            .px(px(space::S2U))
            .py(px(space::S2U))
            .flex()
            .flex_col()
            .when_some(footer_probe, |row, probe| {
                row.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if has_usage {
                            for (key, bounds) in SIDEBAR_FOOTER_PROBE_KEYS.iter().zip(children) {
                                map.insert(key, bounds);
                            }
                        } else {
                            let keys = [SIDEBAR_FOOTER_PROBE_KEYS[0], SIDEBAR_FOOTER_PROBE_KEYS[2]];
                            map.remove(SIDEBAR_FOOTER_PROBE_KEYS[1]);
                            for (key, bounds) in keys.iter().zip(children) {
                                map.insert(key, bounds);
                            }
                        }
                    }
                })
            })
            .child(footer_cell(false, tools.into_any_element()))
            .when_some(usage, |el, row| {
                el.child(footer_cell(true, row.into_any_element()))
            })
            .child(footer_cell(false, settings.into_any_element()));

        let footer = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child(footer);

        let body_layout = sidebar_body_layout(self.sidebar_body_measure.get());
        let root_probe = self.layout_probe.clone();
        let nav_height = Rc::clone(&self.sidebar_nav_height);
        let body_measure = Rc::clone(&self.sidebar_body_measure);

        let mut root = self
            .sidebar_shell()
            .when(!has_query, |el| {
                el.on_children_prepainted(move |children, window, _| {
                    if children.len() < 2 {
                        return;
                    }
                    let body = children[children.len() - 2];
                    if let Some(probe) = root_probe.as_ref()
                        && let Ok(mut map) = probe.lock()
                    {
                        map.insert("sidebar-scroll-viewport", body);
                        map.insert("sidebar-footer", children[children.len() - 1]);
                    }
                    let Some(nav_height) = nav_height.get() else {
                        return;
                    };
                    let measure = SidebarBodyMeasure {
                        body_height: f32::from(body.size.height),
                        nav_height,
                    };
                    body_measure.set(Some(measure));
                    if sidebar_body_layout(Some(measure)) != body_layout {
                        window.request_animation_frame();
                    }
                })
            })
            .id("task-list-pane")
            .key_context("TaskListPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down));

        if let Some(err) = &self.error_message
            && (self.connected || crate::banners::is_actionable_connection_error(err))
        {
            root = root.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .bg(rgb(palette.s1))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .whitespace_nowrap()
                    .truncate()
                    .child(crate::banners::format_connection_error_ko(err)),
            );
        }

        let confirm_active = self.active_selection == SidebarSelection::Confirm;
        let confirm_count = self.confirm_count;
        let on_new = self.callbacks.on_new_session.clone();
        let on_confirm = self.callbacks.on_select_confirm.clone();
        let on_search = self.on_open_search.clone();

        let primary_nav = div()
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        for (key, bounds) in SIDEBAR_NAV_PROBE_KEYS.iter().zip(children) {
                            map.insert(key, bounds);
                        }
                    }
                })
            })
            .w_full()
            .flex()
            .flex_col()
            .px(px(space::S2U))
            .pt(px(space::S1U))
            .pb(px(space::S2U))
            .child(
                render_primary_sidebar_row_with_shortcut(
                    "sidebar-nav-new",
                    IconName::SquarePen,
                    UiCopyKey::SidebarNewChat.text(lang),
                    false,
                    None,
                    Some("⌘ N"),
                    palette,
                )
                .on_click(move |_, _, _| on_new()),
            )
            .child(
                render_primary_sidebar_row_with_shortcut(
                    "sidebar-nav-search",
                    IconName::Search,
                    UiCopyKey::SidebarSearch.text(lang),
                    self.search_nav_active,
                    None,
                    Some("⌘ K"),
                    palette,
                )
                .on_click(move |_, _, _| {
                    if let Some(handler) = on_search.as_ref() {
                        handler();
                    }
                }),
            )
            .child(
                render_primary_sidebar_row(
                    "sidebar-nav-confirm",
                    IconName::Inbox,
                    UiCopyKey::ShellConfirm.text(lang),
                    confirm_active,
                    (confirm_count > 0)
                        .then(|| (confirm_count.min(99).to_string(), StatusTone::Needs)),
                    palette,
                )
                .on_click(move |_, _, _| on_confirm()),
            );
        let nav_block = div()
            .w_full()
            .flex()
            .flex_col()
            .child(primary_nav)
            .when(has_query || self.filter_focused, |el| el.child(filter_box));

        let nav_probe = self.layout_probe.clone();
        let nav_height = Rc::clone(&self.sidebar_nav_height);
        let nav_slot = div()
            .w_full()
            .flex_shrink_0()
            .on_children_prepainted(move |children, _, _| {
                let Some(bounds) = children.first().copied() else {
                    return;
                };
                nav_height.set(Some(f32::from(bounds.size.height)));
                if let Some(probe) = nav_probe.as_ref()
                    && let Ok(mut map) = probe.lock()
                {
                    map.insert("sidebar-primary-nav", bounds);
                }
            })
            .child(nav_block);

        if has_query {
            let entries = self.filtered_entries();
            let count = entries.len();
            let selected_ix = self.selected_index;
            let active_sid = self.active_session_id.clone();
            let lang = self.display_lang;

            let filtered_body = if count == 0 {
                render_empty_sidebar(true, lang, palette, cx).into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_h(px(nara_layout::ZERO_PX))
                    .size_full()
                    .px(px(space::S2U))
                    .pt(px(space::S1_5U))
                    .pb(px(space::legacy::PX28))
                    .child(
                        uniform_list(
                            "task-list-items",
                            count,
                            cx.processor(
                                move |this: &mut Self, range: Range<usize>, _window, cx| {
                                    let mut out = Vec::with_capacity(range.len());
                                    for ix in range {
                                        let Some(entry) = entries.get(ix) else {
                                            continue;
                                        };
                                        out.push(render_task_row(
                                            this,
                                            ix,
                                            entry,
                                            ix == selected_ix,
                                            active_sid.as_deref(),
                                            palette,
                                            cx,
                                        ));
                                    }
                                    out
                                },
                            ),
                        )
                        .track_scroll(self.scroll_handle.clone())
                        .pb(px(space::legacy::PX36))
                        .size_full(),
                    )
                    .into_any_element()
            };

            let ctx_menu = if self.external_context_menu {
                None
            } else {
                self.render_sidebar_context_menu(palette, window, cx)
            };
            return root
                .child(
                    render_fill_column_clip()
                        .child(nav_slot)
                        .child(filtered_body),
                )
                .child(footer)
                .children(ctx_menu);
        }

        let on_add_project = self.callbacks.on_add_project.clone();
        let on_add_bot = self.callbacks.on_add_bot.clone();

        if self
            .sidebar_rendered_layout
            .is_some_and(|rendered| rendered != body_layout)
        {
            self.sidebar_scroll.set_offset(Point::default());
            self.sidebar_revealed_for = None;
            self.sidebar_fallback_revealed_for = None;
        }
        self.sidebar_rendered_layout = Some(body_layout);
        if !self.sidebar_reveal_key_applies() {
            self.sidebar_revealed_for = None;
            self.sidebar_fallback_revealed_for = None;
        }
        let reveal = SidebarReveal {
            needed: self.sidebar_reveal_needed(self.sidebar_revealed_for.as_ref()),
            fallback_needed: self
                .sidebar_reveal_needed(self.sidebar_fallback_revealed_for.as_ref()),
            scroll: self.sidebar_scroll.clone(),
            painted_offset_y: Rc::clone(&self.sidebar_painted_offset_y),
            emitted: Cell::new(false),
            fallback_emitted: Cell::new(false),
        };

        let mut flat_nav = div()
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Some(bounds) = children.last().copied()
                        && let Ok(mut map) = probe.lock()
                    {
                        map.insert("sidebar-list-last", bounds);
                    }
                })
            })
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S0_5U))
            .px(px(space::S2U))
            .pb(px(nara_layout::SIDEBAR_BOTTOM_FADE_HEIGHT_PX + space::S2U));

        let filtered_sessions: Vec<TaskSessionItem> = self.sessions.clone();
        let session_by_id: HashMap<&str, &TaskSessionItem> =
            self.sessions.iter().map(|s| (s.id.as_str(), s)).collect();
        let pinned_sessions: Vec<TaskSessionItem> =
            collect_pinned_sidebar_sessions_with_eligibility(&filtered_sessions, |s| {
                self.is_session_item_pin_eligible(s)
            })
            .into_iter()
            .cloned()
            .collect();
        let pinned_session_ids: HashSet<String> =
            pinned_sessions.iter().map(|s| s.id.clone()).collect();
        if !pinned_sessions.is_empty() {
            let lang = self.display_lang;
            let collapsible = pinned_section_collapsible(pinned_sessions.len());
            let is_collapsed = collapsible && self.pinned_section_collapsed;
            if collapsible {
                flat_nav = flat_nav.child(render_collapsible_section_header(
                    CollapsibleSectionHeaderSpec {
                        toggle_id: "sidebar-pinned-section-toggle",
                        action_id: "sidebar-pinned-noop",
                        title: UiCopyKey::SidebarPinned.text(lang),
                        count: pinned_sessions.len(),
                        always_show_count: true,
                        collapsed: is_collapsed,
                        show_action: false,
                        top_margin_px: density.section_top_margin_px,
                        header_probe_key: "sidebar-pinned-header",
                        toggle_probe_key: "sidebar-pinned-toggle",
                        title_probe_key: "sidebar-pinned-title",
                        count_probe_key: "sidebar-pinned-count",
                        action_probe_key: "sidebar-pinned-noop",
                    },
                    palette,
                    None,
                    cx.listener(|this, _, _, cx| {
                        this.toggle_pinned_section_collapse(cx);
                    }),
                    |_, _, _| {},
                ));
            } else {
                flat_nav = flat_nav.child(
                    div()
                        .id("sidebar-pinned-header")
                        .w_full()
                        .flex_shrink_0()
                        .mt(px(density.section_top_margin_px))
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg3))
                                .child(format!(
                                    "{} · {}",
                                    UiCopyKey::SidebarPinned.text(lang),
                                    pinned_sessions.len()
                                )),
                        ),
                );
            }
            if !is_collapsed {
                let active_sid = self.active_session_id.as_deref();
                for (ix, session) in pinned_sessions.iter().enumerate() {
                    let is_active = active_sid == Some(session.id.as_str());
                    let is_unread = self.unread_session_ids.contains(&session.id) && !is_active;
                    let project_subtitle = self.pinned_project_name(session).map(str::to_string);
                    let sid = session.id.clone();
                    let sid_pin = session.id.clone();
                    let sid_pin_key = session.id.clone();
                    let sid_ctx = session.id.clone();
                    let on_select = self.callbacks.on_select_session.clone();
                    let title = display_session_title_for_kind(
                        &session.title,
                        session.project_id.is_some(),
                    );
                    let row = div()
                        .id(("sidebar-pinned-session", ix))
                        .group("pinned-row")
                        .w_full()
                        .min_h(px(component_size::CONTROL_MD))
                        .flex_shrink_0()
                        .pl(px(space::S2U))
                        .pr(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .bg(if is_active {
                            rgba(palette.sel)
                        } else {
                            crate::theme::transparent()
                        })
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .active(|s| s.bg(rgba(palette.sel)))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.open_session_context_menu(
                                    sid_ctx.clone(),
                                    true,
                                    ev.position,
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sidebar_context_menu = None;
                            this.unread_session_ids.remove(&sid);
                            this.active_session_id = Some(sid.clone());
                            on_select(sid.clone());
                            cx.notify();
                        }))
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(SidebarEllipsisLabel {
                                    text: title.into(),
                                    font_size: type_scale::BODY,
                                    line_height: type_scale::LH_BODY,
                                    font_weight: if is_active || is_unread {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    },
                                    color: Hsla::from(rgb(if is_active {
                                        palette.fg
                                    } else {
                                        palette.fg2
                                    })),
                                    centered: false,
                                    probe: if ix == 0 {
                                        self.layout_probe
                                            .clone()
                                            .map(|p| (p, "sidebar-pinned-0-title"))
                                    } else {
                                        None
                                    },
                                })
                                .when_some(project_subtitle, |col, pname| {
                                    col.child(SidebarEllipsisLabel {
                                        text: pname.into(),
                                        font_size: type_scale::XS2,
                                        line_height: type_scale::LH_XS2,
                                        font_weight: FontWeight::NORMAL,
                                        color: Hsla::from(rgb(palette.fg3)),
                                        centered: false,
                                        probe: if ix == 0 {
                                            self.layout_probe
                                                .clone()
                                                .map(|p| (p, "sidebar-pinned-0-subtitle"))
                                        } else {
                                            None
                                        },
                                    })
                                }),
                        )
                        .when(is_unread, |d| {
                            d.child(
                                div()
                                    .size(px(space::S2U))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(rgb(palette.nara_mine())),
                            )
                        })
                        .child(
                            div()
                                .id(("sidebar-pinned-unpin-btn", ix))
                                .size(px(component_size::CONTROL_MD))
                                .flex_shrink_0()
                                .rounded(px(radius::MD))
                                .focusable()
                                .tab_index(0)
                                .focus(|s| s.bg(rgba(palette.hov)))
                                .hover(|s| s.bg(rgba(palette.hov)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                                    if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                        cx.stop_propagation();
                                        this.request_toggle_pin(sid_pin_key.clone(), false, cx);
                                    }
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.request_toggle_pin(sid_pin.clone(), false, cx);
                                }))
                                .child(icon_svg(
                                    IconName::Pin,
                                    component_size::ICON_MD,
                                    Hsla::from(rgb(palette.fg2)),
                                )),
                        );
                    flat_nav = flat_nav.child(reveal.wrap_if(is_active, row));
                }
            }
        }

        let bots_lang = self.display_lang;
        let on_add_bot_header = on_add_bot.clone();
        flat_nav = flat_nav.child(probe_single_child(
            self.layout_probe.clone(),
            "sidebar-bots-header",
            div()
                .id("sidebar-bots-header")
                .w_full()
                .flex_shrink_0()
                .mt(px(density.section_top_margin_px))
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child(bots_lang.text("봇", "Bots")),
                )
                .child(
                    div()
                        .id("sidebar-add-bot-btn")
                        .tab_index(0)
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(palette.hov)).text_color(rgb(palette.fg)))
                        .focus(|s| s.bg(rgba(palette.sel)).text_color(rgb(palette.fg)))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .on_click(move |_, _, _| on_add_bot_header())
                        .child(icon_svg(
                            IconName::Plus,
                            component_size::ICON_SM,
                            Hsla::from(rgb(palette.fg3)),
                        ))
                        .child(UiCopyKey::ShellNewBot.text(bots_lang)),
                ),
        ));

        {
            let mut bot_grid_rows: Vec<Vec<AnyElement>> = Vec::new();
            let mut current_row: Vec<AnyElement> = Vec::new();
            let flush_cell =
                |cell: AnyElement, rows: &mut Vec<Vec<AnyElement>>, cur: &mut Vec<AnyElement>| {
                    cur.push(cell);
                    if cur.len() == 4 {
                        rows.push(std::mem::take(cur));
                    }
                };
            for (ix, bot) in self.bots.iter().enumerate() {
                let is_active = matches!(&self.active_selection, SidebarSelection::Bot(id) if id == &bot.bot_id);
                let is_menu_target = matches!(
                    &self.sidebar_context_menu,
                    Some(SidebarContextMenu::Bot { bot_id, .. }) if bot_id == &bot.bot_id
                );
                let live_badge = bot_live_status_badge(bot)
                    .map(|b| calm_badge_when_disconnected(b, self.connected));
                let is_halted = bot.paused || bot.estopped;
                let has_unread = !is_halted
                    && live_badge
                        .as_ref()
                        .is_some_and(|b| matches!(b.tone, StatusTone::Needs | StatusTone::Running));
                let bot_id = bot.bot_id.clone();
                let bot_id_ctx = bot.bot_id.clone();
                let bot_id_key = bot.bot_id.clone();
                let bot_id_bounds = bot.bot_id.clone();
                let bot_cell_bounds_for_key = Rc::clone(&self.bot_cell_bounds);
                let bot_cell_bounds_for_paint = Rc::clone(&self.bot_cell_bounds);
                let bot_id_enter = bot.bot_id.clone();
                let on_bot = self.callbacks.on_select_bot.clone();
                let seed = bot
                    .avatar_seed
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(bot.bot_id.as_str());
                let resolved = resolve_bot_avatar(
                    bot.avatar_seed.as_deref(),
                    &bot.bot_id,
                    palette.agents.len(),
                );
                let face = if matches!(resolved, ResolvedBotAvatar::Custom(_)) {
                    render_resolved_bot_avatar(
                        &resolved,
                        palette,
                        None,
                        component_size::CONTROL_MD,
                        palette.sunk,
                    )
                    .into_any_element()
                } else {
                    crate::ui_components::nara::nara_bot_face(
                        seed,
                        component_size::CONTROL_MD,
                        palette,
                    )
                    .into_any_element()
                };
                let avatar_slot = div()
                    .relative()
                    .size(px(component_size::CONTROL_MD))
                    .flex_shrink_0()
                    .child(face)
                    .when(is_halted || has_unread, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(nara_layout::ZERO_PX))
                                .right(px(nara_layout::ZERO_PX))
                                .size(px(space::S2U))
                                .rounded_full()
                                .bg(rgb(if is_halted {
                                    palette.failed
                                } else {
                                    palette.nara_mine()
                                }))
                                .border(px(border::THICK))
                                .border_color(palette.sidebar_bg()),
                        )
                    });
                let cell = div()
                    .id(("sidebar-bot", ix))
                    .tab_index(0)
                    .w_full()
                    .min_w(px(nara_layout::ZERO_PX))
                    .py(px(space::S2U))
                    .px(px(space::S1U))
                    .rounded(px(radius::MD))
                    .border_1()
                    .border_color(if is_menu_target {
                        rgb(palette.ring).into()
                    } else if is_active {
                        rgba(palette.line2).into()
                    } else {
                        crate::theme::transparent()
                    })
                    .bg(if is_active {
                        rgba(palette.sel)
                    } else {
                        crate::theme::transparent()
                    })
                    .hover(|s| s.bg(rgba(palette.hov)))
                    .active(|s| s.bg(rgba(palette.sel)))
                    .focus(|s| s.border_color(rgb(palette.ring)))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::S1U))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_bot_context_menu(bot_id_ctx.clone(), ev.position, window, cx);
                        }),
                    )
                    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                        let key = ev.keystroke.key.as_str();
                        let open_menu = (ev.keystroke.modifiers.shift && key == "f10")
                            || key == "contextmenu"
                            || key == "apps";
                        if open_menu {
                            cx.stop_propagation();
                            window.prevent_default();
                            let pos = bot_cell_bounds_for_key
                                .borrow()
                                .get(&bot_id_key)
                                .copied()
                                .map(|b| gpui::point(b.left(), b.bottom() + px(space::S1U)))
                                .unwrap_or_else(|| gpui::point(px(space::S4U), px(space::S8U)));
                            this.open_bot_context_menu(bot_id_key.clone(), pos, window, cx);
                        } else if matches!(key, "enter" | "space") {
                            cx.stop_propagation();
                            window.prevent_default();
                            (this.callbacks.on_select_bot)(bot_id_enter.clone());
                        }
                    }))
                    .on_click(move |_, _, _| on_bot(bot_id.clone()))
                    .child(avatar_slot)
                    .child(SidebarEllipsisLabel {
                        text: bot.title.clone().into(),
                        font_size: type_scale::XS2,
                        line_height: type_scale::LH_XS2,
                        font_weight: FontWeight::NORMAL,
                        color: Hsla::from(rgb(if is_active { palette.fg } else { palette.fg2 })),
                        centered: true,
                        probe: if ix == 0 {
                            self.layout_probe
                                .clone()
                                .map(|p| (p, "sidebar-bot-0-label"))
                        } else if ix == 1 {
                            self.layout_probe
                                .clone()
                                .map(|p| (p, "sidebar-bot-1-label"))
                        } else {
                            None
                        },
                    });
                let wrapped = if ix == 0 {
                    let probe = self.layout_probe.clone();
                    let bounds_map = Rc::clone(&bot_cell_bounds_for_paint);
                    let bid_paint = bot_id_bounds.clone();
                    let inner = reveal.wrap_if_flex(is_active, cell);
                    div()
                        .flex_1()
                        .min_w_0()
                        .on_children_prepainted(move |children, _, _| {
                            if let Some(bounds) = children.first().copied() {
                                bounds_map.borrow_mut().insert(bid_paint.clone(), bounds);
                                if let Some(probe) = probe.as_ref()
                                    && let Ok(mut map) = probe.lock()
                                {
                                    map.insert("sidebar-bot-0", bounds);
                                }
                            }
                        })
                        .child(inner)
                        .into_any_element()
                } else {
                    let bounds_map = Rc::clone(&bot_cell_bounds_for_paint);
                    let bid_paint = bot_id_bounds.clone();
                    div()
                        .flex_1()
                        .min_w_0()
                        .on_children_prepainted(move |children, _, _| {
                            if let Some(bounds) = children.first().copied() {
                                bounds_map.borrow_mut().insert(bid_paint.clone(), bounds);
                            }
                        })
                        .child(reveal.wrap_if_flex(is_active, cell))
                        .into_any_element()
                };
                flush_cell(wrapped, &mut bot_grid_rows, &mut current_row);
            }
            if !current_row.is_empty() {
                while current_row.len() < 4 {
                    current_row.push(div().flex_1().min_w_0().into_any_element());
                }
                bot_grid_rows.push(current_row);
            }
            let mut grid = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(space::S1U));
            for row_cells in bot_grid_rows {
                grid = grid.child(
                    div()
                        .w_full()
                        .flex()
                        .items_start()
                        .gap(px(space::S1U))
                        .children(row_cells),
                );
            }
            flat_nav = flat_nav.child(grid);
        }

        if !self.rooms.is_empty() {
            let show_create_room = should_show_create_group_room_button(&self.bots);
            let on_create_room = self.callbacks.on_create_room.clone();
            flat_nav = flat_nav.child(render_collapsible_section_header(
                CollapsibleSectionHeaderSpec {
                    toggle_id: "sidebar-rooms-section-toggle",
                    action_id: "sidebar-create-room-btn",
                    title: "그룹 대화",
                    count: self.rooms.len(),
                    always_show_count: false,
                    collapsed: self.rooms_section_collapsed,
                    show_action: show_create_room,
                    top_margin_px: density.section_top_margin_px,
                    header_probe_key: "sidebar-rooms-header",
                    toggle_probe_key: "sidebar-rooms-toggle",
                    title_probe_key: "sidebar-rooms-title",
                    count_probe_key: "sidebar-rooms-count",
                    action_probe_key: "sidebar-create-room-btn",
                },
                palette,
                self.layout_probe.clone(),
                cx.listener(|this, _, _, cx| {
                    this.toggle_rooms_section_collapse(cx);
                }),
                move |_, _, _| {
                    on_create_room();
                },
            ));

            if !self.rooms_section_collapsed {
                if self.rooms.is_empty() {
                    flat_nav = flat_nav.child(
                        div()
                            .flex_shrink_0()
                            .py(px(space::S1_5U))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg4))
                            .child("열린 그룹 대화가 없습니다"),
                    );
                } else {
                    let rooms_expanded = self.rooms_overflow_expanded
                        || self.active_room_past_limit(density.room_preview_limit) == Some(true);
                    let (visible_rooms, hidden_rooms) = visible_sidebar_section_items(
                        &self.rooms,
                        density.room_preview_limit,
                        rooms_expanded,
                    );
                    let visible_room_count = visible_rooms.len();
                    for (ix, room) in visible_rooms.iter().enumerate() {
                        let is_active = matches!(
                            &self.active_selection,
                            SidebarSelection::Room(id) if id == &room.room_id
                        );
                        let live_badge = calm_badge_when_disconnected(
                            room_live_status_badge(room),
                            self.connected,
                        );
                        let room_id = room.room_id.clone();
                        let on_room = self.callbacks.on_select_room.clone();
                        let member_avatars: Vec<(String, Option<String>)> = room
                            .member_avatars
                            .iter()
                            .map(|(bot_id, seed)| {
                                let resolved_seed = seed.clone().or_else(|| {
                                    self.bots
                                        .iter()
                                        .find(|b| &b.bot_id == bot_id)
                                        .and_then(|b| b.avatar_seed.clone())
                                });
                                (bot_id.clone(), resolved_seed)
                            })
                            .collect();
                        let is_last = ix + 1 == visible_room_count;
                        let row = render_sidebar_room_row(
                            SidebarRoomRowParams {
                                id: ("sidebar-room", ix),
                                label: room.name.clone(),
                                member_avatars: &member_avatars,
                                active: is_active,
                                badge: live_badge,
                                vertical_pad_px: density.row_vertical_pad_px,
                                probe: if ix == 0 {
                                    self.layout_probe.clone()
                                } else {
                                    None
                                },
                            },
                            palette,
                            move || on_room(room_id.clone()),
                        );
                        let row = reveal.wrap_if(is_active, row);
                        if ix == 0 || is_last {
                            let probe = self.layout_probe.clone();
                            flat_nav = flat_nav.child(
                                div()
                                    .w_full()
                                    .flex_shrink_0()
                                    .when_some(probe, |el, probe| {
                                        el.on_children_prepainted(move |children, _, _| {
                                            if let Some(bounds) = children.first().copied()
                                                && let Ok(mut map) = probe.lock()
                                            {
                                                if ix == 0 {
                                                    map.insert("sidebar-room-0", bounds);
                                                }
                                                if is_last {
                                                    map.insert("sidebar-room-last", bounds);
                                                }
                                            }
                                        })
                                    })
                                    .child(row),
                            );
                        } else {
                            flat_nav = flat_nav.child(row);
                        }
                    }
                    if hidden_rooms > 0
                        || (self.rooms_overflow_expanded
                            && self.rooms.len() > density.room_preview_limit)
                    {
                        flat_nav = flat_nav.child(render_sidebar_section_overflow_toggle(
                            "sidebar-rooms-overflow",
                            self.rooms_overflow_expanded,
                            hidden_rooms,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_rooms_overflow(cx);
                            }),
                        ));
                    }
                }
            }
        }

        let lang = self.display_lang;
        let on_open_projects = self.on_open_projects.clone();
        let add_project_btn = div()
            .id("sidebar-add-project-btn")
            .flex_shrink_0()
            .size(px(space::legacy::PX22))
            .rounded(px(radius::SM))
            .hover(|s| s.bg(rgba(palette.hov)))
            .active(|s| s.bg(rgba(palette.sel)))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(move |_, _, _| {
                on_add_project();
            })
            .child(icon_svg(
                IconName::Plus,
                component_size::ICON_SM,
                Hsla::from(rgb(palette.fg3)),
            ));
        flat_nav = flat_nav.child(
            div()
                .id("sidebar-projects-header")
                .w_full()
                .flex_shrink_0()
                .mt(px(density.section_top_margin_px))
                .px(px(space::S2U))
                .py(px(space::S1U))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id("sidebar-projects-title")
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .when_some(on_open_projects, |el, cb| {
                            el.cursor_pointer()
                                .hover(|s| s.text_color(rgb(palette.fg)))
                                .on_click(move |_, _, _| cb())
                        })
                        .child(lang.text("프로젝트", "Projects")),
                )
                .child(add_project_btn),
        );

        let projectless_sessions: Vec<TaskSessionItem> = filtered_sessions
            .iter()
            .filter(|s| {
                s.project_id
                    .as_deref()
                    .is_none_or(|pid| pid.trim().is_empty())
                    && !s.status.trim().eq_ignore_ascii_case("archived")
                    && !self.side_chat_session_ids.contains(&s.id)
                    && !pinned_session_ids.contains(&s.id)
            })
            .cloned()
            .collect();
        if !self.projects_section_collapsed && !self.projects.is_empty() {
            let active_sid = self.active_session_id.clone();
            let active_draft_pid = self.active_draft_project_id.clone();
            let waiting_session = self
                .shown_session
                .as_ref()
                .filter(|shown| !shown.scrolled)
                .map(|shown| shown.id.clone());
            let waiting_selection = reveal.needed.then(|| self.sidebar_reveal_key()).flatten();
            let geometry_key = (self.projects.len() > project_window::MIN_PROJECTS).then(|| {
                self.project_geometry_key(
                    (&waiting_session, &waiting_selection),
                    &pinned_sessions,
                    &pinned_session_ids,
                    &session_by_id,
                    projectless_sessions.len(),
                    window,
                )
            });
            let near_view = geometry_key
                .filter(|_| !self.row_focus_kept)
                .and_then(|key| {
                    self.project_window.near_view(
                        key,
                        &self.sidebar_scroll,
                        window.viewport_size().height,
                    )
                });
            let indexes = near_view
                .as_ref()
                .map_or(0..self.projects.len(), |near| near.indexes.clone());
            let built_projects = self.projects[indexes.clone()].to_vec();
            let mut blocks = Vec::with_capacity(built_projects.len());
            for (ix, project) in indexes.zip(&built_projects) {
                let is_active = matches!(&self.active_selection, SidebarSelection::Project(id) if id == &project.id);
                let is_collapsed = self.collapsed_projects.contains(&project.id);
                let overflow_expanded = self.expanded_overflow_projects.contains(&project.id);
                let unpinned_project_tasks: Vec<ProjectTaskSidebarItem> = project
                    .tasks
                    .iter()
                    .filter(|t| {
                        t.session_id
                            .as_deref()
                            .is_none_or(|sid| !pinned_session_ids.contains(sid))
                    })
                    .cloned()
                    .collect();
                let (visible_tasks, hidden_count) =
                    visible_project_tasks(&unpinned_project_tasks, overflow_expanded);
                let has_visible_active_child = !is_collapsed
                    && is_active
                    && visible_tasks.iter().any(|t| {
                        is_project_task_active(
                            t,
                            active_sid.as_deref(),
                            active_draft_pid.as_deref(),
                        )
                    });
                let live_badge = project_live_status_badge(project)
                    .map(|b| calm_badge_when_disconnected(b, self.connected));
                let pid = project.id.clone();
                let pid_for_toggle = project.id.clone();
                let pid_for_new_task = project.id.clone();
                let pid_for_delete = project.id.clone();
                let on_project = self.callbacks.on_select_project.clone();
                let on_new_task = self.callbacks.on_new_task_for_project.clone();

                let project_row = render_flat_entity_row(
                    ("sidebar-project", ix),
                    ("sidebar-project-toggle", ix),
                    ("sidebar-project-new-task", ix),
                    ("sidebar-project-delete", ix),
                    IconName::Folder,
                    None,
                    project.name.clone(),
                    is_active,
                    has_visible_active_child,
                    is_collapsed,
                    !unpinned_project_tasks.is_empty(),
                    live_badge,
                    palette,
                    cx.listener(move |_this, _, _, _cx| {
                        on_project(pid.clone());
                    }),
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_project_collapse(&pid_for_toggle, cx);
                    }),
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.expand_project(&pid_for_new_task, cx);
                        on_new_task(pid_for_new_task.clone());
                    }),
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.handle_project_delete_click(&pid_for_delete, cx);
                    }),
                );
                let awaiting_active_child = is_active
                    && (active_sid.is_some() || active_draft_pid.as_deref() == Some(&project.id))
                    && !project.tasks.iter().any(|t| {
                        is_project_task_active(
                            t,
                            active_sid.as_deref(),
                            active_draft_pid.as_deref(),
                        )
                    });
                let project_row = if awaiting_active_child {
                    reveal.wrap_fallback_if(true, project_row)
                } else {
                    reveal.wrap_if(is_active && !has_visible_active_child, project_row)
                };
                let row = if ix == 0 {
                    probe_single_child(self.layout_probe.clone(), "sidebar-project-0", project_row)
                        .into_any_element()
                } else {
                    project_row.into_any_element()
                };
                let mut block = project_window::Block { row, tasks: None };

                if !is_collapsed && !unpinned_project_tasks.is_empty() {
                    let mut child_stack = div()
                        .ml(px(space::S4U))
                        .mt(px(space::S0_5U))
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U));

                    for task in visible_tasks {
                        let task_active = is_active
                            && is_project_task_active(
                                task,
                                active_sid.as_deref(),
                                active_draft_pid.as_deref(),
                            );
                        let can_pin = self.can_pin_task(task, &session_by_id);
                        let is_unread = task
                            .session_id
                            .as_deref()
                            .is_some_and(|sid| self.unread_session_ids.contains(sid))
                            && !task_active;
                        let row = render_sidebar_project_task_row(
                            task,
                            task_active,
                            is_unread,
                            can_pin,
                            palette,
                            cx,
                        );
                        let shown = self
                            .shown_session
                            .as_mut()
                            .filter(|shown| task.session_id.as_deref() == Some(shown.id.as_str()));
                        child_stack = child_stack.child(match shown {
                            Some(shown) => {
                                let row = probe_single_child(
                                    self.layout_probe.clone(),
                                    "sidebar-shown-task",
                                    row,
                                );
                                if std::mem::replace(&mut shown.scrolled, true) {
                                    reveal.wrap_if(task_active, row)
                                } else {
                                    reveal.reveal_wrapper(row)
                                }
                            }
                            None => reveal.wrap_if(task_active, row),
                        });
                    }

                    if unpinned_project_tasks.len() > SIDEBAR_TASK_PREVIEW_LIMIT {
                        let pid_for_overflow = project.id.clone();
                        let toggle_label = if overflow_expanded {
                            "접기".to_string()
                        } else {
                            format!("더 보기 (+{hidden_count})")
                        };
                        child_stack = child_stack.child(
                            div()
                                .id(("sidebar-project-overflow", ix))
                                .w_full()
                                .flex_shrink_0()
                                .rounded(px(radius::SM))
                                .py(px(space::S1U))
                                .px(px(space::S2U))
                                .hover(|s| s.bg(rgba(palette.hov)))
                                .active(|s| s.bg(rgba(palette.sel)))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_project_overflow(&pid_for_overflow, cx);
                                }))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg4))
                                .child(toggle_label),
                        );
                    }

                    block.tasks = Some(child_stack);
                }
                blocks.push(block);
            }
            let session_revealed = waiting_session.is_some()
                && self.shown_session.as_ref().is_some_and(|s| s.scrolled);
            let revealing =
                session_revealed || reveal.emitted.get() || reveal.fallback_emitted.get();
            flat_nav = if geometry_key.is_some() {
                flat_nav.child(self.project_window.list(
                    near_view,
                    geometry_key.filter(|_| !revealing),
                    &self.sidebar_scroll,
                    blocks,
                ))
            } else {
                flat_nav.children(project_window::rows(blocks))
            };
        }

        if !projectless_sessions.is_empty() {
            let lang = self.display_lang;
            flat_nav = flat_nav.child(
                div()
                    .id("sidebar-general-sessions-header")
                    .w_full()
                    .flex_shrink_0()
                    .mt(px(density.section_top_margin_px))
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_general_sessions_section_collapse(cx);
                    }))
                    .child(
                        div()
                            .id("sidebar-general-sessions-title")
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child(lang.text("대화", "Chats")),
                    )
                    .child(icon_svg(
                        if self.general_sessions_section_collapsed {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        },
                        component_size::ICON_SM,
                        Hsla::from(rgb(palette.fg4)),
                    )),
            );
            let active_sid = self.active_session_id.as_deref();
            for (ix, session) in if self.general_sessions_section_collapsed {
                &[][..]
            } else {
                &projectless_sessions[..]
            }
            .iter()
            .enumerate()
            {
                let is_active = active_sid == Some(session.id.as_str());
                let is_unread = self.unread_session_ids.contains(&session.id) && !is_active;
                let sid = session.id.clone();
                let sid_pin = session.id.clone();
                let sid_pin_key = session.id.clone();
                let sid_ctx = session.id.clone();
                let can_pin = self.is_session_item_pin_eligible(session);
                let on_select = self.callbacks.on_select_session.clone();
                let title = display_session_title_for_kind(&session.title, false);
                let row = div()
                    .id(("sidebar-general-session", ix))
                    .group("gen-row")
                    .w_full()
                    .min_h(px(component_size::CONTROL_MD))
                    .flex_shrink_0()
                    .pl(px(space::S2U))
                    .pr(px(space::S0_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::MD))
                    .bg(if is_active {
                        rgba(palette.sel)
                    } else {
                        crate::theme::transparent()
                    })
                    .hover(|s| s.bg(rgba(palette.hov)))
                    .active(|s| s.bg(rgba(palette.sel)))
                    .cursor_pointer()
                    .when(can_pin, |el| {
                        el.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.open_session_context_menu(
                                    sid_ctx.clone(),
                                    false,
                                    ev.position,
                                    window,
                                    cx,
                                );
                            }),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sidebar_context_menu = None;
                        this.unread_session_ids.remove(&sid);
                        this.active_session_id = Some(sid.clone());
                        on_select(sid.clone());
                        cx.notify();
                    }))
                    .flex()
                    .items_center()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::BODY))
                            .font_weight(if is_active || is_unread {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(rgb(if is_active { palette.fg } else { palette.fg2 }))
                            .child(title),
                    )
                    .when(is_unread, |d| {
                        d.child(
                            div()
                                .size(px(space::S2U))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(rgb(palette.nara_mine())),
                        )
                    })
                    .when(can_pin, |d| {
                        d.child(
                            div()
                                .id(("sidebar-general-pin-btn", ix))
                                .size(px(component_size::CONTROL_MD))
                                .flex_shrink_0()
                                .rounded(px(radius::MD))
                                .opacity(crate::theme::opacity::HIDDEN)
                                .group_hover("gen-row", |s| s.opacity(crate::theme::opacity::FULL))
                                .focusable()
                                .tab_index(0)
                                .focus(|s| {
                                    s.opacity(crate::theme::opacity::FULL).bg(rgba(palette.hov))
                                })
                                .hover(|s| {
                                    s.opacity(crate::theme::opacity::FULL).bg(rgba(palette.hov))
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                                    if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                        cx.stop_propagation();
                                        this.request_toggle_pin(sid_pin_key.clone(), true, cx);
                                    }
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.request_toggle_pin(sid_pin.clone(), true, cx);
                                }))
                                .child(icon_svg(
                                    IconName::Pin,
                                    component_size::ICON_MD,
                                    Hsla::from(rgb(palette.fg4)),
                                )),
                        )
                    });
                flat_nav = flat_nav.child(reveal.wrap_if(is_active, row));
            }
        }

        if reveal.emitted.get() {
            self.sidebar_revealed_for = self.sidebar_reveal_key();
        }
        if reveal.fallback_emitted.get() {
            self.sidebar_fallback_revealed_for = self.sidebar_reveal_key();
        }

        let region_probe = SidebarScrollRegionProbe {
            painted_offset_y: Rc::clone(&self.sidebar_painted_offset_y),
            layout_probe: self.layout_probe.clone(),
        };
        let body = match body_layout {
            SidebarBodyLayout::SplitScroll => render_fill_column_clip().child(nav_slot).child(
                render_sidebar_scroll_region(
                    "flat-sidebar-scroll",
                    &self.sidebar_scroll,
                    flat_nav,
                    palette,
                    region_probe,
                )
                .min_h(px(sidebar_scroll::LIST_MIN_HEIGHT_PX)),
            ),
            SidebarBodyLayout::SingleScroll => render_sidebar_scroll_region(
                "flat-sidebar-body-scroll",
                &self.sidebar_scroll,
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(nav_slot)
                    .child(flat_nav),
                palette,
                region_probe,
            ),
        };

        let ctx_menu = if self.external_context_menu {
            None
        } else {
            self.render_sidebar_context_menu(palette, window, cx)
        };

        root.child(body).child(footer).children(ctx_menu)
    }
}

impl TaskListPane {
    pub(crate) fn render_sidebar_context_menu(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        self.sidebar_context_menu.clone().map(|menu| {
            let lang = self.display_lang;
            let viewport = window.viewport_size();
            let viewport_h = f32::from(viewport.height);
            let inset = px(space::S2U);
            let (origin, content) = match menu {
                SidebarContextMenu::Session {
                    session_id,
                    pinned,
                    position,
                } => {
                    let next_pinned = !pinned;
                    let label = if pinned {
                        lang.text("고정 해제", "Unpin")
                    } else {
                        lang.text("고정", "Pin")
                    };
                    let shortcut = if cfg!(target_os = "macos") {
                        Some("⇧⌘P")
                    } else {
                        Some("Ctrl+Shift+P")
                    };
                    let pane_pin = cx.weak_entity();
                    let action: std::rc::Rc<dyn Fn(&mut Window, &mut App)> =
                        std::rc::Rc::new(move |window, cx| {
                            let sid = session_id.clone();
                            let _ = pane_pin.update(cx, |this, cx| {
                                this.close_sidebar_context_menu(window, true, cx);
                                this.request_toggle_pin(sid, next_pinned, cx);
                            });
                        });
                    let item = crate::selectable_text::context_menu_item_styled(
                        "sidebar-session-context-pin",
                        label,
                        shortcut,
                        true,
                        false,
                        palette,
                        action,
                    )
                    .track_focus(&self.sidebar_context_menu_focus)
                    .on_key_down(cx.listener(
                        |this, ev: &KeyDownEvent, window, cx| {
                            let ks = &ev.keystroke;
                            match ks.key.as_str() {
                                "escape" => {
                                    cx.stop_propagation();
                                    window.prevent_default();
                                    this.close_sidebar_context_menu(window, true, cx);
                                }
                                "tab"
                                    if !ks.modifiers.control
                                        && !ks.modifiers.alt
                                        && !ks.modifiers.platform =>
                                {
                                    cx.stop_propagation();
                                    window.prevent_default();
                                }
                                _ => {}
                            }
                        },
                    ));
                    let popover = crate::selectable_text::context_menu_scroll_container(
                        "sidebar-session-context-menu",
                        viewport_h,
                        &self.sidebar_context_menu_scroll,
                        palette,
                    )
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        let ks = &ev.keystroke;
                        match ks.key.as_str() {
                            "escape" => {
                                cx.stop_propagation();
                                window.prevent_default();
                                this.close_sidebar_context_menu(window, true, cx);
                            }
                            "tab"
                                if !ks.modifiers.control
                                    && !ks.modifiers.alt
                                    && !ks.modifiers.platform =>
                            {
                                cx.stop_propagation();
                                window.prevent_default();
                            }
                            _ => {}
                        }
                    }))
                    .child(item)
                    .into_any_element();
                    let menu_w = px(crate::selectable_text::CONTEXT_MENU_WIDTH_PX)
                        .min(viewport.width - inset - inset);
                    let clamped = crate::ui_components::choice_menu::clamp_popup_origin(
                        position,
                        viewport,
                        menu_w,
                        px(component_size::CONTROL_LG),
                    );
                    (clamped, popover)
                }
                SidebarContextMenu::Bot { bot_id, position } => {
                    let Some(bot) = self.bots.iter().find(|b| b.bot_id == bot_id).cloned() else {
                        return div()
                            .id("sidebar-session-context-backdrop")
                            .absolute()
                            .inset_0();
                    };
                    let items = self.build_bot_menu_items(&bot, cx);
                    let enabled = crate::ui_components::choice_menu::enabled_menu_indices(&items);
                    let selected = self
                        .bot_menu_index
                        .filter(|ix| enabled.contains(ix))
                        .or_else(|| enabled.first().copied());
                    let key_bot = bot.clone();
                    let pane_close = cx.weak_entity();
                    let on_close: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
                        let _ = pane_close.update(cx, |this, cx| {
                            this.close_sidebar_context_menu(window, true, cx);
                        });
                    });
                    let max_h = (viewport.height - inset - inset)
                        .min(px(crate::theme::settings_layout::MENU_HEIGHT));
                    let card_w = px(crate::theme::settings_layout::MENU_WIDTH)
                        .min(viewport.width - inset - inset);
                    let card = crate::ui_components::choice_menu::render_menu_card(
                        "sidebar-bot-context-menu",
                        items,
                        selected,
                        viewport.width,
                        max_h,
                        &self.sidebar_context_menu_scroll,
                        palette,
                        on_close,
                    )
                    .track_focus(&self.sidebar_context_menu_focus)
                    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                        let items = this.build_bot_menu_items(&key_bot, cx);
                        let enabled =
                            crate::ui_components::choice_menu::enabled_menu_indices(&items);
                        let ks = &ev.keystroke;
                        match ks.key.as_str() {
                            "escape" => {
                                cx.stop_propagation();
                                window.prevent_default();
                                this.close_sidebar_context_menu(window, true, cx);
                            }
                            "down" | "up" => {
                                cx.stop_propagation();
                                window.prevent_default();
                                this.bot_menu_index =
                                    crate::ui_components::choice_menu::moved_enabled(
                                        this.bot_menu_index,
                                        &enabled,
                                        ks.key.as_str() == "up",
                                    );
                                if let Some(ix) = this.bot_menu_index {
                                    this.sidebar_context_menu_scroll.scroll_to_item(ix);
                                }
                                cx.notify();
                            }
                            "tab"
                                if !ks.modifiers.control
                                    && !ks.modifiers.alt
                                    && !ks.modifiers.platform =>
                            {
                                cx.stop_propagation();
                                window.prevent_default();
                                this.bot_menu_index =
                                    crate::ui_components::choice_menu::moved_enabled(
                                        this.bot_menu_index,
                                        &enabled,
                                        ks.modifiers.shift,
                                    );
                                if let Some(ix) = this.bot_menu_index {
                                    this.sidebar_context_menu_scroll.scroll_to_item(ix);
                                }
                                cx.notify();
                            }
                            "home" => {
                                cx.stop_propagation();
                                window.prevent_default();
                                this.bot_menu_index = enabled.first().copied();
                                if let Some(ix) = this.bot_menu_index {
                                    this.sidebar_context_menu_scroll.scroll_to_item(ix);
                                }
                                cx.notify();
                            }
                            "end" => {
                                cx.stop_propagation();
                                window.prevent_default();
                                this.bot_menu_index = enabled.last().copied();
                                if let Some(ix) = this.bot_menu_index {
                                    this.sidebar_context_menu_scroll.scroll_to_item(ix);
                                }
                                cx.notify();
                            }
                            "enter" | "space" => {
                                cx.stop_propagation();
                                window.prevent_default();
                                if let Some(ix) = this
                                    .bot_menu_index
                                    .filter(|ix| enabled.contains(ix))
                                    .or_else(|| enabled.first().copied())
                                    && let Some(
                                        crate::ui_components::choice_menu::MenuItem::Action {
                                            disabled: false,
                                            action,
                                            ..
                                        },
                                    ) = items.get(ix)
                                {
                                    let action = action.clone();
                                    this.close_sidebar_context_menu(window, true, cx);
                                    window.defer(cx, move |window, cx| {
                                        action(window, cx);
                                    });
                                }
                            }
                            _ => {}
                        }
                    }))
                    .into_any_element();
                    let clamped = crate::ui_components::choice_menu::clamp_popup_origin(
                        position,
                        viewport,
                        card_w,
                        max_h.min(px(crate::theme::dim::legacy::D360)),
                    );
                    (clamped, card)
                }
            };
            #[cfg(any(test, feature = "test-support"))]
            let menu_probe = self.bot_menu_bounds_probe.clone();
            let backdrop = div()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_sidebar_context_menu(window, false, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, window, cx| {
                        this.close_sidebar_context_menu(window, false, cx);
                    }),
                )
                .child(div().absolute().top(origin.y).left(origin.x).child(content));
            #[cfg(any(test, feature = "test-support"))]
            let backdrop = backdrop.when_some(menu_probe, |el, probe| {
                el.on_children_prepainted(move |children, window, _| {
                    if let Some(card) = children.first().copied()
                        && let Ok(mut slot) = probe.lock()
                    {
                        *slot = Some((card, window.content_mask().bounds));
                    }
                })
            });
            backdrop.id("sidebar-session-context-backdrop")
        })
    }
}

struct SidebarScrollRegionProbe {
    painted_offset_y: Rc<Cell<Option<Pixels>>>,
    layout_probe: Option<crate::bots_pane::LayoutProbe>,
}

fn render_sidebar_scroll_region(
    id: &'static str,
    scroll: &ScrollHandle,
    content: impl IntoElement,
    palette: &'static ThemePalette,
    region_probe: SidebarScrollRegionProbe,
) -> gpui::Div {
    let SidebarScrollRegionProbe {
        painted_offset_y,
        layout_probe: probe,
    } = region_probe;
    let fade_scroll = scroll.clone();
    let thumb_scroll = scroll.clone();
    let thumb_probe = probe.clone();
    let fade_edges = crate::ui_components::nara::scroll_fade_edges(
        (-f32::from(fade_scroll.offset().y)).max(0.0),
        f32::from(fade_scroll.bounds().size.height + fade_scroll.max_offset().height),
        f32::from(fade_scroll.bounds().size.height),
    );
    let fade_overlays = crate::ui_components::nara::render_scroll_fade_overlay_with_heights(
        fade_edges,
        nara_layout::SIDEBAR_TOP_FADE_HEIGHT_PX,
        nara_layout::SIDEBAR_BOTTOM_FADE_HEIGHT_PX,
        palette.sidebar_bg_hex(),
    );
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .when_some(probe, |el, probe| {
            el.on_children_prepainted(move |children, window, _| {
                if let Some(bounds) = children.first().copied()
                    && let Ok(mut map) = probe.lock()
                {
                    map.insert("sidebar-scroll-region", bounds);
                    map.insert("sidebar-scroll-region-clip", window.content_mask().bounds);
                }
            })
        })
        .child(crate::ui_components::render_block_scroll_viewport(
            id, scroll, content,
        ))
        .children(fade_overlays)
        .child(
            canvas(
                move |track, _, _| {
                    let thumb = sidebar_scrollbar_thumb(
                        track,
                        thumb_scroll.bounds().size.height,
                        thumb_scroll.max_offset().height,
                        painted_offset_y
                            .take()
                            .unwrap_or_else(|| thumb_scroll.offset().y),
                    );
                    if let Some(probe) = thumb_probe.as_ref()
                        && let Ok(mut map) = probe.lock()
                    {
                        match thumb {
                            Some(bounds) => {
                                map.insert("sidebar-scrollbar-thumb", bounds);
                            }
                            None => {
                                map.remove("sidebar-scrollbar-thumb");
                            }
                        }
                    }
                    thumb
                },
                move |_, _, _, _| {},
            )
            .absolute()
            .top(px(sidebar_scroll::SCROLLBAR_INSET_PX))
            .bottom(px(sidebar_scroll::SCROLLBAR_INSET_PX))
            .right(px(sidebar_scroll::SCROLLBAR_INSET_PX))
            .w(px(sidebar_scroll::SCROLLBAR_WIDTH_PX)),
        )
}

pub(crate) fn render_primary_sidebar_row(
    id: &'static str,
    icon: IconName,
    label: impl Into<SharedString>,
    active: bool,
    badge: Option<(String, StatusTone)>,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    render_primary_sidebar_row_with_shortcut(id, icon, label, active, badge, None, palette)
}

pub(crate) fn render_primary_sidebar_row_with_shortcut(
    id: &'static str,
    icon: IconName,
    label: impl Into<SharedString>,
    active: bool,
    badge: Option<(String, StatusTone)>,
    shortcut: Option<&'static str>,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    let icon_color = if active {
        rgb(palette.fg)
    } else {
        rgb(palette.fg3)
    };
    let mut row = div()
        .id(id)
        .relative()
        .w_full()
        .flex_shrink_0()
        .h(px(component_size::CONTROL_MD))
        .px(px(space::S2U))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .cursor_pointer()
        .bg(if active {
            rgba(palette.sel)
        } else {
            crate::theme::transparent()
        })
        .hover(|s| s.bg(rgba(palette.hov)))
        .active(|s| s.bg(rgba(palette.sel)))
        .focus(|s| s.bg(rgba(palette.sel)))
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(space::S3U))
                .min_w_0()
                .child(
                    div()
                        .size(px(component_size::ICON_LG))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_svg(
                            icon,
                            component_size::ICON_MD,
                            Hsla::from(icon_color),
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if active {
                            rgb(palette.fg)
                        } else if badge
                            .as_ref()
                            .is_some_and(|(_, tone)| *tone == StatusTone::Needs)
                        {
                            rgb(palette.fg2)
                        } else {
                            rgb(palette.fg3)
                        })
                        .child(label.into()),
                ),
        );

    if let Some((count_text, tone)) = badge {
        #[cfg(all(unix, feature = "test-support"))]
        if id == "sidebar-nav-confirm" {
            crate::scenarios::state_journey_real_server::live_approval::badge(&count_text);
        }
        let count_color = rgb(palette.tone_hex(tone));
        let is_needs = tone == StatusTone::Needs;
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S1U))
                .text_size(px(type_scale::UI))
                .font_weight(if is_needs {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(count_color)
                .child(count_text),
        );
    } else if let Some(hint) = shortcut {
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .child(hint),
        );
    }

    row
}

fn probe_single_child(
    probe: Option<crate::bots_pane::LayoutProbe>,
    key: &'static str,
    child: impl IntoElement,
) -> gpui::Div {
    div()
        .w_full()
        .flex_shrink_0()
        .when_some(probe, |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.first().copied()
                    && let Ok(mut map) = probe.lock()
                {
                    map.insert(key, bounds);
                }
            })
        })
        .child(child)
}

struct CollapsibleSectionHeaderSpec {
    toggle_id: &'static str,
    action_id: &'static str,
    title: &'static str,
    count: usize,
    always_show_count: bool,
    collapsed: bool,
    show_action: bool,
    top_margin_px: f32,
    header_probe_key: &'static str,
    toggle_probe_key: &'static str,
    title_probe_key: &'static str,
    count_probe_key: &'static str,
    action_probe_key: &'static str,
}

fn render_collapsible_section_header(
    spec: CollapsibleSectionHeaderSpec,
    palette: &'static ThemePalette,
    probe: Option<crate::bots_pane::LayoutProbe>,
    on_toggle: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_action: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Div {
    let action_btn = div()
        .id(spec.action_id)
        .flex_shrink_0()
        .size(px(space::legacy::PX22))
        .rounded(px(radius::legacy::R6))
        .hover(|s| s.bg(rgb(palette.s2)))
        .active(|s| s.bg(rgb(palette.s3)))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_click(on_action)
        .child(icon_svg(
            IconName::Plus,
            component_size::ICON_SM,
            Hsla::from(rgb(palette.fg3)),
        ));
    render_collapsible_section_header_with_action(spec, palette, probe, on_toggle, action_btn)
}

fn render_collapsible_section_header_with_action(
    spec: CollapsibleSectionHeaderSpec,
    palette: &'static ThemePalette,
    probe: Option<crate::bots_pane::LayoutProbe>,
    on_toggle: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    action_btn: gpui::Stateful<gpui::Div>,
) -> gpui::Div {
    let chevron_icon = if spec.collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };
    let count_label = if spec.always_show_count {
        Some(format!("· {}", spec.count))
    } else {
        sidebar_section_collapsed_count_label(spec.collapsed, spec.count)
    };

    let toggle_probe = probe.clone();
    let title_key = spec.title_probe_key;
    let count_key = spec.count_probe_key;
    let mut toggle = div()
        .when_some(toggle_probe, |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = probe.lock() {
                    if let Some(b) = children.get(1).copied() {
                        map.insert(title_key, b);
                    }
                    if let Some(b) = children.get(2).copied() {
                        map.insert(count_key, b);
                    } else {
                        map.remove(count_key);
                    }
                }
            })
        })
        .id(spec.toggle_id)
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .py(px(space::S0_5U))
        .pr(px(space::S1U))
        .rounded(px(radius::SM))
        .hover(|s| s.bg(palette.sidebar_hover_bg()))
        .active(|s| s.bg(palette.sidebar_active_bg()))
        .cursor_pointer()
        .on_click(on_toggle)
        .child(
            div()
                .size(px(space::legacy::PX18))
                .flex_shrink_0()
                .rounded(px(radius::XS))
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg(chevron_icon, 11.0, Hsla::from(rgb(palette.fg3)))),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg4))
                .child(spec.title),
        );

    if let Some(label) = count_label {
        toggle = toggle.child(
            div()
                .flex_shrink_0()
                .px(px(space::legacy::PX5_5))
                .py(px(space::legacy::PX1))
                .rounded_full()
                .bg(rgba(palette.hov))
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(label),
        );
    }

    let header_children_probe = probe.clone();
    let toggle_key = spec.toggle_probe_key;
    let action_key = spec.action_probe_key;
    let header = div()
        .when_some(header_children_probe, |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = probe.lock() {
                    if let Some(b) = children.first().copied() {
                        map.insert(toggle_key, b);
                    }
                    if let Some(b) = children.get(1).copied() {
                        map.insert(action_key, b);
                    }
                }
            })
        })
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .mt(px(spec.top_margin_px))
        .mb(px(space::S1U))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S1_5U))
        .child(toggle)
        .when(spec.show_action, |d| d.child(action_btn));

    probe_single_child(probe, spec.header_probe_key, header)
}

fn render_sidebar_section_overflow_toggle(
    id: &'static str,
    overflow_expanded: bool,
    hidden_count: usize,
    palette: &'static ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let label = if overflow_expanded {
        "접기".to_string()
    } else {
        format!("더 보기 (+{hidden_count})")
    };
    div()
        .id(id)
        .w_full()
        .flex_shrink_0()
        .rounded(px(radius::SM))
        .py(px(space::S1U))
        .px(px(space::S2_5U))
        .hover(|s| s.bg(palette.sidebar_hover_bg()))
        .active(|s| s.bg(palette.sidebar_active_bg()))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(on_click)
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg4))
        .whitespace_nowrap()
        .child(label)
}

struct SidebarRoomRowParams<'a> {
    id: (&'static str, usize),
    label: String,
    member_avatars: &'a [(String, Option<String>)],
    active: bool,
    badge: ProjectLiveBadge,
    vertical_pad_px: f32,
    probe: Option<crate::bots_pane::LayoutProbe>,
}

fn render_sidebar_room_row(
    params: SidebarRoomRowParams<'_>,
    palette: &'static ThemePalette,
    on_click: impl Fn() + 'static,
) -> gpui::Stateful<gpui::Div> {
    let badge_color = rgb(palette.tone_hex(params.badge.tone));
    let ground_hex = if params.active {
        match palette.mode {
            ThemeMode::Dark => palette.s2,
            ThemeMode::Light => palette.s1,
        }
    } else {
        palette.sunk
    };
    let resolved_avatars: Vec<ResolvedBotAvatar> = params
        .member_avatars
        .iter()
        .take(3)
        .map(|(bot_id, seed)| resolve_bot_avatar(seed.as_deref(), bot_id, palette.agents.len()))
        .collect();
    let room_seed_refs: Vec<String> = params
        .member_avatars
        .iter()
        .take(3)
        .map(|(bot_id, seed)| {
            seed.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(bot_id.as_str())
                .to_string()
        })
        .collect();
    let has_custom_avatar = resolved_avatars
        .iter()
        .any(|av| matches!(av, ResolvedBotAvatar::Custom(_)));
    let room_seed_slices: Vec<&str> = room_seed_refs.iter().map(String::as_str).collect();
    let pip_hex = matches!(
        params.badge.tone,
        StatusTone::Running | StatusTone::Needs | StatusTone::Done | StatusTone::Failed
    )
    .then(|| palette.tone_hex(params.badge.tone));
    let row_probe = params.probe.clone();
    let left_probe = params.probe;
    div()
        .when_some(row_probe, |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = probe.lock() {
                    if let Some(b) = children.first().copied() {
                        map.insert("sidebar-room-0-left", b);
                    }
                    if let Some(b) = children.get(1).copied() {
                        map.insert("sidebar-room-0-trailing", b);
                    }
                }
            })
        })
        .id(params.id)
        .tab_index(0)
        .relative()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S2_5U))
        .py(px(params.vertical_pad_px))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S1_5U))
        .cursor_pointer()
        .bg(if params.active {
            palette.sidebar_active_bg()
        } else {
            crate::theme::transparent()
        })
        .hover(|s| s.bg(palette.sidebar_hover_bg()))
        .active(|s| s.bg(palette.sidebar_active_bg()))
        .focus(|s| s.bg(palette.sidebar_active_bg()))
        .on_click(move |_, _, _| on_click())
        .child(
            div()
                .when_some(left_probe, |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Some(b) = children.get(1).copied()
                            && let Ok(mut map) = probe.lock()
                        {
                            map.insert("sidebar-room-0-title", b);
                        }
                    })
                })
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w(px(nara_layout::ZERO_PX))
                        .flex_1()
                        .overflow_hidden()
                        .pr(px(space::S0_5U))
                        .text_size(px(type_scale::BODY))
                        .font_weight(if params.active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if params.active {
                            rgb(palette.fg)
                        } else if matches!(params.badge.tone, StatusTone::Needs) {
                            rgb(palette.fg2)
                        } else {
                            rgb(palette.fg3)
                        })
                        .truncate()
                        .child(params.label),
                )
                .child(if has_custom_avatar {
                    render_composite_group_avatar(
                        &resolved_avatars,
                        palette,
                        pip_hex,
                        component_size::GROUP_AVATAR_SM,
                        ground_hex,
                    )
                    .flex_shrink_0()
                    .into_any_element()
                } else {
                    crate::ui_components::nara::nara_group_faces_with_status(
                        &room_seed_slices,
                        component_size::GROUP_AVATAR_SM,
                        pip_hex,
                        ground_hex,
                        palette,
                    )
                    .into_any_element()
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(badge_color)
                .whitespace_nowrap()
                .child(params.badge.label),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_flat_entity_row(
    id: (&'static str, usize),
    toggle_id: (&'static str, usize),
    new_task_id: (&'static str, usize),
    delete_id: (&'static str, usize),
    icon: IconName,
    icon_tint: Option<gpui::Rgba>,
    label: String,
    active: bool,
    child_active: bool,
    collapsed: bool,
    has_tasks: bool,
    badge: Option<ProjectLiveBadge>,
    palette: &'static ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_toggle_collapse: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_new_task: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_delete: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let row_highlighted = active && !child_active;
    let (_, danger_bg, _) = danger_pill_colors(palette);
    let icon_color = icon_tint.unwrap_or_else(|| {
        if active {
            rgb(palette.fg)
        } else {
            rgb(palette.fg4)
        }
    });
    div()
        .id(id)
        .group("proj-row")
        .relative()
        .w_full()
        .min_h(px(component_size::CONTROL_MD))
        .flex_shrink_0()
        .px(px(space::S2U))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S1U))
        .cursor_pointer()
        .bg(if row_highlighted {
            rgba(palette.sel)
        } else {
            crate::theme::transparent()
        })
        .hover(|s| s.bg(rgba(palette.hov)))
        .active(|s| s.bg(rgba(palette.sel)))
        .on_click(on_click)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .when(has_tasks, |el| {
                    el.child(
                        div()
                            .id(toggle_id)
                            .size(px(space::legacy::PX18))
                            .flex_shrink_0()
                            .rounded(px(radius::SM))
                            .hover(|s| s.bg(rgba(palette.hov)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(on_toggle_collapse)
                            .child(icon_svg(
                                if collapsed {
                                    IconName::ChevronRight
                                } else {
                                    IconName::ChevronDown
                                },
                                component_size::ICON_SM,
                                Hsla::from(rgb(palette.fg4)),
                            )),
                    )
                })
                .child(
                    div()
                        .size(px(component_size::ICON_LG))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_svg(
                            icon,
                            component_size::ICON_MD,
                            Hsla::from(icon_color),
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if active { palette.fg } else { palette.fg4 }))
                        .child(label),
                ),
        )
        .when_some(badge, |el, b| {
            el.child(
                div()
                    .size(px(space::S1_5U))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(rgb(palette.tone_hex(b.tone))),
            )
        })
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S0_5U))
                .opacity(crate::theme::opacity::HIDDEN)
                .group_hover("proj-row", |s| s.opacity(crate::theme::opacity::FULL))
                .child(
                    div()
                        .id(new_task_id)
                        .size(px(space::legacy::PX22))
                        .flex_shrink_0()
                        .rounded(px(radius::SM))
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .active(|s| s.bg(rgba(palette.sel)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(on_new_task)
                        .child(icon_svg(
                            IconName::Plus,
                            component_size::ICON_SM,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                )
                .child(
                    div()
                        .id(delete_id)
                        .size(px(space::legacy::PX22))
                        .flex_shrink_0()
                        .rounded(px(radius::SM))
                        .hover(|s| s.bg(danger_bg))
                        .active(|s| s.bg(rgb(palette.s2)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(on_delete)
                        .child(icon_svg(
                            IconName::Trash,
                            component_size::ICON_SM,
                            Hsla::from(rgb(palette.fg4)),
                        )),
                ),
        )
}

fn sanitize_single_line_text(text: SharedString) -> SharedString {
    if !text.contains(['\r', '\n']) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if ch == '\r' || ch == '\n' {
            if !pending_space {
                out.push(' ');
                pending_space = true;
            }
        } else {
            out.push(ch);
            pending_space = false;
        }
    }
    SharedString::from(out)
}

struct SidebarEllipsisLabel {
    text: SharedString,
    font_size: f32,
    line_height: f32,
    font_weight: FontWeight,
    color: Hsla,
    centered: bool,
    probe: Option<(crate::bots_pane::LayoutProbe, &'static str)>,
}

impl IntoElement for SidebarEllipsisLabel {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for SidebarEllipsisLabel {
    type RequestLayoutState = ();
    type PrepaintState = gpui::ShapedLine;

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
        style.size.height = px(self.line_height).into();
        style.min_size.width = px(nara_layout::ZERO_PX).into();
        style.flex_shrink = 1.0;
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
        let mut font = window.text_style().font();
        font.weight = self.font_weight;
        let max_w = bounds.size.width.max(px(nara_layout::ZERO_PX));
        let (display, runs) = if max_w > px(nara_layout::ZERO_PX) {
            let sanitized = sanitize_single_line_text(self.text.clone());
            let mut runs = vec![TextRun {
                len: sanitized.len(),
                font: font.clone(),
                color: self.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let mut wrapper = cx.text_system().line_wrapper(font, px(self.font_size));
            let display = wrapper.truncate_line(sanitized, max_w, "…", &mut runs);
            (display, runs)
        } else {
            (SharedString::default(), Vec::new())
        };
        let line = window
            .text_system()
            .shape_line(display, px(self.font_size), &runs, None);
        if let Some((probe, key)) = self.probe.as_ref()
            && let Ok(mut map) = probe.lock()
        {
            let recorded_w = if max_w > px(nara_layout::ZERO_PX) {
                line.width.min(max_w)
            } else {
                px(nara_layout::ZERO_PX)
            };
            map.insert(
                key,
                Bounds::new(bounds.origin, size(recorded_w, px(self.line_height))),
            );
        }
        line
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        line: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let x = if self.centered {
            bounds.left() + ((bounds.size.width - line.width) * 0.5).max(px(nara_layout::ZERO_PX))
        } else {
            bounds.left()
        };
        let origin = point(x, bounds.top());
        let line_height = px(self.line_height);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            let _ = line.paint(origin, line_height, window, cx);
        });
    }
}

fn render_sidebar_project_task_row(
    task: &ProjectTaskSidebarItem,
    active: bool,
    is_unread: bool,
    can_pin: bool,
    palette: &'static ThemePalette,
    cx: &mut Context<TaskListPane>,
) -> gpui::Stateful<gpui::Div> {
    let danger_bg = palette.danger_bg();
    let row_id = SharedString::from(format!("sidebar-task-{}-{}", task.project_id, task.id));
    let delete_id = SharedString::from(format!(
        "sidebar-task-delete-{}-{}",
        task.project_id, task.id
    ));
    let task_pid = task.project_id.clone();
    let task_sid = task.session_id.clone();
    let task_is_draft = task.is_draft;

    let mut row = div()
        .id(row_id)
        .group("task-row")
        .tab_index(0)
        .relative()
        .w_full()
        .flex_shrink_0()
        .rounded(px(radius::SM))
        .py(px(space::S1_5U))
        .pl(px(space::S2U))
        .pr(px(space::S1_5U))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S1_5U))
        .cursor_pointer()
        .bg(if active {
            palette.sidebar_active_bg()
        } else {
            crate::theme::transparent()
        })
        .hover(|s| s.bg(palette.sidebar_hover_bg()))
        .active(|s| s.bg(palette.sidebar_active_bg()))
        .focus(|s| s.bg(palette.sidebar_active_bg()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .when_some(task_sid.clone().filter(|_| can_pin), |el, sid_ctx| {
            let is_pinned = is_session_pinned(task.pinned_at.as_deref());
            el.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_session_context_menu(
                        sid_ctx.clone(),
                        is_pinned,
                        ev.position,
                        window,
                        cx,
                    );
                }),
            )
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.active_selection = SidebarSelection::Project(task_pid.clone());
            if task_is_draft {
                this.active_session_id = None;
                this.active_draft_project_id = Some(task_pid.clone());
            } else if let Some(sid) = &task_sid {
                this.mark_session_read(sid);
                this.active_session_id = Some(sid.clone());
                this.active_draft_project_id = None;
            }
            (this.callbacks.on_select_project_task)(task_pid.clone(), task_sid.clone());
            cx.notify();
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(type_scale::BODY))
                        .font_weight(if active || is_unread {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            rgb(palette.fg)
                        } else if task.is_draft {
                            rgb(palette.fg2)
                        } else {
                            rgb(palette.fg3)
                        })
                        .child(task.title.clone()),
                ),
        );

    let mut trailing = div()
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .flex_shrink_0();

    if is_unread {
        trailing = trailing.child(
            div()
                .size(px(space::S2U))
                .flex_shrink_0()
                .rounded_full()
                .bg(rgb(palette.nara_mine())),
        );
    }

    if let Some(sid_pin) = task.session_id.clone().filter(|_| can_pin) {
        let sid_pin_key = sid_pin.clone();
        let is_pinned = is_session_pinned(task.pinned_at.as_deref());
        let pin_id =
            SharedString::from(format!("sidebar-task-pin-{}-{}", task.project_id, task.id));
        trailing = trailing.child(
            div()
                .id(pin_id)
                .size(px(component_size::CONTROL_MD))
                .flex_shrink_0()
                .rounded(px(radius::MD))
                .when(!is_pinned, |el| {
                    el.opacity(crate::theme::opacity::HIDDEN)
                        .group_hover("task-row", |s| s.opacity(crate::theme::opacity::FULL))
                })
                .focusable()
                .tab_index(0)
                .focus(|s| s.opacity(crate::theme::opacity::FULL).bg(rgba(palette.hov)))
                .hover(|s| s.opacity(crate::theme::opacity::FULL).bg(rgba(palette.hov)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                    if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        this.request_toggle_pin(sid_pin_key.clone(), !is_pinned, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.request_toggle_pin(sid_pin.clone(), !is_pinned, cx);
                }))
                .child(icon_svg(
                    IconName::Pin,
                    component_size::ICON_MD,
                    Hsla::from(rgb(if is_pinned { palette.fg2 } else { palette.fg4 })),
                )),
        );
    }

    match resolve_task_delete_action(task) {
        SidebarTaskDeleteAction::DiscardDraft {
            project_id: discard_pid,
        } => {
            trailing = trailing.child(
                div()
                    .id(delete_id)
                    .size(px(space::legacy::PX18))
                    .flex_shrink_0()
                    .rounded(px(radius::legacy::R4))
                    .hover(|s| s.bg(danger_bg))
                    .active(|s| s.bg(rgb(palette.s2)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        (this.callbacks.on_discard_draft)(discard_pid.clone());
                        cx.notify();
                    }))
                    .child(icon_svg(
                        IconName::Close,
                        10.5,
                        Hsla::from(rgb(palette.fg4)),
                    )),
            );
        }
        SidebarTaskDeleteAction::DeleteTask {
            project_id: del_pid,
            session_id: sid,
        } => {
            trailing = trailing.child(
                div()
                    .id(delete_id)
                    .size(px(space::legacy::PX18))
                    .flex_shrink_0()
                    .rounded(px(radius::legacy::R4))
                    .hover(|s| s.bg(danger_bg))
                    .active(|s| s.bg(rgb(palette.s2)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.handle_task_delete_click(&del_pid, &sid, cx);
                    }))
                    .child(icon_svg(
                        IconName::Trash,
                        10.5,
                        Hsla::from(rgb(palette.fg4)),
                    )),
            );
        }
        SidebarTaskDeleteAction::None => {}
    }

    row = row.child(trailing);
    row
}

fn render_empty_sidebar(
    has_query: bool,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    cx: &mut Context<TaskListPane>,
) -> gpui::Div {
    let (icon, title, helper) = if has_query {
        (
            IconName::Search,
            lang.text("검색에 맞는 결과가 없습니다", "No matching results"),
            lang.text(
                "다른 키워드로 검색하거나 필터를 지워 보세요.",
                "Try another keyword or clear your filters.",
            ),
        )
    } else {
        (
            IconName::Folder,
            lang.text("열린 작업이 없습니다", "No open tasks"),
            lang.text(
                "새 작업을 시작하면 이곳에 표시됩니다.",
                "Start a new task to see it here.",
            ),
        )
    };

    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(space::S2U))
        .px(px(space::S5U))
        .child(
            div()
                .size(px(component_size::CONTROL_MD))
                .rounded_full()
                .bg(rgb(palette.s1))
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg(icon, 15.0, Hsla::from(rgb(palette.fg4)))),
        )
        .child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child(title),
        )
        .child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .child(helper),
        )
        .child(if has_query {
            div()
                .id("tasks-empty-clear-filter")
                .mt(px(space::S1U))
                .px(px(space::S2_5U))
                .py(px(space::S1U))
                .rounded(px(radius::legacy::R6))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.clear_filter(cx);
                }))
                .child("필터 지우기")
        } else {
            div()
                .id("tasks-empty-new-session")
                .mt(px(space::S1U))
                .px(px(space::S2_5U))
                .py(px(space::S1U))
                .rounded(px(radius::legacy::R6))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, _| {
                    (this.callbacks.on_new_session)();
                }))
                .child("+ 새 작업")
        })
}

fn render_task_row(
    this: &TaskListPane,
    ix: usize,
    entry: &TaskEntry,
    is_selected: bool,
    active_sid: Option<&str>,
    palette: &'static ThemePalette,
    cx: &mut Context<TaskListPane>,
) -> gpui::Stateful<gpui::Div> {
    let show_run_reviewers =
        is_capability_available(this.capabilities.as_ref(), CapabilityId::AfParallelReview);
    let probe = if ix == 0 {
        this.layout_probe.clone()
    } else {
        None
    };
    let (title, subtitle, spec, qa_verdict, review_info, is_active, is_run, pin_meta) = match entry
    {
        TaskEntry::Run(run) => (
            run.run_id.clone(),
            clean_run_subtitle(run),
            badge_for_card_state(&run.card_state),
            run.qa_verdict,
            run.review.as_ref(),
            false,
            true,
            None,
        ),
        TaskEntry::Session(session) => {
            let can_pin = this.is_session_item_pin_eligible(session);
            let is_pinned = is_session_pinned(session.pinned_at.as_deref());
            (
                display_session_title(&session.title),
                None,
                session_status_spec(&session.status),
                None,
                None,
                active_sid == Some(session.id.as_str()),
                false,
                can_pin.then(|| (session.id.clone(), is_pinned)),
            )
        }
    };

    let highlighted = is_selected || is_active;
    let (show_live_indicator, effective_tone, effective_label) =
        sidebar_row_status_presentation(this.connected, spec.tone, spec.label);
    let status_hex = if !show_live_indicator && spec.tone == StatusTone::Running {
        palette.idle
    } else {
        palette.tone_hex(effective_tone)
    };
    let (badge_fg, badge_bg, badge_border) = palette.badge_colors(effective_tone);

    let card_bg = if is_active {
        rgb(palette.s2)
    } else if is_selected {
        rgb(palette.s1)
    } else {
        crate::theme::transparent()
    };
    let title_color = if highlighted {
        rgb(palette.fg)
    } else {
        rgb(palette.fg2)
    };

    let mut content = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(space::S0_5U))
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .overflow_hidden()
                .when(is_run, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S1U))
                            .rounded(px(radius::legacy::R4))
                            .bg(rgba(palette.line2))
                            .text_color(rgb(palette.fg3))
                            .text_size(px(type_scale::legacy::T12))
                            .child("작업"),
                    )
                })
                .when_some(qa_verdict, |d, verdict| {
                    let tone = match verdict {
                        OverallQaVerdict::Pass => StatusTone::Done,
                        OverallQaVerdict::Fail => StatusTone::Failed,
                        OverallQaVerdict::Blocked => StatusTone::Refusal,
                        OverallQaVerdict::Unknown | OverallQaVerdict::Queued => StatusTone::Idle,
                    };
                    let (qfg, qbg, qborder) = palette.badge_colors(tone);
                    d.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::legacy::PX5))
                            .py(px(space::legacy::PX1))
                            .rounded_full()
                            .bg(qbg)
                            .border_1()
                            .border_color(qborder)
                            .text_size(px(type_scale::legacy::T9_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(qfg)
                            .child(format!("QA {}", verdict.label())),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(if highlighted {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(title_color)
                        .child(title),
                ),
        );

    if let Some(sub) = subtitle {
        content = content.child(
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .text_size(px(type_scale::legacy::T12))
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_color(rgb(palette.fg4))
                .child(sub),
        );
    }

    if show_run_reviewers
        && let Some(rev_el) = crate::features::workflows::review_slots_panel::render_run_reviewers(
            review_info,
            palette,
        )
    {
        content = content.child(rev_el);
    }

    let probe_for_row = probe.clone();
    let probe_for_inner = probe;

    div()
        .when_some(probe_for_row, |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = probe.lock()
                    && let Some(b) = children.first().copied()
                {
                    map.insert("task-row-0-card", b);
                }
            })
        })
        .id(("task-row-wrap", ix))
        .h(px(space::S8U))
        .w_full()
        .pb(px(space::legacy::PX3))
        .child(
            div()
                .when_some(probe_for_inner, |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock() {
                            if let Some(b) = children.first().copied() {
                                map.insert("task-row-0-left", b);
                            }
                            if let Some(b) = children.get(1).copied() {
                                map.insert("task-row-0-badge", b);
                            }
                        }
                    })
                })
                .id(("task-row", ix))
                .group("filtered-task-row")
                .h_full()
                .w_full()
                .px(px(space::S2_5U))
                .rounded(px(radius::legacy::R8))
                .bg(card_bg)
                .hover(|s| s.bg(rgb(palette.s2)))
                .cursor_pointer()
                .when_some(pin_meta.clone(), |el, (sid_ctx, is_pinned)| {
                    el.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_session_context_menu(
                                sid_ctx.clone(),
                                is_pinned,
                                ev.position,
                                window,
                                cx,
                            );
                        }),
                    )
                })
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.filter_focused = false;
                    pane.activate_index(ix, cx);
                }))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .overflow_hidden()
                        .child(
                            div()
                                .size(px(space::legacy::PX7))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(rgb(status_hex)),
                        )
                        .child(content),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .when_some(pin_meta, |d, (sid_pin, is_pinned)| {
                            let sid_pin_key = sid_pin.clone();
                            d.child(
                                div()
                                    .id(("sidebar-filtered-pin-btn", ix))
                                    .size(px(space::legacy::PX18))
                                    .flex_shrink_0()
                                    .rounded(px(radius::legacy::R4))
                                    .when(!is_pinned, |el| {
                                        el.opacity(crate::theme::opacity::MUTED)
                                            .group_hover("filtered-task-row", |s| {
                                                s.opacity(crate::theme::opacity::HOVER)
                                            })
                                    })
                                    .focusable()
                                    .tab_index(0)
                                    .focus(|s| {
                                        s.opacity(crate::theme::opacity::HOVER).bg(rgb(palette.s2))
                                    })
                                    .hover(|s| {
                                        s.opacity(crate::theme::opacity::HOVER).bg(rgb(palette.s2))
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_key_down(cx.listener(
                                        move |this, ev: &KeyDownEvent, _, cx| {
                                            if matches!(
                                                ev.keystroke.key.as_str(),
                                                "enter" | "space"
                                            ) {
                                                cx.stop_propagation();
                                                this.request_toggle_pin(
                                                    sid_pin_key.clone(),
                                                    !is_pinned,
                                                    cx,
                                                );
                                            }
                                        },
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.request_toggle_pin(sid_pin.clone(), !is_pinned, cx);
                                    }))
                                    .child(icon_svg(
                                        IconName::Pin,
                                        space::S3U,
                                        Hsla::from(rgb(if is_pinned {
                                            palette.fg2
                                        } else {
                                            palette.fg4
                                        })),
                                    )),
                            )
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(space::S1_5U))
                                .py(px(space::S0_5U))
                                .rounded_full()
                                .bg(badge_bg)
                                .border_1()
                                .border_color(badge_border)
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(badge_fg)
                                .whitespace_nowrap()
                                .child(effective_label),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_runs_and_sessions_with_korean_ime_buffer() {
        let mut composer = ComposerBuffer::new();
        composer.replace_and_mark_text_in_range(None, "결", Some(1..1));
        composer.replace_text_in_range(None, "결제");
        assert_eq!(composer.text(), "결제");

        let runs = [TaskRunItem {
            run_id: "run-1".to_string(),
            card_state: "NEEDS_YOU".to_string(),
            desired: "approve".to_string(),
            worktree: "wt/auth".to_string(),
            qa_verdict: None,
            review: None,
        }];
        let sessions = vec![
            TaskSessionItem {
                id: "s-1".to_string(),
                title: "결제 웹훅 정리".to_string(),
                status: "active".to_string(),
                project_id: Some("p-1".to_string()),
                updated_at: "2026-12-26T10:00:00Z".to_string(),
                pinned_at: None,
            },
            TaskSessionItem {
                id: "s-2".to_string(),
                title: "로그인 점검".to_string(),
                status: "idle".to_string(),
                project_id: Some("p-1".to_string()),
                updated_at: "2026-12-26T09:00:00Z".to_string(),
                pinned_at: None,
            },
        ];
        let q = composer.text().trim().to_ascii_lowercase();
        let matched: Vec<_> = sessions
            .into_iter()
            .filter(|s| s.title.to_ascii_lowercase().contains(&q))
            .collect();
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].id, "s-1");
        assert_eq!(badge_for_card_state(&runs[0].card_state).label, "사람 승인");
    }

    #[test]
    fn hides_raw_uuids_and_scrubs_internal_server_titles() {
        assert!(is_uuid_like("73faf05a-3725-4d86-9b4a-2546bb927fdf"));
        assert!(!is_uuid_like("결제 웹훅 정리"));
        assert_eq!(
            display_session_title("73faf05a-3725-4d86-9b4a-2546bb927fdf"),
            "새 일반 대화"
        );
        assert_eq!(
            display_session_title("  결제 웹훅 정리  "),
            "결제 웹훅 정리"
        );
        assert_eq!(normalize_session_title("Orchestrator"), "새 일반 대화");
        assert_eq!(normalize_session_title("orchestrator"), "새 일반 대화");
        assert_eq!(normalize_session_title("Home Orchestrator"), "새 일반 대화");
        assert_eq!(
            normalize_session_title("PM · agentflow-desk"),
            "agentflow-desk 대화"
        );
        assert_eq!(normalize_session_title("PM: mobile-app"), "mobile-app 대화");

        assert_eq!(session_status_spec("running").label, "작업 중");
        assert_eq!(session_status_spec("idle").label, "대기");
        assert_eq!(session_status_spec("completed").label, "완료");
        assert_eq!(session_status_spec("stopped").label, "종료됨");
        assert_eq!(session_status_spec("waiting").label, "확인 필요");
        assert_eq!(session_status_label("failed"), "오류");
        assert_eq!(session_status_label("a-new-status"), "대기");
    }

    #[test]
    fn omits_placeholder_dash_metadata_from_run_subtitle() {
        let blank_run = TaskRunItem {
            run_id: "run-1".to_string(),
            card_state: "WORKING".to_string(),
            desired: "-".to_string(),
            worktree: "-".to_string(),
            qa_verdict: None,
            review: None,
        };
        assert_eq!(clean_run_subtitle(&blank_run), None);

        let wt_run = TaskRunItem {
            run_id: "run-2".to_string(),
            card_state: "WORKING".to_string(),
            desired: "merge".to_string(),
            worktree: "wt/payments".to_string(),
            qa_verdict: Some(OverallQaVerdict::Pass),
            review: None,
        };
        assert_eq!(clean_run_subtitle(&wt_run).as_deref(), Some("wt/payments"));
    }

    #[test]
    fn computes_adr0005_live_project_and_bot_status_pills() {
        let quiet = ProjectSidebarItem {
            id: "p1".into(),
            name: "AgentFlow Desk".into(),
            branch: Some("main".into()),
            working_count: 0,
            merge_ready_count: 0,
            pending_confirm_count: 0,
            held: false,
            tasks: Vec::new(),
        };
        assert_eq!(project_live_status_badge(&quiet), None);

        let merge_ready = ProjectSidebarItem {
            merge_ready_count: 1,
            ..quiet.clone()
        };
        assert_eq!(
            project_live_status_badge(&merge_ready).map(|b| (b.label, b.tone)),
            Some(("✓ 머지 준비".to_string(), StatusTone::Done))
        );

        let confirm = ProjectSidebarItem {
            pending_confirm_count: 2,
            ..merge_ready.clone()
        };
        assert_eq!(
            project_live_status_badge(&confirm).map(|b| (b.label, b.tone)),
            Some(("⚠ 확인 2".to_string(), StatusTone::Needs))
        );

        let working = ProjectSidebarItem {
            working_count: 3,
            ..confirm.clone()
        };
        assert_eq!(
            project_live_status_badge(&working).map(|b| (b.label, b.tone)),
            Some(("● 3".to_string(), StatusTone::Running))
        );

        let held = ProjectSidebarItem {
            held: true,
            ..working
        };
        assert_eq!(
            project_live_status_badge(&held).map(|b| (b.label, b.tone)),
            Some(("잠김".to_string(), StatusTone::Failed))
        );

        let bot = BotSidebarItem {
            bot_id: "b1".into(),
            title: "코딩봇".into(),
            working: true,
            needs_confirm: false,
            paused: false,
            estopped: false,
            is_primary: true,
            permission_hint: None,
            avatar_seed: None,
            approval_mode: Some("ask_every_time".into()),
            autonomy_level: 0,
            archived: false,
        };
        assert_eq!(
            bot_live_status_badge(&bot).map(|b| b.label),
            Some("● 작업 중".to_string())
        );

        let mixed_bot = BotSidebarItem {
            working: false,
            permission_hint: Some("맡김".into()),
            ..bot.clone()
        };
        assert_eq!(
            bot_live_status_badge(&mixed_bot).map(|b| (b.label, b.tone)),
            Some(("맡김".to_string(), StatusTone::Done))
        );

        assert!(should_show_sidebar_rooms(&[]));
        assert!(should_show_create_group_room_button(&[]));
        assert!(should_show_create_group_room_button(std::slice::from_ref(
            &bot
        )));
        let second_bot = BotSidebarItem {
            bot_id: "b2".into(),
            title: "리뷰봇".into(),
            ..bot.clone()
        };
        assert!(should_show_create_group_room_button(&[
            bot.clone(),
            second_bot.clone()
        ]));
        let estopped_bot = BotSidebarItem {
            working: false,
            estopped: true,
            ..second_bot.clone()
        };
        assert_eq!(
            bot_live_status_badge(&estopped_bot).map(|b| (b.label, b.tone)),
            Some(("전체 정지".to_string(), StatusTone::Failed))
        );
        let paused_bot = BotSidebarItem {
            working: false,
            paused: true,
            ..second_bot
        };
        assert_eq!(
            bot_live_status_badge(&paused_bot).map(|b| b.tone),
            Some(StatusTone::Failed)
        );
        assert!(should_show_create_group_room_button(&[bot, paused_bot]));

        let pipe_room = RoomSidebarItem {
            room_id: "r1".into(),
            name: "버그 조사".into(),
            mode: "pipeline".into(),
            state: "ACTIVE".into(),
            hop_count: 2,
            max_hops: 6,
            member_count: 3,
            standup_next_index: 0,
            member_avatars: vec![
                ("b1".into(), None),
                ("b2".into(), None),
                ("b3".into(), None),
            ],
        };
        assert!(should_show_sidebar_rooms(std::slice::from_ref(&pipe_room)));
        assert_eq!(room_live_status_badge(&pipe_room).label, "2/6");
        assert_eq!(room_live_status_badge(&pipe_room).tone, StatusTone::Done);

        let idle_room = RoomSidebarItem {
            state: "IDLE".into(),
            ..pipe_room.clone()
        };
        assert_eq!(room_live_status_badge(&idle_room).tone, StatusTone::Done);

        let stopped_room = RoomSidebarItem {
            state: "HALTED".into(),
            ..pipe_room.clone()
        };
        assert_eq!(
            (
                room_live_status_badge(&stopped_room).label,
                room_live_status_badge(&stopped_room).tone
            ),
            ("중단됨".to_string(), StatusTone::Failed)
        );
        let paused_room = RoomSidebarItem {
            state: "PAUSED".into(),
            ..pipe_room.clone()
        };
        assert_eq!(
            (
                room_live_status_badge(&paused_room).label,
                room_live_status_badge(&paused_room).tone
            ),
            ("일시정지".to_string(), StatusTone::Failed)
        );

        let halted_room = RoomSidebarItem {
            state: "HALTED_LOOP".into(),
            ..pipe_room.clone()
        };
        assert_eq!(
            (
                room_live_status_badge(&halted_room).label,
                room_live_status_badge(&halted_room).tone
            ),
            ("반복 중단".to_string(), StatusTone::Failed)
        );
        let budget_room = RoomSidebarItem {
            state: "HALTED_BUDGET".into(),
            ..pipe_room.clone()
        };
        assert_eq!(
            (
                room_live_status_badge(&budget_room).label,
                room_live_status_badge(&budget_room).tone
            ),
            ("한도 도달로 중단".to_string(), StatusTone::Failed)
        );
        let estopped_room = RoomSidebarItem {
            state: "ESTOPPED".into(),
            ..pipe_room.clone()
        };
        assert_eq!(
            (
                room_live_status_badge(&estopped_room).label,
                room_live_status_badge(&estopped_room).tone
            ),
            ("전체 정지".to_string(), StatusTone::Failed)
        );
        let awaiting_room = RoomSidebarItem {
            state: "AWAITING_OWNER".into(),
            ..pipe_room
        };
        assert_eq!(
            room_live_status_badge(&awaiting_room).tone,
            StatusTone::Needs
        );
    }

    #[test]
    fn toggles_project_collapse_and_expands_on_new_task() {
        let mut collapsed = BTreeSet::new();
        assert!(!collapsed.contains("proj-a"));

        assert!(toggle_project_collapsed(&mut collapsed, "proj-a"));
        assert!(collapsed.contains("proj-a"));

        assert!(!toggle_project_collapsed(&mut collapsed, "proj-a"));
        assert!(!collapsed.contains("proj-a"));

        assert!(toggle_project_collapsed(&mut collapsed, "proj-a"));
        assert!(ensure_project_expanded(&mut collapsed, "proj-a"));
        assert!(!collapsed.contains("proj-a"));
        assert!(!ensure_project_expanded(&mut collapsed, "proj-a"));
    }

    #[test]
    fn caps_visible_project_tasks_at_five_with_overflow_toggle() {
        let tasks: Vec<ProjectTaskSidebarItem> = (1..=8)
            .map(|i| ProjectTaskSidebarItem {
                id: format!("t-{i}"),
                project_id: "proj-a".to_string(),
                session_id: Some(format!("s-{i}")),
                title: format!("작업 {i}"),
                status_key: "idle".to_string(),
                is_card_state: false,
                is_draft: false,
                pinned_at: None,
            })
            .collect();

        let (visible, hidden) = visible_project_tasks(&tasks, false);
        assert_eq!(visible.len(), SIDEBAR_TASK_PREVIEW_LIMIT);
        assert_eq!(hidden, 3);
        assert_eq!(visible[0].id, "t-1");
        assert_eq!(visible[4].id, "t-5");

        let mut expanded_overflow = BTreeSet::new();
        assert!(toggle_project_overflow(&mut expanded_overflow, "proj-a"));
        let (all_visible, hidden_after) =
            visible_project_tasks(&tasks, expanded_overflow.contains("proj-a"));
        assert_eq!(all_visible.len(), 8);
        assert_eq!(hidden_after, 0);

        assert!(!toggle_project_overflow(&mut expanded_overflow, "proj-a"));
        let (capped_again, hidden_again) =
            visible_project_tasks(&tasks, expanded_overflow.contains("proj-a"));
        assert_eq!(capped_again.len(), 5);
        assert_eq!(hidden_again, 3);

        let (exact_five, zero_hidden) = visible_project_tasks(&tasks[..5], false);
        assert_eq!(exact_five.len(), 5);
        assert_eq!(zero_hidden, 0);
    }

    #[test]
    fn highlights_active_task_and_draft_child_row_cleanly() {
        let draft = ProjectTaskSidebarItem {
            id: "draft:proj-a".to_string(),
            project_id: "proj-a".to_string(),
            session_id: None,
            title: "새 작업".to_string(),
            status_key: "draft".to_string(),
            is_card_state: false,
            is_draft: true,
            pinned_at: None,
        };
        let needs_card = ProjectTaskSidebarItem {
            id: "card-1".to_string(),
            project_id: "proj-a".to_string(),
            session_id: Some("sess-1".to_string()),
            title: "결제 승인 점검".to_string(),
            status_key: "NEEDS_YOU".to_string(),
            is_card_state: true,
            is_draft: false,
            pinned_at: None,
        };
        let running_session = ProjectTaskSidebarItem {
            id: "sess-2".to_string(),
            project_id: "proj-a".to_string(),
            session_id: Some("sess-2".to_string()),
            title: "사이드바 트리 구현".to_string(),
            status_key: "running".to_string(),
            is_card_state: false,
            is_draft: false,
            pinned_at: None,
        };

        assert_eq!(draft.title, "새 작업");
        assert_eq!(project_task_status_spec(&draft).tone, StatusTone::Needs);
        assert_eq!(
            project_task_status_tag(&draft),
            Some(("초안", StatusTone::Needs))
        );
        assert_eq!(
            project_task_status_tag(&needs_card),
            Some(("승인", StatusTone::Needs))
        );
        assert_eq!(project_task_status_tag(&running_session), None);
        assert_eq!(
            project_task_status_spec(&running_session).tone,
            StatusTone::Running
        );

        assert!(is_project_task_active(&draft, None, Some("proj-a")));
        assert!(!is_project_task_active(&draft, None, Some("proj-b")));
        assert!(!is_project_task_active(
            &needs_card,
            Some("sess-1"),
            Some("proj-a")
        ));

        assert!(!is_project_task_active(&draft, Some("sess-2"), None));
        assert!(!is_project_task_active(&needs_card, Some("sess-2"), None));
        assert!(is_project_task_active(
            &running_session,
            Some("sess-2"),
            None
        ));
    }

    #[test]
    fn resolves_direct_sidebar_trash_and_draft_discard_actions() {
        let draft = ProjectTaskSidebarItem {
            id: "draft:proj-a".into(),
            project_id: "proj-a".into(),
            session_id: None,
            title: "새 작업".into(),
            status_key: "draft".into(),
            is_card_state: false,
            is_draft: true,
            pinned_at: None,
        };
        let session_task = ProjectTaskSidebarItem {
            id: "sess-1".into(),
            project_id: "proj-a".into(),
            session_id: Some("sess-1".into()),
            title: "일반 대화".into(),
            status_key: "idle".into(),
            is_card_state: false,
            is_draft: false,
            pinned_at: None,
        };
        let pm_task = ProjectTaskSidebarItem {
            id: "sess-pm".into(),
            project_id: "proj-a".into(),
            session_id: Some("sess-pm".into()),
            title: "프로젝트 대화".into(),
            status_key: "idle".into(),
            is_card_state: false,
            is_draft: false,
            pinned_at: None,
        };
        let card_without_session = ProjectTaskSidebarItem {
            id: "card-1".into(),
            project_id: "proj-a".into(),
            session_id: None,
            title: "백그라운드 작업".into(),
            status_key: "WORKING".into(),
            is_card_state: true,
            is_draft: false,
            pinned_at: None,
        };

        assert_eq!(
            resolve_task_delete_action(&draft),
            SidebarTaskDeleteAction::DiscardDraft {
                project_id: "proj-a".into(),
            }
        );
        assert_eq!(
            resolve_task_delete_action(&session_task),
            SidebarTaskDeleteAction::DeleteTask {
                project_id: "proj-a".into(),
                session_id: "sess-1".into(),
            }
        );
        assert_eq!(
            resolve_task_delete_action(&pm_task),
            SidebarTaskDeleteAction::DeleteTask {
                project_id: "proj-a".into(),
                session_id: "sess-pm".into(),
            }
        );
        assert_eq!(
            resolve_task_delete_action(&card_without_session),
            SidebarTaskDeleteAction::None
        );
    }

    #[test]
    fn toggles_bots_and_rooms_section_collapse_independently_with_count_labels() {
        let mut bots_collapsed = false;
        let mut rooms_collapsed = false;

        assert_eq!(
            sidebar_section_collapsed_count_label(bots_collapsed, 8),
            None
        );
        assert_eq!(
            sidebar_section_collapsed_count_label(rooms_collapsed, 3),
            None
        );

        assert!(toggle_sidebar_section_collapsed(&mut bots_collapsed));
        assert!(bots_collapsed);
        assert!(!rooms_collapsed);
        assert_eq!(
            sidebar_section_collapsed_count_label(bots_collapsed, 8).as_deref(),
            Some("8")
        );
        assert_eq!(
            sidebar_section_collapsed_count_label(bots_collapsed, 0).as_deref(),
            Some("0")
        );
        assert_eq!(
            sidebar_section_collapsed_count_label(rooms_collapsed, 3),
            None
        );

        assert!(toggle_sidebar_section_collapsed(&mut rooms_collapsed));
        assert!(bots_collapsed);
        assert!(rooms_collapsed);
        assert_eq!(
            sidebar_section_collapsed_count_label(rooms_collapsed, 3).as_deref(),
            Some("3")
        );
        assert_eq!(
            sidebar_section_collapsed_count_label(rooms_collapsed, 0).as_deref(),
            Some("0")
        );

        assert!(!toggle_sidebar_section_collapsed(&mut bots_collapsed));
        assert!(!bots_collapsed);
        assert!(rooms_collapsed);
        assert_eq!(
            sidebar_section_collapsed_count_label(bots_collapsed, 8),
            None
        );
        assert_eq!(
            sidebar_section_collapsed_count_label(rooms_collapsed, 3).as_deref(),
            Some("3")
        );
    }

    #[test]
    fn adapts_sidebar_density_and_preview_limits_by_viewport_height() {
        let compact = sidebar_density_for_viewport(560.0);
        assert!(compact.compact_height);
        assert_eq!(compact.section_top_margin_px, 10.0);
        assert_eq!(compact.row_vertical_pad_px, 5.0);
        assert_eq!(compact.bot_preview_limit, usize::MAX);
        assert_eq!(compact.room_preview_limit, 3);

        let medium = sidebar_density_for_viewport(720.0);
        assert!(!medium.compact_height);
        assert_eq!(medium.section_top_margin_px, 14.0);
        assert_eq!(medium.row_vertical_pad_px, 6.0);
        assert_eq!(medium.bot_preview_limit, usize::MAX);
        assert_eq!(medium.room_preview_limit, 4);

        let tall = sidebar_density_for_viewport(900.0);
        assert!(!tall.compact_height);
        assert_eq!(tall.section_top_margin_px, 16.0);
        assert_eq!(tall.row_vertical_pad_px, 7.0);
        assert_eq!(tall.bot_preview_limit, usize::MAX);
        assert_eq!(tall.room_preview_limit, usize::MAX);

        let bots: Vec<usize> = (0..8).collect();
        let (vis_compact, hidden_compact) =
            visible_sidebar_section_items(&bots, compact.bot_preview_limit, false);
        assert_eq!(vis_compact.len(), 8);
        assert_eq!(hidden_compact, 0);

        let (vis_expanded, hidden_expanded) =
            visible_sidebar_section_items(&bots, compact.bot_preview_limit, true);
        assert_eq!(vis_expanded.len(), 8);
        assert_eq!(hidden_expanded, 0);

        let (vis_medium, hidden_medium) =
            visible_sidebar_section_items(&bots, medium.bot_preview_limit, false);
        assert_eq!(vis_medium.len(), 8);
        assert_eq!(hidden_medium, 0);

        let (vis_tall, hidden_tall) =
            visible_sidebar_section_items(&bots, tall.bot_preview_limit, false);
        assert_eq!(vis_tall.len(), 8);
        assert_eq!(hidden_tall, 0);

        let rooms: Vec<usize> = (0..10).collect();
        let (rooms_compact, rooms_hidden_compact) =
            visible_sidebar_section_items(&rooms, compact.room_preview_limit, false);
        assert_eq!(rooms_compact.len(), 3);
        assert_eq!(rooms_hidden_compact, 7);

        let (rooms_empty, rooms_hidden_empty) =
            visible_sidebar_section_items::<usize>(&[], compact.room_preview_limit, false);
        assert!(rooms_empty.is_empty());
        assert_eq!(rooms_hidden_empty, 0);
    }

    #[test]
    fn conversation_filter_capsules_count_and_track_unread_transitions() {
        let initial = vec![
            TaskSessionItem {
                id: "s-run".into(),
                title: "Build".into(),
                status: "running".into(),
                project_id: None,
                updated_at: "2026-12-26T10:00:00Z".into(),
                pinned_at: None,
            },
            TaskSessionItem {
                id: "s-wait".into(),
                title: "Review".into(),
                status: "waiting".into(),
                project_id: None,
                updated_at: "2026-12-26T10:00:00Z".into(),
                pinned_at: None,
            },
            TaskSessionItem {
                id: "s-idle".into(),
                title: "Notes".into(),
                status: "idle".into(),
                project_id: None,
                updated_at: "2026-12-26T10:00:00Z".into(),
                pinned_at: None,
            },
        ];
        let mut last_seen = BTreeMap::new();
        let mut unread = BTreeSet::new();
        sync_session_unread_state(&initial, Some("s-run"), &mut last_seen, &mut unread);
        assert!(unread.is_empty());

        let mut updated = initial.clone();
        updated[0].updated_at = "2026-12-26T10:05:00Z".into();
        updated[2].updated_at = "2026-12-26T10:05:00Z".into();
        sync_session_unread_state(&updated, Some("s-run"), &mut last_seen, &mut unread);
        assert!(!unread.contains("s-run"));
        assert!(unread.contains("s-idle"));

        let counts = FilterCapsuleCounts::from_flags(
            updated
                .iter()
                .map(|session| session_filter_flags_for(session, &unread, Some("s-run"))),
        );
        assert_eq!(counts.all, 3);
        assert_eq!(counts.running, 1);
        assert_eq!(counts.waiting, 1);
        assert_eq!(counts.unread, 1);

        sync_session_unread_state(&updated, Some("s-idle"), &mut last_seen, &mut unread);
        assert!(!unread.contains("s-idle"));
    }

    #[test]
    fn sidebar_rows_stop_motion_and_calm_running_badges_when_disconnected() {
        assert!(sidebar_row_motion_enabled(true));
        assert!(!sidebar_row_motion_enabled(false));
        let (active_motion, active_tone, active_label) =
            sidebar_row_status_presentation(true, StatusTone::Running, "● 작업 중");
        assert!(active_motion);
        assert_eq!(active_tone, StatusTone::Running);
        assert_eq!(active_label, "● 작업 중");

        let (off_motion, off_tone, off_label) =
            sidebar_row_status_presentation(false, StatusTone::Running, "● 작업 중");
        assert!(!off_motion);
        assert_eq!(off_tone, StatusTone::Idle);
        assert_eq!(off_label, "작업 중");

        let (err_motion, err_tone, err_label) =
            sidebar_row_status_presentation(false, StatusTone::Failed, "전체 정지");
        assert!(!err_motion);
        assert_eq!(err_tone, StatusTone::Failed);
        assert_eq!(err_label, "전체 정지");

        let proj_badge = project_live_status_badge(&ProjectSidebarItem {
            id: "p1".into(),
            name: "alpha".into(),
            branch: Some("main".into()),
            working_count: 3,
            merge_ready_count: 0,
            pending_confirm_count: 0,
            held: false,
            tasks: Vec::new(),
        })
        .expect("working project badge");
        let calmed_proj = calm_badge_when_disconnected(proj_badge, false);
        assert_eq!(calmed_proj.tone, StatusTone::Idle);
        assert_eq!(calmed_proj.label, "3");
    }

    #[test]
    fn pinned_sessions_sort_utc_desc_tie_break_id_asc_dedup_and_threshold() {
        let sessions = vec![
            TaskSessionItem {
                id: "s-tie-b".into(),
                title: "Tie B".into(),
                status: "idle".into(),
                project_id: Some("p-1".into()),
                updated_at: "2026-12-28T00:00:00Z".into(),
                pinned_at: Some("2026-12-28T10:00:00Z".into()),
            },
            TaskSessionItem {
                id: "s-tie-a".into(),
                title: "Tie A".into(),
                status: "idle".into(),
                project_id: None,
                updated_at: "2026-12-28T00:00:00Z".into(),
                pinned_at: Some("2026-12-28T19:00:00+09:00".into()),
            },
            TaskSessionItem {
                id: "s-tie-a".into(),
                title: "Duplicate Tie A".into(),
                status: "idle".into(),
                project_id: None,
                updated_at: "2026-12-28T00:00:00Z".into(),
                pinned_at: Some("2026-12-28T10:00:00Z".into()),
            },
            TaskSessionItem {
                id: "s-newest".into(),
                title: "Newest".into(),
                status: "running".into(),
                project_id: Some("p-2".into()),
                updated_at: "2026-12-28T00:00:00Z".into(),
                pinned_at: Some("2026-12-28T11:00:00Z".into()),
            },
            TaskSessionItem {
                id: "s-archived".into(),
                title: "Archived".into(),
                status: "archived".into(),
                project_id: None,
                updated_at: "2026-12-28T00:00:00Z".into(),
                pinned_at: Some("2026-12-28T12:00:00Z".into()),
            },
            TaskSessionItem {
                id: "s-side".into(),
                title: "Side".into(),
                status: "idle".into(),
                project_id: None,
                updated_at: "2026-12-28T00:00:00Z".into(),
                pinned_at: Some("2026-12-28T13:00:00Z".into()),
            },
            TaskSessionItem {
                id: "s-unpinned".into(),
                title: "Unpinned".into(),
                status: "idle".into(),
                project_id: None,
                updated_at: "2026-12-28T15:00:00Z".into(),
                pinned_at: None,
            },
        ];
        let side = BTreeSet::from(["s-side".to_string()]);
        let pinned = collect_pinned_sidebar_sessions(&sessions, &side);
        let ids: Vec<&str> = pinned.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["s-newest", "s-tie-a", "s-tie-b"]);
        assert!(!pinned_section_collapsible(4));
        assert!(pinned_section_collapsible(5));
    }

    #[test]
    fn compare_pinned_preserves_unpinned_order_and_strict_weak_ordering() {
        assert_eq!(
            compare_pinned_at_desc_id_asc(None, "z-id", None, "a-id"),
            std::cmp::Ordering::Equal
        );
        let items = [
            (Some("2026-12-28T10:00:00Z"), "s1"),
            (Some("2026-12-28T19:00:00+09:00"), "s0"),
            (Some("invalid-ts"), "s2"),
            (Some("zzz-invalid"), "s3"),
            (None, "u1"),
            (None, "u0"),
        ];
        for i in 0..items.len() {
            assert_eq!(
                compare_pinned_at_desc_id_asc(items[i].0, items[i].1, items[i].0, items[i].1),
                std::cmp::Ordering::Equal
            );
            for j in 0..items.len() {
                let ab =
                    compare_pinned_at_desc_id_asc(items[i].0, items[i].1, items[j].0, items[j].1);
                let ba =
                    compare_pinned_at_desc_id_asc(items[j].0, items[j].1, items[i].0, items[i].1);
                assert_eq!(ab, ba.reverse());
                for k in 0..items.len() {
                    let bc = compare_pinned_at_desc_id_asc(
                        items[j].0, items[j].1, items[k].0, items[k].1,
                    );
                    let ac = compare_pinned_at_desc_id_asc(
                        items[i].0, items[i].1, items[k].0, items[k].1,
                    );
                    if ab == std::cmp::Ordering::Less && bc == std::cmp::Ordering::Less {
                        assert_eq!(ac, std::cmp::Ordering::Less);
                    }
                    if ab == std::cmp::Ordering::Equal && bc == std::cmp::Ordering::Equal {
                        assert_eq!(ac, std::cmp::Ordering::Equal);
                    }
                }
            }
        }
    }

    #[test]
    fn pin_eligibility_rejects_archived_side_chat_orchestrator_and_work_tasks() {
        let base = SessionPinEligibilityInput {
            archived_at: None,
            status: "idle",
            project_id: Some("p-1"),
            role: Some("pm"),
            purpose: Some("chat"),
            is_side_chat: false,
            is_pending_archive: false,
            project_archived: false,
        };
        assert!(is_session_pin_eligible(base));
        assert!(is_session_pin_eligible(SessionPinEligibilityInput {
            project_id: None,
            role: Some("worker"),
            ..base
        }));
        assert!(!is_session_pin_eligible(SessionPinEligibilityInput {
            archived_at: Some("2026-12-28T00:00:00Z"),
            ..base
        }));
        assert!(!is_session_pin_eligible(SessionPinEligibilityInput {
            status: "archived",
            ..base
        }));
        assert!(!is_session_pin_eligible(SessionPinEligibilityInput {
            is_pending_archive: true,
            ..base
        }));
        assert!(!is_session_pin_eligible(SessionPinEligibilityInput {
            project_archived: true,
            ..base
        }));
        assert!(!is_session_pin_eligible(SessionPinEligibilityInput {
            is_side_chat: true,
            ..base
        }));
        assert!(!is_session_pin_eligible(SessionPinEligibilityInput {
            role: Some("orchestrator"),
            ..base
        }));
        assert!(!is_session_pin_eligible(SessionPinEligibilityInput {
            purpose: Some("work_task"),
            ..base
        }));
    }
}
