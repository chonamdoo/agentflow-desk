use std::collections::BTreeMap;
use std::sync::Arc;

use desk_protocol::{SendMessageModelSelection, StartSessionRequest};

use crate::composer::{ComposerAttachment, ComposerBuffer};

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Chat {
    Existing(Arc<str>),
    New(u64),
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Origin {
    pub server: Arc<str>,
    pub chat: Chat,
}

#[derive(Debug)]
pub struct SendContent {
    pub text: gpui::SharedString,
    pub files: Vec<ComposerAttachment>,
    pub start: Option<StartSessionRequest>,
    pub model_selection: Option<SendMessageModelSelection>,
}

#[derive(Debug, PartialEq)]
struct RecallAccess {
    generation: u64,
    cycle: u64,
    quote: bool,
    memory: bool,
}

#[derive(Debug)]
pub struct SendIntent {
    access: std::sync::Weak<RecallAccess>,
    client_message_id: Option<Arc<str>>,
    pub id: u64,
    pub generation: u64,
    pub origin: Origin,
    pub content: Arc<SendContent>,
    pub recall: Option<desk_protocol::recall::RecallSelection>,
}

impl SendIntent {
    pub(crate) fn client_message_id(&self) -> Option<&str> {
        self.client_message_id.as_deref()
    }

    pub(crate) fn recall_allowed(&self, cycle: u64) -> bool {
        let Some(recall) = &self.recall else {
            return true;
        };
        self.access.upgrade().is_some_and(|access| {
            self.generation == access.generation
                && cycle == access.cycle
                && (!recall.has_quotes() || access.quote)
                && (recall.exclusions().is_empty() || access.memory)
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SendFailure {
    ConnectionChanged,
    Files(String),
    Rejected(String),
    InstallOriginUnknown,
    Unknown,
}

impl SendFailure {
    pub fn reason(&self) -> &str {
        match self {
            Self::ConnectionChanged => "서버 연결이 바뀌어 보내지 않았어요.",
            Self::Files(reason) | Self::Rejected(reason) => reason,
            Self::InstallOriginUnknown => {
                "설치 출처 확인이 필요해 메시지를 보내지 않았어요. 소유자 확인 후 다시 보낼 수 있어요."
            }
            Self::Unknown => {
                "전송 여부를 확인할 수 없어요. 다시 보내기 전에 원래 대화 기록을 확인하세요."
            }
        }
    }
}

pub struct Entry {
    pub intent: Arc<SendIntent>,
    pub failure: Option<SendFailure>,
}

#[derive(Default)]
pub struct SendOutbox {
    access: Option<Arc<RecallAccess>>,
    next_request: u64,
    next_draft: u64,
    pub generation: u64,
    pub active: Option<Origin>,
    pub recall: Option<desk_protocol::recall::RecallSelection>,
    pub entries: BTreeMap<u64, Entry>,
}

impl SendOutbox {
    pub(crate) fn sync_recall(&mut self, cycle: Option<u64>, quote: bool, memory: bool) -> bool {
        let next = cycle.filter(|_| quote || memory).map(|cycle| RecallAccess {
            generation: self.generation,
            cycle,
            quote,
            memory,
        });
        if self.access.as_deref() == next.as_ref() {
            return false;
        }
        self.access = next.map(Arc::new);
        self.recall.take().is_some()
    }

    pub fn fresh_chat(&mut self) -> Chat {
        self.next_draft += 1;
        Chat::New(self.next_draft)
    }

    pub fn visible(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .values()
            .filter(|entry| self.active.as_ref() == Some(&entry.intent.origin))
    }

    pub fn sending(&self) -> bool {
        self.visible().any(|entry| entry.failure.is_none())
    }

    #[cfg(test)]
    pub fn capture_composer(
        &mut self,
        composer: &mut ComposerBuffer,
        files: &mut Vec<ComposerAttachment>,
        start: impl FnOnce() -> StartSessionRequest,
    ) -> Option<Arc<SendIntent>> {
        self.capture_composer_with_model(composer, files, start, None)
    }

    pub fn capture_composer_with_model(
        &mut self,
        composer: &mut ComposerBuffer,
        files: &mut Vec<ComposerAttachment>,
        start: impl FnOnce() -> StartSessionRequest,
        model_selection: Option<SendMessageModelSelection>,
    ) -> Option<Arc<SendIntent>> {
        if self.sending() {
            return None;
        }
        let origin = self.active.as_ref()?;
        let text = match composer.take_for_send() {
            Some(text) => gpui::SharedString::from(text),
            None if files.is_empty() => return None,
            None => {
                composer.clear();
                gpui::SharedString::default()
            }
        };
        let is_new = matches!(origin.chat, Chat::New(_));
        let start = is_new.then(start);
        let model_selection = (!is_new).then_some(model_selection).flatten();
        let content = Arc::new(SendContent {
            text,
            files: std::mem::take(files),
            start,
            model_selection,
        });
        let recall = self.recall.take();
        Some(self.enqueue(origin.clone(), content, recall))
    }

    pub fn capture(&mut self, content: Arc<SendContent>) -> Option<Arc<SendIntent>> {
        self.capture_with_client_id(content, None)
    }

    pub(crate) fn capture_with_client_id(
        &mut self,
        content: Arc<SendContent>,
        client_message_id: Option<Arc<str>>,
    ) -> Option<Arc<SendIntent>> {
        if self.sending() || (content.text.trim().is_empty() && content.files.is_empty()) {
            return None;
        }
        let origin = self.active.clone()?;
        if matches!(origin.chat, Chat::New(_)) != content.start.is_some() {
            return None;
        }
        let client_message_id = client_message_id.filter(|id| !id.trim().is_empty());
        Some(self.enqueue_with_client_id(origin, content, None, client_message_id))
    }

    pub(crate) fn capture_retry(
        &mut self,
        server: Arc<str>,
        session: &str,
        prompt: String,
        files: Vec<ComposerAttachment>,
        model_selection: Option<SendMessageModelSelection>,
    ) -> Option<Arc<SendIntent>> {
        let origin = Origin {
            server,
            chat: Chat::Existing(Arc::from(session)),
        };
        if (prompt.trim().is_empty() && files.is_empty())
            || self
                .entries
                .values()
                .any(|entry| entry.intent.origin == origin && entry.failure.is_none())
        {
            return None;
        }
        Some(self.enqueue(
            origin,
            Arc::new(SendContent {
                text: prompt.into(),
                files,
                start: None,
                model_selection,
            }),
            None,
        ))
    }

    pub fn record_preserved_with_failure(
        &mut self,
        origin: Origin,
        text: String,
        failure: SendFailure,
    ) -> Option<u64> {
        if text.trim().is_empty() && failure.reason().trim().is_empty() {
            return None;
        }
        let content = Arc::new(SendContent {
            text: gpui::SharedString::from(text),
            files: Vec::new(),
            start: None,
            model_selection: None,
        });
        let intent = self.enqueue(origin, content, None);
        let id = intent.id;
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.failure = Some(failure);
        }
        Some(id)
    }

    fn enqueue(
        &mut self,
        origin: Origin,
        content: Arc<SendContent>,
        recall: Option<desk_protocol::recall::RecallSelection>,
    ) -> Arc<SendIntent> {
        self.enqueue_with_client_id(origin, content, recall, None)
    }

    fn enqueue_with_client_id(
        &mut self,
        origin: Origin,
        content: Arc<SendContent>,
        recall: Option<desk_protocol::recall::RecallSelection>,
        client_message_id: Option<Arc<str>>,
    ) -> Arc<SendIntent> {
        self.next_request += 1;
        let intent = Arc::new(SendIntent {
            access: self.access.as_ref().map(Arc::downgrade).unwrap_or_default(),
            client_message_id,
            id: self.next_request,
            generation: self.generation,
            origin,
            content,
            recall,
        });
        self.entries.insert(
            intent.id,
            Entry {
                intent: Arc::clone(&intent),
                failure: None,
            },
        );
        intent
    }

    pub fn finish(&mut self, id: u64, failure: Option<SendFailure>) -> Option<Arc<SendIntent>> {
        let entry = self.entries.get_mut(&id)?;
        if entry.failure.is_some() {
            return None;
        }
        let intent = if failure.is_none() {
            self.entries.remove(&id)?.intent
        } else {
            entry.failure = failure;
            Arc::clone(&entry.intent)
        };
        (self.active.as_ref() == Some(&intent.origin) && self.generation == intent.generation)
            .then_some(intent)
    }

    #[cfg(test)]
    pub fn retry(
        &mut self,
        id: u64,
        files: Option<Vec<ComposerAttachment>>,
    ) -> Option<Arc<SendIntent>> {
        self.retry_with_model(id, files, None)
    }

    pub fn retry_with_model(
        &mut self,
        id: u64,
        files: Option<Vec<ComposerAttachment>>,
        model_selection: Option<SendMessageModelSelection>,
    ) -> Option<Arc<SendIntent>> {
        let entry = self.entries.get(&id)?;
        if self.active.as_ref() != Some(&entry.intent.origin) || self.sending() {
            return None;
        }
        match (&entry.failure, &files) {
            (Some(SendFailure::Files(_)), Some(files)) if !files.is_empty() => (),
            (
                Some(
                    SendFailure::ConnectionChanged
                    | SendFailure::Rejected(_)
                    | SendFailure::InstallOriginUnknown,
                ),
                None,
            ) => (),
            _ => return None,
        }
        if entry.intent.recall.is_some()
            && (entry.intent.generation != self.generation
                || !self
                    .access
                    .as_ref()
                    .is_some_and(|scope| entry.intent.recall_allowed(scope.cycle)))
        {
            return None;
        }
        let origin = entry.intent.origin.clone();
        let recall = entry.intent.recall.clone();
        let client_message_id = entry.intent.client_message_id.clone();
        let is_new = matches!(entry.intent.origin.chat, Chat::New(_));
        let mut content = self.entries.remove(&id)?.intent.content.clone();
        if files.is_some() || !is_new {
            let old = Arc::try_unwrap(content).unwrap_or_else(|old| SendContent {
                text: old.text.clone(),
                files: old.files.clone(),
                start: old.start.clone(),
                model_selection: old.model_selection.clone(),
            });
            let next_files = files.unwrap_or(old.files);
            let next_model = if is_new { None } else { model_selection };
            content = Arc::new(SendContent {
                text: old.text,
                files: next_files,
                start: old.start,
                model_selection: next_model,
            });
        }
        Some(self.enqueue_with_client_id(origin, content, recall, client_message_id))
    }
}
