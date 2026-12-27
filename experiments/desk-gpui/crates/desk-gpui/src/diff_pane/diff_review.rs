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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilePatchIdentity {
    pub signature: u64,
    pub nth: usize,
    pub shared: bool,
}

fn hash_patch_rows(rows: &[PatchRow]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for row in rows {
        hash ^= row.marker as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        for byte in row.text.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash ^= b'\n' as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn build_file_patch_entries<'a>(
    rows: &[VirtualDiffRow],
    files: &'a [String],
) -> Vec<(&'a str, Vec<PatchRow>, FilePatchIdentity)> {
    let mut by_file_index: Vec<Vec<PatchRow>> = vec![Vec::new(); files.len()];
    for row in rows {
        if let VirtualDiffRow::Line {
            file_index,
            kind,
            old_line,
            new_line,
            content,
            ..
        } = row
            && let Some(bucket) = by_file_index.get_mut(*file_index)
        {
            let marker = match kind {
                DiffLineKind::Addition => '+',
                DiffLineKind::Deletion => '-',
                DiffLineKind::Context => ' ',
                DiffLineKind::NoNewlineMeta => continue,
            };
            bucket.push(PatchRow {
                marker,
                text: content.clone(),
                old_line: *old_line,
                new_line: *new_line,
            });
        }
    }
    let mut path_totals: HashMap<&str, usize> = HashMap::new();
    for path in files {
        *path_totals.entry(path.as_str()).or_insert(0) += 1;
    }
    let mut seen_by_path_sig: HashMap<(&str, u64), usize> = HashMap::new();
    let mut entries = Vec::with_capacity(files.len());
    for (idx, path) in files.iter().enumerate() {
        let patch_rows = std::mem::take(&mut by_file_index[idx]);
        let sig = hash_patch_rows(&patch_rows);
        let nth_slot = seen_by_path_sig.entry((path.as_str(), sig)).or_insert(0);
        let nth = *nth_slot;
        *nth_slot += 1;
        let shared = path_totals.get(path.as_str()).copied().unwrap_or(1) > 1;
        entries.push((
            path.as_str(),
            patch_rows,
            FilePatchIdentity {
                signature: sig,
                nth,
                shared,
            },
        ));
    }
    entries
}

pub fn file_patch_identities(rows: &[VirtualDiffRow], files: &[String]) -> Vec<FilePatchIdentity> {
    build_file_patch_entries(rows, files)
        .into_iter()
        .map(|(_, _, id)| id)
        .collect()
}

#[cfg(test)]
pub fn file_patch_identity(
    rows: &[VirtualDiffRow],
    files: &[String],
    target_file_index: usize,
) -> Option<FilePatchIdentity> {
    let entries = build_file_patch_entries(rows, files);
    entries.get(target_file_index).map(|(_, _, id)| *id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    pub id: String,
    pub path: String,
    pub scope_key: String,
    pub range: ReviewRange,
    pub moved: Option<ReviewRange>,
    pub quote: Vec<String>,
    pub file_entry: Option<FilePatchIdentity>,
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
pub enum ReviewNoticeKind {
    Sent,
    SendFailed(String),
    Blocked(ReviewSendBlockReason),
}

impl ReviewNoticeKind {
    pub fn is_error(&self) -> bool {
        !matches!(self, Self::Sent)
    }

    pub fn text(&self, lang: NaraDisplayLang) -> String {
        match self {
            Self::Sent => lang
                .text("리뷰 의견을 보냈어요.", "Review sent to the agent.")
                .to_string(),
            Self::SendFailed(err) => {
                if err == "server_disconnected" {
                    lang.text(
                        "리뷰를 보내지 못했어요: Nara 서버에 연결되지 않았습니다.",
                        "Review not sent: Not connected to Nara server.",
                    )
                    .to_string()
                } else if err == "unknown_delivery" {
                    lang.text(
                        "리뷰를 보내지 못했어요: 전송 결과를 확인할 수 없습니다.",
                        "Review not sent: Delivery status could not be confirmed.",
                    )
                    .to_string()
                } else {
                    format!(
                        "{}: {err}",
                        lang.text("리뷰를 보내지 못했어요", "Review not sent")
                    )
                }
            }
            Self::Blocked(reason) => reason.message(lang).to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReviewSend {
    pub session_id: String,
    pub request_id: u64,
    pub client_message_id: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionSendingReview {
    request_id: u64,
    client_message_id: String,
    sent_items: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct DiffReviewState {
    comments_by_session: HashMap<String, Vec<ReviewComment>>,
    sending_by_session: HashMap<String, SessionSendingReview>,
    pending_client_keys: HashMap<String, (String, String)>,
    notices_by_session: HashMap<String, ReviewNoticeKind>,
    active_session_id: Option<String>,
    active_project_id: Option<String>,
    next_id: u64,
    next_request_id: u64,
    pub selection: Option<LineSelection>,
    pub editing_id: Option<String>,
    pub list_expanded: bool,
}

impl DiffReviewState {
    pub fn set_session_context(
        &mut self,
        session_id: Option<&str>,
        project_id: Option<&str>,
    ) -> (bool, Option<String>) {
        let session_changed = self.active_session_id.as_deref() != session_id;
        let project_changed = self.active_project_id.as_deref() != project_id;
        if session_changed || project_changed {
            self.selection = None;
            self.editing_id = None;
            self.list_expanded = false;
        }
        self.active_session_id = session_id.map(str::to_string);
        self.active_project_id = project_id.map(str::to_string);
        let restored_draft = self.restore_open_draft_if_any();
        (session_changed || project_changed, restored_draft)
    }

    pub fn clear_active_view(&mut self) {
        self.active_session_id = None;
        self.active_project_id = None;
        self.selection = None;
        self.editing_id = None;
        self.list_expanded = false;
    }

    pub fn clear_all(&mut self) {
        self.comments_by_session.clear();
        self.sending_by_session.clear();
        self.pending_client_keys.clear();
        self.notices_by_session.clear();
        self.clear_active_view();
    }

    #[cfg(test)]
    pub fn active_session_id(&self) -> Option<&str> {
        self.active_session_id.as_deref()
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

    pub fn is_sending(&self) -> bool {
        self.active_session_id
            .as_deref()
            .is_some_and(|sid| self.sending_by_session.contains_key(sid))
    }

    pub fn is_comment_locked(&self, id: &str) -> bool {
        let Some(sid) = self.active_session_id.as_deref() else {
            return false;
        };
        self.sending_by_session
            .get(sid)
            .is_some_and(|s| s.sent_items.iter().any(|(sent_id, _)| sent_id == id))
    }

    pub fn active_notice(&self) -> Option<&ReviewNoticeKind> {
        let sid = self.active_session_id.as_deref()?;
        self.notices_by_session.get(sid)
    }

    pub fn set_active_notice(&mut self, notice: Option<ReviewNoticeKind>) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        match notice {
            Some(kind) => {
                self.notices_by_session.insert(sid, kind);
            }
            None => {
                self.notices_by_session.remove(&sid);
            }
        }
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

    pub fn restore_open_draft_if_any(&mut self) -> Option<String> {
        let sid = self.active_session_id.as_deref()?;
        let list = self.comments_by_session.get(sid)?;
        let item = list.iter().find(|c| c.draft.is_some())?;
        self.editing_id = Some(item.id.clone());
        item.draft.clone()
    }

    pub fn start_or_update_comment(
        &mut self,
        path: String,
        scope_key: String,
        range: ReviewRange,
        quote: Vec<String>,
        file_entry: Option<FilePatchIdentity>,
        extend_existing: bool,
    ) -> Option<(String, bool)> {
        let sid = self.active_session_id.clone()?;
        if extend_existing
            && let Some(existing_id) = self.editing_id.clone()
            && !self.is_comment_locked(&existing_id)
            && let Some(list) = self.comments_by_session.get_mut(&sid)
            && let Some(item) = list.iter_mut().find(|c| c.id == existing_id)
            && item.path == path
            && item.scope_key == scope_key
            && item.file_entry == file_entry
        {
            item.range = range;
            item.moved = None;
            item.quote = quote;
            item.outdated = false;
            return Some((existing_id, true));
        }
        if let Some(existing_id) = self.editing_id.clone() {
            let has_text = self
                .comments_by_session
                .get(&sid)
                .and_then(|list| list.iter().find(|c| c.id == existing_id))
                .is_some_and(ReviewComment::is_unsaved);
            if has_text {
                return Some((existing_id, true));
            }
            self.cancel_comment(&existing_id);
        }
        self.next_id = self.next_id.wrapping_add(1);
        let id = format!("rc-{}", self.next_id);
        self.comments_by_session
            .entry(sid.clone())
            .or_default()
            .push(ReviewComment {
                id: id.clone(),
                path,
                scope_key,
                range,
                moved: None,
                quote,
                file_entry,
                body: String::new(),
                draft: Some(String::new()),
                outdated: false,
            });
        self.editing_id = Some(id.clone());
        self.notices_by_session.remove(&sid);
        Some((id, false))
    }

    pub fn begin_edit(&mut self, id: &str) -> Option<String> {
        if self.is_comment_locked(id) {
            return None;
        }
        let sid = self.active_session_id.clone()?;
        if let Some(prev) = self.editing_id.clone()
            && prev != id
        {
            let has_unsaved = self
                .comments_by_session
                .get(&sid)
                .and_then(|list| list.iter().find(|c| c.id == prev))
                .is_some_and(ReviewComment::is_unsaved);
            if has_unsaved {
                return None;
            }
            self.cancel_comment(&prev);
        }
        let list = self.comments_by_session.get_mut(&sid)?;
        let item = list.iter_mut().find(|c| c.id == id)?;
        let initial = item.draft.clone().unwrap_or_else(|| item.body.clone());
        item.draft = Some(initial.clone());
        self.editing_id = Some(id.to_string());
        Some(initial)
    }

    pub fn save_comment(&mut self, id: &str, raw_text: &str) -> bool {
        if self.is_comment_locked(id) {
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
        if self.is_comment_locked(id) {
            return;
        }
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
        if self.is_comment_locked(id) {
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
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        let has_in_flight = self.sending_by_session.contains_key(&sid);
        if let Some(list) = self.comments_by_session.get_mut(&sid) {
            list.retain(|c| {
                self.sending_by_session
                    .get(&sid)
                    .is_some_and(|s| s.sent_items.iter().any(|(id, _)| id == &c.id))
            });
            if list.is_empty() {
                self.comments_by_session.remove(&sid);
            }
        }
        if !has_in_flight {
            self.pending_client_keys.remove(&sid);
        }
        self.selection = None;
        self.editing_id = None;
        self.list_expanded = false;
        self.notices_by_session.remove(&sid);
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
        if self.is_sending() {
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

    pub fn begin_send(&mut self) -> Option<PendingReviewSend> {
        let sid = self.active_session_id.clone()?;
        if self.sending_by_session.contains_key(&sid) || self.has_unsaved_edit() {
            return None;
        }
        let saved = self.saved_comments();
        if saved.is_empty() {
            return None;
        }
        let entries: Vec<ReviewEntry> = saved
            .iter()
            .map(|c| ReviewEntry {
                path: c.path.clone(),
                range: c.current_range(),
                quote: c.quote.clone(),
                body: c.body.clone(),
            })
            .collect();
        let sent_items: Vec<(String, String)> = saved
            .iter()
            .map(|c| (c.id.clone(), c.body.clone()))
            .collect();
        let message = format_review_message(&entries);
        self.next_request_id = self.next_request_id.wrapping_add(1);
        let request_id = self.next_request_id;
        let client_message_id = match self.pending_client_keys.get(&sid) {
            Some((prev_msg, prev_id)) if prev_msg == &message => prev_id.clone(),
            _ => desk_protocol::new_review_client_message_id(),
        };
        self.pending_client_keys
            .insert(sid.clone(), (message.clone(), client_message_id.clone()));
        self.sending_by_session.insert(
            sid.clone(),
            SessionSendingReview {
                request_id,
                client_message_id: client_message_id.clone(),
                sent_items,
            },
        );
        self.notices_by_session.remove(&sid);
        Some(PendingReviewSend {
            session_id: sid,
            request_id,
            client_message_id,
            message,
        })
    }

    pub fn finish_send(&mut self, session_id: &str, request_id: u64, result: Result<(), String>) {
        let matches = self
            .sending_by_session
            .get(session_id)
            .is_some_and(|s| s.request_id == request_id);
        if !matches {
            return;
        }
        let sending = self
            .sending_by_session
            .remove(session_id)
            .expect("matched sending state");
        match result {
            Ok(()) => {
                self.pending_client_keys.remove(session_id);
                let mut cleared_editing = false;
                if let Some(list) = self.comments_by_session.get_mut(session_id) {
                    list.retain(|c| {
                        let sent = sending.sent_items.iter().any(|(id, body)| {
                            id == &c.id
                                && &c.body == body
                                && c.draft.as_deref().is_none_or(|d| d.trim() == c.body.trim())
                        });
                        if sent && self.editing_id.as_deref() == Some(c.id.as_str()) {
                            cleared_editing = true;
                        }
                        !sent
                    });
                    if list.is_empty() {
                        self.comments_by_session.remove(session_id);
                    }
                }
                if self.active_session_id.as_deref() == Some(session_id) {
                    self.list_expanded = false;
                    if cleared_editing {
                        self.editing_id = None;
                        self.selection = None;
                    }
                }
                self.notices_by_session
                    .insert(session_id.to_string(), ReviewNoticeKind::Sent);
            }
            Err(err) => {
                if should_drop_pending_client_key(&err) {
                    self.pending_client_keys.remove(session_id);
                }
                self.notices_by_session
                    .insert(session_id.to_string(), ReviewNoticeKind::SendFailed(err));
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
        let entries = build_file_patch_entries(rows, files);
        let mut by_path: HashMap<&str, Vec<(&[PatchRow], FilePatchIdentity)>> = HashMap::new();
        for (path, patch_rows, identity) in &entries {
            by_path
                .entry(*path)
                .or_default()
                .push((patch_rows.as_slice(), *identity));
        }
        for comment in list.iter_mut() {
            if comment.scope_key != scope_key {
                continue;
            }
            let matched = by_path.get(comment.path.as_str()).and_then(|same| {
                if let Some(entry) = comment.file_entry {
                    let exact = same
                        .iter()
                        .find(|(_, id)| id.signature == entry.signature && id.nth == entry.nth);
                    if exact.is_some() {
                        return exact;
                    }
                    if same.len() == 1 && !entry.shared {
                        return same.first();
                    }
                    None
                } else if same.len() == 1 {
                    same.first()
                } else {
                    None
                }
            });
            let Some((file_rows, identity)) = matched else {
                comment.moved = None;
                comment.outdated = true;
                continue;
            };
            match relocate_range(file_rows, comment.current_range(), &comment.quote) {
                Some(next) => {
                    comment.outdated = false;
                    comment.file_entry = Some(*identity);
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
        file_entry: Option<FilePatchIdentity>,
    ) -> usize {
        self.active_comments()
            .iter()
            .filter(|c| {
                !c.outdated
                    && c.scope_key == scope_key
                    && c.path == path
                    && c.file_entry == file_entry
                    && c.current_range().end_side == side
                    && c.current_range().end == line_number
            })
            .count()
    }
}

fn should_drop_pending_client_key(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("idempotency_key_conflict")
        || lower.contains("invalid_client_message_id")
        || lower.contains("http error 401")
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
    fn session_switch_isolates_sends_reuses_client_id_and_restores_open_draft() {
        let mut state = DiffReviewState::default();
        state.set_session_context(Some("sess-a"), Some("proj-1"));
        let (id_a, _) = state
            .start_or_update_comment(
                "src/a.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 1,
                    side: DiffSide::Additions,
                    end: 1,
                    end_side: DiffSide::Additions,
                },
                vec!["+a".into()],
                None,
                false,
            )
            .expect("comment a");
        assert!(state.save_comment(&id_a, "Fix A"));
        let send1 = state.begin_send().expect("send 1");
        assert_eq!(send1.session_id, "sess-a");
        assert!(state.is_sending());

        state.set_session_context(Some("sess-b"), Some("proj-1"));
        assert!(!state.is_sending());
        assert_eq!(state.saved_count(), 0);
        let (draft_b, _) = state
            .start_or_update_comment(
                "src/b.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 5,
                    side: DiffSide::Additions,
                    end: 5,
                    end_side: DiffSide::Additions,
                },
                vec!["+b".into()],
                None,
                false,
            )
            .expect("draft b");
        state.set_draft(&draft_b, "Draft in B".into());

        state.finish_send("sess-a", send1.request_id, Err("network".into()));
        assert_eq!(state.active_session_id(), Some("sess-b"));
        assert!(state.active_notice().is_none());

        state.clear_active_view();
        let (_, restored_draft) = state.set_session_context(Some("sess-b"), Some("proj-1"));
        assert_eq!(restored_draft.as_deref(), Some("Draft in B"));
        assert_eq!(state.editing_id.as_deref(), Some(draft_b.as_str()));

        state.set_session_context(Some("sess-a"), Some("proj-1"));
        assert_eq!(state.saved_count(), 1);
        assert!(state.active_notice().is_some());
        let retry = state.begin_send().expect("retry send");
        assert_eq!(retry.client_message_id, send1.client_message_id);
        state.finish_send("sess-a", send1.request_id, Ok(()));
        assert!(state.is_sending());
        state.finish_send("sess-a", retry.request_id, Ok(()));
        assert!(!state.is_sending());
        assert_eq!(state.saved_count(), 0);
    }

    #[test]
    fn shift_extend_updates_range_without_losing_draft_text() {
        let mut state = DiffReviewState::default();
        state.set_session_context(Some("sess-1"), Some("proj-1"));
        let (id, _) = state
            .start_or_update_comment(
                "src/lib.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 1,
                    side: DiffSide::Additions,
                    end: 1,
                    end_side: DiffSide::Additions,
                },
                vec!["+one".into()],
                None,
                false,
            )
            .expect("comment id");
        state.set_draft(&id, "Keep this draft".into());
        let (updated_id, kept) = state
            .start_or_update_comment(
                "src/lib.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 1,
                    side: DiffSide::Additions,
                    end: 3,
                    end_side: DiffSide::Additions,
                },
                vec!["+one".into(), "+two".into(), "+three".into()],
                None,
                true,
            )
            .expect("updated");
        assert!(kept);
        assert_eq!(updated_id, id);
        let comment = state.editing_comment().expect("editing");
        assert_eq!(comment.draft.as_deref(), Some("Keep this draft"));
        assert_eq!(comment.range.end, 3);
        assert_eq!(comment.quote.len(), 3);
    }

    #[test]
    fn reanchor_distinguishes_duplicate_paths_by_patch_identity() {
        let rows = vec![
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 0,
                kind: DiffLineKind::Addition,
                old_line: None,
                new_line: Some(1),
                content: "first patch".into(),
            },
            VirtualDiffRow::Line {
                file_index: 1,
                hunk_index: 0,
                line_index: 0,
                kind: DiffLineKind::Addition,
                old_line: None,
                new_line: Some(1),
                content: "second patch".into(),
            },
        ];
        let files = vec!["src/dup.rs".into(), "src/dup.rs".into()];
        let id_second = file_patch_identity(&rows, &files, 1).expect("second identity");

        let mut state = DiffReviewState::default();
        state.set_session_context(Some("sess-1"), Some("proj-1"));
        let (cid, _) = state
            .start_or_update_comment(
                "src/dup.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 1,
                    side: DiffSide::Additions,
                    end: 1,
                    end_side: DiffSide::Additions,
                },
                vec!["+second patch".into()],
                Some(id_second),
                false,
            )
            .expect("comment id");
        state.save_comment(&cid, "Check duplicate patch");
        state.reanchor_for_rows("session", &rows, &files);
        assert!(!state.active_comments()[0].outdated);

        let only_first_rows = vec![rows[0].clone()];
        let only_first_files = vec!["src/dup.rs".into()];
        state.reanchor_for_rows("session", &only_first_rows, &only_first_files);
        assert!(state.active_comments()[0].outdated);
    }

    #[test]
    fn live_localization_updates_notices_and_labels() {
        let notice = ReviewNoticeKind::SendFailed("server_disconnected".into());
        assert_ne!(
            notice.text(NaraDisplayLang::Ko),
            notice.text(NaraDisplayLang::En)
        );
        assert_eq!(comments_count_label(1, NaraDisplayLang::Ko), "의견 1개");
        assert_eq!(comments_count_label(2, NaraDisplayLang::En), "2 comments");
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

    #[test]
    fn uuid_client_id_conflict_drop_unmodified_open_edit_and_patch_scoped_counts() {
        let mut state = DiffReviewState::default();
        state.set_session_context(Some("sess-1"), Some("proj-1"));
        let entry_a = FilePatchIdentity {
            signature: 11,
            nth: 0,
            shared: true,
        };
        let entry_b = FilePatchIdentity {
            signature: 22,
            nth: 0,
            shared: true,
        };
        let (id1, _) = state
            .start_or_update_comment(
                "src/dup.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 5,
                    side: DiffSide::Additions,
                    end: 5,
                    end_side: DiffSide::Additions,
                },
                vec!["+a".into()],
                Some(entry_a),
                false,
            )
            .expect("id1");
        assert!(state.save_comment(&id1, "Note A"));
        assert_eq!(
            state.line_comment_count(
                "src/dup.rs",
                DiffSide::Additions,
                5,
                "session",
                Some(entry_a)
            ),
            1
        );
        assert_eq!(
            state.line_comment_count(
                "src/dup.rs",
                DiffSide::Additions,
                5,
                "session",
                Some(entry_b)
            ),
            0
        );

        let (id2, _) = state
            .start_or_update_comment(
                "src/other.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 1,
                    side: DiffSide::Additions,
                    end: 1,
                    end_side: DiffSide::Additions,
                },
                vec!["+x".into()],
                None,
                false,
            )
            .expect("id2");
        assert!(state.save_comment(&id2, "Note B"));

        assert_eq!(state.begin_edit(&id1).as_deref(), Some("Note A"));
        state.set_draft(&id1, "Unsaved change".into());
        assert!(state.begin_edit(&id2).is_none());
        assert_eq!(state.editing_id.as_deref(), Some(id1.as_str()));

        state.set_draft(&id1, "Note A".into());
        let send1 = state.begin_send().expect("send 1");
        assert!(send1.client_message_id.starts_with("review-"));
        assert_ne!(send1.client_message_id, "review-sess-1-1");
        state.finish_send(
            "sess-1",
            send1.request_id,
            Err("http error 409: idempotency_key_conflict".into()),
        );
        let send2 = state.begin_send().expect("send 2");
        assert_ne!(send2.client_message_id, send1.client_message_id);
        state.finish_send("sess-1", send2.request_id, Ok(()));
        assert_eq!(state.saved_count(), 0);
        assert!(state.editing_id.is_none());
    }

    #[test]
    fn reanchor_updates_file_entry_so_badge_count_and_shift_extend_survive_refresh() {
        let initial_rows = vec![VirtualDiffRow::Line {
            file_index: 0,
            hunk_index: 0,
            line_index: 0,
            kind: DiffLineKind::Addition,
            old_line: None,
            new_line: Some(10),
            content: "let target = 1;".into(),
        }];
        let files = vec!["src/lib.rs".into()];
        let initial_ids = file_patch_identities(&initial_rows, &files);
        assert_eq!(initial_ids.len(), 1);

        let mut state = DiffReviewState::default();
        state.set_session_context(Some("sess-1"), Some("proj-1"));
        let (cid, _) = state
            .start_or_update_comment(
                "src/lib.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 10,
                    side: DiffSide::Additions,
                    end: 10,
                    end_side: DiffSide::Additions,
                },
                vec!["+let target = 1;".into()],
                Some(initial_ids[0]),
                false,
            )
            .expect("comment id");
        state.set_draft(&cid, "Check this line".into());

        let refreshed_rows = vec![
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 0,
                kind: DiffLineKind::Addition,
                old_line: None,
                new_line: Some(9),
                content: "let preamble = 0;".into(),
            },
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 1,
                kind: DiffLineKind::Addition,
                old_line: None,
                new_line: Some(10),
                content: "let target = 1;".into(),
            },
        ];
        let refreshed_ids = file_patch_identities(&refreshed_rows, &files);
        assert_ne!(initial_ids[0].signature, refreshed_ids[0].signature);

        state.reanchor_for_rows("session", &refreshed_rows, &files);
        assert_eq!(
            state.line_comment_count(
                "src/lib.rs",
                DiffSide::Additions,
                10,
                "session",
                Some(refreshed_ids[0]),
            ),
            1
        );
        let (extended_id, kept) = state
            .start_or_update_comment(
                "src/lib.rs".into(),
                "session".into(),
                ReviewRange {
                    start: 9,
                    side: DiffSide::Additions,
                    end: 10,
                    end_side: DiffSide::Additions,
                },
                vec!["+let preamble = 0;".into(), "+let target = 1;".into()],
                Some(refreshed_ids[0]),
                true,
            )
            .expect("extended comment");
        assert!(kept);
        assert_eq!(extended_id, cid);
        let editing = state.editing_comment().expect("editing");
        assert_eq!(editing.draft.as_deref(), Some("Check this line"));
        assert_eq!(editing.file_entry, Some(refreshed_ids[0]));
        assert_eq!(editing.range.start, 9);
    }
}
