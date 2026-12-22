use super::{BackendController, BackendMsg, ConnectionMode, refresh_connection_snapshot};
use crate::composer::{ComposerAttachment, build_protocol_attachments};
use crate::thread_pane::chat_send::{Chat, SendFailure, SendIntent};
use desk_protocol::{
    DeskError, MessageAttachment, SendMessageStatus, StartSessionOutcome, WhenBusy,
};
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, LazyLock};

fn draft_account_scope(server: &str, config: &desk_protocol::DeskConfig) -> Arc<str> {
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    match config.credential() {
        desk_protocol::AuthCredential::InstallToken(token) => {
            let digest = KEY.hash_one((server, config.base_url().as_str(), token));
            Arc::from(format!("{server}#acct:{digest:016x}"))
        }
        desk_protocol::AuthCredential::AttachSessionCookie { .. } => {
            Arc::from(format!("{server}#attach"))
        }
    }
}

#[cfg(test)]
#[test]
fn remote_drafts_follow_device_credentials_not_forwarded_ports() {
    let scope = |server: &str, port, cookie| {
        let url = format!("http://127.0.0.1:{port}");
        let config = desk_protocol::DeskConfig::new_remote_attach(
            &url,
            format!("af_attach={cookie}"),
            url.clone(),
        )
        .unwrap();
        draft_account_scope(server, &config)
    };
    let same = "ssh:me@example/instance-a";
    assert_eq!(scope(same, 3001, "first"), scope(same, 3002, "rotated"));
    assert_ne!(
        scope(same, 3001, "first"),
        scope("ssh:other@example/instance-a", 3001, "first")
    );
    assert_ne!(
        scope(same, 3001, "first"),
        scope("ssh:me@example/instance-b", 3001, "first")
    );
    let local = |token: &str| {
        let config = desk_protocol::DeskConfig::new("http://127.0.0.1:4317", token).unwrap();
        draft_account_scope("local:desk", &config)
    };
    let first = "a".repeat(64);
    let second = "b".repeat(64);
    assert_eq!(local(&first), local(&first));
    assert_ne!(local(&first), local(&second));
}

fn server_identity(client: &desk_protocol::DeskClient, mode: &ConnectionMode) -> Arc<str> {
    match mode {
        ConnectionMode::Local {
            identity: Some(identity),
            ..
        } => Arc::clone(identity),
        ConnectionMode::Local { identity: None, .. } => {
            static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
            let config = client.config();
            let installation = KEY.hash_one((config.base_url().as_str(), config.token()));
            Arc::from(format!("local-installation:{installation:016x}"))
        }
        ConnectionMode::Remote {
            destination,
            instance_id,
            ..
        } => Arc::from(format!("ssh:{destination}/{instance_id}")),
    }
}

impl BackendController {
    pub(crate) fn client_for_draft_scope(
        &self,
        ticket: &crate::bots_pane::BotPromptTicket,
    ) -> Option<desk_protocol::DeskClient> {
        let slot = self.client_slot.lock().expect("client slot");
        let client = slot.as_ref()?;
        if self.connection_generation() != ticket.generation || client.gate().is_revoked() {
            return None;
        }
        let mode = self
            .connection_mode_slot
            .lock()
            .expect("connection mode slot");
        let server = server_identity(client, mode.as_ref()?);
        (draft_account_scope(&server, client.config()) == ticket.scope).then(|| client.clone())
    }

    pub(crate) fn draft_connection_scope(&self, generation: u64) -> Option<Arc<str>> {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != generation {
            return None;
        }
        let client = slot.as_ref()?;
        let mode = self
            .connection_mode_slot
            .lock()
            .expect("connection mode slot");
        let server = server_identity(client, mode.as_ref()?);
        Some(draft_account_scope(&server, client.config()))
    }

    pub(crate) fn send_chat(self: &Arc<Self>, intent: Arc<SendIntent>) {
        self.send_chat_with(intent, build_protocol_attachments);
    }

    fn send_chat_with(
        self: &Arc<Self>,
        intent: Arc<SendIntent>,
        prepare: impl FnOnce(&[ComposerAttachment]) -> Result<Vec<MessageAttachment>, String>
        + Send
        + 'static,
    ) {
        let cycle = {
            let slot = self.client_slot.lock().expect("client slot");
            slot.as_ref()
                .filter(|_| self.connection_generation() == intent.generation)
                .map(|client| client.gate().connection_cycle())
        };
        let backend = Arc::clone(self);
        self.runtime.spawn(async move {
            let result = async {
                let cycle = cycle.ok_or(SendFailure::ConnectionChanged)?;
                let files = if intent.content.files.is_empty() {
                    Vec::new()
                } else {
                    let content = Arc::clone(&intent.content);
                    tokio::task::spawn_blocking(move || prepare(&content.files))
                        .await
                        .map_err(|_| {
                            SendFailure::Files(
                                "파일을 준비하지 못했어요. 파일을 다시 선택하세요.".into(),
                            )
                        })?
                        .map_err(SendFailure::Files)?
                };
                let client = {
                    let slot = backend.client_slot.lock().expect("client slot");
                    slot.as_ref()
                        .filter(|client| {
                            backend.connection_generation() == intent.generation
                                && client.gate().connection_cycle() == cycle
                                && intent.recall_allowed(cycle)
                                && !client.gate().is_revoked()
                        })
                        .cloned()
                }
                .ok_or(SendFailure::ConnectionChanged)?;
                if matches!(intent.origin.chat, Chat::New(_))
                    && intent.recall.as_ref().is_some_and(|r| r.has_quotes())
                {
                    return Err(SendFailure::Rejected(
                        "기존 대화를 연 뒤 발화를 인용하세요.".into(),
                    ));
                }
                match &intent.origin.chat {
                    Chat::Existing(sid) => {
                        let response = match client
                            .send_session_message_with_recall(
                                sid,
                                &intent.content.text,
                                &files,
                                WhenBusy::Queue,
                                intent.content.model_selection.as_ref(),
                                intent.recall.as_ref(),
                            )
                            .await
                        {
                            Ok(response) => response,
                            Err(DeskError::HttpStatus {
                                status: 400,
                                ref message,
                            }) if intent.content.model_selection.is_some()
                                && (message.contains("model_unavailable")
                                    || message.contains("invalid_model_selection")
                                    || message.contains("invalid_effort")
                                    || message.contains("subscription model")) =>
                            {
                                if backend.connection_generation() != intent.generation
                                    || client.gate().connection_cycle() != cycle
                                    || client.gate().is_revoked()
                                    || !intent.recall_allowed(cycle)
                                {
                                    return Err(SendFailure::ConnectionChanged);
                                }
                                client
                                    .send_session_message_with_recall(
                                        sid,
                                        &intent.content.text,
                                        &files,
                                        WhenBusy::Queue,
                                        None,
                                        intent.recall.as_ref(),
                                    )
                                    .await
                                    .map_err(classify_send_error)?
                            }
                            Err(err) => return Err(classify_send_error(err)),
                        };
                        match response.status {
                            SendMessageStatus::Sent
                            | SendMessageStatus::Steered
                            | SendMessageStatus::Queued => Ok(None),
                            SendMessageStatus::Unknown => Err(SendFailure::Unknown),
                        }
                    }
                    Chat::New(_) => {
                        let start = intent
                            .content
                            .start
                            .as_ref()
                            .expect("new chat start options");
                        match client
                            .start_session_excluding_memories(
                                start,
                                Some(&intent.content.text),
                                &files,
                                intent.recall.as_ref().map_or(&[], |r| r.exclusions()),
                            )
                            .await
                            .map_err(classify_send_error)?
                        {
                            StartSessionOutcome::Started { session_id, .. }
                            | StartSessionOutcome::Queued { session_id, .. }
                            | StartSessionOutcome::Joined { session_id } => Ok(Some(session_id)),
                            StartSessionOutcome::Conflict { .. } => Err(SendFailure::Rejected(
                                "겹치는 작업이 있어 새 대화를 시작하지 못했어요.".into(),
                            )),
                            StartSessionOutcome::Skipped => Err(SendFailure::Rejected(
                                "서버에서 새 대화를 시작하지 않았어요.".into(),
                            )),
                        }
                    }
                }
            }
            .await;
            let created = matches!(result, Ok(Some(_)));
            let _ = backend
                .ui_tx
                .send(BackendMsg::ChatSendFinished {
                    request: intent.id,
                    result,
                })
                .await;
            if created && let Some(client) = backend.client_for_view(intent.generation) {
                refresh_connection_snapshot(
                    &client,
                    &backend.realtime_slot,
                    &backend.ui_tx,
                    Some((&backend.realtime_gen, intent.generation)),
                )
                .await;
            }
        });
    }
}

impl BackendController {
    pub(crate) fn cancel_queued_message(&self, session_id: String, message_id: String) {
        let connection = self.connection_generation();
        let client = self.client_for_view(connection);
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => client
                    .cancel_queued_message(&session_id, &message_id)
                    .await
                    .map_err(|error| cancel_failure(&error)),
                None => Err(CANCEL_OFFLINE_KO),
            };
            let _ = tx
                .send(BackendMsg::QueuedMessageCancelled {
                    connection,
                    session_id,
                    result,
                })
                .await;
        });
    }
}

const CANCEL_OFFLINE_KO: &str =
    "서버에 연결되지 않아 취소하지 못했어요. 다시 연결되면 눌러 주세요.";

fn cancel_failure(error: &DeskError) -> &'static str {
    let DeskError::HttpStatus { status, message } = error else {
        return CANCEL_OFFLINE_KO;
    };
    match *status {
        409 if message.contains("already_sent") => "이미 보낸 말이라 취소하지 못했어요.",
        409 if message.contains("session_archived") => {
            "보관한 대화라서 취소하지 못했어요. 대화를 되돌린 뒤 다시 눌러 주세요."
        }
        401 | 403 => "이 말을 취소할 권한이 없어요.",
        404 => "서버에서 이 말을 찾지 못했어요.",
        _ => "서버가 취소하지 못했어요. 다시 눌러 주세요.",
    }
}

fn classify_send_error(error: DeskError) -> SendFailure {
    if let Some(reason) = crate::global_search_modal::recall::rejection(&error) {
        return SendFailure::Rejected(reason.into());
    }
    match error {
        DeskError::InvalidConfig(_) | DeskError::SessionRevoked => SendFailure::ConnectionChanged,
        DeskError::HttpStatus {
            status: 401 | 403, ..
        } => SendFailure::Rejected("이 대화에 메시지를 보낼 권한이 없어요.".into()),
        DeskError::HttpStatus { status: 404, .. } => {
            SendFailure::Rejected("서버에서 이 대화를 찾지 못했어요.".into())
        }
        DeskError::HttpStatus { status: 413, .. } => {
            SendFailure::Files("첨부 파일이 너무 커요. 더 작은 파일을 선택하세요.".into())
        }
        DeskError::HttpStatus {
            status: 415,
            message,
        } => {
            let detail = message.trim();
            if detail.is_empty() {
                SendFailure::Files("지원하지 않는 첨부 파일 형식이에요.".into())
            } else {
                SendFailure::Files(format!("지원하지 않는 첨부 파일 형식이에요: {detail}"))
            }
        }
        DeskError::HttpStatus {
            status: 400,
            message,
        } if is_attachment_http_error(&message) => {
            let detail = message.trim();
            if detail.is_empty() {
                SendFailure::Files("첨부 파일을 확인해 주세요.".into())
            } else {
                SendFailure::Files(format!("첨부 파일을 보낼 수 없어요: {detail}"))
            }
        }
        DeskError::HttpStatus { status, .. } if (400..500).contains(&status) && status != 408 => {
            SendFailure::Rejected(format!("서버가 메시지를 받지 않았어요 (HTTP {status})."))
        }
        _ => SendFailure::Unknown,
    }
}

fn is_attachment_http_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("attachment")
        || lower.contains("too_many_attachments")
        || lower.contains("unsupported_attachment")
        || lower.contains("invalid_attachment")
        || lower.contains("base64")
        || lower.contains("mime")
}

#[cfg(test)]
#[path = "chat_transport_tests.rs"]
mod tests;
