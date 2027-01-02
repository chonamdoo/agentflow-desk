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

pub(super) fn server_identity(
    client: &desk_protocol::DeskClient,
    mode: &ConnectionMode,
) -> Arc<str> {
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

pub(crate) fn deterministic_server_identity(
    config: &desk_protocol::DeskConfig,
    mode: &ConnectionMode,
) -> String {
    match mode {
        ConnectionMode::Local {
            identity: Some(identity),
            ..
        } => identity.trim().to_string(),
        ConnectionMode::Local { identity: None, .. } => {
            let normalized = config.base_url().as_str().trim_end_matches('/');
            format!("local-url:{normalized}")
        }
        ConnectionMode::Remote {
            destination,
            instance_id,
            ..
        } => format!("ssh:{}/{}", destination.trim(), instance_id.trim()),
    }
}

pub(crate) fn deterministic_bookmark_profile_scope(
    server: &str,
    config: &desk_protocol::DeskConfig,
) -> String {
    let trimmed_server = server.trim();
    match config.credential() {
        desk_protocol::AuthCredential::InstallToken(token) => {
            let token_digest = desk_protocol::sha256_hex(token.as_bytes());
            format!("{trimmed_server}#token:{token_digest}")
        }
        desk_protocol::AuthCredential::AttachSessionCookie { .. } => {
            format!("{trimmed_server}#attach")
        }
    }
}

#[cfg(test)]
#[test]
fn deterministic_bookmark_profile_scope_is_stable_across_calls_and_ports() {
    let remote_a = desk_protocol::DeskConfig::new_remote_attach(
        "http://127.0.0.1:3001",
        "af_attach=cookie-a".to_string(),
        "http://127.0.0.1:3001".to_string(),
    )
    .unwrap();
    let remote_b = desk_protocol::DeskConfig::new_remote_attach(
        "http://127.0.0.1:3002",
        "af_attach=cookie-b".to_string(),
        "http://127.0.0.1:3002".to_string(),
    )
    .unwrap();
    let mode_a = ConnectionMode::Remote {
        destination: "me@example".to_string(),
        instance_id: "inst-1".to_string(),
        local_port: 3001,
    };
    let mode_b = ConnectionMode::Remote {
        destination: "me@example".to_string(),
        instance_id: "inst-1".to_string(),
        local_port: 3002,
    };
    let sa = deterministic_bookmark_profile_scope(
        &deterministic_server_identity(&remote_a, &mode_a),
        &remote_a,
    );
    let sb = deterministic_bookmark_profile_scope(
        &deterministic_server_identity(&remote_b, &mode_b),
        &remote_b,
    );
    assert_eq!(sa, "ssh:me@example/inst-1#attach");
    assert_eq!(sa, sb);

    let local_1 =
        desk_protocol::DeskConfig::new("http://127.0.0.1:4317/", &"a".repeat(64)).unwrap();
    let local_2 = desk_protocol::DeskConfig::new("http://127.0.0.1:4317", &"a".repeat(64)).unwrap();
    let local_other =
        desk_protocol::DeskConfig::new("http://127.0.0.1:4317", &"b".repeat(64)).unwrap();
    let local_mode = ConnectionMode::Local {
        is_standalone: false,
        identity: None,
    };
    let l1 = deterministic_bookmark_profile_scope(
        &deterministic_server_identity(&local_1, &local_mode),
        &local_1,
    );
    let l2 = deterministic_bookmark_profile_scope(
        &deterministic_server_identity(&local_2, &local_mode),
        &local_2,
    );
    let l3 = deterministic_bookmark_profile_scope(
        &deterministic_server_identity(&local_other, &local_mode),
        &local_other,
    );
    assert_eq!(l1, l2);
    assert!(l1.starts_with("local-url:http://127.0.0.1:4317#token:"));
    assert_ne!(l1, l3);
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

    pub(crate) fn bookmark_profile_scope(&self, generation: u64) -> Option<String> {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != generation {
            return None;
        }
        let client = slot.as_ref()?;
        let mode = self
            .connection_mode_slot
            .lock()
            .expect("connection mode slot");
        let server = deterministic_server_identity(client.config(), mode.as_ref()?);
        Some(deterministic_bookmark_profile_scope(
            &server,
            client.config(),
        ))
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
                            .send_session_message_with_recall_and_client_id(
                                sid,
                                &intent.content.text,
                                &files,
                                WhenBusy::Queue,
                                intent.content.model_selection.as_ref(),
                                intent.recall.as_ref(),
                                intent.client_message_id(),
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
                                    .send_session_message_with_recall_and_client_id(
                                        sid,
                                        &intent.content.text,
                                        &files,
                                        WhenBusy::Queue,
                                        None,
                                        intent.recall.as_ref(),
                                        intent.client_message_id(),
                                    )
                                    .await
                                    .map_err(classify_send_error)?
                            }
                            Err(err) => return Err(classify_send_error(err)),
                        };
                        match response.status {
                            SendMessageStatus::Sent
                            | SendMessageStatus::Steered
                            | SendMessageStatus::Queued => {
                                Ok(moved_chat_id(sid, response.session_id.as_deref()))
                            }
                            SendMessageStatus::Unknown => Err(SendFailure::Unknown),
                        }
                    }
                    Chat::New(_) => {
                        let start = intent
                            .content
                            .start
                            .as_ref()
                            .expect("new chat start options");
                        let stripped_text = if !start.pinned_skills.is_empty() {
                            let stripped =
                                crate::thread_pane::slash_commands::strip_admitted_slash_skills(
                                    &intent.content.text,
                                    &start.pinned_skills,
                                );
                            if stripped.trim().is_empty() {
                                None
                            } else {
                                Some(stripped)
                            }
                        } else {
                            None
                        };
                        let prompt_text = stripped_text
                            .as_deref()
                            .unwrap_or(intent.content.text.as_ref());
                        match client
                            .start_session_excluding_memories(
                                start,
                                Some(prompt_text),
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

fn moved_chat_id(sent_to: &str, answered: Option<&str>) -> Option<String> {
    answered
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != sent_to)
        .map(str::to_owned)
}

fn classify_send_error(error: DeskError) -> SendFailure {
    if error.api_error_code().as_deref() == Some(desk_protocol::INSTALL_ORIGIN_UNKNOWN_CODE) {
        return SendFailure::InstallOriginUnknown;
    }
    if let Some(reason) = crate::global_search_modal::recall::rejection(&error) {
        return SendFailure::Rejected(reason.into());
    }
    if let DeskError::HttpStatus {
        status: 400,
        ref message,
    } = error
        && is_attachment_http_error(message)
    {
        let detail = message.trim();
        return if detail.is_empty() {
            SendFailure::Files("첨부 파일을 확인해 주세요.".into())
        } else {
            SendFailure::Files(format!("첨부 파일을 보낼 수 없어요: {detail}"))
        };
    }
    if let Some(reason) = error.refusal_message() {
        return SendFailure::Rejected(reason);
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
