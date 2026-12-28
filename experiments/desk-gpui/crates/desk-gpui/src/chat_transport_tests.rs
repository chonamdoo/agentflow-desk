use super::*;
use crate::backend::install_desk_client_with_mode;
use crate::bots_pane::BotPromptTicket;
use crate::composer::ComposerAttachmentKind;
use crate::thread_pane::chat_send::{Origin, SendContent, SendOutbox};
use desk_protocol::{DeskClient, DeskConfig, StartSessionRequest};
use serde_json::{Value, json};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

struct Harness {
    backend: Arc<BackendController>,
    receipts: async_channel::Receiver<BackendMsg>,
    outbox: SendOutbox,
    path: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn run(test: impl AsyncFnOnce(&mut Harness)) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let (tx, receipts) = async_channel::unbounded();
    let path = std::env::temp_dir().join(format!(
        "desk-send-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, b"ABC").unwrap();
    let mut h = Harness {
        backend: Arc::new(BackendController::new(rt.clone(), tx)),
        receipts,
        outbox: SendOutbox::default(),
        path,
    };
    rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), test(&mut h))
            .await
            .expect("send did not settle")
    });
}

struct Server {
    listener: TcpListener,
    client: DeskClient,
}

impl Server {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client =
            DeskClient::new(DeskConfig::new(url.as_str(), "t".repeat(32)).unwrap()).unwrap();
        Self { listener, client }
    }

    async fn request(&self, method: &str, path: &str) -> (TcpStream, Vec<u8>) {
        let (socket, request, body) = self.read_request().await;
        assert_eq!(request, format!("{method} {path} HTTP/1.1"));
        (socket, body)
    }

    async fn read_request(&self) -> (TcpStream, String, Vec<u8>) {
        let (mut socket, _) = self.listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        let request = line.trim_end().to_owned();
        let mut len = None;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((header, value)) = line.split_once(':')
                && header.eq_ignore_ascii_case("content-length")
            {
                len = Some(value.trim().parse().unwrap());
            }
        }
        let mut bytes = vec![0; len.unwrap_or(0)];
        reader.read_exact(&mut bytes).await.unwrap();
        (socket, request, bytes)
    }

    async fn post(&self, path: &str) -> (TcpStream, Value) {
        let (socket, bytes) = self.request("POST", path).await;
        (socket, serde_json::from_slice(&bytes).unwrap())
    }

    fn no_more(self) {
        assert_eq!(
            self.listener
                .into_std()
                .unwrap()
                .accept()
                .unwrap_err()
                .kind(),
            ErrorKind::WouldBlock
        );
    }
}

async fn respond(mut socket: TcpStream, status: &str, json: &str) {
    socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{json}", json.len()).as_bytes()).await.unwrap();
}

impl Harness {
    fn install(&mut self, server: &Server, chat: Chat) {
        self.install_as(
            &server.client,
            server.client.config().base_url().as_str(),
            chat,
        );
    }

    fn install_as(&mut self, client: &DeskClient, identity: &str, chat: Chat) {
        let generation = install_desk_client_with_mode(
            &self.backend.client_slot,
            &self.backend.connection_mode_slot,
            &self.backend.realtime_gen,
            client,
            ConnectionMode::Local {
                is_standalone: false,
                identity: Some(Arc::from(identity)),
            },
        );
        let server = self.backend.draft_connection_scope(generation).unwrap();
        self.outbox.generation = generation;
        self.outbox.active = Some(Origin { server, chat });
    }

    fn select(&mut self, chat: Chat) {
        self.outbox.active.as_mut().unwrap().chat = chat;
    }

    fn input(
        &self,
        text: &str,
        file: bool,
        start: Option<StartSessionRequest>,
    ) -> Arc<SendContent> {
        Arc::new(SendContent {
            text: gpui::SharedString::new(text),
            files: if file { self.selection() } else { vec![] },
            start,
            model_selection: None,
        })
    }

    fn selection(&self) -> Vec<ComposerAttachment> {
        vec![ComposerAttachment {
            path: self.path.clone(),
            name: "원본.txt".into(),
            size_bytes: 3,
            kind: ComposerAttachmentKind::File,
            media_type: "text/plain".into(),
        }]
    }

    fn hold_preparation(
        &self,
        intent: Arc<SendIntent>,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (entered, wait) = tokio::sync::oneshot::channel();
        let (release, resume) = std::sync::mpsc::channel();
        self.backend.send_chat_with(intent, move |files| {
            entered.send(()).unwrap();
            resume.recv().unwrap();
            build_protocol_attachments(files)
        });
        (wait, release)
    }

    async fn receipt(&self, id: u64) -> Result<Option<String>, SendFailure> {
        let BackendMsg::ChatSendFinished { request, result } = self.receipts.recv().await.unwrap()
        else {
            panic!("unexpected UI event")
        };
        assert_eq!(request, id);
        result
    }
}

fn existing(id: &str) -> Chat {
    Chat::Existing(Arc::from(id))
}

fn original_input(body: &Value, text: &str) {
    assert_eq!(body["input"]["text"], text);
    let files = body["input"]["attachments"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["name"], "원본.txt");
    assert_eq!(files[0]["source"]["data"], "QUJD");
}

#[test]
fn original_session_receives_one_post_and_late_ack_leaves_next_send_pending() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("A"));
        let mut composer = crate::composer::ComposerBuffer::default();
        composer.replace_text_in_range(None, "original A");
        let mut files = h.selection();
        let a = h
            .outbox
            .capture_composer(&mut composer, &mut files, || {
                panic!("existing chat cannot start a session")
            })
            .unwrap();
        assert!(composer.text().is_empty() && files.is_empty());
        assert!(
            h.outbox
                .capture_composer(&mut composer, &mut files, || panic!("double enter"))
                .is_none()
        );
        let (entered, release) = h.hold_preparation(a.clone());
        entered.await.unwrap();
        h.select(existing("B"));
        composer.replace_text_in_range(None, "B typing");
        let b = h
            .outbox
            .capture_composer(&mut composer, &mut files, || panic!("existing chat"))
            .unwrap();
        release.send(()).unwrap();
        let (socket, body) = x.post("/api/sessions/A/messages").await;
        original_input(&body, "original A");
        respond(socket, "200 OK", r#"{"status":"running"}"#).await;
        assert_eq!(h.receipt(a.id).await.unwrap(), None);
        assert!(h.outbox.finish(a.id, None).is_none());
        let current = h.outbox.visible().next().unwrap();
        assert_eq!(current.intent.id, b.id);
        assert_eq!(current.intent.content.text, "B typing");
        assert!(h.outbox.sending());
        x.no_more();
    });
}

#[test]
fn switched_server_and_same_server_reconnect_make_zero_posts() {
    run(async |h| {
        for replace_server in [true, false] {
            let x = Server::new().await;
            let y = Server::new().await;
            h.install(&x, existing("same"));
            let a = h.outbox.capture(h.input("only X", true, None)).unwrap();
            let (entered, release) = h.hold_preparation(a.clone());
            entered.await.unwrap();
            h.install(if replace_server { &y } else { &x }, existing("same"));
            release.send(()).unwrap();
            let failure = h.receipt(a.id).await.unwrap_err();
            assert_eq!(failure, SendFailure::ConnectionChanged);
            assert!(h.outbox.finish(a.id, Some(failure)).is_none());
            if replace_server {
                assert_eq!(h.outbox.visible().count(), 0);
                h.install(&x, existing("same"));
            }
            let recovered = h.outbox.visible().next().unwrap();
            assert_eq!(recovered.intent.content.text, "only X");
            assert_eq!(recovered.intent.content.files[0].path, h.path);
            assert!(!h.outbox.sending());
            x.no_more();
            y.no_more();
        }
    });
}

#[test]
fn new_draft_posts_original_start_options_and_does_not_select_created_session() {
    run(async |h| {
        let x = Server::new().await;
        let first = h.outbox.fresh_chat();
        h.install(&x, first.clone());
        let mut picker = StartSessionRequest {
            project_id: Some("P1".into()),
            provider: Some("codex".into()),
            account_id: Some("account-a".into()),
            model: Some("model-a".into()),
            effort: Some("high".into()),
            create_worktree: Some(false),
            ..Default::default()
        };
        let mut composer = crate::composer::ComposerBuffer::default();
        composer.replace_text_in_range(None, "start A");
        let mut files = h.selection();
        let a = h
            .outbox
            .capture_composer(&mut composer, &mut files, || picker.clone())
            .unwrap();
        assert!(
            h.outbox
                .capture_composer(&mut composer, &mut files, || panic!("double click"))
                .is_none()
        );
        let (entered, release) = h.hold_preparation(a.clone());
        entered.await.unwrap();
        let next = h.outbox.fresh_chat();
        assert_ne!(next, first);
        h.select(next.clone());
        picker.project_id = Some("P2".into());
        picker.model = Some("model-b".into());
        picker.account_id = Some("account-b".into());
        composer.replace_text_in_range(None, "draft B");
        let newer = h
            .outbox
            .capture_composer(&mut composer, &mut files, || picker)
            .unwrap();
        release.send(()).unwrap();
        let (socket, body) = x.post("/api/sessions").await;
        original_input(&body, "start A");
        for (key, value) in [
            ("projectId", "P1"),
            ("accountId", "account-a"),
            ("provider", "codex"),
            ("model", "model-a"),
            ("effort", "high"),
        ] {
            assert_eq!(body[key], value);
        }
        assert_eq!(body["workspace"], json!({"mode":"repo_root"}));
        respond(
            socket,
            "200 OK",
            r#"{"status":"started","sessionId":"created-A"}"#,
        )
        .await;
        assert_eq!(h.receipt(a.id).await.unwrap().as_deref(), Some("created-A"));
        assert!(h.outbox.finish(a.id, None).is_none());
        assert_eq!(h.outbox.active.as_ref().unwrap().chat, next);
        assert_eq!(h.outbox.visible().next().unwrap().intent.id, newer.id);
        assert!(h.outbox.sending());
        let (refresh, _) = x.request("GET", "/api/snapshot").await;
        respond(
            refresh,
            "200 OK",
            r#"{"seq":1,"runner":{"state":"connected"}}"#,
        )
        .await;
        assert!(
            matches!(h.receipts.recv().await.unwrap(), BackendMsg::ConnectionSnapshotUpdated(g, state) if g == a.generation && state.last_seq == 1)
        );
        x.no_more();
    });
}

#[test]
fn unreadable_file_is_reselectable_only_at_origin_and_dropped_ack_never_retries() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("A"));
        std::fs::remove_file(&h.path).unwrap();
        let a = h
            .outbox
            .capture(h.input("keep original", true, None))
            .unwrap();
        h.backend.send_chat(a.clone());
        h.select(existing("B"));
        let failure = h.receipt(a.id).await.unwrap_err();
        assert!(matches!(&failure, SendFailure::Files(message) if message.contains("원본.txt")));
        assert!(h.outbox.finish(a.id, Some(failure)).is_none());
        assert_eq!(h.outbox.visible().count(), 0);
        assert!(
            h.outbox
                .retry(a.id, Some(a.content.files.clone()))
                .is_none()
        );
        h.select(existing("A"));
        assert_eq!(
            h.outbox.visible().next().unwrap().intent.content.text,
            "keep original"
        );
        assert!(h.outbox.retry(a.id, None).is_none());
        std::fs::write(&h.path, b"ABC").unwrap();
        let retry = h.outbox.retry(a.id, Some(a.content.files.clone())).unwrap();
        assert_ne!(a.id, retry.id);
        h.backend.send_chat(retry.clone());
        let (socket, body) = x.post("/api/sessions/A/messages").await;
        original_input(&body, "keep original");
        drop(socket);
        let unknown = h.receipt(retry.id).await.unwrap_err();
        assert_eq!(unknown, SendFailure::Unknown);
        assert!(h.outbox.finish(retry.id, Some(unknown)).is_some());
        assert!(h.outbox.retry(retry.id, None).is_none());
        assert!(!h.outbox.sending());
        x.no_more();
    });
}

#[test]
fn definite_rejection_preserves_origin_while_another_text_send_finishes() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("A"));
        let a = h.outbox.capture(h.input("original", false, None)).unwrap();
        h.backend.send_chat(a.clone());
        let (late_a, a_body) = x.post("/api/sessions/A/messages").await;
        assert_eq!(a_body["input"]["text"], "original");
        h.select(existing("B"));
        let b = h.outbox.capture(h.input("newer", false, None)).unwrap();
        h.backend.send_chat(b.clone());
        let (b_socket, body) = x.post("/api/sessions/B/messages").await;
        assert_eq!(body["input"]["text"], "newer");
        respond(late_a, "403 Forbidden", "{}").await;
        let failure = h.receipt(a.id).await.unwrap_err();
        assert!(matches!(failure, SendFailure::Rejected(_)));
        assert!(h.outbox.finish(a.id, Some(failure)).is_none());
        assert!(h.outbox.sending());
        respond(b_socket, "200 OK", r#"{"status":"queued"}"#).await;
        assert!(h.receipt(b.id).await.unwrap().is_none());
        assert!(h.outbox.finish(b.id, None).is_some());
        assert_eq!(h.outbox.visible().count(), 0);
        h.select(existing("A"));
        let restored = h.outbox.retry(a.id, None).unwrap();
        assert_eq!(restored.content.text, "original");
        assert!(h.outbox.finish(a.id, None).is_none());
        assert!(h.outbox.sending());
        x.no_more();
    });
}

#[test]
fn automatic_realtime_disconnect_invalidates_prepared_message_without_replacing_http_client() {
    run(async |h| {
        use desk_protocol::{ConnectionState, RealtimeClient, RealtimeOptions};
        let x = Server::new().await;
        h.install(&x, existing("A"));
        let realtime = RealtimeClient::with_options(
            x.client.clone(),
            RealtimeOptions {
                initial_backoff: Duration::from_secs(60),
                max_backoff: Duration::from_secs(60),
                ..Default::default()
            },
        );
        let (handle, _) = tokio::join!(realtime.start(), async {
            let (socket, _) = x.request("GET", "/api/snapshot").await;
            respond(
                socket,
                "200 OK",
                r#"{"seq":1,"runner":{"state":"connected"}}"#,
            )
            .await;
        });
        let handle = handle.unwrap();
        let mut state = handle.state();
        let (handshake, _) = x.request("GET", "/ws").await;
        let a = h
            .outbox
            .capture(h.input("stay on this connection", true, None))
            .unwrap();
        let (entered, release) = h.hold_preparation(a.clone());
        entered.await.unwrap();
        respond(handshake, "503 Service Unavailable", "{}").await;
        state
            .wait_for(|s| s.connection == ConnectionState::Disconnected)
            .await
            .unwrap();
        release.send(()).unwrap();
        assert_eq!(
            h.receipt(a.id).await.unwrap_err(),
            SendFailure::ConnectionChanged
        );
        assert_eq!(h.backend.connection_generation(), a.generation);
        handle.shutdown().await;
        x.no_more();
    });
}

#[test]
fn in_flight_start_ack_cannot_refresh_or_redirect_replacement_server() {
    run(async |h| {
        let x = Server::new().await;
        let y = Server::new().await;
        let draft = h.outbox.fresh_chat();
        h.install(&x, draft.clone());
        let a = h
            .outbox
            .capture(h.input("start on X", false, Some(StartSessionRequest::default())))
            .unwrap();
        h.backend.send_chat(a.clone());
        let (socket, body) = x.post("/api/sessions").await;
        assert_eq!(body["input"]["text"], "start on X");
        h.install(&y, draft);
        let b = h
            .outbox
            .capture(h.input("keep on Y", false, Some(StartSessionRequest::default())))
            .unwrap();
        respond(
            socket,
            "200 OK",
            r#"{"status":"started","sessionId":"created-on-X"}"#,
        )
        .await;
        assert_eq!(
            h.receipt(a.id).await.unwrap().as_deref(),
            Some("created-on-X")
        );
        assert!(h.outbox.finish(a.id, None).is_none());
        assert_eq!(h.outbox.visible().next().unwrap().intent.id, b.id);
        assert!(h.outbox.sending());
        x.no_more();
        y.no_more();
    });
}

#[test]
fn received_existing_send_ack_after_same_server_reconnect_keeps_new_draft_and_sends_once() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("A"));
        let a = h
            .outbox
            .capture(h.input("before reconnect", true, None))
            .unwrap();
        h.backend.send_chat(a.clone());
        let (socket, body) = x.post("/api/sessions/A/messages").await;
        original_input(&body, "before reconnect");
        h.install(&x, existing("A"));
        assert_ne!(h.outbox.generation, a.generation);
        assert_eq!(h.backend.connection_generation(), h.outbox.generation);
        let origin = h.outbox.active.clone().unwrap();
        assert_eq!(origin, a.origin);
        let mut composer = crate::composer::ComposerBuffer::default();
        composer.replace_text_in_range(None, "new draft after reconnect");
        let next_file = ComposerAttachment {
            path: h.path.clone(),
            name: "다음.txt".into(),
            size_bytes: 3,
            kind: ComposerAttachmentKind::File,
            media_type: "text/plain".into(),
        };
        let mut files = vec![next_file.clone()];
        assert!(
            h.outbox
                .capture_composer(&mut composer, &mut files, || panic!("existing chat"))
                .is_none()
        );
        respond(socket, "200 OK", r#"{"status":"queued"}"#).await;
        assert_eq!(h.receipt(a.id).await.unwrap(), None);
        assert!(h.outbox.finish(a.id, None).is_none());
        assert!(h.outbox.finish(a.id, None).is_none());
        assert!(h.receipts.try_recv().is_err());
        assert_eq!(h.outbox.active.as_ref(), Some(&origin));
        assert_eq!(h.outbox.visible().count(), 0);
        assert!(!h.outbox.sending());
        assert_eq!(composer.text(), "new draft after reconnect");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, next_file.name);
        assert_eq!(files[0].path, next_file.path);
        let b = h
            .outbox
            .capture_composer(&mut composer, &mut files, || panic!("existing chat"))
            .unwrap();
        assert_ne!(b.id, a.id);
        assert_eq!(b.generation, h.outbox.generation);
        assert_eq!(b.origin, origin);
        assert_eq!(b.content.text, "new draft after reconnect");
        assert_eq!(b.content.files[0].name, "다음.txt");
        assert!(composer.text().is_empty() && files.is_empty());
        x.no_more();
    });
}

#[test]
fn sends_composer_model_selection_with_attachments_and_falls_back_on_model_unavailable() {
    run(async |h| {
        use desk_protocol::SendMessageModelSelection;
        let x = Server::new().await;
        h.install(&x, existing("A"));
        let model_selection = SendMessageModelSelection {
            service_tier: None,
            provider: Some("claude".to_string()),
            model: "claude-opus-5-5".to_string(),
            effort: Some("medium".to_string()),
            account_id: "host:claude".to_string(),
        };
        let intent = h
            .outbox
            .capture(Arc::new(SendContent {
                text: gpui::SharedString::new("@UI 디자인 검토해줘"),
                files: h.selection(),
                start: None,
                model_selection: Some(model_selection.clone()),
            }))
            .unwrap();
        h.backend.send_chat(intent.clone());
        let (socket, body) = x.post("/api/sessions/A/messages").await;
        assert_eq!(body["input"]["text"], "@UI 디자인 검토해줘");
        assert_eq!(body["input"]["attachments"].as_array().unwrap().len(), 1);
        assert_eq!(body["modelSelection"]["provider"], "claude");
        assert_eq!(body["modelSelection"]["model"], "claude-opus-5-5");
        assert_eq!(body["modelSelection"]["effort"], "medium");
        assert_eq!(body["modelSelection"]["accountId"], "host:claude");
        respond(socket, "200 OK", r#"{"status":"sent"}"#).await;
        assert_eq!(h.receipt(intent.id).await.unwrap(), None);
        h.outbox.finish(intent.id, None);

        let fallback_intent = h
            .outbox
            .capture(Arc::new(SendContent {
                text: gpui::SharedString::new("retry fallback"),
                files: vec![],
                start: None,
                model_selection: Some(model_selection),
            }))
            .unwrap();
        h.backend.send_chat(fallback_intent.clone());
        let (socket1, body1) = x.post("/api/sessions/A/messages").await;
        assert_eq!(body1["modelSelection"]["model"], "claude-opus-5-5");
        respond(
            socket1,
            "400 Bad Request",
            r#"{"error":{"code":"model_unavailable","message":"This subscription model is unavailable"}}"#,
        )
        .await;
        let (socket2, body2) = x.post("/api/sessions/A/messages").await;
        assert!(body2.get("modelSelection").is_none());
        assert_eq!(body2["input"]["text"], "retry fallback");
        respond(socket2, "200 OK", r#"{"status":"sent"}"#).await;
        assert_eq!(h.receipt(fallback_intent.id).await.unwrap(), None);
        x.no_more();
    });
}

#[test]
fn classify_send_error_maps_415_and_400_attachment_errors_to_files_and_retry_preserves_files() {
    let err_415 = classify_send_error(desk_protocol::DeskError::HttpStatus {
        status: 415,
        message: "Unsupported attachment MIME type: image/heic".to_string(),
    });
    assert!(matches!(err_415, SendFailure::Files(msg) if msg.contains("image/heic")));

    let err_400_att = classify_send_error(desk_protocol::DeskError::HttpStatus {
        status: 400,
        message: "too_many_attachments: At most 4 attachments".to_string(),
    });
    assert!(matches!(err_400_att, SendFailure::Files(msg) if msg.contains("too_many_attachments")));

    let err_400_other = classify_send_error(desk_protocol::DeskError::HttpStatus {
        status: 400,
        message: "invalid prompt".to_string(),
    });
    assert!(matches!(err_400_other, SendFailure::Rejected(_)));

    let mut outbox = SendOutbox::default();
    let files = vec![ComposerAttachment {
        path: std::path::PathBuf::from("/tmp/retry.png"),
        name: "retry.png".to_string(),
        size_bytes: 64,
        kind: ComposerAttachmentKind::Image,
        media_type: "image/png".to_string(),
    }];
    let intent = outbox
        .capture_retry(
            Arc::from("local"),
            "sess-1",
            String::new(),
            files.clone(),
            None,
        )
        .expect("image-only retry captures attachments");
    assert_eq!(intent.content.files, files);
}

#[test]
fn home_project_request_and_confirm_reject_stale_generation_and_revoked_session_without_http() {
    run(async |h| {
        let server = Server::new().await;
        h.install(&server, existing("orch-1"));
        let active_gen = h.outbox.generation;

        h.backend.send_home_project_request(
            active_gen + 99,
            Some(101),
            "Alpha".into(),
            desk_protocol::HomeProjectRequestBody {
                content: "Ship fix".into(),
                target_project_id: Some("p-alpha".into()),
                ..Default::default()
            },
        );
        assert_eq!(h.receipt(101).await, Err(SendFailure::ConnectionChanged));
        let BackendMsg::HomeProjectRequestFinished {
            generation,
            result: Err(msg),
            ..
        } = h.receipts.recv().await.unwrap()
        else {
            panic!("expected HomeProjectRequestFinished error");
        };
        assert_eq!(generation, active_gen + 99);
        assert!(msg.contains("서버 연결이 바뀌어"));

        h.backend.confirm_home_project_request(
            active_gen + 99,
            "hb-1".into(),
            desk_protocol::ConfirmHomeProjectRequestBody {
                content: "Ship fix".into(),
                target_project_id: "p-alpha".into(),
                target_epoch: "ep-1".into(),
                model_selection: None,
            },
        );
        let BackendMsg::HomeProjectConfirmFinished {
            generation,
            binding_id,
            result: Err(msg),
        } = h.receipts.recv().await.unwrap()
        else {
            panic!("expected HomeProjectConfirmFinished error");
        };
        assert_eq!(generation, active_gen + 99);
        assert_eq!(binding_id, "hb-1");
        assert!(msg.contains("서버 연결이 바뀌어"));

        server.client.gate().revoke();
        h.backend.send_home_project_request(
            active_gen,
            Some(102),
            "Alpha".into(),
            desk_protocol::HomeProjectRequestBody {
                content: "After revoke".into(),
                target_project_id: Some("p-alpha".into()),
                ..Default::default()
            },
        );
        assert_eq!(h.receipt(102).await, Err(SendFailure::ConnectionChanged));
        let BackendMsg::HomeProjectRequestFinished { result: Err(_), .. } =
            h.receipts.recv().await.unwrap()
        else {
            panic!("expected HomeProjectRequestFinished error after revoke");
        };

        server.no_more();
    });
}

impl Harness {
    fn ticket(&self) -> BotPromptTicket {
        BotPromptTicket {
            request: 7,
            generation: self.outbox.generation,
            scope: self.outbox.active.as_ref().unwrap().server.clone(),
        }
    }

    fn dispatch(&self, ticket: BotPromptTicket) {
        self.backend.run_bot_prompt_with_options_and_attachments(
            "bot".into(),
            "hi".into(),
            None,
            Vec::new(),
            ticket,
        );
    }

    async fn bot_receipt(&self) -> Result<(), String> {
        let BackendMsg::BotPromptFinished { request, result } = self.receipts.recv().await.unwrap()
        else {
            panic!("ticketed send leaked an unscoped event")
        };
        assert_eq!(request, 7);
        assert!(self.receipts.is_empty());
        result
    }
}

#[test]
fn bot_dispatch_rechecks_scope_even_with_current_generation() {
    run(async |h| {
        let x = Server::new().await;
        let y = Server::new().await;
        let same_url_other_account = DeskClient::new(
            DeskConfig::new(x.client.config().base_url().as_str(), "z".repeat(32)).unwrap(),
        )
        .unwrap();
        h.install_as(&x.client, "shared", existing("a"));
        let original = h.ticket();
        assert!(h.backend.client_for_draft_scope(&original).is_some());
        for client in [&y.client, &same_url_other_account] {
            h.install_as(client, "shared", existing("a"));
            let current = h.ticket();
            assert_ne!(original.scope, current.scope);
            assert!(h.backend.client_for_draft_scope(&current).is_some());
            h.dispatch(BotPromptTicket {
                generation: current.generation,
                ..original.clone()
            });
            assert!(h.bot_receipt().await.is_err());
        }
        x.no_more();
        y.no_more();
    });
}

#[test]
fn stale_or_revoked_bot_ticket_sends_neither_http_nor_global_ui_events() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("a"));
        let old = h.ticket();
        h.install(&x, existing("a"));
        assert_eq!(old.scope, h.ticket().scope);
        h.dispatch(old);
        assert!(h.bot_receipt().await.is_err());
        x.client.gate().revoke();
        assert!(h.backend.client_for_draft_scope(&h.ticket()).is_none());
        h.dispatch(h.ticket());
        assert!(h.bot_receipt().await.is_err());
        x.no_more();
    });
}

#[test]
fn bot_attachment_encoding_cannot_outlive_connection_or_gate_cycle() {
    run(async |h| {
        let x = Server::new().await;
        let y = Server::new().await;
        for change in ["server", "generation", "cycle", "revoke"] {
            h.install(&x, existing("a"));
            let (entered, wait) = tokio::sync::oneshot::channel();
            let (release, resume) = std::sync::mpsc::channel();
            h.backend.run_bot_prompt_inner(
                "bot".into(),
                "hi".into(),
                None,
                h.selection(),
                None,
                Some(h.ticket()),
                move |files| {
                    entered.send(()).unwrap();
                    resume.recv().unwrap();
                    build_protocol_attachments(files)
                },
            );
            wait.await.unwrap();
            match change {
                "server" => h.install(&y, existing("a")),
                "generation" => h.install(&x, existing("a")),
                "cycle" => x.client.gate().advance_connection_cycle(),
                _ => x.client.gate().revoke(),
            }
            release.send(()).unwrap();
            assert!(h.bot_receipt().await.is_err(), "{change}");
        }
        x.no_more();
        y.no_more();
    });
}

#[test]
fn bot_response_after_reconnect_only_emits_the_original_ticket() {
    run(async |h| {
        for status in ["200 OK", "404 Not Found", "500 Internal Server Error"] {
            let x = Server::new().await;
            let y = Server::new().await;
            h.install(&x, existing("a"));
            h.dispatch(h.ticket());
            let (socket, body) = x.post("/api/bots/bot/messages").await;
            assert_eq!(body["content"], "hi");
            h.install(&y, existing("a"));
            respond(socket, status, "{}").await;
            assert_eq!(h.bot_receipt().await.is_ok(), status == "200 OK");
            x.no_more();
            y.no_more();
        }
    });
}

#[test]
fn roster_fetch_errors_only_reach_the_current_generation() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("a"));
        let generation = h.outbox.generation;
        let (_, tx) = h.backend.scoped_client();
        x.client.gate().revoke();
        for current in [true, false] {
            if !current {
                let y = Server::new().await;
                h.install(&y, existing("a"));
                y.no_more();
            }
            let full = crate::backend::fetch_and_emit_bots(
                &x.client,
                &h.backend.active_bot_slot,
                &h.backend.active_bot_conversations,
                &tx,
            )
            .await;
            let summary = crate::backend::fetch_and_emit_bots_summary(&x.client, &tx).await;
            for result in [full, summary] {
                if let Err(err) = result {
                    tx.send(BackendMsg::BotsError(Some(err))).await.unwrap();
                }
            }
            let mut errors = 0;
            while let Ok(msg) = h.receipts.try_recv() {
                let msg = msg.for_connection(generation);
                assert!(matches!(msg, Some(BackendMsg::BotsError(Some(_)))));
                errors += 1;
            }
            assert_eq!(errors, if current { 2 } else { 0 });
        }
        x.no_more();
    });
}

#[test]
fn bot_reads_drop_inflight_responses_after_connection_switch() {
    #[derive(Clone, Copy, Debug)]
    enum Delayed {
        Details,
        Approvals,
        Scope,
        Messages,
    }

    impl Delayed {
        fn matches(self, path: &str) -> bool {
            match self {
                Self::Details => path == "/api/bots/bot-b",
                Self::Approvals => path == "/api/bots/approvals",
                Self::Scope => path == "/api/bots/bot-a",
                Self::Messages => path.starts_with("/api/bots/bot-a/messages"),
            }
        }
    }

    fn body(path: &str) -> String {
        match path {
            "/api/bots/status" => r#"{"estop":true}"#.to_owned(),
            "/api/bots" => json!({
                "bots": [
                    { "botId": "bot-a", "kind": "primary", "instructionsMd": "a" },
                    { "botId": "bot-b" },
                ],
            })
            .to_string(),
            "/api/bots/bot-a" | "/api/bots/bot-b" => json!({
                "bot": { "botId": path.trim_start_matches("/api/bots/") },
                "instructionsMd": "detail",
            })
            .to_string(),
            _ => r#"{"bots":[],"estop":true,"cards":[],"runs":[],"messages":[]}"#.to_owned(),
        }
    }

    run(async |h| {
        let runtime = tokio::runtime::Handle::current();
        for (delayed, status) in [
            (None, "200 OK"),
            (Some(Delayed::Details), "200 OK"),
            (Some(Delayed::Details), "503 Unavailable"),
            (Some(Delayed::Approvals), "200 OK"),
            (Some(Delayed::Approvals), "503 Unavailable"),
            (Some(Delayed::Scope), "200 OK"),
            (Some(Delayed::Scope), "503 Unavailable"),
            (Some(Delayed::Messages), "200 OK"),
            (Some(Delayed::Messages), "503 Unavailable"),
        ] {
            let x = Server::new().await;
            let y = Server::new().await;
            h.install(&x, existing("a"));
            let generation = h.outbox.generation;
            *h.backend.active_bot_slot.lock().unwrap() = None;
            h.backend.active_bot_conversations.lock().unwrap().clear();
            let (_, tx) = h.backend.scoped_client();
            let backend = Arc::clone(&h.backend);
            let baseline = runtime.metrics().num_alive_tasks();
            let mut fetch = Box::pin(async {
                match crate::backend::fetch_and_emit_bots(
                    &x.client,
                    &backend.active_bot_slot,
                    &backend.active_bot_conversations,
                    &tx,
                )
                .await
                {
                    Ok(()) => true,
                    Err(err) => {
                        tx.send(BackendMsg::BotsError(Some(err))).await.unwrap();
                        false
                    }
                }
            });
            let mut accept = Box::pin(x.read_request());
            let mut before_switch = Vec::new();
            let mut switched = None;
            let mut finished = None;
            while finished.is_none() || runtime.metrics().num_alive_tasks() > baseline {
                let served = tokio::select! {
                    ok = &mut fetch, if finished.is_none() => {
                        finished = Some(ok);
                        None
                    }
                    request = &mut accept => Some(request),
                    () = tokio::task::yield_now(), if finished.is_some() => None,
                };
                let Some((socket, request, _)) = served else {
                    continue;
                };
                accept.set(x.read_request());
                let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
                let trigger = switched.is_none() && delayed.is_some_and(|d| d.matches(&path));
                if trigger {
                    while let Ok(msg) = h.receipts.try_recv() {
                        before_switch.push(msg);
                    }
                    h.install(&y, existing("a"));
                    switched = Some(h.outbox.generation);
                }
                respond(
                    socket,
                    if trigger { status } else { "200 OK" },
                    &body(&path),
                )
                .await;
            }
            drop(accept);
            drop(fetch);
            y.no_more();
            let mut after = Vec::new();
            while let Ok(msg) = h.receipts.try_recv() {
                after.push(msg);
            }
            if let Some(next) = switched {
                assert_ne!(next, generation);
                let listed = before_switch.iter().any(|msg| match msg {
                    BackendMsg::Scoped { connection, msg } if *connection == generation => {
                        matches!(**msg, BackendMsg::BotsLoaded { .. })
                    }
                    _ => false,
                });
                assert!(
                    listed,
                    "{delayed:?} list response must reach the UI before the switch"
                );
                assert!(
                    after.is_empty(),
                    "{delayed:?} {status}: {} stale message(s) reached the UI after the switch",
                    after.len()
                );
                continue;
            }
            assert!(delayed.is_none(), "{delayed:?} request was never issued");
            assert_eq!(finished, Some(true));
            let mut roster = false;
            let mut details = false;
            let mut approvals = false;
            let mut scope = false;
            let mut messages = false;
            for msg in after {
                match msg
                    .for_connection(generation)
                    .expect("current connection result")
                {
                    BackendMsg::BotsLoaded { .. } => roster = true,
                    BackendMsg::BotModelPreferencesLoaded { prefs, .. } => {
                        details |= prefs.iter().any(|pref| pref.0 == "bot-b");
                    }
                    BackendMsg::BotInstructionsSnapshotsLoaded { snapshots, .. } => {
                        details |= snapshots.iter().any(|snapshot| snapshot.0 == "bot-b");
                    }
                    BackendMsg::BotApprovalCardsLoaded(_) => approvals = true,
                    BackendMsg::BotScopeLoaded { bot_id, .. } => scope |= bot_id == "bot-a",
                    BackendMsg::BotMessagesPageLoaded {
                        bot_id,
                        result: Ok(_),
                        ..
                    } => messages |= bot_id == "bot-a",
                    BackendMsg::Scoped { .. } => panic!("double scoped bot read"),
                    _ => {}
                }
            }
            assert!(roster, "current roster missing");
            assert!(details, "current bot detail missing");
            assert!(approvals, "current approvals missing");
            assert!(scope, "current scope missing");
            assert!(messages, "current messages missing");
        }
    });
}

#[test]
fn recall_exclusions_are_bound_to_the_message_and_retries_cannot_cross_connections() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("A"));
        let mut composer = crate::composer::ComposerBuffer::default();
        composer.replace_text_in_range(None, "reply");
        h.outbox
            .sync_recall(Some(x.client.gate().connection_cycle()), true, true);
        h.outbox.recall = Some(
            desk_protocol::recall::RecallSelection::new(
                "unique-request".into(),
                vec![],
                vec!["skip-me".into()],
            )
            .unwrap(),
        );
        let first = h
            .outbox
            .capture_composer(&mut composer, &mut vec![], || panic!("existing"))
            .unwrap();
        assert!(h.outbox.recall.is_none());
        h.backend.send_chat(first.clone());
        let (socket, body) = x.post("/api/sessions/A/messages").await;
        assert_eq!(body["excludeMemoryIds"], json!(["skip-me"]));
        assert_eq!(body["clientMessageId"], "unique-request");
        assert!(body.get("quoteRefs").is_none());
        respond(
            socket,
            "409 Conflict",
            r#"{"error":{"code":"approval_revoked"}}"#,
        )
        .await;
        let failure = h.receipt(first.id).await.unwrap_err();
        assert!(failure.reason().contains("철회"));
        h.outbox.finish(first.id, Some(failure));
        let again = h.outbox.retry(first.id, None).unwrap();
        assert_eq!(again.recall, first.recall);
        h.outbox
            .finish(again.id, Some(SendFailure::ConnectionChanged));
        h.outbox.generation += 1;
        assert!(h.outbox.retry(again.id, None).is_none());
        let other = h.outbox.capture(h.input("plain", false, None)).unwrap();
        assert!(other.recall.is_none());
        x.no_more();
    });
}

#[test]
fn recall_reconnect_or_capability_change_cancels_selection_dispatch_and_retry() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("A"));
        let selection = desk_protocol::recall::RecallSelection::new(
            "selected".into(),
            vec![],
            vec!["skip-me".into()],
        )
        .unwrap();
        for disconnect in [true, false] {
            let cycle = x.client.gate().connection_cycle();
            h.outbox.sync_recall(Some(cycle), true, true);
            h.outbox.recall = Some(selection.clone());
            let mut composer = crate::composer::ComposerBuffer::default();
            composer.replace_text_in_range(None, "reply");
            let first = h
                .outbox
                .capture_composer(&mut composer, &mut vec![], || panic!("existing"))
                .unwrap();
            assert!(first.recall_allowed(cycle));
            h.outbox.recall = Some(selection.clone());
            if disconnect {
                x.client.gate().advance_connection_cycle();
            } else {
                assert!(h.outbox.sync_recall(Some(cycle), true, false));
                h.outbox.sync_recall(Some(cycle), true, true);
            }
            h.backend.send_chat(first.clone());
            let failure = h.receipt(first.id).await.unwrap_err();
            assert_eq!(failure, SendFailure::ConnectionChanged);
            h.outbox
                .sync_recall(Some(x.client.gate().connection_cycle()), true, true);
            assert!(h.outbox.recall.is_none());
            h.outbox.finish(first.id, Some(failure));
            assert!(h.outbox.retry(first.id, None).is_none());
        }
        x.no_more();
    });
}

#[test]
fn an_answer_from_another_chat_is_reported_for_a_provider_never_seen_before() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("A"));
        for (answer, moved) in [
            (r#"{"status":"running","sessionId":"B"}"#, Some("B")),
            (r#"{"status":"queued","sessionId":" B "}"#, Some("B")),
            (r#"{"status":"steered","sessionId":"B"}"#, Some("B")),
            (r#"{"status":"running","sessionId":"A"}"#, None),
            (r#"{"status":"running","sessionId":"  "}"#, None),
            (r#"{"status":"running","sessionId":null}"#, None),
            (r#"{"status":"running"}"#, None),
        ] {
            let intent = h
                .outbox
                .capture(Arc::new(SendContent {
                    text: "이어서 해 줘".into(),
                    files: vec![],
                    start: None,
                    model_selection: Some(desk_protocol::SendMessageModelSelection {
                        service_tier: None,
                        provider: Some("unheard-of".into()),
                        model: "unheard-of-1".into(),
                        effort: None,
                        account_id: "unheard-of-account".into(),
                    }),
                }))
                .unwrap();
            h.backend.send_chat(intent.clone());
            let (socket, body) = x.post("/api/sessions/A/messages").await;
            assert_eq!(body["modelSelection"]["accountId"], "unheard-of-account");
            respond(socket, "200 OK", answer).await;
            assert_eq!(
                h.receipt(intent.id).await.unwrap().as_deref(),
                moved,
                "{answer}"
            );
            h.outbox.finish(intent.id, None);
            if moved.is_some() {
                let (socket, _) = x.request("GET", "/api/snapshot").await;
                respond(socket, "503 Service Unavailable", "{}").await;
            }
        }
    });
}

#[test]
fn a_refused_message_never_moves_even_when_the_answer_names_another_chat() {
    run(async |h| {
        let x = Server::new().await;
        h.install(&x, existing("A"));
        for (status, answer) in [
            ("409 Conflict", r#"{"sessionId":"B"}"#),
            ("200 OK", r#"{"status":"something-new","sessionId":"B"}"#),
        ] {
            let intent = h
                .outbox
                .capture(h.input("이어서 해 줘", false, None))
                .unwrap();
            h.backend.send_chat(intent.clone());
            let (socket, _) = x.post("/api/sessions/A/messages").await;
            respond(socket, status, answer).await;
            assert!(h.receipt(intent.id).await.is_err(), "{answer}");
            h.outbox.finish(intent.id, None);
        }
        x.no_more();
    });
}

#[test]
fn classify_send_error_shows_the_words_of_a_refusal_and_keeps_its_own_without_them() {
    let rejected = |status: u16, body: &str| {
        classify_send_error(desk_protocol::DeskError::HttpStatus {
            status,
            message: body.to_string(),
        })
    };
    assert_eq!(
        rejected(
            403,
            r#"{"error":{"code":"protected_path","message":"이 폴더는 쓸 수 없어요."}}"#
        ),
        SendFailure::Rejected("이 폴더는 쓸 수 없어요.".into())
    );
    assert_eq!(
        rejected(
            409,
            r#"{"error":{"code":"invalid_session_cwd","message":"이 프로젝트 폴더의 실제 위치를 확인할 수 없어요."}}"#
        ),
        SendFailure::Rejected("이 프로젝트 폴더의 실제 위치를 확인할 수 없어요.".into())
    );
    assert!(matches!(
        rejected(
            400,
            r#"{"error":{"code":"too_many_attachments","message":"At most 4 attachments"}}"#
        ),
        SendFailure::Files(msg) if msg.contains("too_many_attachments")
    ));
    for body in [
        "",
        r#"{"error":{"code":"protected_path"}}"#,
        r#"{"error":{"code":"forbidden","message":"This endpoint is not permitted for this mobile session."}}"#,
    ] {
        assert_eq!(
            rejected(403, body),
            SendFailure::Rejected("이 대화에 메시지를 보낼 권한이 없어요.".into()),
            "{body}"
        );
    }
    assert_eq!(
        rejected(409, r#"{"error":{"code":"conflict"}}"#),
        SendFailure::Rejected("서버가 메시지를 받지 않았어요 (HTTP 409).".into())
    );
}
