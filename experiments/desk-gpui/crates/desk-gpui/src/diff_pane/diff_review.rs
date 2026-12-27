use std::collections::HashMap;

use desk_protocol::{DiffLineKind, VirtualDiffRow};

use crate::diff_pane::DiffScopeChoice;
use crate::ui_components::nara::NaraDisplayLang;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffSide {
    Additions,
    Deletions,
}

impl DiffSide {
    pub const fn word(self) -> &'static str {
        match self {
            Self::Additions => "new",
            Self::Deletions => "old",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ReviewRange {
    pub start: u64,
    pub side: DiffSide,
    pub end: u64,
    pub end_side: DiffSide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewEntry {
    pub path: String,
    pub range: ReviewRange,
    pub quote: Vec<String>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchRow {
    pub marker: char,
    pub text: String,
    pub old_line: Option<u64>,
    pub new_line: Option<u64>,
}

impl PatchRow {
    fn formatted(&self) -> String {
        let mut out = String::with_capacity(self.text.len() + 1);
        out.push(self.marker);
        out.push_str(&self.text);
        out
    }

    fn line_for(&self, side: DiffSide) -> Option<u64> {
        match side {
            DiffSide::Additions => self.new_line,
            DiffSide::Deletions => self.old_line,
        }
    }

    fn resolve_side(&self, picked: DiffSide) -> DiffSide {
        if self.line_for(picked).is_some() {
            picked
        } else if self.marker == '-' {
            DiffSide::Deletions
        } else {
            DiffSide::Additions
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    pub id: String,
    pub path: String,
    pub scope_key: String,
    pub range: ReviewRange,
    pub moved: Option<ReviewRange>,
    pub quote: Vec<String>,
    pub body: String,
    pub draft: Option<String>,
    pub outdated: bool,
}

impl ReviewComment {
    pub fn current_range(&self) -> ReviewRange {
        self.moved.unwrap_or(self.range)
    }

    pub fn is_unsaved(&self) -> bool {
        self.draft
            .as_deref()
            .is_some_and(|draft| draft.trim() != self.body.trim())
    }

    pub fn is_saved(&self) -> bool {
        !self.body.trim().is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedLineAnchor {
    pub file_index: usize,
    pub row_index: usize,
    pub line_number: u64,
    pub side: DiffSide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineSelection {
    pub file_index: usize,
    pub start_row_index: usize,
    pub start_line: u64,
    pub start_side: DiffSide,
    pub end_row_index: usize,
    pub end_line: u64,
    pub end_side: DiffSide,
}

impl LineSelection {
    pub fn single(anchor: SelectedLineAnchor) -> Self {
        Self {
            file_index: anchor.file_index,
            start_row_index: anchor.row_index,
            start_line: anchor.line_number,
            start_side: anchor.side,
            end_row_index: anchor.row_index,
            end_line: anchor.line_number,
            end_side: anchor.side,
        }
    }

    pub fn extend_to(self, anchor: SelectedLineAnchor) -> Self {
        if self.file_index != anchor.file_index {
            return Self::single(anchor);
        }
        Self {
            file_index: self.file_index,
            start_row_index: self.start_row_index,
            start_line: self.start_line,
            start_side: self.start_side,
            end_row_index: anchor.row_index,
            end_line: anchor.line_number,
            end_side: anchor.side,
        }
    }

    pub fn contains_row(&self, file_index: usize, row_index: usize) -> bool {
        if self.file_index != file_index {
            return false;
        }
        let lo = self.start_row_index.min(self.end_row_index);
        let hi = self.start_row_index.max(self.end_row_index);
        row_index >= lo && row_index <= hi
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewSendBlockReason {
    NoSession,
    Offline,
    Archived,
    ReadOnly,
    UnsavedEdit,
    Empty,
    InFlight,
}

impl ReviewSendBlockReason {
    pub const fn message(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::NoSession => lang.text("선택된 세션이 없어요.", "No active session selected."),
            Self::Offline => lang.text(
                "오프라인 상태라 리뷰 의견을 보낼 수 없어요.",
                "Offline: review comments cannot be sent.",
            ),
            Self::Archived => lang.text(
                "보관한 대화라 의견을 보낼 수 없어요.",
                "This conversation is archived, so review comments cannot be sent.",
            ),
            Self::ReadOnly => lang.text(
                "읽기 전용 상태라 리뷰 의견을 보낼 수 없어요.",
                "Read-only mode: review comments cannot be sent.",
            ),
            Self::UnsavedEdit => lang.text(
                "편집 중인 의견을 먼저 저장하거나 취소하세요.",
                "Save or cancel the comment you're editing first.",
            ),
            Self::Empty => lang.text(
                "보낼 리뷰 의견이 없어요.",
                "No saved review comments to send.",
            ),
            Self::InFlight => lang.text("리뷰 의견을 보내는 중…", "Sending review comments…"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewNotice {
    pub is_error: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct DiffReviewState {
    comments_by_session: HashMap<String, Vec<ReviewComment>>,
    active_session_id: Option<String>,
    active_project_id: Option<String>,
    next_id: u64,
    pub selection: Option<LineSelection>,
    pub editing_id: Option<String>,
    pub list_expanded: bool,
    pub sending: bool,
    pub pending_sent_ids: Vec<(String, String)>,
    pub notice: Option<ReviewNotice>,
}

impl DiffReviewState {
    pub fn set_session_context(
        &mut self,
        session_id: Option<&str>,
        project_id: Option<&str>,
    ) -> bool {
        let project_changed = self.active_project_id.as_deref() != project_id
            && self.active_project_id.is_some()
            && project_id.is_some();
        let session_changed = self.active_session_id.as_deref() != session_id;
        if project_changed {
            self.comments_by_session.clear();
            self.pending_sent_ids.clear();
            self.sending = false;
            self.notice = None;
        }
        if session_changed || project_changed {
            self.selection = None;
            self.editing_id = None;
            self.list_expanded = false;
            self.pending_sent_ids.clear();
            self.sending = false;
            self.notice = None;
        }
        self.active_session_id = session_id.map(str::to_string);
        self.active_project_id = project_id.map(str::to_string);
        session_changed || project_changed
    }

    pub fn clear_all(&mut self) {
        self.comments_by_session.clear();
        self.active_session_id = None;
        self.active_project_id = None;
        self.selection = None;
        self.editing_id = None;
        self.list_expanded = false;
        self.sending = false;
        self.pending_sent_ids.clear();
        self.notice = None;
    }

    pub fn active_comments(&self) -> &[ReviewComment] {
        let Some(sid) = self.active_session_id.as_deref() else {
            return &[];
        };
        self.comments_by_session
            .get(sid)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn saved_comments(&self) -> Vec<&ReviewComment> {
        self.active_comments()
            .iter()
            .filter(|c| c.is_saved())
            .collect()
    }

    pub fn saved_count(&self) -> usize {
        self.active_comments()
            .iter()
            .filter(|c| c.is_saved())
            .count()
    }

    pub fn has_unsaved_edit(&self) -> bool {
        self.active_comments().iter().any(ReviewComment::is_unsaved)
    }

    pub fn editing_comment(&self) -> Option<&ReviewComment> {
        let id = self.editing_id.as_deref()?;
        self.active_comments().iter().find(|c| c.id == id)
    }

    pub fn start_comment(
        &mut self,
        path: String,
        scope_key: String,
        range: ReviewRange,
        quote: Vec<String>,
    ) -> Option<String> {
        let sid = self.active_session_id.clone()?;
        if let Some(existing_id) = self.editing_id.take() {
            self.cancel_comment(&existing_id);
        }
        self.next_id = self.next_id.wrapping_add(1);
        let id = format!("rc-{}", self.next_id);
        self.comments_by_session
            .entry(sid)
            .or_default()
            .push(ReviewComment {
                id: id.clone(),
                path,
                scope_key,
                range,
                moved: None,
                quote,
                body: String::new(),
                draft: Some(String::new()),
                outdated: false,
            });
        self.editing_id = Some(id.clone());
        self.notice = None;
        Some(id)
    }

    pub fn begin_edit(&mut self, id: &str) -> Option<String> {
        if self.sending {
            return None;
        }
        let sid = self.active_session_id.clone()?;
        let body = {
            let list = self.comments_by_session.get_mut(&sid)?;
            let item = list.iter_mut().find(|c| c.id == id)?;
            item.draft = Some(item.body.clone());
            item.body.clone()
        };
        if let Some(prev) = self.editing_id.take()
            && prev != id
        {
            self.cancel_comment(&prev);
        }
        self.editing_id = Some(id.to_string());
        Some(body)
    }

    pub fn save_comment(&mut self, id: &str, raw_text: &str) -> bool {
        if self.sending {
            return false;
        }
        let Some(sid) = self.active_session_id.clone() else {
            return false;
        };
        let trimmed = raw_text.trim().to_string();
        let mut changed = false;
        if let Some(list) = self.comments_by_session.get_mut(&sid) {
            if let Some(pos) = list.iter().position(|c| c.id == id) {
                if trimmed.is_empty() {
                    if list[pos].body.is_empty() {
                        list.remove(pos);
                    } else {
                        list[pos].draft = None;
                    }
                } else {
                    list[pos].body = trimmed;
                    list[pos].draft = None;
                    changed = true;
                }
            }
            if list.is_empty() {
                self.comments_by_session.remove(&sid);
            }
        }
        if self.editing_id.as_deref() == Some(id) {
            self.editing_id = None;
            self.selection = None;
        }
        changed
    }

    pub fn set_draft(&mut self, id: &str, text: String) {
        let Some(sid) = self.active_session_id.as_deref() else {
            return;
        };
        if let Some(item) = self
            .comments_by_session
            .get_mut(sid)
            .and_then(|list| list.iter_mut().find(|c| c.id == id))
        {
            item.draft = Some(text);
        }
    }

    pub fn cancel_comment(&mut self, id: &str) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        if let Some(list) = self.comments_by_session.get_mut(&sid) {
            if let Some(pos) = list.iter().position(|c| c.id == id) {
                if list[pos].body.is_empty() {
                    list.remove(pos);
                } else {
                    list[pos].draft = None;
                }
            }
            if list.is_empty() {
                self.comments_by_session.remove(&sid);
            }
        }
        if self.editing_id.as_deref() == Some(id) {
            self.editing_id = None;
            self.selection = None;
        }
    }

    pub fn remove_comment(&mut self, id: &str) {
        if self.sending {
            return;
        }
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        if let Some(list) = self.comments_by_session.get_mut(&sid) {
            list.retain(|c| c.id != id);
            if list.is_empty() {
                self.comments_by_session.remove(&sid);
            }
        }
        if self.editing_id.as_deref() == Some(id) {
            self.editing_id = None;
            self.selection = None;
        }
    }

    pub fn discard_active_session(&mut self) {
        if self.sending {
            return;
        }
        if let Some(sid) = self.active_session_id.as_deref() {
            self.comments_by_session.remove(sid);
        }
        self.selection = None;
        self.editing_id = None;
        self.list_expanded = false;
        self.notice = None;
    }

    pub fn evaluate_send_blocked(
        &self,
        connected: bool,
        archived: bool,
        read_only: bool,
    ) -> Option<ReviewSendBlockReason> {
        if self.active_session_id.is_none() {
            return Some(ReviewSendBlockReason::NoSession);
        }
        if self.sending {
            return Some(ReviewSendBlockReason::InFlight);
        }
        if archived {
            return Some(ReviewSendBlockReason::Archived);
        }
        if read_only {
            return Some(ReviewSendBlockReason::ReadOnly);
        }
        if !connected {
            return Some(ReviewSendBlockReason::Offline);
        }
        if self.has_unsaved_edit() {
            return Some(ReviewSendBlockReason::UnsavedEdit);
        }
        if self.saved_count() == 0 {
            return Some(ReviewSendBlockReason::Empty);
        }
        None
    }

    pub fn begin_send(&mut self) -> Option<(String, String)> {
        let sid = self.active_session_id.clone()?;
        if self.sending || self.has_unsaved_edit() {
            return None;
        }
        let entries: Vec<ReviewEntry> = self
            .saved_comments()
            .into_iter()
            .map(|c| ReviewEntry {
                path: c.path.clone(),
                range: c.current_range(),
                quote: c.quote.clone(),
                body: c.body.clone(),
            })
            .collect();
        if entries.is_empty() {
            return None;
        }
        let message = format_review_message(&entries);
        self.pending_sent_ids = self
            .saved_comments()
            .into_iter()
            .map(|c| (c.id.clone(), c.body.clone()))
            .collect();
        self.sending = true;
        self.notice = None;
        Some((sid, message))
    }

    pub fn finish_send(
        &mut self,
        session_id: &str,
        result: Result<(), String>,
        lang: NaraDisplayLang,
    ) {
        if self.active_session_id.as_deref() != Some(session_id) {
            return;
        }
        let sent_ids = std::mem::take(&mut self.pending_sent_ids);
        self.sending = false;
        match result {
            Ok(()) => {
                if let Some(list) = self.comments_by_session.get_mut(session_id) {
                    list.retain(|c| {
                        !sent_ids
                            .iter()
                            .any(|(id, body)| id == &c.id && &c.body == body && c.draft.is_none())
                    });
                    if list.is_empty() {
                        self.comments_by_session.remove(session_id);
                    }
                }
                self.list_expanded = false;
                self.notice = Some(ReviewNotice {
                    is_error: false,
                    text: lang
                        .text("리뷰 의견을 보냈어요.", "Review sent to the agent.")
                        .to_string(),
                });
            }
            Err(err) => {
                self.notice = Some(ReviewNotice {
                    is_error: true,
                    text: format!(
                        "{}: {err}",
                        lang.text("리뷰를 보내지 못했어요", "Review not sent")
                    ),
                });
            }
        }
    }

    pub fn reanchor_for_rows(
        &mut self,
        scope_key: &str,
        rows: &[VirtualDiffRow],
        files: &[String],
    ) {
        let Some(sid) = self.active_session_id.as_deref() else {
            return;
        };
        let Some(list) = self.comments_by_session.get_mut(sid) else {
            return;
        };
        let mut patch_by_path: HashMap<&str, Vec<PatchRow>> = HashMap::new();
        for row in rows {
            if let VirtualDiffRow::Line {
                file_index,
                kind,
                old_line,
                new_line,
                content,
                ..
            } = row
                && let Some(path) = files.get(*file_index)
            {
                let marker = match kind {
                    DiffLineKind::Addition => '+',
                    DiffLineKind::Deletion => '-',
                    DiffLineKind::Context => ' ',
                    DiffLineKind::NoNewlineMeta => continue,
                };
                patch_by_path
                    .entry(path.as_str())
                    .or_default()
                    .push(PatchRow {
                        marker,
                        text: content.clone(),
                        old_line: *old_line,
                        new_line: *new_line,
                    });
            }
        }
        for comment in list.iter_mut() {
            if comment.scope_key != scope_key {
                continue;
            }
            let Some(file_rows) = patch_by_path.get(comment.path.as_str()) else {
                comment.moved = None;
                comment.outdated = true;
                continue;
            };
            match relocate_range(file_rows, comment.current_range(), &comment.quote) {
                Some(next) => {
                    comment.outdated = false;
                    comment.moved = (next != comment.range).then_some(next);
                }
                None => {
                    comment.moved = None;
                    comment.outdated = true;
                }
            }
        }
    }

    pub fn line_comment_count(
        &self,
        path: &str,
        side: DiffSide,
        line_number: u64,
        scope_key: &str,
    ) -> usize {
        self.active_comments()
            .iter()
            .filter(|c| {
                !c.outdated
                    && c.scope_key == scope_key
                    && c.path == path
                    && c.current_range().end_side == side
                    && c.current_range().end == line_number
            })
            .count()
    }
}

pub fn diff_scope_key(scope: DiffScopeChoice, turn_id: Option<&str>) -> String {
    match scope {
        DiffScopeChoice::Session => "session".to_string(),
        DiffScopeChoice::Uncommitted => "uncommitted".to_string(),
        DiffScopeChoice::Turn => format!("turn:{}", turn_id.unwrap_or("")),
    }
}

pub fn range_label(range: ReviewRange) -> String {
    if range.side != range.end_side {
        return format!(
            "{} line {} to {} line {}",
            range.side.word(),
            range.start,
            range.end_side.word(),
            range.end
        );
    }
    if range.start == range.end {
        return format!("{} line {}", range.side.word(), range.start);
    }
    format!(
        "{} lines {}\u{2013}{}",
        range.side.word(),
        range.start,
        range.end
    )
}

pub fn fence_for(lines: &[String]) -> String {
    let mut longest = 0usize;
    for line in lines {
        let mut run = 0usize;
        for ch in line.chars() {
            if ch == '`' {
                run += 1;
                longest = longest.max(run);
            } else {
                run = 0;
            }
        }
    }
    "`".repeat(longest.saturating_add(1).max(3))
}

pub fn format_review_message(entries: &[ReviewEntry]) -> String {
    let mut sorted: Vec<&ReviewEntry> = entries
        .iter()
        .filter(|e| !e.body.trim().is_empty())
        .collect();
    if sorted.is_empty() {
        return String::new();
    }
    sorted.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.range.start.cmp(&b.range.start))
            .then_with(|| a.range.end.cmp(&b.range.end))
    });
    let count = sorted.len();
    let intro = if count == 1 {
        "1 review comment on your changes. Please address it.".to_string()
    } else {
        format!("{count} review comments on your changes. Please address each one.")
    };
    let mut parts = Vec::with_capacity(count + 1);
    parts.push(intro);
    for (idx, entry) in sorted.iter().enumerate() {
        let mut lines = Vec::new();
        lines.push(format!(
            "{}. {}, {}",
            idx + 1,
            entry.path,
            range_label(entry.range)
        ));
        if !entry.quote.is_empty() {
            let fence = fence_for(&entry.quote);
            lines.push(format!("{fence}diff"));
            lines.extend(entry.quote.iter().cloned());
            lines.push(fence);
        }
        lines.push(entry.body.trim().to_string());
        parts.push(lines.join("\n"));
    }
    parts.join("\n\n")
}

pub fn relocate_range(
    rows: &[PatchRow],
    range: ReviewRange,
    quote: &[String],
) -> Option<ReviewRange> {
    if quote.is_empty() {
        return rows
            .iter()
            .any(|r| r.line_for(range.end_side) == Some(range.end))
            .then_some(range);
    }
    let q_len = quote.len();
    if q_len > rows.len() {
        return None;
    }
    let mut best: Option<(usize, u64)> = None;
    for i in 0..=(rows.len() - q_len) {
        let matched = quote
            .iter()
            .enumerate()
            .all(|(k, q)| rows[i + k].formatted() == *q);
        if !matched {
            continue;
        }
        let top = &rows[i];
        let top_side = top.resolve_side(range.side);
        let top_line = top.line_for(top_side).unwrap_or(0);
        let dist = top_line.abs_diff(range.start);
        if best.is_none_or(|(_, best_dist)| dist < best_dist) {
            best = Some((i, dist));
        }
    }
    let (best_idx, _) = best?;
    let top = &rows[best_idx];
    let bottom = &rows[best_idx + q_len - 1];
    let side = top.resolve_side(range.side);
    let end_side = bottom.resolve_side(range.end_side);
    Some(ReviewRange {
        start: top.line_for(side).unwrap_or(0),
        side,
        end: bottom.line_for(end_side).unwrap_or(0),
        end_side,
    })
}

pub fn capture_selection_range(
    rows: &[VirtualDiffRow],
    selection: LineSelection,
) -> Option<(ReviewRange, Vec<String>)> {
    let lo = selection.start_row_index.min(selection.end_row_index);
    let hi = selection.start_row_index.max(selection.end_row_index);
    let forward = selection.start_row_index <= selection.end_row_index;
    let first_side = if forward {
        selection.start_side
    } else {
        selection.end_side
    };
    let last_side = if forward {
        selection.end_side
    } else {
        selection.start_side
    };
    let mut captured: Vec<PatchRow> = Vec::new();
    for (ix, row) in rows.iter().enumerate() {
        if ix < lo || ix > hi {
            continue;
        }
        if let VirtualDiffRow::Line {
            file_index,
            kind,
            old_line,
            new_line,
            content,
            ..
        } = row
            && *file_index == selection.file_index
        {
            let marker = match kind {
                DiffLineKind::Addition => '+',
                DiffLineKind::Deletion => '-',
                DiffLineKind::Context => ' ',
                DiffLineKind::NoNewlineMeta => continue,
            };
            captured.push(PatchRow {
                marker,
                text: content.clone(),
                old_line: *old_line,
                new_line: *new_line,
            });
        }
    }
    let first = captured.first()?;
    let last = captured.last()?;
    let side = first.resolve_side(first_side);
    let end_side = last.resolve_side(last_side);
    let start = first.line_for(side)?;
    let end = last.line_for(end_side)?;
    let quote = captured.iter().map(PatchRow::formatted).collect();
    Some((
        ReviewRange {
            start,
            side,
            end,
            end_side,
        },
        quote,
    ))
}

pub fn anchor_from_unified_row(
    row_index: usize,
    row: &VirtualDiffRow,
) -> Option<SelectedLineAnchor> {
    let VirtualDiffRow::Line {
        file_index,
        kind,
        old_line,
        new_line,
        ..
    } = row
    else {
        return None;
    };
    match kind {
        DiffLineKind::Addition => Some(SelectedLineAnchor {
            file_index: *file_index,
            row_index,
            line_number: (*new_line)?,
            side: DiffSide::Additions,
        }),
        DiffLineKind::Deletion => Some(SelectedLineAnchor {
            file_index: *file_index,
            row_index,
            line_number: (*old_line)?,
            side: DiffSide::Deletions,
        }),
        DiffLineKind::Context => {
            if let Some(n) = *new_line {
                Some(SelectedLineAnchor {
                    file_index: *file_index,
                    row_index,
                    line_number: n,
                    side: DiffSide::Additions,
                })
            } else {
                Some(SelectedLineAnchor {
                    file_index: *file_index,
                    row_index,
                    line_number: (*old_line)?,
                    side: DiffSide::Deletions,
                })
            }
        }
        DiffLineKind::NoNewlineMeta => None,
    }
}

pub fn comments_count_label(count: usize, lang: NaraDisplayLang) -> String {
    match lang {
        NaraDisplayLang::Ko => format!("의견 {count}개"),
        NaraDisplayLang::En => {
            if count == 1 {
                "1 comment".to_string()
            } else {
                format!("{count} comments")
            }
        }
    }
}

pub fn send_review_label(sending: bool, lang: NaraDisplayLang) -> &'static str {
    if sending {
        lang.text("보내는 중…", "Sending…")
    } else {
        lang.text("에이전트에게 보내기", "Send to agent")
    }
}

pub fn discard_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("모두 버리기", "Discard")
}

pub fn save_comment_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("의견 저장", "Comment")
}

pub fn cancel_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("취소", "Cancel")
}

pub fn edit_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("수정", "Edit")
}

pub fn delete_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("삭제", "Delete")
}

pub fn comment_placeholder(lang: NaraDisplayLang) -> &'static str {
    lang.text(
        "이 줄에서 바꿀 내용을 입력하세요…",
        "What should the agent change here?",
    )
}

pub fn outdated_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("변경됨", "Outdated")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_review_message_matches_web_diff_review_single_and_multi() {
        let single = format_review_message(&[ReviewEntry {
            path: "src/lib.rs".into(),
            range: ReviewRange {
                start: 10,
                side: DiffSide::Additions,
                end: 10,
                end_side: DiffSide::Additions,
            },
            quote: vec!["+let x = 1;".into()],
            body: "  Rename x to count.  ".into(),
        }]);
        assert_eq!(
            single,
            "1 review comment on your changes. Please address it.\n\n1. src/lib.rs, new line 10\n```diff\n+let x = 1;\n```\nRename x to count."
        );

        let multi = format_review_message(&[
            ReviewEntry {
                path: "src/z.rs".into(),
                range: ReviewRange {
                    start: 3,
                    side: DiffSide::Deletions,
                    end: 5,
                    end_side: DiffSide::Additions,
                },
                quote: vec!["-old".into(), "+new".into()],
                body: "Keep fallback.".into(),
            },
            ReviewEntry {
                path: "src/a.rs".into(),
                range: ReviewRange {
                    start: 20,
                    side: DiffSide::Additions,
                    end: 22,
                    end_side: DiffSide::Additions,
                },
                quote: vec!["+let s = \"```\";".into()],
                body: "Use a constant.".into(),
            },
            ReviewEntry {
                path: "src/a.rs".into(),
                range: ReviewRange {
                    start: 2,
                    side: DiffSide::Deletions,
                    end: 4,
                    end_side: DiffSide::Deletions,
                },
                quote: vec![],
                body: "Double check.".into(),
            },
            ReviewEntry {
                path: "src/skip.rs".into(),
                range: ReviewRange {
                    start: 1,
                    side: DiffSide::Additions,
                    end: 1,
                    end_side: DiffSide::Additions,
                },
                quote: vec![],
                body: "   ".into(),
            },
        ]);
        assert_eq!(
            multi,
            "3 review comments on your changes. Please address each one.\n\n\
             1. src/a.rs, old lines 2\u{2013}4\n\
             Double check.\n\n\
             2. src/a.rs, new lines 20\u{2013}22\n\
             ````diff\n\
             +let s = \"```\";\n\
             ````\n\
             Use a constant.\n\n\
             3. src/z.rs, old line 3 to new line 5\n\
             ```diff\n\
             -old\n\
             +new\n\
             ```\n\
             Keep fallback."
        );
    }

    #[test]
    fn session_and_project_switch_isolate_and_clear_draft_comments() {
        let mut state = DiffReviewState::default();
        state.set_session_context(Some("sess-a"), Some("proj-1"));
        let id = state
            .start_comment(
                "src/a.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 1,
                    side: DiffSide::Additions,
                    end: 1,
                    end_side: DiffSide::Additions,
                },
                vec!["+a".into()],
            )
            .expect("comment id");
        assert!(state.save_comment(&id, "Check A"));
        assert_eq!(state.saved_count(), 1);

        state.set_session_context(Some("sess-b"), Some("proj-1"));
        assert_eq!(state.saved_count(), 0);
        assert!(state.editing_id.is_none());
        assert!(state.selection.is_none());
        assert!(state.begin_send().is_none());

        state.set_session_context(Some("sess-a"), Some("proj-1"));
        assert_eq!(state.saved_count(), 1);

        state.set_session_context(Some("sess-c"), Some("proj-2"));
        assert_eq!(state.saved_count(), 0);
        state.set_session_context(Some("sess-a"), Some("proj-2"));
        assert_eq!(state.saved_count(), 0);
    }

    #[test]
    fn reanchor_relocates_moved_lines_and_marks_removed_lines_outdated() {
        let mut state = DiffReviewState::default();
        state.set_session_context(Some("sess-1"), Some("proj-1"));
        let id = state
            .start_comment(
                "src/lib.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 2,
                    side: DiffSide::Additions,
                    end: 2,
                    end_side: DiffSide::Additions,
                },
                vec!["+let moved = 1;".into()],
            )
            .expect("comment id");
        state.save_comment(&id, "Verify value");

        let rows = vec![
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 0,
                kind: DiffLineKind::Addition,
                old_line: None,
                new_line: Some(10),
                content: "let header = 0;".into(),
            },
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 1,
                kind: DiffLineKind::Addition,
                old_line: None,
                new_line: Some(11),
                content: "let moved = 1;".into(),
            },
        ];
        state.reanchor_for_rows("session", &rows, &["src/lib.rs".into()]);
        let comment = &state.active_comments()[0];
        assert!(!comment.outdated);
        assert_eq!(comment.current_range().start, 11);

        state.reanchor_for_rows("session", &[], &["src/lib.rs".into()]);
        let comment = &state.active_comments()[0];
        assert!(comment.outdated);
        assert_eq!(comment.current_range().start, 2);
    }

    #[test]
    fn localization_strings_cover_ko_and_en() {
        assert_eq!(comments_count_label(1, NaraDisplayLang::Ko), "의견 1개");
        assert_eq!(comments_count_label(1, NaraDisplayLang::En), "1 comment");
        assert_eq!(comments_count_label(3, NaraDisplayLang::En), "3 comments");
        assert_ne!(
            send_review_label(false, NaraDisplayLang::Ko),
            send_review_label(false, NaraDisplayLang::En)
        );
        assert_ne!(
            discard_label(NaraDisplayLang::Ko),
            discard_label(NaraDisplayLang::En)
        );
        assert_ne!(
            ReviewSendBlockReason::Offline.message(NaraDisplayLang::Ko),
            ReviewSendBlockReason::Offline.message(NaraDisplayLang::En)
        );
    }

    #[test]
    fn capture_selection_range_reorders_upward_picks_and_skips_meta_lines() {
        let rows = vec![
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 0,
                kind: DiffLineKind::Deletion,
                old_line: Some(3),
                new_line: None,
                content: "old".into(),
            },
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 1,
                kind: DiffLineKind::NoNewlineMeta,
                old_line: None,
                new_line: None,
                content: "\\ No newline at end of file".into(),
            },
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 2,
                kind: DiffLineKind::Addition,
                old_line: None,
                new_line: Some(5),
                content: "new".into(),
            },
        ];
        assert!(anchor_from_unified_row(1, &rows[1]).is_none());
        let first = anchor_from_unified_row(0, &rows[0]).expect("deletion anchor");
        let last = anchor_from_unified_row(2, &rows[2]).expect("addition anchor");
        let upward = LineSelection::single(last).extend_to(first);
        let (range, quote) = capture_selection_range(&rows, upward).expect("captured");
        assert_eq!(
            range,
            ReviewRange {
                start: 3,
                side: DiffSide::Deletions,
                end: 5,
                end_side: DiffSide::Additions,
            }
        );
        assert_eq!(quote, vec!["-old".to_string(), "+new".to_string()]);
    }
}
