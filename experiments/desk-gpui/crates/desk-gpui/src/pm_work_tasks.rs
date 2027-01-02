use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use desk_protocol::{
    ApprovalDecision, Capabilities, DeskError, HostMode, RuntimeResponse, Session,
    UserQuestionPrompt, WORK_TASK_SESSION_PURPOSE, WorkTaskAttempt, WorkTaskChildItem,
    WorkTaskDetailResponse, WorkTaskItem, WorkTaskListResponse, WorkTaskMutationResponse,
    WorkTaskRequestDetail, WorkTaskSkillEvidence, WorkTaskStatus, WorkTaskTeamSummary,
    WorkTasksRealtimeEvent, is_blocked_work_task_reason, is_empty_plan_body,
    is_pm_work_tasks_available, validate_session_question_identifier,
};
use gpui::{
    App, Div, FontWeight, Hsla, MouseButton, ParentElement, SharedString, Stateful, Styled, Window,
    div, prelude::*, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::session_question_card::SessionQuestionMeta;
use crate::theme::{StatusTone, ThemePalette, nara_layout, radius, space, type_scale};
use crate::ui_components::nara::NaraDisplayLang;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PmWorkTaskFilter {
    #[default]
    All,
    NeedsReview,
    Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmWorkTaskMutationAction {
    Pause,
    Resume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PmWorkTaskActionGuard {
    pub connected: bool,
    pub revoked: bool,
    pub host_mode: HostMode,
    pub host_can_mutate: bool,
    pub bots_estop: bool,
    pub archived: bool,
}

pub fn build_work_task_question_meta(
    task_session_id: &str,
    req: &WorkTaskRequestDetail,
) -> Option<SessionQuestionMeta> {
    if req.request_type != "question" || !req.options.is_empty() {
        return None;
    }
    let session_id = validate_session_question_identifier(task_session_id, "sessionId").ok()?;
    let request_id = validate_session_question_identifier(&req.id, "requestId").ok()?;
    if !request_id.starts_with("wreq-") {
        return None;
    }
    let context = req
        .content
        .get("context")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&req.title);
    Some(SessionQuestionMeta {
        inbox_id: request_id.to_string(),
        session_id: session_id.to_string(),
        request_id: request_id.to_string(),
        item_id: request_id.to_string(),
        title: req.title.clone(),
        body: context.to_string(),
        questions: vec![UserQuestionPrompt {
            id: "answer".to_string(),
            header: Some(req.title.clone()),
            question: context.to_string(),
            options: Vec::new(),
            multi_select: false,
            allow_free_text: true,
        }],
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmWorkTaskActionError {
    pub message: String,
    pub code: Option<String>,
    pub should_refresh: bool,
    pub is_read_only_device: bool,
    pub blocks_list_writes: bool,
}

impl PmWorkTaskActionError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            should_refresh: false,
            is_read_only_device: false,
            blocks_list_writes: false,
        }
    }

    pub fn from_desk_error(err: &DeskError, lang: NaraDisplayLang) -> Self {
        let code = err.api_error_code();
        let is_read_only_device = err.is_read_only_device();
        let (message, should_refresh) = match (code.as_deref(), err) {
            (Some("capability_unavailable"), _) => (
                lang.text(
                    "작업 세션 기능이 꺼져 있어요.",
                    "Work tasks are disabled on this server.",
                )
                .to_string(),
                false,
            ),
            (Some("owner_required"), _) => (
                lang.text(
                    "소유자 권한에서만 작업 상태를 바꿀 수 있어요.",
                    "Only the owner can change work task state.",
                )
                .to_string(),
                false,
            ),
            _ if is_read_only_device => (
                lang.text(
                    "보기만 권한에서는 작업 상태를 바꿀 수 없어요.",
                    "Read-only access cannot change work tasks.",
                )
                .to_string(),
                false,
            ),
            (Some("estop_active"), _) => (
                lang.text(
                    "전체 멈춤 중에는 이어 갈 수 없어요.",
                    "Cannot resume while emergency stop is active.",
                )
                .to_string(),
                true,
            ),
            (Some("estop_epoch_changed"), _) => (
                lang.text(
                    "멈춤 상태가 바뀌어 발송하지 않았어요. 다시 확인해 주세요.",
                    "Stop state changed before sending. Please review again.",
                )
                .to_string(),
                true,
            ),
            (Some("task_already_done"), _) => (
                lang.text("이미 끝난 작업이에요.", "This task is already complete.")
                    .to_string(),
                true,
            ),
            (Some("work_task_not_running"), _) => (
                lang.text(
                    "지금 바꿀 수 있는 상태가 아니에요.",
                    "This task cannot be changed in its current state.",
                )
                .to_string(),
                true,
            ),
            (Some("work_task_not_resumable"), _) => (
                lang.text(
                    "지금은 이어 갈 수 없는 작업이에요.",
                    "This task cannot be resumed right now.",
                )
                .to_string(),
                true,
            ),
            (Some("work_task_still_running"), _) => (
                lang.text(
                    "이전 실행이 아직 끝나지 않았어요.",
                    "The previous run is still stopping.",
                )
                .to_string(),
                true,
            ),
            (Some("provider_mcp_unsupported"), _) => (
                lang.text(
                    "이 프로바이더는 결과 제출 도구를 지원하지 않아요.",
                    "This provider does not support result submission tools.",
                )
                .to_string(),
                true,
            ),
            (Some("work_session_archived"), _) => (
                lang.text(
                    "보관된 작업 대화는 보관을 푼 뒤 이어 갈 수 있어요.",
                    "Unarchive this work session before resuming.",
                )
                .to_string(),
                true,
            ),
            (Some("project_archived"), _) => (
                lang.text(
                    "제거된 프로젝트의 작업은 이어 갈 수 없어요.",
                    "Tasks in a removed project cannot be resumed.",
                )
                .to_string(),
                true,
            ),
            (Some("session_not_found" | "work_tasks_not_found" | "work_task_not_found"), _) => (
                lang.text("이 작업 세션을 찾지 못했어요.", "Work task not found.")
                    .to_string(),
                true,
            ),
            (Some("work_request_needs_answer"), _) => (
                lang.text(
                    "선택지나 승인으로 직접 답해 주세요.",
                    "Please respond directly to this work request.",
                )
                .to_string(),
                true,
            ),
            _ if err.is_forbidden() => (
                lang.text(
                    "이 작업을 바꿀 권한이 없어요.",
                    "You do not have permission to change this task.",
                )
                .to_string(),
                false,
            ),
            _ => (
                err.refusal_message().unwrap_or_else(|| {
                    lang.text(
                        "작업 정보를 처리하지 못했어요. 다시 시도해 주세요.",
                        "Could not complete the work task request. Please try again.",
                    )
                    .to_string()
                }),
                false,
            ),
        };
        let blocks_list_writes = is_read_only_device
            || err.is_forbidden()
            || matches!(
                code.as_deref(),
                Some(
                    "capability_unavailable"
                        | "owner_required"
                        | "forbidden"
                        | "session_not_found"
                        | "work_tasks_not_found"
                        | "work_task_not_found"
                        | "work_session_archived"
                        | "project_archived"
                )
            );
        Self {
            message,
            code,
            should_refresh,
            is_read_only_device,
            blocks_list_writes,
        }
    }
}

pub fn is_work_task_purpose(purpose: &str) -> bool {
    purpose
        .trim()
        .eq_ignore_ascii_case(WORK_TASK_SESSION_PURPOSE)
}

pub fn status_meta(
    status: &str,
    reason: Option<&str>,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    match WorkTaskStatus::from_wire(status, reason) {
        WorkTaskStatus::NeedsReview if reason.is_some_and(is_blocked_work_task_reason) => {
            (lang.text("막힘", "Blocked"), StatusTone::Needs)
        }
        WorkTaskStatus::NotStarted => (lang.text("시작 전", "Not started"), StatusTone::Idle),
        WorkTaskStatus::Waiting => (lang.text("대기", "Waiting"), StatusTone::Idle),
        WorkTaskStatus::Running => (lang.text("진행 중", "Running"), StatusTone::Running),
        WorkTaskStatus::NeedsReview => (lang.text("확인 필요", "Needs review"), StatusTone::Needs),
        WorkTaskStatus::Paused => (lang.text("멈춤", "Paused"), StatusTone::Idle),
        WorkTaskStatus::Failed => (lang.text("실패", "Failed"), StatusTone::Failed),
        WorkTaskStatus::Done => (lang.text("완료", "Done"), StatusTone::Done),
    }
}

pub fn unblock_label(unblock: Option<&str>, lang: NaraDisplayLang) -> Option<&'static str> {
    match unblock? {
        "project_permission" => Some(lang.text("프로젝트 권한 열기", "Open project permissions")),
        "permission_limits" => Some(lang.text("권한 상한 열기", "Open permission limits")),
        "inbox" => Some(lang.text("확인함 열기", "Open inbox")),
        _ => None,
    }
}

pub fn completion_kind_label(completion: &str, lang: NaraDisplayLang) -> Option<&'static str> {
    match completion.trim() {
        "checks" => Some(lang.text("코드 검사 (run.done)", "Code checks (run.done)")),
        "human_choice" => Some(lang.text("사람 선택", "Human choice")),
        "human_approval" => Some(lang.text("사람 승인", "Human approval")),
        _ => None,
    }
}

pub fn result_submission_meta(
    task: &WorkTaskItem,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    if task.reason.as_deref() == Some("provider_mcp_unsupported") {
        (
            lang.text("결과 제출 불가", "Submit unsupported"),
            StatusTone::Failed,
        )
    } else {
        (lang.text("제출 지원", "Submit supported"), StatusTone::Done)
    }
}

pub fn skill_evidence_status_meta(
    ev: &WorkTaskSkillEvidence,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    match ev.status.trim() {
        "delivered" => (lang.text("전달됨", "Delivered"), StatusTone::Done),
        "failed" => (lang.text("실패", "Failed"), StatusTone::Failed),
        _ => (lang.text("미확인", "Unverified"), StatusTone::Needs),
    }
}

pub fn pm_team_stop_reason_label(
    reason: Option<&str>,
    lang: NaraDisplayLang,
) -> Option<&'static str> {
    let raw = reason.map(str::trim).filter(|s| !s.is_empty())?;
    Some(match raw {
        "budget" | "budget_limit" | "token_limit" | "limit" | "usage_limit" => {
            lang.text("한도 도달", "Limit reached")
        }
        "timeout" => lang.text("시간 초과", "Timed out"),
        "user" => lang.text("사용자 멈춤", "Stopped by user"),
        "estop" => lang.text("전체 정지", "Emergency stop"),
        "server_restarted" => lang.text("서버 재시작", "Server restarted"),
        "denied" => lang.text("거절됨", "Denied"),
        _ => lang.text("확인할 수 없음", "Unconfirmed"),
    })
}

pub fn pm_team_state_meta(
    team: &WorkTaskTeamSummary,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    if team.is_budget_limit_reached() {
        return (lang.text("한도 도달", "Limit reached"), StatusTone::Needs);
    }
    if team.is_timeout_stopped() {
        return (lang.text("시간 초과", "Timed out"), StatusTone::Needs);
    }
    match team.state.trim() {
        "running" => (lang.text("진행 중", "Running"), StatusTone::Running),
        "stopping" => (lang.text("멈추는 중", "Stopping"), StatusTone::Needs),
        "stopped" | "paused" => (lang.text("멈춤", "Paused"), StatusTone::Idle),
        "finished" | "done" => (lang.text("완료", "Finished"), StatusTone::Done),
        "failed" => (lang.text("실패", "Failed"), StatusTone::Failed),
        _ => (
            lang.text("확인할 수 없음", "Unconfirmed"),
            StatusTone::Needs,
        ),
    }
}

pub fn format_tokens_compact(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

pub fn pm_team_usage_label(team: &WorkTaskTeamSummary, lang: NaraDisplayLang) -> Option<String> {
    if team.limit_tokens == 0 && team.used_tokens == 0 {
        return None;
    }
    let used = format_tokens_compact(team.used_tokens);
    let body = if team.limit_tokens > 0 {
        format!("{used} / {}", format_tokens_compact(team.limit_tokens))
    } else {
        used
    };
    Some(if team.usage_complete {
        body
    } else if lang == NaraDisplayLang::En {
        format!("~{body} (estimated)")
    } else {
        format!("약 {body} (일부 추정)")
    })
}

pub fn pm_child_item_status_meta(
    item: &WorkTaskChildItem,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    if item.unconfirmed {
        return (
            lang.text("확인할 수 없음", "Unconfirmed"),
            StatusTone::Needs,
        );
    }
    if let Some(wait) = item.waiting.as_deref() {
        return match wait {
            "approval" => (
                lang.text("승인 대기", "Waiting approval"),
                StatusTone::Needs,
            ),
            "usage_limit" => (lang.text("한도 대기", "Usage limit"), StatusTone::Needs),
            "turn" => (lang.text("응답 대기", "Waiting turn"), StatusTone::Idle),
            _ => (lang.text("대기", "Waiting"), StatusTone::Idle),
        };
    }
    match item.status.trim() {
        "in_progress" | "running" => (lang.text("진행 중", "Running"), StatusTone::Running),
        "completed" | "done" => (lang.text("완료", "Done"), StatusTone::Done),
        "failed" => (lang.text("실패", "Failed"), StatusTone::Failed),
        "cancelled" | "canceled" => (lang.text("취소됨", "Cancelled"), StatusTone::Idle),
        _ => (
            lang.text("확인할 수 없음", "Unconfirmed"),
            StatusTone::Needs,
        ),
    }
}

pub fn format_elapsed_short(elapsed_ms: Option<i64>, lang: NaraDisplayLang) -> Option<String> {
    let ms = elapsed_ms.filter(|&v| v >= 0)?;
    let secs = ms / 1_000;
    if secs < 60 {
        return Some(if lang == NaraDisplayLang::En {
            format!("{secs}s")
        } else {
            format!("{secs}초")
        });
    }
    let mins = secs / 60;
    if mins < 60 {
        return Some(if lang == NaraDisplayLang::En {
            format!("{mins}m")
        } else {
            format!("{mins}분")
        });
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    Some(if lang == NaraDisplayLang::En {
        format!("{hours}h {rem_mins}m")
    } else {
        format!("{hours}시간 {rem_mins}분")
    })
}

fn tone_color(tone: StatusTone, palette: &'static ThemePalette) -> Hsla {
    match tone {
        StatusTone::Needs => Hsla::from(rgb(palette.needs)),
        StatusTone::Running => Hsla::from(rgb(palette.fg)),
        StatusTone::Done => Hsla::from(rgb(palette.done)),
        StatusTone::Failed => Hsla::from(rgb(palette.failed)),
        _ => Hsla::from(rgb(palette.fg3)),
    }
}

const UNIX_PATH_ROOTS: [&str; 17] = [
    "/Users/",
    "/home/",
    "/tmp/",
    "/var/",
    "/etc/",
    "/opt/",
    "/private/",
    "/Volumes/",
    "/root/",
    "/usr/",
    "/srv/",
    "/mnt/",
    "/workspaces/",
    "/workspace/",
    "/Applications/",
    "/Library/",
    "~/",
];

fn is_path_hard_delim(ch: char) -> bool {
    matches!(
        ch,
        '\n' | '\r' | '\t' | '"' | '\'' | '`' | ')' | ']' | '|' | ',' | ';' | '<' | '>'
    )
}

fn is_unix_path_prefix_boundary(prev: Option<char>) -> bool {
    prev.is_none_or(|c| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '.' | '/' | '-'))
}

fn is_win_path_prefix_boundary(prev: Option<char>) -> bool {
    prev.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
}

fn starts_with_any_path_root(s: &str, prev: Option<char>) -> Option<(usize, char)> {
    if s.len() >= 7
        && s.get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("file://"))
    {
        return Some((7, '/'));
    }
    if is_unix_path_prefix_boundary(prev) {
        for root in UNIX_PATH_ROOTS {
            if s.starts_with(root) {
                return Some((root.len(), '/'));
            }
        }
    }
    if is_win_path_prefix_boundary(prev) {
        let bytes = s.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\'
        {
            return Some((3, '\\'));
        }
    }
    None
}

fn segment_has_file_ext(seg: &str) -> bool {
    let trimmed = seg.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    let Some((_, ext)) = trimmed.rsplit_once('.') else {
        return false;
    };
    !ext.is_empty() && ext.len() <= 6 && ext.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn looks_like_spaced_path_continuation(
    rest_after_space: &str,
    sep: char,
    cur_seg: &str,
    open_parens: usize,
) -> bool {
    let rest_after_space = rest_after_space.trim_start_matches(' ');
    if rest_after_space.is_empty() {
        return false;
    }
    let first = rest_after_space.chars().next().unwrap_or('\n');
    if first.is_whitespace() || first == '/' || first == '\\' {
        return false;
    }
    if is_path_hard_delim(first) && !(first == ')' && open_parens > 0) {
        return false;
    }
    if starts_with_any_path_root(rest_after_space, Some(' ')).is_some() {
        return false;
    }
    let mut prev = ' ';
    let mut span_end = rest_after_space.len();
    let mut parens = open_parens;
    for (idx, ch) in rest_after_space.char_indices() {
        if ch == '(' {
            parens = parens.saturating_add(1);
            prev = ch;
            continue;
        }
        if ch == ')' && parens > 0 {
            parens -= 1;
            prev = ch;
            continue;
        }
        if is_path_hard_delim(ch) || ch == ':' {
            span_end = idx;
            break;
        }
        if prev == ' ' && starts_with_any_path_root(&rest_after_space[idx..], Some(' ')).is_some() {
            span_end = idx;
            break;
        }
        if prev == ' ' && (ch == '/' || ch == '\\') {
            span_end = idx;
            break;
        }
        if ch == sep {
            return true;
        }
        prev = ch;
    }
    if segment_has_file_ext(cur_seg) {
        return false;
    }
    let span = &rest_after_space[..span_end];
    span.split_whitespace()
        .any(|tok| !tok.is_empty() && !tok.contains('@') && segment_has_file_ext(tok))
}

fn consume_local_path_end(
    text: &str,
    start: usize,
    root_len: usize,
    sep: char,
    prev: Option<char>,
) -> usize {
    if let Some(quote) = prev.filter(|c| matches!(c, '"' | '\'' | '`')) {
        let mut qpos = start + root_len;
        while qpos < text.len() {
            let ch = text[qpos..].chars().next().unwrap_or('\n');
            if ch == quote {
                return qpos;
            }
            if matches!(ch, '\n' | '\r' | '\t') {
                break;
            }
            qpos += ch.len_utf8();
        }
    }
    let mut pos = start + root_len;
    let mut seg_start = pos;
    let mut open_parens = 0usize;
    while pos < text.len() {
        let ch = text[pos..].chars().next().unwrap_or('\n');
        if ch == '(' {
            open_parens = open_parens.saturating_add(1);
            pos += ch.len_utf8();
            continue;
        }
        if ch == ')' && open_parens > 0 {
            open_parens -= 1;
            pos += ch.len_utf8();
            continue;
        }
        if is_path_hard_delim(ch) {
            break;
        }
        if ch == ':' && pos >= start + root_len {
            break;
        }
        if ch == ' ' {
            let after_space = &text[pos + 1..];
            let cur_seg = &text[seg_start..pos];
            if looks_like_spaced_path_continuation(after_space, sep, cur_seg, open_parens) {
                pos += 1;
                continue;
            }
            break;
        }
        if ch.is_whitespace() {
            break;
        }
        pos += ch.len_utf8();
        if ch == sep {
            seg_start = pos;
        }
    }
    pos
}

fn mask_local_paths(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    let mut prev: Option<char> = None;
    while pos < text.len() {
        if let Some((root_len, sep)) = starts_with_any_path_root(&text[pos..], prev) {
            let end = consume_local_path_end(text, pos, root_len, sep, prev);
            if end > pos + root_len {
                out.push_str("[경로 숨김]");
                prev = Some(']');
                pos = end;
                continue;
            }
        }
        let ch = text[pos..].chars().next().unwrap_or('\0');
        out.push(ch);
        prev = Some(ch);
        pos += ch.len_utf8();
    }
    out
}

fn is_email_local_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn mask_emails(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let mut local_start = i;
            while local_start > cursor && is_email_local_byte(bytes[local_start - 1]) {
                local_start -= 1;
            }
            let mut domain_end = i + 1;
            while domain_end < bytes.len() && is_email_domain_byte(bytes[domain_end]) {
                domain_end += 1;
            }
            while domain_end > i + 1 && bytes[domain_end - 1] == b'.' {
                domain_end -= 1;
            }
            let domain = &text[i + 1..domain_end];
            let valid_tld = domain.rsplit_once('.').is_some_and(|(host, tld)| {
                !host.is_empty() && tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic())
            });
            if local_start < i && valid_tld {
                out.push_str(&text[cursor..local_start]);
                out.push_str("[계정 숨김]");
                cursor = domain_end;
                i = domain_end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[cursor..]);
    out
}

pub fn sanitize_pm_display_text(raw: &str) -> String {
    let secrets_masked = crate::thread_pane::session_tool_approvals::mask_secrets_text(raw);
    let paths_masked = mask_local_paths(&secrets_masked);
    let emails_masked = mask_emails(&paths_masked);
    desk_protocol::format_visible_bidi_and_invisible(&emails_masked)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkTaskDetailSyncKey {
    pub attempt: u32,
    pub session_id: Option<String>,
    pub request_id: Option<String>,
    pub status: String,
    pub reason: Option<String>,
    pub ended_at: Option<String>,
    pub children: Option<desk_protocol::WorkTaskChildCounts>,
    pub team: Option<WorkTaskTeamSummary>,
    pub unobserved: Vec<String>,
}

impl WorkTaskDetailSyncKey {
    pub fn from_task(task: &WorkTaskItem) -> Self {
        Self {
            attempt: task.attempt,
            session_id: task.session_id.clone(),
            request_id: task.request.as_ref().map(|r| r.id.clone()),
            status: task.status.clone(),
            reason: task.reason.clone(),
            ended_at: task.ended_at.clone(),
            children: task.children.clone(),
            team: task.team.clone(),
            unobserved: task.unobserved.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkTaskChoicePreview {
    pub id: String,
    pub title: String,
    pub format: Option<String>,
    pub content: Option<String>,
}

pub fn choice_option_previews(req: &WorkTaskRequestDetail) -> Vec<WorkTaskChoicePreview> {
    let raw_options = req.content.get("options").and_then(|v| v.as_array());
    req.options
        .iter()
        .map(|opt| {
            let matched = raw_options.and_then(|items| {
                items
                    .iter()
                    .find(|item| item.get("id").and_then(|v| v.as_str()) == Some(opt.id.as_str()))
            });
            let format = matched
                .and_then(|item| item.get("format"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let content = matched
                .and_then(|item| item.get("content"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(ToString::to_string);
            WorkTaskChoicePreview {
                id: opt.id.clone(),
                title: opt.title.clone(),
                format,
                content,
            }
        })
        .collect()
}

#[derive(Debug, Default)]
pub struct PmWorkTasksUiState {
    pub connection_gen: u64,
    pub parent_session_id: Option<String>,
    pub project_id: Option<String>,
    pub request_seq: u64,
    pub detail_request_seq: u64,
    pub mutation_seq: u64,
    pub list: Option<WorkTaskListResponse>,
    pub detail: Option<(String, WorkTaskDetailResponse)>,
    pub loading: bool,
    pub detail_loading: bool,
    pub detail_in_flight_key: Option<(String, WorkTaskDetailSyncKey)>,
    pub last_detail_sync_key: Option<(String, WorkTaskDetailSyncKey)>,
    pub detail_synced_revision: Option<(String, String)>,
    pub detail_in_flight_revision: Option<(String, String)>,
    pub last_detail_sync_revision: Option<(String, String)>,
    pub error: Option<String>,
    pub error_blocks_writes: bool,
    pub busy_task_id: Option<String>,
    pub continuing_team_session_id: Option<String>,
    pub pending_resume_task_ids: std::collections::VecDeque<String>,
    pub action_error: Option<String>,
    pub device_read_only: bool,
    pub filter: PmWorkTaskFilter,
    pub sheet_open: bool,
    pub more_menu_open: bool,
    pub active_past_attempt_session_id: Option<String>,
    pub pending_decisions: HashSet<String>,
    seen_pm_answers: HashMap<(u64, String), u64>,
    pub work_task_parents: HashMap<String, String>,
    pub pm_session_ids: HashSet<String>,
    pub session_projects: HashMap<String, String>,
}

impl PmWorkTasksUiState {
    pub fn on_connection_change(&mut self, next_conn: u64) {
        self.connection_gen = next_conn;
        self.parent_session_id = None;
        self.project_id = None;
        self.request_seq = self.request_seq.wrapping_add(1);
        self.detail_request_seq = self.detail_request_seq.wrapping_add(1);
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        self.list = None;
        self.detail = None;
        self.loading = false;
        self.detail_loading = false;
        self.detail_in_flight_key = None;
        self.last_detail_sync_key = None;
        self.detail_synced_revision = None;
        self.detail_in_flight_revision = None;
        self.last_detail_sync_revision = None;
        self.error = None;
        self.error_blocks_writes = false;
        self.busy_task_id = None;
        self.continuing_team_session_id = None;
        self.pending_resume_task_ids.clear();
        self.action_error = None;
        self.device_read_only = false;
        self.filter = PmWorkTaskFilter::All;
        self.sheet_open = false;
        self.more_menu_open = false;
        self.active_past_attempt_session_id = None;
        self.pending_decisions.clear();
        self.work_task_parents.clear();
        self.pm_session_ids.clear();
        self.session_projects.clear();
    }

    pub fn sync_sessions(&mut self, sessions: &[Session]) {
        self.work_task_parents.clear();
        self.pm_session_ids.clear();
        self.session_projects.clear();
        for s in sessions {
            if let Some(pid) = s
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                self.session_projects.insert(s.id.clone(), pid.to_string());
            }
            if s.role.trim().eq_ignore_ascii_case("pm") {
                self.pm_session_ids.insert(s.id.clone());
            }
            if is_work_task_purpose(&s.purpose)
                && let Some(parent_id) = s
                    .parent_session_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty() && *v != s.id.as_str())
            {
                self.work_task_parents
                    .insert(s.id.clone(), parent_id.to_string());
            }
        }
    }

    pub fn resolve_pm_parent_for_session(&self, sid: &str) -> Option<String> {
        if let Some(parent) = self.work_task_parents.get(sid) {
            return Some(parent.clone());
        }
        if self.pm_session_ids.contains(sid) {
            return Some(sid.to_string());
        }
        if let Some((parent, _)) = self.parent_session_id.as_deref().zip(self.list.as_ref())
            && self.list.as_ref().is_some_and(|list| {
                list.tasks
                    .iter()
                    .any(|task| task.session_id.as_deref() == Some(sid))
            })
        {
            return Some(parent.to_string());
        }
        if let Some(parent) = self.parent_session_id.as_deref()
            && self.active_past_attempt_session_id.as_deref() == Some(sid)
        {
            return Some(parent.to_string());
        }
        None
    }

    pub fn is_task_session(&self, sid: &str) -> bool {
        self.work_task_parents.contains_key(sid)
            || self.list.as_ref().is_some_and(|list| {
                list.tasks
                    .iter()
                    .any(|task| task.session_id.as_deref() == Some(sid))
            })
            || self.is_past_attempt_session(sid)
    }

    pub fn is_past_attempt_session(&self, sid: &str) -> bool {
        if self.active_past_attempt_session_id.as_deref() == Some(sid) {
            return true;
        }
        if let Some((_, detail)) = &self.detail {
            let is_current = detail.task.session_id.as_deref() == Some(sid);
            if !is_current
                && detail
                    .attempts
                    .iter()
                    .any(|attempt| attempt.session_id.as_deref() == Some(sid))
            {
                return true;
            }
        }
        if self.list.is_some()
            && self.work_task_parents.contains_key(sid)
            && self.task_for_session(sid).is_none()
        {
            return true;
        }
        false
    }

    pub fn has_verified_active_task_list_for(&self, sid: &str) -> bool {
        let Some(list) = self.list.as_ref() else {
            return false;
        };
        self.parent_session_id.as_deref() == Some(list.session_id.as_str())
            && self.project_id.as_deref() == Some(list.project_id.as_str())
            && list
                .tasks
                .iter()
                .any(|task| task.session_id.as_deref() == Some(sid))
    }

    pub fn task_session_read_only_reason(
        &self,
        sid: &str,
        lang: NaraDisplayLang,
    ) -> Option<&'static str> {
        if !self.is_task_session(sid) {
            return None;
        }
        if self.is_past_attempt_session(sid) {
            return Some(lang.text(
                "지난 시도는 읽기 전용이에요.",
                "Past attempts are read-only.",
            ));
        }
        let verified_active = self.has_verified_active_task_list_for(sid);
        if self.error_blocks_writes || (self.error.is_some() && !verified_active) {
            return Some(lang.text(
                "작업 상태를 확인하지 못해 읽기 전용이에요.",
                "Task state unavailable; read-only until refreshed.",
            ));
        }
        if !verified_active && (self.loading || self.list.is_none()) {
            return Some(lang.text(
                "작업 상태를 확인하는 중이라 잠시 읽기 전용이에요.",
                "Checking task state; temporarily read-only.",
            ));
        }
        if !verified_active {
            return Some(lang.text(
                "최신 작업 시도가 아니므로 읽기 전용이에요.",
                "Not the latest task attempt; read-only.",
            ));
        }
        None
    }

    pub fn task_for_session(&self, sid: &str) -> Option<&WorkTaskItem> {
        self.list
            .as_ref()?
            .tasks
            .iter()
            .find(|task| task.session_id.as_deref() == Some(sid))
    }

    pub fn detail_for_task(&self, task_id: &str) -> Option<&WorkTaskDetailResponse> {
        self.detail
            .as_ref()
            .filter(|(id, _)| id == task_id)
            .map(|(_, detail)| detail)
    }

    pub fn clear_active_scope(&mut self) {
        self.parent_session_id = None;
        self.project_id = None;
        self.request_seq = self.request_seq.wrapping_add(1);
        self.detail_request_seq = self.detail_request_seq.wrapping_add(1);
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        self.list = None;
        self.detail = None;
        self.loading = false;
        self.detail_loading = false;
        self.detail_in_flight_key = None;
        self.last_detail_sync_key = None;
        self.detail_synced_revision = None;
        self.detail_in_flight_revision = None;
        self.last_detail_sync_revision = None;
        self.error = None;
        self.error_blocks_writes = false;
        self.busy_task_id = None;
        self.pending_resume_task_ids.clear();
        self.action_error = None;
        self.sheet_open = false;
        self.more_menu_open = false;
        self.active_past_attempt_session_id = None;
    }

    pub fn begin_list_load(
        &mut self,
        parent_session_id: String,
        project_id: Option<String>,
    ) -> (u64, String, u64) {
        let same_parent = self.parent_session_id.as_deref() == Some(parent_session_id.as_str())
            && self.project_id == project_id;
        if !same_parent {
            self.list = None;
            self.detail = None;
            self.detail_request_seq = self.detail_request_seq.wrapping_add(1);
            self.mutation_seq = self.mutation_seq.wrapping_add(1);
            self.detail_loading = false;
            self.detail_in_flight_key = None;
            self.last_detail_sync_key = None;
            self.detail_synced_revision = None;
            self.detail_in_flight_revision = None;
            self.error_blocks_writes = false;
            self.busy_task_id = None;
            self.pending_resume_task_ids.clear();
            self.filter = PmWorkTaskFilter::All;
            self.sheet_open = false;
            self.more_menu_open = false;
            self.action_error = None;
            self.active_past_attempt_session_id = None;
        }
        self.parent_session_id = Some(parent_session_id.clone());
        self.project_id = project_id;
        self.request_seq = self.request_seq.wrapping_add(1);
        self.loading = true;
        self.error = None;
        (self.connection_gen, parent_session_id, self.request_seq)
    }

    pub fn reset_detail_sync_for_task(&mut self, task_id: &str) {
        let same_in_flight = self
            .detail_in_flight_key
            .as_ref()
            .is_some_and(|(id, _)| id == task_id);
        if !same_in_flight
            && self
                .last_detail_sync_key
                .as_ref()
                .is_some_and(|(id, _)| id == task_id)
        {
            self.last_detail_sync_key = None;
            self.last_detail_sync_revision = None;
        }
    }

    pub fn plan_active_detail_refresh(
        &mut self,
        active_sid: &str,
    ) -> Option<(u64, String, String, u64)> {
        if self.is_past_attempt_session(active_sid) {
            return None;
        }
        let list_revision = self.list.as_ref()?.revision.clone();
        let task = self.task_for_session(active_sid)?;
        let task_id = task.id.clone();
        let key = WorkTaskDetailSyncKey::from_task(task);
        if self
            .detail_in_flight_key
            .as_ref()
            .is_some_and(|(id, k)| id == &task_id && k == &key)
            && self.detail_in_flight_revision == Some((task_id.clone(), list_revision.clone()))
        {
            return None;
        }
        let cached_matches = self.detail.as_ref().is_some_and(|(id, detail)| {
            id == &task_id
                && WorkTaskDetailSyncKey::from_task(&detail.task) == key
                && self.detail_synced_revision == Some((task_id.clone(), list_revision.clone()))
        });
        if cached_matches {
            self.last_detail_sync_key = Some((task_id, key));
            return None;
        }
        if self
            .last_detail_sync_key
            .as_ref()
            .is_some_and(|(id, k)| id == &task_id && k == &key)
            && self.last_detail_sync_revision == Some((task_id.clone(), list_revision))
        {
            return None;
        }
        self.begin_detail_load_with_key(task_id, Some(key))
    }

    pub fn begin_detail_load(&mut self, task_id: String) -> Option<(u64, String, String, u64)> {
        let key = self
            .list
            .as_ref()
            .and_then(|list| list.tasks.iter().find(|t| t.id == task_id))
            .map(WorkTaskDetailSyncKey::from_task);
        self.begin_detail_load_with_key(task_id, key)
    }

    fn begin_detail_load_with_key(
        &mut self,
        task_id: String,
        key: Option<WorkTaskDetailSyncKey>,
    ) -> Option<(u64, String, String, u64)> {
        let parent = self.parent_session_id.clone()?;
        self.detail_request_seq = self.detail_request_seq.wrapping_add(1);
        self.detail_loading = true;
        let rev_entry = self
            .list
            .as_ref()
            .map(|l| (task_id.clone(), l.revision.clone()));
        self.detail_in_flight_key = key.clone().map(|k| (task_id.clone(), k));
        self.detail_in_flight_revision = rev_entry.clone();
        self.last_detail_sync_key = key.map(|k| (task_id.clone(), k));
        self.last_detail_sync_revision = rev_entry;
        if self.detail.as_ref().is_some_and(|(id, _)| id != &task_id) {
            self.detail = None;
            self.detail_synced_revision = None;
        }
        Some((
            self.connection_gen,
            parent,
            task_id,
            self.detail_request_seq,
        ))
    }

    pub fn begin_mutation(&mut self, task_id: &str) -> Option<(u64, String, String, u64)> {
        if self.busy_task_id.is_some() {
            return None;
        }
        let parent = self.parent_session_id.clone()?;
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        self.busy_task_id = Some(task_id.to_string());
        self.action_error = None;
        self.more_menu_open = false;
        Some((
            self.connection_gen,
            parent,
            task_id.to_string(),
            self.mutation_seq,
        ))
    }

    pub fn accept_list(
        &mut self,
        connection: u64,
        parent_session_id: &str,
        request_seq: u64,
        result: Result<WorkTaskListResponse, PmWorkTaskActionError>,
        viewing_pm_directly: bool,
    ) -> bool {
        if connection != self.connection_gen
            || self.parent_session_id.as_deref() != Some(parent_session_id)
            || request_seq != self.request_seq
        {
            return false;
        }
        self.loading = false;
        match result {
            Ok(list) => {
                if list.session_id != parent_session_id {
                    self.error = Some("응답 대상 PM 대화가 일치하지 않아요.".to_string());
                    self.error_blocks_writes = true;
                    return true;
                }
                if let Some(expected_pid) = self.project_id.as_deref()
                    && list.project_id != expected_pid
                {
                    self.error = Some("응답 프로젝트가 현재 프로젝트와 달라요.".to_string());
                    self.error_blocks_writes = true;
                    return true;
                }
                self.project_id = Some(list.project_id.clone());
                self.error = None;
                self.error_blocks_writes = false;
                let answer_count = list.pm.answer_count;
                if let Some((detail_id, detail)) = self.detail.as_mut()
                    && let Some(list_task) = list.tasks.iter().find(|t| t.id == *detail_id)
                {
                    let list_req_id = list_task.request.as_ref().map(|r| r.id.as_str());
                    let detail_req_id = detail.request.as_ref().map(|r| r.id.as_str());
                    if list_req_id != detail_req_id
                        || list_task.attempt != detail.task.attempt
                        || list_task.session_id != detail.task.session_id
                    {
                        detail.request = None;
                    }
                }
                self.list = Some(list);
                if viewing_pm_directly {
                    self.seen_pm_answers
                        .insert((connection, parent_session_id.to_string()), answer_count);
                }
                true
            }
            Err(err) => {
                if err.is_read_only_device {
                    self.device_read_only = true;
                }
                if err.blocks_list_writes {
                    self.error_blocks_writes = true;
                }
                self.error = Some(err.message);
                true
            }
        }
    }

    pub fn accept_detail(
        &mut self,
        connection: u64,
        parent_session_id: &str,
        task_id: &str,
        request_seq: u64,
        result: Result<WorkTaskDetailResponse, PmWorkTaskActionError>,
    ) -> bool {
        if connection != self.connection_gen
            || self.parent_session_id.as_deref() != Some(parent_session_id)
            || request_seq != self.detail_request_seq
        {
            return false;
        }
        self.detail_loading = false;
        self.detail_in_flight_key = None;
        let synced_rev = self.detail_in_flight_revision.take();
        match result {
            Ok(detail) => {
                if detail.task.id != task_id {
                    return false;
                }
                self.detail_synced_revision = synced_rev.or_else(|| {
                    self.list
                        .as_ref()
                        .map(|l| (task_id.to_string(), l.revision.clone()))
                });
                self.detail = Some((task_id.to_string(), detail));
                true
            }
            Err(err) => {
                if err.is_read_only_device {
                    self.device_read_only = true;
                }
                self.action_error = Some(err.message);
                true
            }
        }
    }

    pub fn accept_mutation(
        &mut self,
        connection: u64,
        parent_session_id: &str,
        task_id: &str,
        mutation_seq: u64,
        result: Result<WorkTaskMutationResponse, PmWorkTaskActionError>,
    ) -> bool {
        if connection != self.connection_gen
            || self.parent_session_id.as_deref() != Some(parent_session_id)
            || mutation_seq != self.mutation_seq
        {
            return false;
        }
        self.busy_task_id = None;
        match result {
            Ok(updated) => {
                if updated.task.id == task_id {
                    if let Some(list) = self.list.as_mut()
                        && let Some(row) = list.tasks.iter_mut().find(|t| t.id == task_id)
                    {
                        *row = updated.task.clone();
                    }
                    if let Some((id, detail)) = self.detail.as_mut()
                        && id == task_id
                    {
                        detail.task = updated.task;
                    }
                }
                self.action_error = None;
                true
            }
            Err(err) => {
                if err.is_read_only_device {
                    self.device_read_only = true;
                }
                self.action_error = Some(err.message);
                err.should_refresh
            }
        }
    }

    pub fn should_refresh_for_ws_event(
        &self,
        connection: u64,
        event: &WorkTasksRealtimeEvent,
    ) -> bool {
        if connection != self.connection_gen {
            return false;
        }
        if self.parent_session_id.as_deref() != Some(event.session_id.as_str()) {
            return false;
        }
        if let Some(expected_pid) = self.project_id.as_deref()
            && event.project_id != expected_pid
        {
            return false;
        }
        self.list
            .as_ref()
            .is_none_or(|list| list.revision != event.revision)
    }

    pub fn mark_pm_answers_seen(&mut self) {
        let (Some(parent), Some(list)) = (self.parent_session_id.as_ref(), self.list.as_ref())
        else {
            return;
        };
        self.seen_pm_answers
            .insert((self.connection_gen, parent.clone()), list.pm.answer_count);
    }

    pub fn unread_pm_answer_count(&self) -> u64 {
        let (Some(parent), Some(list)) = (self.parent_session_id.as_ref(), self.list.as_ref())
        else {
            return 0;
        };
        let Some(&seen) = self
            .seen_pm_answers
            .get(&(self.connection_gen, parent.clone()))
        else {
            return 0;
        };
        list.pm.answer_count.saturating_sub(seen)
    }

    pub fn can_mutate(
        &self,
        caps: Option<&Capabilities>,
        guard: PmWorkTaskActionGuard,
        active_sid: Option<&str>,
    ) -> bool {
        is_pm_work_tasks_available(caps)
            && guard.connected
            && !guard.revoked
            && guard.host_mode == HostMode::Normal
            && guard.host_can_mutate
            && !guard.bots_estop
            && !self.device_read_only
            && !self.loading
            && !(self.parent_session_id.is_some() && self.list.is_none())
            && !self.error_blocks_writes
            && self.error.is_none()
            && !guard.archived
            && !active_sid.is_some_and(|sid| {
                self.task_session_read_only_reason(sid, NaraDisplayLang::Ko)
                    .is_some()
            })
    }

    pub fn can_send_task_decision(
        &self,
        caps: Option<&Capabilities>,
        guard: PmWorkTaskActionGuard,
        active_sid: Option<&str>,
        task_session_id: Option<&str>,
        request: &WorkTaskRequestDetail,
    ) -> bool {
        if !self.can_mutate(caps, guard, active_sid) {
            return false;
        }
        if task_session_id.is_none() || task_session_id != active_sid {
            return false;
        }
        if self.pending_decisions.contains(&request.id) {
            return false;
        }
        if let Some(list_task) = self.list.as_ref().and_then(|list| {
            list.tasks
                .iter()
                .find(|task| task.session_id.as_deref() == task_session_id)
        }) {
            let list_req_id = list_task.request.as_ref().map(|r| r.id.as_str());
            if list_req_id != Some(request.id.as_str())
                || list_task.session_id.as_deref() != task_session_id
            {
                return false;
            }
        }
        if matches!(request.request_type.as_str(), "send" | "send_check") {
            return request.send_content().is_some();
        }
        if request.request_type == "result" {
            if !request.options.is_empty() {
                let previews = choice_option_previews(request);
                return previews.len() == request.options.len()
                    && previews.iter().all(|p| p.content.is_some());
            }
            return request
                .content
                .get("content")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !is_empty_plan_body(s));
        }
        true
    }

    pub fn has_pm_team_summary(&self) -> bool {
        self.list.as_ref().is_some_and(|list| {
            list.pm.team.is_some()
                || list
                    .pm
                    .children
                    .as_ref()
                    .is_some_and(|counts| counts.total() > 0)
                || !list.pm.unobserved.is_empty()
        })
    }

    pub fn outcome_tally(&self) -> (usize, usize, usize, usize, usize) {
        let Some(list) = self.list.as_ref() else {
            return (0, 0, 0, 0, 0);
        };
        let mut done = 0usize;
        let mut failed = 0usize;
        let mut needs = 0usize;
        let mut running = 0usize;
        let mut waiting = 0usize;
        for task in &list.tasks {
            match task.effective_status() {
                WorkTaskStatus::Done => done += 1,
                WorkTaskStatus::Failed => failed += 1,
                WorkTaskStatus::NeedsReview => needs += 1,
                WorkTaskStatus::Running => running += 1,
                WorkTaskStatus::NotStarted | WorkTaskStatus::Waiting | WorkTaskStatus::Paused => {
                    waiting += 1
                }
            }
        }
        (done, failed, needs, running, waiting)
    }

    pub fn filtered_tasks(&self) -> Vec<&WorkTaskItem> {
        let Some(list) = self.list.as_ref() else {
            return Vec::new();
        };
        list.tasks
            .iter()
            .filter(|task| match self.filter {
                PmWorkTaskFilter::All => true,
                PmWorkTaskFilter::NeedsReview => {
                    task.effective_status() == WorkTaskStatus::NeedsReview
                }
                PmWorkTaskFilter::Running => task.effective_status() == WorkTaskStatus::Running,
            })
            .collect()
    }

    pub fn filter_counts(&self) -> (usize, usize, usize) {
        let Some(list) = self.list.as_ref() else {
            return (0, 0, 0);
        };
        let mut needs = 0usize;
        let mut running = 0usize;
        for task in &list.tasks {
            match task.effective_status() {
                WorkTaskStatus::NeedsReview => needs += 1,
                WorkTaskStatus::Running => running += 1,
                _ => {}
            }
        }
        (list.tasks.len(), needs, running)
    }
}

pub struct PmWorkTaskListCallbacks {
    pub on_select_filter: Arc<dyn Fn(PmWorkTaskFilter, &mut Window, &mut App) + 'static>,
    pub on_open_task: Arc<dyn Fn(String, String, &mut Window, &mut App) + 'static>,
    pub on_retry: Arc<dyn Fn(&mut Window, &mut App) + 'static>,
    pub on_unblock: Arc<dyn Fn(String, &mut Window, &mut App) + 'static>,
    pub on_continue_team: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
    pub can_continue_team: bool,
}

pub fn render_pm_work_task_list_panel(
    state: &PmWorkTasksUiState,
    active_session_id: Option<&str>,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    callbacks: PmWorkTaskListCallbacks,
) -> Stateful<Div> {
    let (total, needs, running) = state.filter_counts();
    let mut root = div()
        .id("pm-work-tasks-panel")
        .w_full()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(space::S2U))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(lang.text("작업 목록", "Work tasks")),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(total.to_string()),
                ),
        );

    let mut filter_bar = div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap(px(space::S1U))
        .pb(px(space::S2U))
        .border_b_1()
        .border_color(rgba(palette.line));
    for (filter, label) in [
        (
            PmWorkTaskFilter::All,
            format!("{} {total}", lang.text("전체", "All")),
        ),
        (
            PmWorkTaskFilter::NeedsReview,
            format!("{} {needs}", lang.text("확인 필요", "Needs review")),
        ),
        (
            PmWorkTaskFilter::Running,
            format!("{} {running}", lang.text("진행 중", "Running")),
        ),
    ] {
        let active = state.filter == filter;
        let on_filter = Arc::clone(&callbacks.on_select_filter);
        let id_suffix = match filter {
            PmWorkTaskFilter::All => "all",
            PmWorkTaskFilter::NeedsReview => "needs",
            PmWorkTaskFilter::Running => "running",
        };
        filter_bar = filter_bar.child(
            div()
                .id(SharedString::from(format!("pm-task-filter-{id_suffix}")))
                .cursor_pointer()
                .h(px(crate::theme::component_size::CONTROL_SM))
                .px(px(space::S2U))
                .rounded(px(radius::PILL))
                .flex()
                .items_center()
                .bg(if active {
                    rgba(palette.sel)
                } else {
                    crate::theme::transparent()
                })
                .hover(|s| s.bg(rgba(palette.hov)))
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
                    rgb(palette.fg3)
                })
                .whitespace_nowrap()
                .on_click(move |_, window, cx| on_filter(filter, window, cx))
                .child(label),
        );
    }
    root = root.child(filter_bar);

    if total > 0 {
        let (done_n, failed_n, needs_n, running_n, waiting_n) = state.outcome_tally();
        let tally_text = if lang == NaraDisplayLang::En {
            format!(
                "Done {done_n} · Failed {failed_n} · Review {needs_n} · Running {running_n} · Hold {waiting_n}"
            )
        } else {
            format!(
                "완료 {done_n} · 실패 {failed_n} · 확인 필요 {needs_n} · 진행 {running_n} · 대기/보류 {waiting_n}"
            )
        };
        root = root.child(
            div()
                .id("pm-work-tasks-tally")
                .w_full()
                .px(px(space::S1_5U))
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(tally_text),
        );
    }

    if let Some(list) = state.list.as_ref()
        && state.has_pm_team_summary()
    {
        let mut team_card = div()
            .id("pm-team-summary-card")
            .w_full()
            .flex_shrink_0()
            .p(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1U));
        let mut header_row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(lang.text("PM 팀 상태", "PM team status")),
            );
        let has_unconfirmed_children = list.pm.children.as_ref().is_some_and(|c| c.unconfirmed > 0);
        let has_unobserved = !list.pm.unobserved.is_empty();
        let header_status = if let Some(team) = list.pm.team.as_ref() {
            if team.state == "finished" && has_unconfirmed_children {
                Some((
                    lang.text("확인할 수 없음", "Unconfirmed"),
                    StatusTone::Needs,
                ))
            } else {
                Some(pm_team_state_meta(team, lang))
            }
        } else if has_unconfirmed_children || has_unobserved {
            Some((
                lang.text("확인할 수 없음", "Unconfirmed"),
                StatusTone::Needs,
            ))
        } else {
            None
        };
        if let Some((team_label, team_tone)) = header_status {
            header_row = header_row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tone_color(team_tone, palette))
                    .child(team_label),
            );
        }
        team_card = team_card.child(header_row);
        if let Some(team) = list.pm.team.as_ref()
            && let Some(usage) = pm_team_usage_label(team, lang)
        {
            team_card = team_card.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(format!("{}: {usage}", lang.text("사용량", "Usage"))),
            );
        }
        if let Some(team) = list.pm.team.as_ref()
            && let Some(stop_label) = pm_team_stop_reason_label(team.stop_reason.as_deref(), lang)
            && !team.needs_single_continue()
        {
            team_card = team_card.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(format!(
                        "{}: {stop_label}",
                        lang.text("멈춤 사유", "Stop reason")
                    )),
            );
        }
        if let Some(team) = list.pm.team.as_ref()
            && team.needs_single_continue()
        {
            let continue_hint = if team.is_budget_limit_reached() {
                lang.text("100만을 더 쓸 수 있어요.", "You can use 1M more tokens.")
            } else {
                lang.text(
                    "시간 초과로 멈췄어요. 이어서 계속할 수 있어요.",
                    "Stopped after timeout. You can continue.",
                )
            };
            let mut continue_row = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .id("pm-team-continue-hint")
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.needs))
                        .child(continue_hint),
                );
            if let Some(on_continue) = callbacks.on_continue_team.clone() {
                let target_sid = list.session_id.clone();
                let enabled = callbacks.can_continue_team
                    && !state.loading
                    && state.continuing_team_session_id.is_none();
                continue_row = continue_row.child(action_button(
                    "pm-team-continue-btn",
                    lang.text("이어 하기", "Continue"),
                    true,
                    enabled,
                    palette,
                    move |window, cx| on_continue(target_sid.clone(), window, cx),
                ));
            }
            team_card = team_card.child(continue_row);
        }
        if let Some(counts) = list.pm.children.as_ref()
            && counts.total() > 0
        {
            let mut parts = Vec::new();
            if counts.running > 0 {
                parts.push(format!(
                    "{} {}",
                    lang.text("진행", "Running"),
                    counts.running
                ));
            }
            if counts.waiting > 0 {
                parts.push(format!(
                    "{} {}",
                    lang.text("대기", "Waiting"),
                    counts.waiting
                ));
            }
            if counts.blocked > 0 {
                parts.push(format!(
                    "{} {}",
                    lang.text("막힘", "Blocked"),
                    counts.blocked
                ));
            }
            if counts.done > 0 {
                parts.push(format!("{} {}", lang.text("완료", "Done"), counts.done));
            }
            if counts.failed > 0 {
                parts.push(format!("{} {}", lang.text("실패", "Failed"), counts.failed));
            }
            if counts.cancelled > 0 {
                parts.push(format!(
                    "{} {}",
                    lang.text("취소", "Cancelled"),
                    counts.cancelled
                ));
            }
            if counts.unconfirmed > 0 {
                parts.push(format!(
                    "{} {}",
                    lang.text("확인할 수 없음", "Unconfirmed"),
                    counts.unconfirmed
                ));
            }
            team_card = team_card.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg2))
                    .child(parts.join(" · ")),
            );
        }
        let has_unconfirmed = list.pm.children.as_ref().is_some_and(|c| c.unconfirmed > 0)
            || !list.pm.unobserved.is_empty();
        if has_unconfirmed {
            team_card = team_card.child(
                div()
                    .id("pm-team-unobserved-notice")
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.needs))
                    .child(lang.text(
                        "확인할 수 없음 · 일부 팀원 상태가 확인되지 않았어요.",
                        "Unconfirmed · Some teammate states could not be verified.",
                    )),
            );
        }
        root = root.child(team_card);
    }

    if let Some(err) = state.error.as_deref() {
        let on_retry = Arc::clone(&callbacks.on_retry);
        let error_box = div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S1_5U))
            .py(px(space::S2U))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.failed))
                    .child(err.to_string()),
            )
            .child(div().flex().items_center().child(action_button(
                "pm-work-tasks-retry-btn",
                lang.text("다시 시도", "Retry"),
                false,
                !state.loading,
                palette,
                move |window, cx| on_retry(window, cx),
            )));
        root = root.child(error_box);
        if state.list.is_none() {
            return root;
        }
    }

    if state.loading && state.list.is_none() {
        return root.child(
            div()
                .px(px(space::S1_5U))
                .py(px(space::S2U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(lang.text("작업 목록을 불러오는 중이에요…", "Loading work tasks…")),
        );
    }

    let rows = state.filtered_tasks();
    if rows.is_empty() {
        return root.child(
            div()
                .px(px(space::S1_5U))
                .py(px(space::S2U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(lang.text("표시할 작업이 없어요.", "No tasks to show.")),
        );
    }

    let mut list_col = div().w_full().flex().flex_col().flex_shrink_0();
    for task in rows {
        let (status_label, tone) = status_meta(&task.status, task.reason.as_deref(), lang);
        let is_active =
            active_session_id.is_some() && task.session_id.as_deref() == active_session_id;
        let mut meta_parts = vec![task.provider.clone()];
        if let Some(comp) = completion_kind_label(&task.completion, lang) {
            meta_parts.push(comp.to_string());
        }
        if let Some(todo) = &task.todo {
            meta_parts.push(format!(
                "{} {}/{}",
                lang.text("할 일", "Todo"),
                todo.done,
                todo.total
            ));
        } else if task.unobserved.iter().any(|field| field == "todo") {
            meta_parts.push(
                lang.text("할 일 확인할 수 없음", "Todo unconfirmed")
                    .to_string(),
            );
        }
        if let Some(elapsed) = format_elapsed_short(task.elapsed_ms, lang) {
            meta_parts.push(elapsed);
        }
        if let Some(files) = task.changed_files.filter(|&n| n > 0) {
            meta_parts.push(format!("{} {files}", lang.text("바뀐 파일", "Changed")));
        } else if task.changed_files.is_none()
            && task.unobserved.iter().any(|field| field == "changedFiles")
        {
            meta_parts.push(
                lang.text("바뀐 파일 확인할 수 없음", "Changed files unconfirmed")
                    .to_string(),
            );
        }
        let task_unconfirmed = task.children.as_ref().is_some_and(|c| c.unconfirmed > 0)
            || !task.unobserved.is_empty();
        let task_budget_limit = task
            .team
            .as_ref()
            .is_some_and(WorkTaskTeamSummary::is_budget_limit_reached);
        let task_timeout_stopped = task
            .team
            .as_ref()
            .is_some_and(WorkTaskTeamSummary::is_timeout_stopped);
        if task_budget_limit {
            meta_parts.push(
                lang.text("한도 도달 · 100만 추가 가능", "Limit reached · +1M")
                    .to_string(),
            );
        } else if task_timeout_stopped {
            meta_parts.push(lang.text("시간 초과", "Timed out").to_string());
        }
        if task_unconfirmed {
            meta_parts.push(lang.text("확인할 수 없음", "Unconfirmed").to_string());
        }
        if let Some(ev) = task.skill_evidence.as_ref() {
            let (ev_label, _) = skill_evidence_status_meta(ev, lang);
            meta_parts.push(format!("{}: {ev_label}", lang.text("스킬", "Skills")));
        }
        let open_target = task.session_id.clone().map(|sid| (task.id.clone(), sid));
        let on_open = Arc::clone(&callbacks.on_open_task);
        let row_tone = match tone {
            StatusTone::Running => crate::ui_components::nara::PmTaskStatusTone::Running,
            StatusTone::Needs => crate::ui_components::nara::PmTaskStatusTone::Waiting,
            StatusTone::Done => crate::ui_components::nara::PmTaskStatusTone::Done,
            StatusTone::Failed | StatusTone::Refusal => {
                crate::ui_components::nara::PmTaskStatusTone::Failed
            }
            _ => crate::ui_components::nara::PmTaskStatusTone::Idle,
        };
        let row = crate::ui_components::nara::render_pm_task_row(
            crate::ui_components::nara::PmTaskRowSpec {
                task_id: task.id.clone(),
                title: sanitize_pm_display_text(&task.title),
                status_label: status_label.to_string(),
                status_tone: row_tone,
                summary: meta_parts.join(" · "),
                selected: is_active,
                interactive: open_target.is_some(),
                on_open_detail: open_target.map(|(tid, sid)| {
                    std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                        on_open(tid.clone(), sid.clone(), window, cx);
                    }) as crate::ui_components::nara::ClosedSlotCallback
                }),
            },
            palette,
        );
        list_col = list_col.child(row);
    }
    root.child(list_col)
}

pub struct PmWorkTaskBackBarProps<'a> {
    pub task: Option<&'a WorkTaskItem>,
    pub unread_pm_answers: u64,
    pub is_past_attempt: bool,
    pub menu_open: bool,
    pub can_mutate: bool,
    pub busy: bool,
    pub action_error: Option<&'a str>,
    pub lang: NaraDisplayLang,
    pub palette: &'static ThemePalette,
}

pub struct PmWorkTaskBackBarCallbacks {
    pub on_back_to_pm: Arc<dyn Fn(&mut Window, &mut App) + 'static>,
    pub on_toggle_menu: Arc<dyn Fn(&mut Window, &mut App) + 'static>,
    pub on_mutate: Arc<dyn Fn(String, PmWorkTaskMutationAction, &mut Window, &mut App) + 'static>,
    pub on_continue_team: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
    pub on_unblock: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
}

pub fn render_pm_work_task_back_bar(
    props: PmWorkTaskBackBarProps<'_>,
    callbacks: PmWorkTaskBackBarCallbacks,
) -> Stateful<Div> {
    let palette = props.palette;
    let lang = props.lang;
    let on_back = Arc::clone(&callbacks.on_back_to_pm);
    let mut left = div()
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .id("work-task-back-to-pm")
                .cursor_pointer()
                .h(px(crate::theme::component_size::CONTROL_SM))
                .px(px(space::S2U))
                .rounded(px(radius::SM))
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .hover(|s| s.bg(rgba(palette.hov)))
                .on_click(move |_, window, cx| on_back(window, cx))
                .child(icon_svg(
                    IconName::ArrowLeft,
                    space::S3_5U,
                    Hsla::from(rgb(palette.fg2)),
                ))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .whitespace_nowrap()
                        .child(lang.text("PM 대화", "PM chat")),
                )
                .when(props.unread_pm_answers > 0, |d| {
                    d.child(
                        div()
                            .id("work-task-back-to-pm-count")
                            .px(px(space::S1_5U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.action_bg))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.action_fg))
                            .child(format!("+{}", props.unread_pm_answers.min(99))),
                    )
                }),
        );
    if let Some(task) = props.task {
        let (label, tone) = status_meta(&task.status, task.reason.as_deref(), lang);
        left = left.child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tone_color(tone, palette))
                .whitespace_nowrap()
                .child(label),
        );
    }
    if props.is_past_attempt {
        left = left.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(lang.text("지난 시도 · 읽기 전용", "Past attempt · Read only")),
        );
    }

    let team_needs_continue = props.task.is_some_and(|task| {
        task.team
            .as_ref()
            .is_some_and(WorkTaskTeamSummary::needs_single_continue)
    });
    let team_budget_limit = props.task.is_some_and(|task| {
        task.team
            .as_ref()
            .is_some_and(WorkTaskTeamSummary::is_budget_limit_reached)
    });
    if team_needs_continue && !props.is_past_attempt {
        let hint = if team_budget_limit {
            lang.text("100만을 더 쓸 수 있어요", "1M more available")
        } else {
            lang.text("시간 초과", "Timed out")
        };
        left = left.child(
            div()
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.needs))
                .whitespace_nowrap()
                .child(hint),
        );
    }
    let continue_session_id = props
        .task
        .filter(|_| !props.is_past_attempt && team_needs_continue)
        .and_then(|task| task.session_id.clone());
    let action_btn = props
        .task
        .filter(|_| !props.is_past_attempt)
        .and_then(|task| {
            if team_needs_continue {
                task.can_resume.then(|| {
                    (
                        task.id.clone(),
                        PmWorkTaskMutationAction::Resume,
                        lang.text("이어 하기", "Continue"),
                        IconName::Play,
                    )
                })
            } else if task.can_pause {
                Some((
                    task.id.clone(),
                    PmWorkTaskMutationAction::Pause,
                    lang.text("멈추기", "Pause"),
                    IconName::Pause,
                ))
            } else if task.can_resume {
                Some((
                    task.id.clone(),
                    PmWorkTaskMutationAction::Resume,
                    lang.text("이어 가기", "Resume"),
                    IconName::Play,
                ))
            } else {
                None
            }
        });

    let unblock_action = props
        .task
        .filter(|task| {
            !props.is_past_attempt
                && task
                    .reason
                    .as_deref()
                    .is_some_and(is_blocked_work_task_reason)
        })
        .and_then(|task| {
            task.unblock
                .clone()
                .zip(unblock_label(task.unblock.as_deref(), lang))
        });

    let mut right = div().relative().flex().items_center().flex_shrink_0();
    if let Some((task_id, action, action_label, icon)) = action_btn {
        let on_mutate = Arc::clone(&callbacks.on_mutate);
        let enabled = props.can_mutate && !props.busy;
        if team_needs_continue {
            let on_continue_team = callbacks.on_continue_team.clone();
            right = right.child(action_button(
                "pm-task-budget-resume-btn",
                action_label,
                true,
                enabled,
                palette,
                move |window, cx| {
                    if let (Some(sid), Some(cb)) =
                        (continue_session_id.as_ref(), on_continue_team.as_ref())
                    {
                        cb(sid.clone(), window, cx);
                    } else {
                        on_mutate(task_id.clone(), action, window, cx);
                    }
                },
            ));
        } else {
            let on_toggle = Arc::clone(&callbacks.on_toggle_menu);
            let on_unblock_cb = callbacks.on_unblock.clone();
            right = right
                .child(
                    div()
                        .id("pm-task-more-toggle")
                        .cursor_pointer()
                        .h(px(crate::theme::component_size::CONTROL_SM))
                        .w(px(crate::theme::component_size::CONTROL_SM))
                        .rounded(px(radius::SM))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .on_click(move |_, window, cx| on_toggle(window, cx))
                        .child(icon_svg(
                            IconName::Dots,
                            space::S3_5U,
                            Hsla::from(rgb(palette.fg2)),
                        )),
                )
                .when(props.menu_open, |d| {
                    d.child(
                        div()
                            .id("pm-task-more-menu")
                            .absolute()
                            .right_0()
                            .top(px(crate::theme::component_size::CONTROL_SM + space::S1U))
                            .min_w(px(space::both_sides(space::S9U)))
                            .p(px(space::S1U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.surface_card))
                            .border(px(crate::theme::border::HAIRLINE))
                            .border_color(rgba(palette.line))
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .id("pm-task-more-action")
                                    .h(px(crate::theme::component_size::CONTROL_SM))
                                    .px(px(space::S2_5U))
                                    .rounded(px(radius::SM))
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .when(enabled, |btn| {
                                        btn.cursor_pointer()
                                            .hover(|s| s.bg(rgba(palette.hov)))
                                            .on_click(move |_, window, cx| {
                                                on_mutate(task_id.clone(), action, window, cx);
                                            })
                                    })
                                    .text_size(px(type_scale::UI))
                                    .text_color(if enabled {
                                        rgb(palette.fg)
                                    } else {
                                        rgb(palette.text_disabled)
                                    })
                                    .child(icon_svg(
                                        icon,
                                        space::S3_5U,
                                        Hsla::from(rgb(if enabled {
                                            palette.fg2
                                        } else {
                                            palette.text_disabled
                                        })),
                                    ))
                                    .child(action_label),
                            )
                            .when_some(
                                unblock_action.clone().zip(on_unblock_cb),
                                |menu, ((target, label), cb)| {
                                    menu.child(
                                        div()
                                            .id("pm-task-more-unblock")
                                            .h(px(crate::theme::component_size::CONTROL_SM))
                                            .px(px(space::S2_5U))
                                            .rounded(px(radius::SM))
                                            .flex()
                                            .items_center()
                                            .gap(px(space::S1_5U))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgba(palette.hov)))
                                            .on_click(move |_, window, cx| {
                                                cb(target.clone(), window, cx);
                                            })
                                            .text_size(px(type_scale::UI))
                                            .text_color(rgb(palette.fg))
                                            .child(label),
                                    )
                                },
                            ),
                    )
                });
        }
    } else if let Some(((target, label), on_unblock_cb)) = unblock_action.zip(callbacks.on_unblock)
    {
        let on_toggle = Arc::clone(&callbacks.on_toggle_menu);
        right = right
            .child(
                div()
                    .id("pm-task-more-toggle")
                    .cursor_pointer()
                    .h(px(crate::theme::component_size::CONTROL_SM))
                    .w(px(crate::theme::component_size::CONTROL_SM))
                    .rounded(px(radius::SM))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(rgba(palette.hov)))
                    .on_click(move |_, window, cx| on_toggle(window, cx))
                    .child(icon_svg(
                        IconName::Dots,
                        space::S3_5U,
                        Hsla::from(rgb(palette.fg2)),
                    )),
            )
            .when(props.menu_open, |d| {
                d.child(
                    div()
                        .id("pm-task-more-menu")
                        .absolute()
                        .right_0()
                        .top(px(crate::theme::component_size::CONTROL_SM + space::S1U))
                        .min_w(px(space::both_sides(space::S9U)))
                        .p(px(space::S1U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.surface_card))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(rgba(palette.line))
                        .child(
                            div()
                                .id("pm-task-more-unblock")
                                .h(px(crate::theme::component_size::CONTROL_SM))
                                .px(px(space::S2_5U))
                                .rounded(px(radius::SM))
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(palette.hov)))
                                .on_click(move |_, window, cx| {
                                    on_unblock_cb(target.clone(), window, cx);
                                })
                                .text_size(px(type_scale::UI))
                                .text_color(rgb(palette.fg))
                                .child(label),
                        ),
                )
            });
    }

    div()
        .id("pm-work-task-back-bar")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .border_b_1()
        .border_color(rgba(palette.line))
        .bg(rgb(palette.bg))
        .child(
            div()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(left)
                .child(right),
        )
        .when_some(props.action_error, |col, err| {
            col.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .pb(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.failed))
                    .child(err.to_string()),
            )
        })
}

pub struct PmWorkTaskDecisionCallbacks {
    pub on_respond:
        Arc<dyn Fn(String, String, String, RuntimeResponse, &mut Window, &mut App) + 'static>,
    pub on_open_attempt: Arc<dyn Fn(String, String, &mut Window, &mut App) + 'static>,
}

pub fn render_pm_work_task_decision_card(
    detail: &WorkTaskDetailResponse,
    can_respond: bool,
    busy: bool,
    free_text_question_card: Option<Div>,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    callbacks: PmWorkTaskDecisionCallbacks,
) -> Option<Stateful<Div>> {
    let has_attempts = !detail.attempts.is_empty();
    let has_children = !detail.child_items.is_empty();
    let has_skill_evidence = detail.task.skill_evidence.is_some();
    let req = detail.request.as_ref();
    if req.is_none() && !has_attempts && !has_children && !has_skill_evidence {
        return None;
    }

    let mut wrap = div()
        .id("pm-task-decision-wrap")
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));

    if let Some(req) = req {
        let task_session_id = detail.task.session_id.clone();
        let is_send = req.request_type == "send";
        let is_send_check = req.request_type == "send_check";
        let is_choice = req.request_type == "result" && !req.options.is_empty();
        let is_approval = req.request_type == "result" && req.options.is_empty();
        let badge_label = if is_send {
            lang.text("발송 별도 승인", "Separate send approval")
        } else if is_send_check {
            lang.text("발송 확인", "Confirm delivery")
        } else {
            lang.text("결과 확인", "Review")
        };

        let mut card = div()
            .id(SharedString::from(format!(
                "pm-task-decision-{}",
                detail.task.id
            )))
            .w_full()
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.lift))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(if is_send || is_send_check {
                palette.tint_border(palette.needs)
            } else {
                rgba(palette.line)
            })
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(sanitize_pm_display_text(&req.title)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if is_send || is_send_check {
                                rgb(palette.needs)
                            } else {
                                rgb(palette.fg3)
                            })
                            .child(badge_label),
                    ),
            );

        let enabled = can_respond && !busy && task_session_id.is_some();
        if is_send || is_send_check {
            let send_content = req.send_content();
            let has_send_content = send_content.is_some();
            if let Some(send) = send_content {
                let recipients_text = if send.recipients.is_empty() {
                    send.account_label.clone()
                } else {
                    send.recipients.join(", ")
                };
                let mut kv = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .text_size(px(type_scale::XS2))
                    .child(div().text_color(rgb(palette.fg2)).child(format!(
                        "{}: {} ({})",
                        lang.text("보내는 계정", "Account"),
                        send.account_label,
                        send.kind
                    )))
                    .child(div().text_color(rgb(palette.fg2)).child(format!(
                        "{}: {recipients_text}",
                        lang.text("받는 곳", "Recipients")
                    )));
                if let Some(subject) = send.subject.as_deref() {
                    kv = kv.child(
                        div()
                            .text_color(rgb(palette.fg2))
                            .child(format!("{}: {subject}", lang.text("제목", "Subject"))),
                    );
                }
                card = card.child(kv).child(
                    div()
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s1))
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg))
                        .child(send.body),
                );
            } else {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.failed))
                        .child(lang.text(
                            "발송 대상과 본문을 확인하지 못해 승인할 수 없어요.",
                            "Cannot approve without recipient and body details.",
                        )),
                );
            }
            let send_ready = enabled && has_send_content;
            if is_send {
                let tid = detail.task.id.clone();
                let rid = req.id.clone();
                let sid = task_session_id.clone().unwrap_or_default();
                let on_ok = Arc::clone(&callbacks.on_respond);
                let on_no = Arc::clone(&callbacks.on_respond);
                let tid2 = tid.clone();
                let rid2 = rid.clone();
                let sid2 = sid.clone();
                card = card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::S2U))
                        .child(action_button(
                            "pm-send-approve-btn",
                            lang.text("발송 승인", "Approve send"),
                            true,
                            send_ready,
                            palette,
                            move |window, cx| {
                                on_ok(
                                    tid.clone(),
                                    sid.clone(),
                                    rid.clone(),
                                    RuntimeResponse::Approval {
                                        decision: ApprovalDecision::AllowOnce,
                                        message: None,
                                        decided_by: None,
                                    },
                                    window,
                                    cx,
                                );
                            },
                        ))
                        .child(action_button(
                            "pm-send-deny-btn",
                            lang.text("거절", "Deny"),
                            false,
                            enabled,
                            palette,
                            move |window, cx| {
                                on_no(
                                    tid2.clone(),
                                    sid2.clone(),
                                    rid2.clone(),
                                    RuntimeResponse::Approval {
                                        decision: ApprovalDecision::Deny,
                                        message: None,
                                        decided_by: None,
                                    },
                                    window,
                                    cx,
                                );
                            },
                        )),
                );
            } else {
                let mut row = div().flex().flex_wrap().gap(px(space::S2U));
                for (choice_id, choice_label, primary) in [
                    ("sent", lang.text("보내졌어요", "Sent"), true),
                    (
                        "not_sent",
                        lang.text("보내지지 않았어요", "Not sent"),
                        false,
                    ),
                ] {
                    let tid = detail.task.id.clone();
                    let rid = req.id.clone();
                    let sid = task_session_id.clone().unwrap_or_default();
                    let on_pick = Arc::clone(&callbacks.on_respond);
                    row = row.child(action_button(
                        SharedString::from(format!("pm-send-check-{choice_id}")),
                        choice_label,
                        primary,
                        send_ready,
                        palette,
                        move |window, cx| {
                            let answers = BTreeMap::from([(
                                "choice".to_string(),
                                vec![choice_id.to_string()],
                            )]);
                            on_pick(
                                tid.clone(),
                                sid.clone(),
                                rid.clone(),
                                RuntimeResponse::Answer { answers },
                                window,
                                cx,
                            );
                        },
                    ));
                }
                card = card.child(row);
            }
        } else if is_choice || (req.request_type == "question" && !req.options.is_empty()) {
            let answer_key = if req.request_type == "question" {
                "answer"
            } else {
                "choice"
            };
            if let Some(summary) = req
                .content
                .get("summary")
                .or_else(|| req.content.get("context"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(sanitize_pm_display_text(summary)),
                );
            }
            let choice_previews = is_choice.then(|| choice_option_previews(req));
            if let Some(previews) = choice_previews.as_ref() {
                let mut preview_col = div().w_full().flex().flex_col().gap(px(space::S1_5U));
                for preview in previews {
                    let safe_title = sanitize_pm_display_text(&preview.title);
                    let header = match preview.format.as_deref() {
                        Some(fmt) => format!("{safe_title} ({fmt})"),
                        None => safe_title,
                    };
                    let mut box_el = div()
                        .id(SharedString::from(format!(
                            "pm-task-choice-preview-{}",
                            preview.id
                        )))
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s1))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg2))
                                .child(header),
                        );
                    if let Some(body) = preview.content.as_deref() {
                        box_el = box_el.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg))
                                .child(sanitize_pm_display_text(body)),
                        );
                    } else {
                        box_el = box_el.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.failed))
                                .child(lang.text(
                                    "선택안 내용을 확인하지 못해 승인할 수 없어요.",
                                    "Cannot approve without option preview content.",
                                )),
                        );
                    }
                    preview_col = preview_col.child(box_el);
                }
                card = card.child(preview_col);
            }
            let mut opts = div().flex().flex_wrap().gap(px(space::S2U));
            for opt in &req.options {
                let opt_enabled = enabled
                    && choice_previews.as_ref().is_none_or(|previews| {
                        previews
                            .iter()
                            .find(|p| p.id == opt.id)
                            .is_some_and(|p| p.content.is_some())
                    });
                let tid = detail.task.id.clone();
                let rid = req.id.clone();
                let sid = task_session_id.clone().unwrap_or_default();
                let opt_id = opt.id.clone();
                let key_str = answer_key.to_string();
                let on_pick = Arc::clone(&callbacks.on_respond);
                opts = opts.child(action_button(
                    SharedString::from(format!("pm-task-opt-{}", opt.id)),
                    sanitize_pm_display_text(&opt.title),
                    false,
                    opt_enabled,
                    palette,
                    move |window, cx| {
                        let answers = BTreeMap::from([(key_str.clone(), vec![opt_id.clone()])]);
                        on_pick(
                            tid.clone(),
                            sid.clone(),
                            rid.clone(),
                            RuntimeResponse::Answer { answers },
                            window,
                            cx,
                        );
                    },
                ));
            }
            card = card.child(opts);
        } else if req.request_type == "question" {
            if let Some(question_card) = free_text_question_card {
                card = card.child(question_card);
            } else {
                if let Some(context) = req
                    .content
                    .get("context")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    card = card.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child(sanitize_pm_display_text(context)),
                    );
                }
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.failed))
                        .child(lang.text(
                            "질문 입력창을 준비하지 못했어요. 최신 상태를 다시 불러와 주세요.",
                            "Could not open the answer input. Refresh and try again.",
                        )),
                );
            }
        } else if is_approval {
            let summary = req
                .content
                .get("summary")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let body = req
                .content
                .get("content")
                .and_then(|v| v.as_str())
                .filter(|s| !is_empty_plan_body(s));
            if let Some(summary) = summary
                && body.is_none_or(|b| b.trim() != summary)
            {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(sanitize_pm_display_text(summary)),
                );
            }
            if let Some(body) = body {
                card = card.child(
                    div()
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s1))
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.fg))
                        .child(sanitize_pm_display_text(body)),
                );
            } else {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.failed))
                        .child(lang.text(
                            "승인할 본문을 확인하지 못해 승인할 수 없어요.",
                            "Cannot approve without review content.",
                        )),
                );
            }
            let approve_enabled = enabled && body.is_some();
            let tid = detail.task.id.clone();
            let rid = req.id.clone();
            let sid = task_session_id.clone().unwrap_or_default();
            let tid2 = tid.clone();
            let rid2 = rid.clone();
            let sid2 = sid.clone();
            let on_ok = Arc::clone(&callbacks.on_respond);
            let on_no = Arc::clone(&callbacks.on_respond);
            card = card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .child(action_button(
                        "pm-result-approve-btn",
                        lang.text("승인", "Approve"),
                        true,
                        approve_enabled,
                        palette,
                        move |window, cx| {
                            on_ok(
                                tid.clone(),
                                sid.clone(),
                                rid.clone(),
                                RuntimeResponse::Approval {
                                    decision: ApprovalDecision::AllowOnce,
                                    message: None,
                                    decided_by: None,
                                },
                                window,
                                cx,
                            );
                        },
                    ))
                    .child(action_button(
                        "pm-result-deny-btn",
                        lang.text("거절", "Deny"),
                        false,
                        enabled,
                        palette,
                        move |window, cx| {
                            on_no(
                                tid2.clone(),
                                sid2.clone(),
                                rid2.clone(),
                                RuntimeResponse::Approval {
                                    decision: ApprovalDecision::Deny,
                                    message: None,
                                    decided_by: None,
                                },
                                window,
                                cx,
                            );
                        },
                    )),
            );
        }

        wrap = wrap.child(card);
    }

    if let Some(ev) = detail.task.skill_evidence.as_ref() {
        wrap = wrap.child(render_skill_evidence_panel(&detail.task, ev, lang, palette));
    }

    if has_children {
        wrap = wrap.child(render_child_items(&detail.child_items, lang, palette));
    }

    if has_attempts {
        wrap = wrap.child(render_past_attempts(
            &detail.task.id,
            &detail.attempts,
            lang,
            palette,
            callbacks.on_open_attempt,
        ));
    }

    Some(wrap)
}

fn render_compact_chip(label: String, tone: StatusTone, palette: &'static ThemePalette) -> Div {
    let (fg, bg, border) = palette.badge_colors(tone);
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S1_5U))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .bg(bg)
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(border)
        .text_size(px(type_scale::XS3))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(label)
}

fn render_skill_evidence_panel(
    task: &WorkTaskItem,
    ev: &WorkTaskSkillEvidence,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let (ev_label, ev_tone) = skill_evidence_status_meta(ev, lang);
    let (sub_label, sub_tone) = result_submission_meta(task, lang);
    let mut header_chips = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U))
        .child(render_compact_chip(ev_label.to_string(), ev_tone, palette));
    if ev.is_selective_unsupported() {
        header_chips = header_chips.child(
            div()
                .id("pm-skill-selective-unsupported")
                .child(render_compact_chip(
                    lang.text("선택형 미지원", "Selective unsupported")
                        .to_string(),
                    StatusTone::Needs,
                    palette,
                )),
        );
    }
    header_chips = header_chips.child(div().id("pm-skill-submit-support").child(
        render_compact_chip(sub_label.to_string(), sub_tone, palette),
    ));
    let read_note = if ev.worker_read_confirmed {
        lang.text("작업자 읽기 확인됨", "Worker read confirmed")
    } else {
        lang.text(
            "전달과 실제 적용은 별개예요 · 작업자 읽기 미확인",
            "Delivery is separate from application · Worker read unconfirmed",
        )
    };
    let mut panel = div()
        .id("pm-task-skill-evidence")
        .w_full()
        .p(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(lang.text("스킬 전달 근거", "Skill delivery evidence")),
        )
        .child(header_chips)
        .child(
            div()
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg3))
                .child(read_note),
        );
    for skill in &ev.skills {
        let mut meta = Vec::new();
        if let Some(src) = skill.source.as_deref().filter(|s| !s.trim().is_empty()) {
            meta.push(src.to_string());
        }
        if let Some(ch) = skill
            .delivery_channel
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            meta.push(ch.to_string());
        }
        let status_text = if skill.missing || skill.status == "failed" {
            lang.text("실패/누락", "Failed/Missing")
        } else if skill.body_delivered_to_worker {
            lang.text("전달됨", "Delivered")
        } else {
            lang.text("미확인", "Unverified")
        };
        meta.push(status_text.to_string());
        panel = panel.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(skill.skill_id.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(meta.join(" · ")),
                ),
        );
    }
    panel
}

fn render_child_items(
    items: &[WorkTaskChildItem],
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let mut col = div()
        .id("pm-task-child-items")
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .pt(px(space::S1U))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(format!(
                    "{} ({})",
                    lang.text("팀원 진행 현황", "Teammates"),
                    items.len()
                )),
        );
    for item in items {
        let (label, tone) = pm_child_item_status_meta(item, lang);
        let raw_title = item
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(item.id.as_str());
        let title = sanitize_pm_display_text(raw_title);
        let mut sub_parts = Vec::new();
        if let Some(role) = item.role.as_deref().filter(|s| !s.trim().is_empty()) {
            sub_parts.push(sanitize_pm_display_text(role));
        }
        if let Some(tokens) = item.total_tokens {
            sub_parts.push(format!("{} tok", format_tokens_compact(tokens)));
        }
        if let Some(summary) = item.summary.as_deref().filter(|s| !s.trim().is_empty()) {
            sub_parts.push(sanitize_pm_display_text(summary));
        }
        col = col.child(
            div()
                .w_full()
                .py(px(space::S1U))
                .border_b_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .child(title),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tone_color(tone, palette))
                                .child(label),
                        ),
                )
                .when(!sub_parts.is_empty(), |row| {
                    row.child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(sub_parts.join(" · ")),
                    )
                }),
        );
    }
    col
}

fn render_past_attempts(
    task_id: &str,
    attempts: &[WorkTaskAttempt],
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    on_open_attempt: Arc<dyn Fn(String, String, &mut Window, &mut App) + 'static>,
) -> Div {
    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .pt(px(space::S1U))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(lang.text("지난 시도", "Past attempts")),
        );
    for attempt in attempts {
        let (label, tone) = status_meta(&attempt.status, attempt.reason.as_deref(), lang);
        let sid_opt = attempt.session_id.clone();
        let tid = task_id.to_string();
        let on_open = Arc::clone(&on_open_attempt);
        col = col.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .py(px(space::S1U))
                .border_b_1()
                .border_color(rgba(palette.line))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(tone_color(tone, palette))
                        .child(format!(
                            "{}{} · {label}",
                            attempt.attempt,
                            lang.text("번째", " try")
                        )),
                )
                .when_some(sid_opt, |row, sid| {
                    row.child(
                        div()
                            .id(SharedString::from(format!(
                                "pm-attempt-open-{}-{}",
                                task_id, attempt.attempt
                            )))
                            .cursor_pointer()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
                            .on_click(move |_, window, cx| {
                                on_open(tid.clone(), sid.clone(), window, cx)
                            })
                            .child(lang.text("읽기 전용 열기", "Open read-only")),
                    )
                }),
        );
    }
    col
}

fn action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (bg, fg) = if primary {
        crate::theme::primary_action_style(palette, enabled)
    } else if enabled {
        (rgb(palette.s2), rgb(palette.fg))
    } else {
        (rgb(palette.s1), rgb(palette.text_disabled))
    };
    div()
        .id(id.into())
        .h(px(crate::theme::component_size::CONTROL_SM))
        .px(px(space::S3U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .bg(bg)
        .text_size(px(type_scale::UI))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when(enabled, |d| {
            d.cursor_pointer()
                .on_click(move |_, window, cx| on_click(window, cx))
        })
        .child(label.into())
}

pub fn render_pm_work_task_mobile_pill(
    count: usize,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3U))
        .pt(px(space::S1_5U))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id("pm-work-tasks-mobile-trigger")
                .cursor_pointer()
                .h(px(crate::theme::component_size::CONTROL_MD))
                .px(px(space::S3_5U))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.lift))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .on_click(move |_, window, cx| on_open(window, cx))
                .child(format!("{} {count}", lang.text("작업", "Tasks"))),
        )
}

pub fn render_pm_work_task_sheet_overlay(
    panel: Stateful<Div>,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    on_close: Arc<dyn Fn(&mut Window, &mut App) + 'static>,
) -> Stateful<Div> {
    let on_bg = Arc::clone(&on_close);
    let on_btn = Arc::clone(&on_close);
    div()
        .id("pm-work-tasks-sheet-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(palette.scrim))
        .flex()
        .justify_end()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| on_bg(window, cx))
        .child(
            div()
                .id("pm-work-tasks-sheet-panel")
                .w(px(nara_layout::OVERVIEW_CARD_WIDTH_PX))
                .h_full()
                .bg(rgb(palette.surface_card))
                .border_l_1()
                .border_color(rgba(palette.line))
                .p(px(space::S3U))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .overflow_y_scroll()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div().w_full().flex().items_center().justify_end().child(
                        div()
                            .id("pm-work-tasks-sheet-close")
                            .cursor_pointer()
                            .h(px(crate::theme::component_size::CONTROL_SM))
                            .px(px(space::S2U))
                            .rounded(px(radius::SM))
                            .flex()
                            .items_center()
                            .hover(|s| s.bg(rgba(palette.hov)))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .on_click(move |_, window, cx| on_btn(window, cx))
                            .child(lang.text("닫기", "Close")),
                    ),
                )
                .child(panel),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{
        CAPABILITIES_SCHEMA, CapabilityId, CapabilityState, CapabilityUnavailableReason,
    };
    use serde_json::{Value, json};

    const FIXTURE: &str =
        include_str!("../../../../../design/fixtures/pm-work-tasks/responses.json");

    fn fixture_doc() -> Value {
        serde_json::from_str(FIXTURE).expect("fixture json")
    }

    fn available_caps() -> Capabilities {
        Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::SessionsPmWorkTasks.id().to_string(),
                CapabilityState::Available,
            )]),
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        }
    }

    fn normal_guard() -> PmWorkTaskActionGuard {
        PmWorkTaskActionGuard {
            connected: true,
            revoked: false,
            host_mode: HostMode::Normal,
            host_can_mutate: true,
            bots_estop: false,
            archived: false,
        }
    }

    #[test]
    fn guards_stale_wrong_pm_wrong_project_and_connection_switch() {
        let doc = fixture_doc();
        let list: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list parse");

        let mut state = PmWorkTasksUiState::default();
        let (c1, p1, seq1) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        let (_, _, seq2) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(!state.accept_list(c1, &p1, seq1, Ok(list.clone()), false));

        let mut wrong_pm = list.clone();
        wrong_pm.session_id = "other-pm".to_string();
        assert!(state.accept_list(c1, &p1, seq2, Ok(wrong_pm), false));
        assert!(state.list.is_none());

        let (_, _, seq3) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        let mut wrong_proj = list.clone();
        wrong_proj.project_id = "other-project".to_string();
        assert!(state.accept_list(c1, &p1, seq3, Ok(wrong_proj), false));
        assert!(state.list.is_none());

        let (_, _, seq4) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c1, &p1, seq4, Ok(list.clone()), true));
        assert_eq!(state.unread_pm_answer_count(), 0);

        let mut bumped = list.clone();
        bumped.pm.answer_count = 3;
        bumped.revision = "fedcba9876543210".to_string();
        let (_, _, seq5) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c1, &p1, seq5, Ok(bumped), false));
        assert_eq!(state.unread_pm_answer_count(), 3);
        state.mark_pm_answers_seen();
        assert_eq!(state.unread_pm_answer_count(), 0);

        state.on_connection_change(2);
        assert!(state.list.is_none());
        assert_eq!(state.unread_pm_answer_count(), 0);
        assert!(!state.accept_list(c1, &p1, seq5, Ok(list), false));
    }

    #[test]
    fn past_attempt_offline_readonly_and_missing_send_fields_block_actions() {
        let doc = fixture_doc();
        let detail: WorkTaskDetailResponse =
            serde_json::from_value(doc["details"]["sendOpen"].clone()).expect("send detail");
        let retried: WorkTaskDetailResponse =
            serde_json::from_value(doc["details"]["retriedDone"].clone()).expect("retried detail");
        let mut list: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list");
        let caps = available_caps();
        let guard = normal_guard();

        let mut state = PmWorkTasksUiState::default();
        list.tasks.push(retried.task.clone());
        let (c, p, lseq) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c, &p, lseq, Ok(list), false));
        state.detail = Some(("slice-copy-3".to_string(), retried));
        assert!(state.is_past_attempt_session("session-copy-1"));
        assert!(!state.is_past_attempt_session("session-copy-3"));
        assert!(!state.can_mutate(Some(&caps), guard, Some("session-copy-1")));
        assert!(state.can_mutate(Some(&caps), guard, Some("session-copy-3")));
        assert!(!state.can_mutate(
            Some(&caps),
            PmWorkTaskActionGuard {
                connected: false,
                ..guard
            },
            Some("session-copy-3"),
        ));
        assert!(!state.can_mutate(
            Some(&caps),
            PmWorkTaskActionGuard {
                bots_estop: true,
                ..guard
            },
            Some("session-copy-3"),
        ));
        assert!(!state.can_mutate(
            Some(&caps),
            PmWorkTaskActionGuard {
                host_mode: HostMode::BootHold,
                ..guard
            },
            Some("session-copy-3"),
        ));
        assert!(!state.can_mutate(
            Some(&caps),
            PmWorkTaskActionGuard {
                host_can_mutate: false,
                ..guard
            },
            Some("session-copy-3"),
        ));

        let disabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::SessionsPmWorkTasks.id().to_string(),
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::Disabled,
                },
            )]),
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        };
        assert!(!state.can_mutate(Some(&disabled_caps), guard, Some("session-copy-3")));

        let send_req = detail.request.clone().expect("send req");
        assert!(state.can_send_task_decision(
            Some(&caps),
            guard,
            Some("session-mail"),
            Some("session-mail"),
            &send_req,
        ));
        assert!(!state.can_send_task_decision(
            Some(&caps),
            PmWorkTaskActionGuard {
                bots_estop: true,
                ..guard
            },
            Some("session-mail"),
            Some("session-mail"),
            &send_req,
        ));
        assert!(!state.can_send_task_decision(
            Some(&caps),
            PmWorkTaskActionGuard {
                host_mode: HostMode::Quarantine,
                ..guard
            },
            Some("session-mail"),
            Some("session-mail"),
            &send_req,
        ));
        assert!(!state.can_send_task_decision(
            Some(&caps),
            guard,
            Some("other-session"),
            Some("session-mail"),
            &send_req,
        ));

        let mut missing_body = send_req.clone();
        missing_body
            .content
            .as_object_mut()
            .expect("obj")
            .remove("body");
        assert!(!state.can_send_task_decision(
            Some(&caps),
            guard,
            Some("session-mail"),
            Some("session-mail"),
            &missing_body,
        ));

        state.device_read_only = true;
        assert!(!state.can_mutate(Some(&caps), guard, Some("session-copy-3")));
    }

    #[test]
    fn task_session_read_only_fails_closed_for_loading_error_and_unlisted_past_attempts() {
        let doc = fixture_doc();
        let list: WorkTaskListResponse = serde_json::from_value(doc["list"].clone()).expect("list");
        let mut state = PmWorkTasksUiState::default();
        state
            .work_task_parents
            .insert("session-copy".to_string(), "session-pm".to_string());
        state
            .work_task_parents
            .insert("session-old-copy".to_string(), "session-pm".to_string());

        assert!(
            state
                .task_session_read_only_reason("session-copy", NaraDisplayLang::Ko)
                .is_some()
        );
        assert!(
            state
                .task_session_read_only_reason("session-pm", NaraDisplayLang::Ko)
                .is_none()
        );

        let (c, p, lseq) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(
            state
                .task_session_read_only_reason("session-copy", NaraDisplayLang::Ko)
                .is_some()
        );

        assert!(state.accept_list(
            c,
            &p,
            lseq,
            Err(PmWorkTaskActionError::plain("offline")),
            false,
        ));
        assert!(
            state
                .task_session_read_only_reason("session-copy", NaraDisplayLang::Ko)
                .is_some()
        );

        let (_, _, lseq2) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c, &p, lseq2, Ok(list), false));
        assert!(
            state
                .task_session_read_only_reason("session-copy", NaraDisplayLang::Ko)
                .is_none()
        );
        assert!(state.is_past_attempt_session("session-old-copy"));
        assert!(
            state
                .task_session_read_only_reason("session-old-copy", NaraDisplayLang::Ko)
                .is_some()
        );

        let (_, _, lseq3) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(
            state
                .task_session_read_only_reason("session-copy", NaraDisplayLang::Ko)
                .is_none()
        );
        assert!(
            state
                .task_session_read_only_reason("session-old-copy", NaraDisplayLang::Ko)
                .is_some()
        );
        assert!(state.accept_list(
            c,
            &p,
            lseq3,
            Err(PmWorkTaskActionError::plain("timeout")),
            false,
        ));
        assert!(
            state
                .task_session_read_only_reason("session-copy", NaraDisplayLang::Ko)
                .is_none()
        );
        assert!(
            state
                .task_session_read_only_reason("session-old-copy", NaraDisplayLang::Ko)
                .is_some()
        );

        let hard_err = PmWorkTaskActionError::from_desk_error(
            &DeskError::HttpStatus {
                status: 403,
                message: json!({ "error": { "code": "owner_required", "message": "denied" } })
                    .to_string(),
            },
            NaraDisplayLang::Ko,
        );
        assert!(hard_err.blocks_list_writes);
        let missing = PmWorkTaskActionError::from_desk_error(
            &DeskError::HttpStatus {
                status: 404,
                message: json!({ "error": { "code": "session_not_found" } }).to_string(),
            },
            NaraDisplayLang::Ko,
        );
        assert!(missing.blocks_list_writes);
        let (_, _, lseq4) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c, &p, lseq4, Err(hard_err), false));
        assert!(
            state
                .task_session_read_only_reason("session-copy", NaraDisplayLang::Ko)
                .is_some()
        );
        let (_, _, _lseq5) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(
            state
                .task_session_read_only_reason("session-copy", NaraDisplayLang::Ko)
                .is_some()
        );
    }

    #[test]
    fn free_text_question_builds_wreq_meta_and_rejects_option_questions() {
        let doc = fixture_doc();
        let question_open: WorkTaskDetailResponse =
            serde_json::from_value(doc["details"]["questionOpen"].clone()).expect("questionOpen");
        let with_options = question_open.request.clone().expect("req");
        assert!(build_work_task_question_meta("session-survey", &with_options).is_none());

        let mut free_text = with_options;
        free_text.options.clear();
        let meta = build_work_task_question_meta("session-survey", &free_text)
            .expect("free-text question meta");
        assert_eq!(meta.inbox_id, free_text.id);
        assert_eq!(meta.request_id, free_text.id);
        assert_eq!(meta.session_id, "session-survey");
        assert_eq!(meta.questions.len(), 1);
        assert_eq!(meta.questions[0].id, "answer");
        assert!(meta.questions[0].options.is_empty());
        assert!(meta.questions[0].allow_free_text);
    }

    #[test]
    fn ws_event_filter_checks_connection_pm_project_and_revision() {
        let doc = fixture_doc();
        let list: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list parse");
        let mut state = PmWorkTasksUiState::default();
        let (c, p, seq) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        state.accept_list(c, &p, seq, Ok(list), false);

        let same_rev = WorkTasksRealtimeEvent {
            action: "updated".to_string(),
            project_id: "project-1".to_string(),
            session_id: "session-pm".to_string(),
            revision: "0123456789abcdef".to_string(),
            at: "2026-12-23T05:00:00Z".to_string(),
        };
        assert!(!state.should_refresh_for_ws_event(c, &same_rev));

        let next_rev = WorkTasksRealtimeEvent {
            revision: "9999999999999999".to_string(),
            ..same_rev.clone()
        };
        assert!(state.should_refresh_for_ws_event(c, &next_rev));
        assert!(!state.should_refresh_for_ws_event(c + 1, &next_rev));

        let other_pm = WorkTasksRealtimeEvent {
            session_id: "other-pm".to_string(),
            ..next_rev.clone()
        };
        assert!(!state.should_refresh_for_ws_event(c, &other_pm));

        let other_project = WorkTasksRealtimeEvent {
            project_id: "other-project".to_string(),
            ..next_rev
        };
        assert!(!state.should_refresh_for_ws_event(c, &other_project));
    }

    #[test]
    fn unknown_server_status_and_reason_render_needs_review() {
        assert_eq!(
            status_meta("mystery_status", None, NaraDisplayLang::Ko),
            ("확인 필요", StatusTone::Needs)
        );
        assert_eq!(
            status_meta("running", Some("mystery_reason"), NaraDisplayLang::Ko),
            ("확인 필요", StatusTone::Needs)
        );
        assert_eq!(
            status_meta("done", None, NaraDisplayLang::Ko),
            ("완료", StatusTone::Done)
        );
        assert_eq!(
            format_elapsed_short(Some(120_000), NaraDisplayLang::Ko),
            Some("2분".to_string())
        );
        assert_eq!(format_elapsed_short(None, NaraDisplayLang::Ko), None);
    }

    #[test]
    fn filter_counts_and_past_attempt_sidebar_classification() {
        let doc = fixture_doc();
        let list: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list parse");
        let mut state = PmWorkTasksUiState::default();
        let (c, p, seq) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        state.accept_list(c, &p, seq, Ok(list), false);
        assert_eq!(state.filter_counts(), (6, 5, 0));
        state.filter = PmWorkTaskFilter::NeedsReview;
        assert_eq!(state.filtered_tasks().len(), 5);
        state.filter = PmWorkTaskFilter::Running;
        assert_eq!(state.filtered_tasks().len(), 0);
        assert!(is_work_task_purpose("work_task"));
        assert!(!is_work_task_purpose("chat"));
        let err = PmWorkTaskActionError::from_desk_error(
            &DeskError::HttpStatus {
                status: 503,
                message:
                    json!({ "error": { "code": "capability_unavailable", "message": "disabled" } })
                        .to_string(),
            },
            NaraDisplayLang::Ko,
        );
        assert_eq!(err.code.as_deref(), Some("capability_unavailable"));
        assert!(!err.should_refresh);
    }

    #[test]
    fn detail_sync_refetches_on_new_request_and_revision_without_duplicates_or_stale_overwrite() {
        let doc = fixture_doc();
        let approval_open: WorkTaskDetailResponse =
            serde_json::from_value(doc["details"]["approvalOpen"].clone()).expect("approvalOpen");
        let list_base: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list");
        let caps = available_caps();

        let mut running_task = approval_open.task.clone();
        running_task.status = "running".to_string();
        running_task.reason = None;
        running_task.request = None;

        let mut running_detail = approval_open.clone();
        running_detail.task = running_task.clone();
        running_detail.request = None;

        let mut list_running = list_base.clone();
        list_running.tasks = vec![running_task];

        let mut state = PmWorkTasksUiState::default();
        let (c, p, lseq1) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c, &p, lseq1, Ok(list_running), false));

        let (dc1, dp1, dt1, dseq1) = state
            .plan_active_detail_refresh("session-copy")
            .expect("initial detail fetch");
        assert_eq!(dt1, "slice-copy");
        assert!(state.plan_active_detail_refresh("session-copy").is_none());
        assert!(state.accept_detail(dc1, &dp1, &dt1, dseq1, Ok(running_detail)));
        assert!(state.plan_active_detail_refresh("session-copy").is_none());

        let mut list_req1 = list_base.clone();
        list_req1.revision = "1111111111111111".to_string();
        list_req1.tasks = vec![approval_open.task.clone()];
        let (_, _, lseq2) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c, &p, lseq2, Ok(list_req1), false));

        let (dc2, dp2, dt2, dseq2) = state
            .plan_active_detail_refresh("session-copy")
            .expect("refetch when request transitions from null to wreq-copy");
        assert_ne!(dseq2, dseq1);
        assert!(state.plan_active_detail_refresh("session-copy").is_none());

        let mut task_req2 = approval_open.task.clone();
        let mut req2_summary = task_req2.request.clone().expect("req summary");
        req2_summary.id = "wreq-copy-2".to_string();
        task_req2.request = Some(req2_summary);
        let mut list_req2 = list_base.clone();
        list_req2.revision = "2222222222222222".to_string();
        list_req2.tasks = vec![task_req2.clone()];
        let (_, _, lseq3) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c, &p, lseq3, Ok(list_req2), false));

        let (dc3, dp3, dt3, dseq3) = state
            .plan_active_detail_refresh("session-copy")
            .expect("preempt in-flight detail on revision request wreq-copy-2");
        assert!(!state.accept_detail(dc2, &dp2, &dt2, dseq2, Ok(approval_open.clone())));

        let mut detail_req2 = approval_open.clone();
        detail_req2.task = task_req2;
        if let Some(req) = detail_req2.request.as_mut() {
            req.id = "wreq-copy-2".to_string();
        }
        assert!(state.accept_detail(dc3, &dp3, &dt3, dseq3, Ok(detail_req2.clone())));
        assert_eq!(
            state
                .detail_for_task("slice-copy")
                .and_then(|d| d.request.as_ref())
                .map(|r| r.id.as_str()),
            Some("wreq-copy-2")
        );
        assert!(state.plan_active_detail_refresh("session-copy").is_none());

        let mut list_cleared = list_base;
        list_cleared.revision = "3333333333333333".to_string();
        let mut cleared_task = approval_open.task;
        cleared_task.request = None;
        cleared_task.status = "running".to_string();
        cleared_task.reason = None;
        list_cleared.tasks = vec![cleared_task];
        let (_, _, lseq4) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c, &p, lseq4, Ok(list_cleared), false));
        assert!(
            state
                .detail_for_task("slice-copy")
                .and_then(|d| d.request.as_ref())
                .is_none()
        );
        assert!(!state.can_send_task_decision(
            Some(&caps),
            normal_guard(),
            Some("session-copy"),
            Some("session-copy"),
            detail_req2.request.as_ref().expect("req2"),
        ));

        let (dc4, dp4, dt4, dseq4) = state
            .plan_active_detail_refresh("session-copy")
            .expect("refetch when request closes");
        assert!(state.accept_detail(
            dc4,
            &dp4,
            &dt4,
            dseq4,
            Err(PmWorkTaskActionError::plain("transient")),
        ));
        assert!(state.plan_active_detail_refresh("session-copy").is_none());
        state.reset_detail_sync_for_task("slice-copy");
        assert!(state.plan_active_detail_refresh("session-copy").is_some());
    }

    #[test]
    fn choice_option_previews_match_fixture_and_fail_closed_when_content_missing() {
        let doc = fixture_doc();
        let choice_open: WorkTaskDetailResponse =
            serde_json::from_value(doc["details"]["choiceOpen"].clone()).expect("choiceOpen");
        let req = choice_open.request.expect("choice request");
        let previews = choice_option_previews(&req);
        assert_eq!(previews.len(), 2);
        assert_eq!(previews[0].id, "option-1");
        assert_eq!(previews[0].format.as_deref(), Some("svg"));
        assert_eq!(
            previews[0].content.as_deref(),
            Some("<svg xmlns='http://www.w3.org/2000/svg'/>")
        );
        assert_eq!(previews[1].id, "option-2");
        assert_eq!(previews[1].format.as_deref(), Some("html"));
        assert_eq!(previews[1].content.as_deref(), Some("<p>차가운 색</p>"));

        let caps = available_caps();
        let state = PmWorkTasksUiState::default();
        assert!(state.can_send_task_decision(
            Some(&caps),
            normal_guard(),
            Some("session-poster"),
            Some("session-poster"),
            &req,
        ));

        let mut missing_content = req.clone();
        missing_content.content["options"][1]
            .as_object_mut()
            .expect("opt obj")
            .remove("content");
        assert!(!state.can_send_task_decision(
            Some(&caps),
            normal_guard(),
            Some("session-poster"),
            Some("session-poster"),
            &missing_content,
        ));

        let mut whitespace_content = req;
        whitespace_content.content["options"][1]["content"] = json!("   \n\t ");
        assert!(!state.can_send_task_decision(
            Some(&caps),
            normal_guard(),
            Some("session-poster"),
            Some("session-poster"),
            &whitespace_content,
        ));

        let approval_open: WorkTaskDetailResponse =
            serde_json::from_value(doc["details"]["approvalOpen"].clone()).expect("approvalOpen");
        let approval_req = approval_open.request.expect("approval request");
        assert!(state.can_send_task_decision(
            Some(&caps),
            normal_guard(),
            Some("session-copy"),
            Some("session-copy"),
            &approval_req,
        ));
        let mut blank_approval = approval_req.clone();
        blank_approval.content["content"] = json!("   ");
        assert!(!state.can_send_task_decision(
            Some(&caps),
            normal_guard(),
            Some("session-copy"),
            Some("session-copy"),
            &blank_approval,
        ));
        let mut empty_json_approval = approval_req;
        empty_json_approval.content["content"] = json!("{}");
        assert!(!state.can_send_task_decision(
            Some(&caps),
            normal_guard(),
            Some("session-copy"),
            Some("session-copy"),
            &empty_json_approval,
        ));

        let q_detail: WorkTaskDetailResponse =
            serde_json::from_value(doc["details"]["questionOpen"].clone()).expect("questionOpen");
        let unconfirmed_child = q_detail
            .child_items
            .iter()
            .find(|c| c.unconfirmed)
            .expect("unconfirmed teammate");
        assert_eq!(
            pm_child_item_status_meta(unconfirmed_child, NaraDisplayLang::Ko),
            ("확인할 수 없음", StatusTone::Needs)
        );
        let usage_wait_child = q_detail
            .child_items
            .iter()
            .find(|c| c.waiting.as_deref() == Some("usage_limit"))
            .expect("usage limit teammate");
        assert_eq!(
            pm_child_item_status_meta(usage_wait_child, NaraDisplayLang::Ko),
            ("한도 대기", StatusTone::Needs)
        );
        let budget_team = WorkTaskTeamSummary {
            state: "stopped".to_string(),
            used_tokens: 1_000_000,
            limit_tokens: 1_000_000,
            usage_complete: false,
            stop_reason: Some("budget".to_string()),
        };
        assert!(budget_team.is_budget_limit_reached());
        assert!(budget_team.needs_single_continue());
        assert_eq!(
            pm_team_state_meta(&budget_team, NaraDisplayLang::Ko),
            ("한도 도달", StatusTone::Needs)
        );
        let timeout_team = WorkTaskTeamSummary {
            state: "stopped".to_string(),
            used_tokens: 420_000,
            limit_tokens: 1_000_000,
            usage_complete: true,
            stop_reason: Some("timeout".to_string()),
        };
        assert!(timeout_team.is_timeout_stopped());
        assert!(timeout_team.needs_single_continue());
        assert_eq!(
            pm_team_state_meta(&timeout_team, NaraDisplayLang::Ko),
            ("시간 초과", StatusTone::Needs)
        );
        assert_eq!(
            pm_team_stop_reason_label(Some("mystery_code"), NaraDisplayLang::Ko),
            Some("확인할 수 없음")
        );
        assert!(
            pm_team_usage_label(&budget_team, NaraDisplayLang::Ko)
                .expect("usage")
                .contains("일부 추정")
        );

        let selective_ev = WorkTaskSkillEvidence {
            status: "unobservable".to_string(),
            reason: Some("skill_transport_unsupported".to_string()),
            ..Default::default()
        };
        assert!(selective_ev.is_selective_unsupported());
        assert_eq!(
            skill_evidence_status_meta(&selective_ev, NaraDisplayLang::Ko),
            ("미확인", StatusTone::Needs)
        );
        assert_eq!(
            result_submission_meta(&q_detail.task, NaraDisplayLang::Ko),
            ("제출 지원", StatusTone::Done)
        );

        assert_eq!(
            sanitize_pm_display_text("파일 /Users/alice/My Project/src/main.rs 확인"),
            "파일 [경로 숨김] 확인"
        );
        assert_eq!(
            sanitize_pm_display_text("파일 \"/Users/alice/계약 기밀자료.pdf\" 확인"),
            "파일 \"[경로 숨김]\" 확인"
        );
        assert_eq!(
            sanitize_pm_display_text("파일 /Users/alice/계약  기밀자료.pdf 확인"),
            "파일 [경로 숨김] 확인"
        );
        assert_eq!(
            sanitize_pm_display_text("파일 /Users/alice/보고서 (최종).pdf 확인"),
            "파일 [경로 숨김] 확인"
        );
        assert_eq!(
            sanitize_pm_display_text("파일 \"/Users/alice/인사 평가 최종본\" 확인"),
            "파일 \"[경로 숨김]\" 확인"
        );
        assert_eq!(
            sanitize_pm_display_text("(/Users/alice/plan.pdf) 확인"),
            "([경로 숨김]) 확인"
        );
        let mut recovery_lock_state = PmWorkTasksUiState::default();
        recovery_lock_state.continuing_team_session_id = Some("session-a".to_string());
        recovery_lock_state.clear_active_scope();
        assert_eq!(
            recovery_lock_state.continuing_team_session_id.as_deref(),
            Some("session-a")
        );
        let _ = recovery_lock_state
            .begin_list_load("session-b".to_string(), Some("project-1".to_string()));
        assert_eq!(
            recovery_lock_state.continuing_team_session_id.as_deref(),
            Some("session-a")
        );
        recovery_lock_state.on_connection_change(2);
        assert_eq!(recovery_lock_state.continuing_team_session_id, None);
        assert_eq!(
            sanitize_pm_display_text("파일 \"/Users/alice/May Payroll Report.pdf\" 확인"),
            "파일 \"[경로 숨김]\" 확인"
        );
        assert_eq!(
            sanitize_pm_display_text("파일 /Users/alice/May Payroll Report.pdf 확인"),
            "파일 [경로 숨김] 확인"
        );
        assert_eq!(
            sanitize_pm_display_text("윈도우 C:\\Users\\Alice Smith\\doc.txt 실패"),
            "윈도우 [경로 숨김] 실패"
        );
        assert_eq!(
            sanitize_pm_display_text("홈 ~/My Folder/plan.md 및 file:///tmp/a.log"),
            "홈 [경로 숨김] 및 [경로 숨김]"
        );
        assert_eq!(
            sanitize_pm_display_text("연락 alice.bob@example.com \u{202E}숨김"),
            "연락 [계정 숨김] <U+202E>숨김"
        );
        assert!(
            !sanitize_pm_display_text("token=ghp_123456789012345678901234")
                .contains("ghp_123456789012345678901234")
        );

        let mut loading_state = PmWorkTasksUiState::default();
        let (lc, lp, lseq) =
            loading_state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(!loading_state.can_mutate(Some(&caps), normal_guard(), Some("session-pm")));
        let mut rev_list: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list");
        let target_sid = rev_list.tasks[0].session_id.clone().expect("sid");
        assert!(loading_state.accept_list(lc, &lp, lseq, Ok(rev_list.clone()), false));
        assert!(loading_state.can_mutate(Some(&caps), normal_guard(), Some(&target_sid)));
        let (dc, dp, dtid, dseq) = loading_state
            .plan_active_detail_refresh(&target_sid)
            .expect("initial detail refresh");
        let mut mock_detail = q_detail.clone();
        mock_detail.task = rev_list.tasks[0].clone();
        assert!(loading_state.accept_detail(dc, &dp, &dtid, dseq, Ok(mock_detail)));
        assert!(
            loading_state
                .plan_active_detail_refresh(&target_sid)
                .is_none()
        );
        rev_list.revision = format!("{}-next", rev_list.revision);
        let (lc2, lp2, lseq2) =
            loading_state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(!loading_state.can_mutate(Some(&caps), normal_guard(), Some(&target_sid)));
        assert!(loading_state.accept_list(lc2, &lp2, lseq2, Ok(rev_list), false));
        assert!(
            loading_state
                .plan_active_detail_refresh(&target_sid)
                .is_some()
        );
    }
}
