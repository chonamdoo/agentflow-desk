use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range;

use desk_protocol::secret_requests::wipe_string;
use desk_protocol::{
    DeskError, SECRET_VALUE_MAX_BYTES, SecretRequest, SecretRequestAnswer, SecretRequestStatus,
    SecretRequestValues,
};

use crate::composer::ComposerBuffer;
use crate::ime::utf16_len;

#[path = "secret_request_view.rs"]
mod view;

pub use view::SecretRequestCard;

const DISCONNECTED: &str = "연결이 끊겨 비밀 값을 넣을 수 없어요. 다시 연결한 뒤 넣어 주세요.";
const SIGNED_OUT: &str = "로그인이 풀렸어요. 다시 로그인한 뒤 비밀 값을 넣어 주세요.";
const FULL_STOP: &str = "전체 정지 중에는 비밀 값을 넣을 수 없어요.";
const HOST_HOLD: &str = "호스트 점검 중에는 비밀 값을 넣을 수 없어요.";
const OWNER_ONLY: &str = "이 비밀 값은 소유자만 넣을 수 있어요. 소유자의 기기에서 넣어 주세요.";
const READ_ONLY: &str = "이 기기는 보기만 할 수 있어요. 비밀 값은 허용한 기기에서 넣어 주세요.";
const ARCHIVED: &str =
    "지난 기록에서 다시 보여 준 요청이에요. 필요하면 AI에게 다시 요청해 달라고 해 주세요.";

const LOAD_FAILED: &str = "비밀 값 요청을 불러오지 못했어요. 잠시 뒤 다시 확인해요.";
const ALREADY_ANSWERED: &str = "이미 답한 요청이에요. 방금 넣은 값은 저장하지 않았어요.";
const AGENT_STOPPED: &str = "AI가 멈춰서 요청이 끝났어요. 방금 넣은 값은 저장하지 않았어요.";
const EXPIRED: &str = "시간이 지나 요청이 끝났어요. 방금 넣은 값은 저장하지 않았어요.";
const NOT_FOUND: &str = "요청을 찾지 못했어요. 필요하면 AI에게 다시 요청해 달라고 해 주세요.";
const INVALID_VALUES: &str = "값이 비었거나 너무 길어서 저장하지 못했어요. 값을 다시 넣어 주세요.";
const NOT_SAVED: &str = "저장하지 못했어요. 값을 다시 넣어 주세요.";
const UNCONFIRMED: &str = "저장됐는지 확인하지 못했어요. 칸이 그대로 있으면 값을 다시 넣어 주세요.";
const DECLINE_ALREADY_ANSWERED: &str = "이미 답한 요청이에요. 거절은 반영하지 않았어요.";
const DECLINE_AGENT_STOPPED: &str = "AI가 멈춰서 요청이 끝났어요. 거절은 반영하지 않았어요.";
const DECLINE_EXPIRED: &str = "시간이 지나 요청이 끝났어요. 거절은 반영하지 않았어요.";
const NOT_DECLINED: &str = "거절을 보내지 못했어요. 다시 거절해 주세요.";
const DECLINE_UNCONFIRMED: &str =
    "거절됐는지 확인하지 못했어요. 칸이 그대로 있으면 다시 거절해 주세요.";
const TOO_LONG: &str = "값이 너무 길어요. 한 칸에 16,384바이트까지 넣을 수 있어요.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SecretRequestGate {
    pub connected: bool,
    pub signed_out: bool,
    pub archived: bool,
    pub read_only: bool,
    pub full_stop: bool,
    pub host_hold: bool,
    pub visible: bool,
}

impl SecretRequestGate {
    fn reachable(self) -> bool {
        self.connected && !self.signed_out
    }

    fn lock_reason(self) -> Option<&'static str> {
        if self.archived {
            Some(ARCHIVED)
        } else if self.signed_out {
            Some(SIGNED_OUT)
        } else if !self.connected {
            Some(DISCONNECTED)
        } else if self.read_only {
            Some(READ_ONLY)
        } else if self.full_stop {
            Some(FULL_STOP)
        } else if self.host_hold {
            Some(HOST_HOLD)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRequestLoad {
    pub session_id: String,
    pub request: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretAnswerTicket {
    pub session_id: String,
    pub request_id: String,
    pub connection_generation: u64,
    sequence: u64,
    save: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretRequestFailure {
    AlreadyAnswered,
    AgentStopped,
    Expired,
    NotFound,
    InvalidValues,
    OwnerOnly,
    ReadOnly,
    SignedOut,
    Unsupported,
    NotSaved,
    Unconfirmed,
}

impl From<&DeskError> for SecretRequestFailure {
    fn from(error: &DeskError) -> Self {
        let code = error.api_error_code();
        match (error, code.as_deref()) {
            (DeskError::SessionRevoked | DeskError::HttpStatus { status: 401, .. }, _) => {
                Self::SignedOut
            }
            (_, Some("already_answered")) => Self::AlreadyAnswered,
            (_, Some("agent_stopped")) => Self::AgentStopped,
            (_, Some("expired")) => Self::Expired,
            (_, Some("not_found")) => Self::NotFound,
            (_, Some("fields_mismatch" | "invalid_value")) => Self::InvalidValues,
            (_, Some("owner_required")) => Self::OwnerOnly,
            (DeskError::HttpStatus { status: 403, .. }, _) => Self::ReadOnly,
            (
                DeskError::HttpStatus {
                    status: 404 | 405, ..
                },
                _,
            ) => Self::Unsupported,
            (DeskError::HttpStatus { .. } | DeskError::InvalidConfig(_), _) => Self::NotSaved,
            _ => Self::Unconfirmed,
        }
    }
}

impl SecretRequestFailure {
    fn lock_reason(self) -> Option<&'static str> {
        match self {
            Self::OwnerOnly => Some(OWNER_ONLY),
            Self::ReadOnly => Some(READ_ONLY),
            Self::SignedOut => Some(SIGNED_OUT),
            _ => None,
        }
    }

    fn final_status(self) -> Option<SecretRequestStatus> {
        match self {
            Self::AgentStopped => Some(SecretRequestStatus::Cancelled),
            Self::Expired => Some(SecretRequestStatus::TimedOut),
            Self::AlreadyAnswered | Self::NotFound | Self::Unsupported => {
                Some(SecretRequestStatus::Unknown)
            }
            _ => None,
        }
    }

    fn notice(self, save: bool) -> Option<&'static str> {
        let (saving, declining) = match self {
            Self::AlreadyAnswered => (ALREADY_ANSWERED, DECLINE_ALREADY_ANSWERED),
            Self::AgentStopped => (AGENT_STOPPED, DECLINE_AGENT_STOPPED),
            Self::Expired => (EXPIRED, DECLINE_EXPIRED),
            Self::NotFound | Self::Unsupported => (NOT_FOUND, NOT_FOUND),
            Self::InvalidValues => (INVALID_VALUES, NOT_DECLINED),
            Self::NotSaved => (NOT_SAVED, NOT_DECLINED),
            Self::Unconfirmed => (UNCONFIRMED, DECLINE_UNCONFIRMED),
            Self::OwnerOnly | Self::ReadOnly | Self::SignedOut => return None,
        };
        Some(if save { saving } else { declining })
    }
}

fn is_final(status: SecretRequestStatus) -> bool {
    !matches!(
        status,
        SecretRequestStatus::Pending | SecretRequestStatus::Unknown
    )
}

pub struct SecretDraft {
    buffer: ComposerBuffer,
    revealed: bool,
}

impl SecretDraft {
    fn new() -> Self {
        Self {
            buffer: ComposerBuffer::new(),
            revealed: false,
        }
    }

    fn replaces_text(&self, range_utf16: Option<&Range<usize>>) -> bool {
        range_utf16.map_or_else(
            || self.buffer.is_composing() || !self.buffer.selected_range().is_empty(),
            |range| !range.is_empty(),
        )
    }

    fn insert(&mut self, range_utf16: Option<Range<usize>>, text: &str) -> bool {
        if matches!(text, "\n" | "\r" | "\r\n") {
            return false;
        }
        let mut clean = text.replace("\r\n", "\n").replace('\r', "\n");
        clean.retain(|ch| ch != '\0');
        let kept = if text.len() > 1 {
            clean.trim_end_matches('\n')
        } else {
            clean.as_str()
        };
        let changed = !kept.is_empty() || self.replaces_text(range_utf16.as_ref());
        self.buffer.replace_text_in_range(range_utf16, kept);
        wipe_string(&mut clean);
        changed
    }

    fn compose(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        selected_utf16: Option<Range<usize>>,
    ) -> bool {
        let changed = !text.is_empty() || self.replaces_text(range_utf16.as_ref());
        self.buffer
            .replace_and_mark_text_in_range(range_utf16, text, selected_utf16);
        changed
    }

    fn blank(&self) -> bool {
        self.buffer.text().trim().is_empty()
    }

    fn too_long(&self) -> bool {
        self.buffer.text().len() > SECRET_VALUE_MAX_BYTES
    }

    fn wipe(&mut self) {
        let covered = " ".repeat(self.buffer.text().len());
        let end = utf16_len(self.buffer.text());
        self.buffer.replace_text_in_range(Some(0..end), &covered);
        std::hint::black_box(self.buffer.text());
        self.buffer = ComposerBuffer::new();
        self.revealed = false;
    }
}

struct ShownText {
    text: String,
    cursor: usize,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    first_byte: usize,
    masked: bool,
}

const MASK: &str = "•";
const SHOWN_CHARS_BESIDE_CURSOR: usize = 256;

impl ShownText {
    fn new(buffer: &ComposerBuffer, masked: bool) -> Self {
        let value = buffer.text();
        let cursor = buffer.cursor_utf8();
        let first_byte = value[..cursor]
            .char_indices()
            .rev()
            .take(SHOWN_CHARS_BESIDE_CURSOR)
            .last()
            .map_or(cursor, |(ix, _)| ix);
        let last_byte = value[cursor..]
            .char_indices()
            .nth(SHOWN_CHARS_BESIDE_CURSOR)
            .map_or(value.len(), |(ix, _)| cursor + ix);
        let window = &value[first_byte..last_byte];
        let text = if masked {
            MASK.repeat(window.chars().count())
        } else {
            window
                .chars()
                .map(|ch| if ch == '\n' { ' ' } else { ch })
                .collect()
        };
        let place = |byte: usize| {
            let inside = byte.clamp(first_byte, last_byte);
            if masked {
                value[first_byte..inside].chars().count() * MASK.len()
            } else {
                inside - first_byte
            }
        };
        let selected = buffer.selected_range();
        Self {
            cursor: place(cursor),
            selected: place(selected.start)..place(selected.end),
            marked: buffer
                .marked_range()
                .map(|range| place(range.start)..place(range.end)),
            text,
            first_byte,
            masked,
        }
    }

    fn byte_in(&self, value: &str, shown_index: usize) -> usize {
        let Some(rest) = value.get(self.first_byte..) else {
            return value.len();
        };
        let offset = if self.masked {
            rest.char_indices()
                .nth(shown_index / MASK.len())
                .map_or(rest.len(), |(ix, _)| ix)
        } else {
            crate::composer::floor_char_boundary(rest, shown_index)
        };
        self.first_byte + offset
    }
}

impl fmt::Debug for SecretDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretDraft")
            .field("value", &"[redacted]")
            .field("revealed", &self.revealed)
            .finish()
    }
}

impl Drop for SecretDraft {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[derive(Debug)]
struct AnswerNotice {
    request_id: String,
    text: &'static str,
}

#[derive(Debug, Default)]
pub struct SecretRequests {
    session_id: Option<String>,
    generation: u64,
    gate: SecretRequestGate,
    latest_turn: Option<String>,
    refused: Option<&'static str>,
    answer_refused: Option<&'static str>,
    requests: Vec<SecretRequest>,
    seen_pending: HashSet<String>,
    ended: HashMap<String, SecretRequestStatus>,
    draft_owner: Option<String>,
    drafts: Vec<SecretDraft>,
    answering: Option<SecretAnswerTicket>,
    notice: Option<AnswerNotice>,
    load_failed: bool,
    latest_request: u64,
    answer_sequence: u64,
}

impl SecretRequests {
    pub fn sync(
        &mut self,
        session_id: Option<&str>,
        generation: u64,
        gate: SecretRequestGate,
        latest_turn: Option<&str>,
    ) -> Option<SecretRequestLoad> {
        if self.session_id.as_deref() != session_id || self.generation != generation {
            *self = Self {
                session_id: session_id.map(str::to_string),
                generation,
                latest_request: self.latest_request + 1,
                answer_sequence: self.answer_sequence,
                ..Self::default()
            };
        }
        if self.latest_turn.as_deref() != latest_turn {
            self.latest_turn = latest_turn.map(str::to_string);
        }
        let was_reachable = self.gate.reachable();
        self.gate = gate;
        if was_reachable && !gate.reachable() {
            self.latest_request += 1;
        }
        self.settle_drafts();
        (gate.reachable() && !was_reachable)
            .then(|| self.reload())
            .flatten()
    }

    fn reload(&mut self) -> Option<SecretRequestLoad> {
        let session_id = self.session_id.clone()?;
        if !self.gate.reachable() {
            return None;
        }
        self.latest_request += 1;
        Some(SecretRequestLoad {
            session_id,
            request: self.latest_request,
        })
    }

    pub fn reload_for(&mut self, session_id: &str) -> Option<SecretRequestLoad> {
        (self.session_id.as_deref() == Some(session_id))
            .then(|| self.reload())
            .flatten()
    }

    pub fn retry_failed_load(&mut self) -> Option<SecretRequestLoad> {
        self.load_failed.then(|| self.reload()).flatten()
    }

    pub fn clear_for_disconnect(&mut self) {
        self.latest_request += 1;
        self.gate.connected = false;
        self.settle_drafts();
    }

    pub fn loaded(
        &mut self,
        load: &SecretRequestLoad,
        result: Result<Vec<SecretRequest>, SecretRequestFailure>,
    ) {
        if load.request != self.latest_request
            || self.session_id.as_deref() != Some(load.session_id.as_str())
        {
            return;
        }
        self.load_failed = false;
        match result {
            Ok(requests) => {
                self.refused = None;
                self.requests = requests;
            }
            Err(SecretRequestFailure::NotFound | SecretRequestFailure::Unsupported) => {
                self.requests.clear();
            }
            Err(failure) => match failure.lock_reason() {
                Some(reason) => self.refused = Some(reason),
                None => self.load_failed = true,
            },
        }
        self.settle_drafts();
        self.drop_settled_notice();
        let pending: Vec<String> = self
            .requests
            .iter()
            .filter(|request| self.is_pending(request))
            .map(|request| request.request_id.clone())
            .collect();
        self.seen_pending.extend(pending);
    }

    fn drop_settled_notice(&mut self) {
        let done = self.notice.as_ref().is_some_and(|notice| {
            self.current()
                .is_some_and(|request| request.request_id != notice.request_id)
                || self.requests.iter().any(|request| {
                    request.request_id == notice.request_id && is_final(self.status_of(request))
                })
        });
        if done {
            self.notice = None;
        }
    }

    fn status_of(&self, request: &SecretRequest) -> SecretRequestStatus {
        match self.ended.get(&request.request_id) {
            Some(SecretRequestStatus::Unknown)
                if request.status != SecretRequestStatus::Pending =>
            {
                request.status
            }
            Some(status) => *status,
            None => request.status,
        }
    }

    fn is_pending(&self, request: &SecretRequest) -> bool {
        self.status_of(request) == SecretRequestStatus::Pending
    }

    pub fn current(&self) -> Option<&SecretRequest> {
        self.requests
            .iter()
            .find(|request| self.is_pending(request))
    }

    pub fn pending_count(&self) -> usize {
        self.requests
            .iter()
            .filter(|request| self.is_pending(request))
            .count()
    }

    pub fn settled(&self) -> Option<SecretRequestStatus> {
        if self.gate.archived {
            return None;
        }
        self.requests
            .iter()
            .rev()
            .filter(|request| {
                self.seen_pending.contains(&request.request_id)
                    || self.latest_turn.as_deref() == Some(request.turn_id.as_str())
            })
            .map(|request| self.status_of(request))
            .find(|status| is_final(*status))
    }

    pub fn lock_reason(&self) -> Option<&'static str> {
        self.gate
            .lock_reason()
            .or(self.answer_refused)
            .or(self.refused)
    }

    pub fn answering(&self) -> Option<bool> {
        self.answering.as_ref().map(|ticket| ticket.save)
    }

    pub fn notice(&self) -> Option<&'static str> {
        if self.accepts_input() && self.drafts.iter().any(SecretDraft::too_long) {
            return Some(TOO_LONG);
        }
        self.notice
            .as_ref()
            .filter(|notice| {
                self.current()
                    .is_none_or(|request| request.request_id == notice.request_id)
            })
            .map(|notice| notice.text)
            .or(self.load_failed.then_some(LOAD_FAILED))
    }

    pub fn shows_anything(&self) -> bool {
        self.current().is_some() || self.settled().is_some() || self.notice().is_some()
    }

    pub fn accepts_input(&self) -> bool {
        self.draft_owner.is_some()
    }

    pub fn drafts(&self) -> &[SecretDraft] {
        &self.drafts
    }

    fn draft_mut(&mut self, field: usize) -> Option<&mut SecretDraft> {
        self.drafts.get_mut(field)
    }

    fn edit(&mut self, field: usize, change: impl FnOnce(&mut SecretDraft) -> bool) {
        if self.draft_mut(field).is_some_and(change) {
            self.notice = None;
        }
    }

    fn select(&mut self, field: usize, change: impl FnOnce(&mut ComposerBuffer)) {
        if let Some(draft) = self.draft_mut(field) {
            change(&mut draft.buffer);
        }
    }

    fn is_masked(&self, field: usize) -> bool {
        self.current()
            .and_then(|request| request.fields.get(field))
            .is_none_or(|spec| spec.secret)
            && self.drafts.get(field).is_none_or(|draft| !draft.revealed)
    }

    pub fn toggle_reveal(&mut self, field: usize) {
        if let Some(draft) = self.draft_mut(field) {
            draft.revealed = !draft.revealed;
        }
    }

    pub fn conceal(&mut self) -> bool {
        let mut changed = false;
        for draft in &mut self.drafts {
            changed |= std::mem::take(&mut draft.revealed);
        }
        changed
    }

    pub fn can_save(&self) -> bool {
        let Some(request) = self.current().filter(|_| self.accepts_input()) else {
            return false;
        };
        request
            .fields
            .iter()
            .zip(&self.drafts)
            .all(|(field, draft)| !draft.too_long() && (field.optional || !draft.blank()))
    }

    fn can_save_with_enter(&self) -> bool {
        self.can_save() && self.drafts.iter().any(|draft| !draft.blank())
    }

    pub fn begin_save(&mut self) -> Option<(SecretAnswerTicket, SecretRequestAnswer)> {
        if !self.can_save() {
            return None;
        }
        let names: Vec<String> = self
            .current()?
            .fields
            .iter()
            .map(|field| field.name.clone())
            .collect();
        let mut values = SecretRequestValues::default();
        for (name, draft) in names.iter().zip(&mut self.drafts) {
            if let Some(value) = draft.buffer.take_for_send() {
                values.insert(name, value);
            }
        }
        let ticket = self.begin(true)?;
        Some((ticket, SecretRequestAnswer::Save(values)))
    }

    pub fn begin_decline(&mut self) -> Option<(SecretAnswerTicket, SecretRequestAnswer)> {
        if !self.accepts_input() {
            return None;
        }
        Some((self.begin(false)?, SecretRequestAnswer::Decline))
    }

    fn begin(&mut self, save: bool) -> Option<SecretAnswerTicket> {
        self.answer_sequence += 1;
        let ticket = SecretAnswerTicket {
            session_id: self.session_id.clone()?,
            request_id: self.current()?.request_id.clone(),
            connection_generation: self.generation,
            sequence: self.answer_sequence,
            save,
        };
        self.answering = Some(ticket.clone());
        self.notice = None;
        self.settle_drafts();
        Some(ticket)
    }

    pub fn answered(
        &mut self,
        ticket: &SecretAnswerTicket,
        result: Result<SecretRequestStatus, SecretRequestFailure>,
    ) -> Option<SecretRequestLoad> {
        if self.answering.as_ref() != Some(ticket) {
            return self.reload_for(&ticket.session_id);
        }
        self.answering = None;
        match result {
            Ok(status) => {
                self.ended.insert(ticket.request_id.clone(), status);
            }
            Err(failure) => {
                if let Some(status) = failure.final_status() {
                    self.ended.insert(ticket.request_id.clone(), status);
                }
                self.answer_refused = failure.lock_reason();
                self.notice = failure.notice(ticket.save).map(|text| AnswerNotice {
                    request_id: ticket.request_id.clone(),
                    text,
                });
            }
        }
        self.settle_drafts();
        self.reload()
    }

    fn settle_drafts(&mut self) {
        let owner = self
            .current()
            .filter(|_| {
                self.lock_reason().is_none() && self.gate.visible && self.answering.is_none()
            })
            .map(|request| (request.request_id.clone(), request.fields.len()));
        if self.draft_owner.as_ref() == owner.as_ref().map(|(id, _)| id)
            && self.drafts.len() == owner.as_ref().map_or(0, |(_, count)| *count)
        {
            return;
        }
        self.drafts.clear();
        if let Some((id, count)) = owner {
            self.drafts.resize_with(count, SecretDraft::new);
            self.draft_owner = Some(id);
        } else {
            self.draft_owner = None;
        }
    }
}

#[cfg(test)]
#[path = "secret_request_card_tests.rs"]
mod tests;
