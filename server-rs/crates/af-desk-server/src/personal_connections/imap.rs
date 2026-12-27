use super::{ReadError, identifier};
use crate::{
    auth::IngressMode,
    batch1_context::db_error_response,
    http_primitives::run_db,
    routes_batch3::{Batch3Context, connectors_runtime as rt},
    routes_wave0::json_response_opts,
    vault::ServerVault,
};
use af_desk_db::{
    DbError,
    personal_connections::{ImapLinkCheck, ReadContext, ReadPermit, ReadPrincipal},
    personal_oauth::Link,
    write::sha256_lower_hex,
};
use af_vault::{Zeroize, Zeroizing};
use bytes::Bytes;
use chrono::{DateTime, FixedOffset, Utc};
use http::{Response, StatusCode};
use http_body_util::Full;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};
use uuid::Uuid;

type Outcome<T> = Result<T, ReadError>;
const MAX_ITEMS: usize = 20;
const MAX_PAGES: usize = 10;
const MAX_RAW_BODY_BYTES: usize = 65_536;
const MAX_BODY_CHARS: usize = 4_096;
const MAX_LINE_BYTES: usize = 65_536;
const MAX_SEARCH_LINE_BYTES: usize = 2 * 1024 * 1024;
const MAX_LITERAL_BYTES: usize = 131_072;
const MAX_RESPONSE_ITEMS: usize = 1_024;
const IMAP_IO_TIMEOUT_SECS: u64 = 12;
const TTL: Duration = Duration::from_secs(120);

pub struct ImapCredentials {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: Zeroizing<String>,
    pub mailbox: String,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ImapStage {
    HostValidation,
    TcpConnect,
    TlsHandshake,
    Authentication,
    MailboxSelect,
    MessageList,
    MessageBody,
}

impl ImapStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HostValidation => "host_validation",
            Self::TcpConnect => "tcp_connect",
            Self::TlsHandshake => "tls_handshake",
            Self::Authentication => "authentication",
            Self::MailboxSelect => "mailbox_select",
            Self::MessageList => "message_list",
            Self::MessageBody => "message_body",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImapStageError {
    pub stage: ImapStage,
    pub code: &'static str,
    pub message: String,
    pub status: http::StatusCode,
}

impl ImapStageError {
    fn to_read_error(&self) -> ReadError {
        match self.stage {
            ImapStage::Authentication => ReadError::Reauthenticate,
            ImapStage::HostValidation => ReadError::Denied,
            ImapStage::TcpConnect
            | ImapStage::TlsHandshake
            | ImapStage::MailboxSelect
            | ImapStage::MessageList
            | ImapStage::MessageBody => ReadError::Unavailable,
        }
    }
}

pub struct ImapProbeResult {
    pub mailbox: String,
    pub uid_validity: u32,
    pub exists: u32,
}

pub struct ImapSyncResult {
    pub mailbox: String,
    pub uid_validity: u32,
    pub exists: u32,
    pub fetched_count: usize,
    pub cursor_reset: bool,
    pub last_uid: u32,
}

pub fn verified_provider_presets() -> Value {
    json!([
        {
            "provider": "naver",
            "label": "Naver Mail",
            "imapHost": "imap.naver.com",
            "imapPort": 993,
            "tls": "implicit",
            "defaultMailbox": "INBOX",
            "smtpSupported": false,
            "appPasswordRevocationGuidance": app_password_revocation_guidance("imap.naver.com")
        },
        {
            "provider": "daum",
            "label": "Daum Mail",
            "imapHost": "imap.daum.net",
            "imapPort": 993,
            "tls": "implicit",
            "defaultMailbox": "INBOX",
            "smtpSupported": false,
            "appPasswordRevocationGuidance": app_password_revocation_guidance("imap.daum.net")
        },
        {
            "provider": "icloud",
            "label": "iCloud Mail",
            "imapHost": "imap.mail.me.com",
            "imapPort": 993,
            "tls": "implicit",
            "defaultMailbox": "INBOX",
            "smtpSupported": false,
            "appPasswordRevocationGuidance": app_password_revocation_guidance("imap.mail.me.com")
        }
    ])
}

pub fn app_password_revocation_guidance(imap_host: &str) -> Value {
    let host = imap_host.trim().to_ascii_lowercase();
    match host.as_str() {
        "imap.naver.com" => json!({
            "provider": "naver",
            "providerRevoked": false,
            "url": "https://nid.naver.com/user2/help/myInfoV2?m=viewSecurity",
            "steps": [
                "네이버 계정 보안 설정 > 2단계 인증 > 애플리케이션 비밀번호 관리로 이동하세요.",
                "이 연결에 발급한 앱 비밀번호를 찾아 삭제하세요."
            ]
        }),
        "imap.daum.net" => json!({
            "provider": "daum",
            "providerRevoked": false,
            "url": "https://accounts.kakao.com/weblogin/account/info",
            "steps": [
                "카카오 계정 관리 > 계정 보안 > 앱 비밀번호로 이동하세요.",
                "이 연결에 발급한 앱 비밀번호를 찾아 삭제하세요."
            ]
        }),
        "imap.mail.me.com" => json!({
            "provider": "icloud",
            "providerRevoked": false,
            "url": "https://account.apple.com/",
            "steps": [
                "Apple 계정 > 로그인 및 보안 > 앱 암호로 이동하세요.",
                "이 연결에 발급한 앱 암호를 선택해 폐기하세요."
            ]
        }),
        _ => json!({
            "provider": "custom",
            "providerRevoked": false,
            "url": null,
            "steps": [
                "메일 제공자의 계정 보안 설정에서 앱 비밀번호 관리 화면을 여세요.",
                "이 연결에 발급한 앱 비밀번호를 직접 폐기하세요."
            ]
        }),
    }
}

fn valid_mailbox(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.trim() == name
        && !name.chars().any(char::is_control)
}

fn valid_credential_field(value: &str, max_len: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_len
        && !value.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    connector_id: String,
    request_id: String,
    operation: String,
    args: Value,
}

#[derive(Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Search {
    start: DateTime<FixedOffset>,
    end: DateTime<FixedOffset>,
    time_zone: String,
    mailbox: String,
    limit: usize,
    #[serde(default)]
    search: String,
    cursor: Option<String>,
}

pub(crate) fn valid_chat_search(args: &Value) -> bool {
    serde_json::from_value::<Search>(args.clone())
        .is_ok_and(|s| s.cursor.is_none() && s.validate().is_ok())
}

impl Search {
    fn validate(&self) -> Outcome<()> {
        let offset = match self.time_zone.as_str() {
            "UTC" => 0,
            "Asia/Seoul" => 32400,
            _ => return Err(ReadError::Invalid),
        };
        if !valid_mailbox(&self.mailbox)
            || !(1..=MAX_ITEMS).contains(&self.limit)
            || self.end <= self.start
            || self.end - self.start > chrono::Duration::days(31)
            || [self.start, self.end].iter().any(|t| {
                t.timestamp() < 946_684_800
                    || t.timestamp_subsec_nanos() != 0
                    || t.offset().local_minus_utc() != offset
            })
            || self.search.len() > 200
            || self.search.trim() != self.search
            || self.search.chars().any(char::is_control)
        {
            return Err(ReadError::Invalid);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Selection {
    source: String,
    message_ref: String,
}

#[derive(Clone)]
struct CursorState {
    uid_validity: u32,
    remaining_uids: Vec<u32>,
    seen: HashSet<(String, String, u32, u32)>,
    page_count: usize,
}

#[derive(Clone)]
struct MessageTarget {
    mailbox: String,
    uid_validity: u32,
    uid: u32,
    received_at: DateTime<Utc>,
}

struct Reference {
    used: Arc<AtomicBool>,
    run: Uuid,
    who: ReadPrincipal,
    permit: ReadPermit,
    created: Instant,
    search: Search,
    uid_validity: u32,
    messages: HashMap<String, MessageTarget>,
    next: Option<(String, CursorState)>,
}

impl Reference {
    fn matches(&self, access: &Access<'_>) -> bool {
        self.run == access.run
            && self.created.elapsed() < TTL
            && self.who == *access.who
            && self.permit == access.permit
    }
}

struct Lease {
    used: Arc<AtomicBool>,
    committed: bool,
    created: Instant,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if !self.committed {
            self.used.store(false, Ordering::Release);
        }
    }
}

#[derive(Default)]
struct CacheInner {
    references: HashMap<String, Reference>,
    uid_validities: HashMap<(String, String), u32>,
}

#[derive(Default)]
pub(super) struct Cache(Mutex<CacheInner>);

impl Cache {
    pub(super) fn clear(&self, remove: impl Fn(&ReadPermit) -> bool) {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut removed_connections = HashSet::new();
        inner.references.retain(|_, r| {
            if remove(&r.permit) {
                removed_connections.insert(r.permit.connection.clone());
                false
            } else {
                true
            }
        });
        inner
            .uid_validities
            .retain(|(conn, _), _| !removed_connections.contains(conn));
    }

    pub(super) fn clear_connection_id(&self, id: &str) {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .references
            .retain(|_, r| r.permit.connection != id && r.permit.connector != id);
        inner.uid_validities.retain(|(conn, _), _| conn != id);
    }

    fn record_uid_validity(&self, connection_id: &str, mailbox: &str, uid_validity: u32) -> bool {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let key = (connection_id.to_owned(), mailbox.to_owned());
        let changed = inner
            .uid_validities
            .get(&key)
            .is_some_and(|&prev| prev != uid_validity);
        if changed {
            inner.references.retain(|_, r| {
                !(r.permit.connection == connection_id && r.search.mailbox == mailbox)
            });
        }
        inner.uid_validities.insert(key, uid_validity);
        changed
    }

    fn reserve(
        &self,
        access: &Access<'_>,
        search: &mut Search,
    ) -> Outcome<(Option<CursorState>, Option<Lease>)> {
        let Some(cursor) = search.cursor.take() else {
            return Ok((None, None));
        };
        let inner = self.0.lock().map_err(|_| ReadError::Unavailable)?;
        let r = inner
            .references
            .values()
            .find(|r| r.next.as_ref().is_some_and(|n| n.0 == cursor))
            .ok_or(ReadError::Changed)?;
        if !r.matches(access) || r.search != *search {
            return Err(ReadError::Changed);
        }
        let (_, state) = r.next.as_ref().ok_or(ReadError::Changed)?;
        if inner
            .uid_validities
            .get(&(access.permit.connection.clone(), search.mailbox.clone()))
            .is_some_and(|&current| current != state.uid_validity)
        {
            return Err(ReadError::Changed);
        }
        if r.used.swap(true, Ordering::AcqRel) {
            return Err(ReadError::Changed);
        }
        Ok((
            Some(state.clone()),
            Some(Lease {
                used: r.used.clone(),
                committed: false,
                created: r.created,
            }),
        ))
    }

    fn selected(
        &self,
        access: &Access<'_>,
        selection: &Selection,
    ) -> Outcome<(MessageTarget, Search)> {
        let inner = self.0.lock().map_err(|_| ReadError::Unavailable)?;
        let r = inner
            .references
            .get(&selection.source)
            .filter(|r| r.matches(access))
            .ok_or(ReadError::Changed)?;
        let target = r
            .messages
            .get(&selection.message_ref)
            .ok_or(ReadError::Changed)?;
        if inner
            .uid_validities
            .get(&(access.permit.connection.clone(), target.mailbox.clone()))
            .is_some_and(|&current| current != target.uid_validity)
        {
            return Err(ReadError::Changed);
        }
        Ok((target.clone(), r.search.clone()))
    }
}

pub struct Run<'a> {
    id: Uuid,
    cache: &'a Cache,
}

impl<'a> Run<'a> {
    pub fn new(state: &'a crate::routes_batch3::Batch3State) -> Self {
        Self {
            id: Uuid::new_v4(),
            cache: &state.personal_reads.imap,
        }
    }
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        self.cache
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .references
            .retain(|_, r| r.run != self.id);
    }
}

struct ImapResponseItem {
    line: String,
    literals: Vec<Vec<u8>>,
}

struct ImapSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_tag: u32,
}

impl ImapSession {
    async fn connect_tls(
        creds: &ImapCredentials,
        ctx: &Batch3Context<'_>,
    ) -> Result<Self, ImapStageError> {
        if !valid_credential_field(&creds.host, 255)
            || creds.port == 0
            || !valid_credential_field(&creds.username, 256)
            || !valid_credential_field(creds.password.as_str(), 256)
            || !valid_mailbox(&creds.mailbox)
        {
            return Err(ImapStageError {
                stage: ImapStage::HostValidation,
                code: "invalid_imap_config",
                message: "Invalid IMAP host, port, credentials, or mailbox".to_owned(),
                status: http::StatusCode::UNPROCESSABLE_ENTITY,
            });
        }
        let addr = rt::resolve_safe_connect_addr(&creds.host, creds.port, ctx)
            .await
            .map_err(|fail| ImapStageError {
                stage: ImapStage::HostValidation,
                code: fail.code,
                message: fail.message,
                status: fail.status,
            })?;

        let tcp_probe = tokio::time::timeout(
            Duration::from_secs(IMAP_IO_TIMEOUT_SECS),
            tokio::net::TcpStream::connect(addr),
        )
        .await;
        match tcp_probe {
            Ok(Ok(stream)) => drop(stream),
            _ => {
                return Err(ImapStageError {
                    stage: ImapStage::TcpConnect,
                    code: "imap_tcp_connect_failed",
                    message: format!(
                        "Could not connect to IMAP host {}:{}",
                        creds.host, creds.port
                    ),
                    status: http::StatusCode::BAD_GATEWAY,
                });
            }
        }

        let mut cmd = Command::new("openssl");
        crate::vault::scrub_child_command_env(&mut cmd);
        cmd.arg("s_client")
            .arg("-quiet")
            .arg("-verify_return_error")
            .arg("-verify_hostname")
            .arg(&creds.host)
            .arg("-servername")
            .arg(&creds.host)
            .arg("-connect")
            .arg(addr.to_string());

        #[cfg(any(test, feature = "test-support"))]
        if let Some(ca_path) = ctx
            .state
            .imap_test_ca_file(&format!("{}:{}", creds.host, creds.port))
        {
            cmd.arg("-verifyCAfile").arg(ca_path);
        }

        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|_| ImapStageError {
            stage: ImapStage::TlsHandshake,
            code: "imap_tls_unavailable",
            message: "TLS client could not be started".to_owned(),
            status: http::StatusCode::BAD_GATEWAY,
        })?;
        let stdin = child.stdin.take().ok_or_else(|| ImapStageError {
            stage: ImapStage::TlsHandshake,
            code: "imap_tls_unavailable",
            message: "TLS client stdin unavailable".to_owned(),
            status: http::StatusCode::BAD_GATEWAY,
        })?;
        let stdout = child.stdout.take().ok_or_else(|| ImapStageError {
            stage: ImapStage::TlsHandshake,
            code: "imap_tls_unavailable",
            message: "TLS client stdout unavailable".to_owned(),
            status: http::StatusCode::BAD_GATEWAY,
        })?;

        let mut session = Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_tag: 1,
        };

        let greeting = match session.read_item(ImapStage::TlsHandshake).await {
            Ok(item) => item,
            Err(_) => {
                let _ = session.child.kill().await;
                return Err(ImapStageError {
                    stage: ImapStage::TlsHandshake,
                    code: "imap_tls_failed",
                    message: format!(
                        "TLS handshake or certificate verification failed for {}:{}",
                        creds.host, creds.port
                    ),
                    status: http::StatusCode::BAD_GATEWAY,
                });
            }
        };

        let upper = greeting.line.to_ascii_uppercase();
        if !(upper.starts_with("* OK") || upper.starts_with("* PREAUTH")) {
            let _ = session.child.kill().await;
            return Err(ImapStageError {
                stage: ImapStage::TlsHandshake,
                code: "imap_tls_failed",
                message: "IMAP server did not send a valid TLS greeting".to_owned(),
                status: http::StatusCode::BAD_GATEWAY,
            });
        }
        Ok(session)
    }

    fn alloc_tag(&mut self) -> String {
        let tag = format!("A{:04}", self.next_tag);
        self.next_tag = self.next_tag.wrapping_add(1);
        tag
    }

    async fn read_line_capped(
        &mut self,
        stage: ImapStage,
        max_bytes: usize,
    ) -> Result<String, ImapStageError> {
        let mut buf = Vec::new();
        let res = tokio::time::timeout(Duration::from_secs(IMAP_IO_TIMEOUT_SECS), async {
            loop {
                let available = self.stdout.fill_buf().await?;
                if available.is_empty() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "imap eof",
                    ));
                }
                if let Some(pos) = available.iter().position(|&b| b == b'\n') {
                    let take = pos + 1;
                    if buf.len() + take > max_bytes {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "imap line too long",
                        ));
                    }
                    buf.extend_from_slice(&available[..take]);
                    self.stdout.consume(take);
                    return Ok(());
                }
                let take = available.len();
                if buf.len() + take > max_bytes {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "imap line too long",
                    ));
                }
                buf.extend_from_slice(available);
                self.stdout.consume(take);
            }
        })
        .await;
        match res {
            Ok(Ok(())) => {
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                Ok(String::from_utf8_lossy(&buf).into_owned())
            }
            _ => Err(ImapStageError {
                stage,
                code: "imap_io_error",
                message: "IMAP read failed or timed out".to_owned(),
                status: http::StatusCode::BAD_GATEWAY,
            }),
        }
    }

    async fn read_item(&mut self, stage: ImapStage) -> Result<ImapResponseItem, ImapStageError> {
        self.read_item_with_cap(stage, MAX_LINE_BYTES).await
    }

    async fn read_item_with_cap(
        &mut self,
        stage: ImapStage,
        max_line_bytes: usize,
    ) -> Result<ImapResponseItem, ImapStageError> {
        let mut line = self.read_line_capped(stage, max_line_bytes).await?;
        let mut literals = Vec::new();
        while let Some(lit_len) = parse_trailing_literal_len(&line) {
            if lit_len > MAX_LITERAL_BYTES || literals.len() >= 8 {
                return Err(ImapStageError {
                    stage,
                    code: "imap_literal_too_large",
                    message: "IMAP response literal exceeded limit".to_owned(),
                    status: http::StatusCode::BAD_GATEWAY,
                });
            }
            let mut bytes = vec![0u8; lit_len];
            let read_res = tokio::time::timeout(
                Duration::from_secs(IMAP_IO_TIMEOUT_SECS),
                self.stdout.read_exact(&mut bytes),
            )
            .await;
            if !matches!(read_res, Ok(Ok(_))) {
                return Err(ImapStageError {
                    stage,
                    code: "imap_io_error",
                    message: "IMAP literal read failed".to_owned(),
                    status: http::StatusCode::BAD_GATEWAY,
                });
            }
            literals.push(bytes);
            let cont = self.read_line_capped(stage, max_line_bytes).await?;
            line.push(' ');
            line.push_str(&cont);
        }
        Ok(ImapResponseItem { line, literals })
    }

    async fn write_bytes(&mut self, bytes: &[u8], stage: ImapStage) -> Result<(), ImapStageError> {
        let res = tokio::time::timeout(Duration::from_secs(IMAP_IO_TIMEOUT_SECS), async {
            self.stdin.write_all(bytes).await?;
            self.stdin.flush().await
        })
        .await;
        if !matches!(res, Ok(Ok(()))) {
            return Err(ImapStageError {
                stage,
                code: "imap_io_error",
                message: "IMAP write failed".to_owned(),
                status: http::StatusCode::BAD_GATEWAY,
            });
        }
        Ok(())
    }

    async fn read_until_tagged(
        &mut self,
        tag: &str,
        stage: ImapStage,
    ) -> Result<(String, Vec<ImapResponseItem>), ImapStageError> {
        self.read_until_tagged_with_cap(tag, stage, MAX_LINE_BYTES)
            .await
    }

    async fn read_until_tagged_with_cap(
        &mut self,
        tag: &str,
        stage: ImapStage,
        max_line_bytes: usize,
    ) -> Result<(String, Vec<ImapResponseItem>), ImapStageError> {
        let prefix = format!("{tag} ");
        let mut untagged = Vec::new();
        for _ in 0..MAX_RESPONSE_ITEMS {
            let item = self.read_item_with_cap(stage, max_line_bytes).await?;
            if let Some(rest) = item.line.strip_prefix(&prefix) {
                return Ok((rest.to_owned(), untagged));
            }
            untagged.push(item);
        }
        Err(ImapStageError {
            stage,
            code: "imap_response_overflow",
            message: "IMAP response exceeded line limit".to_owned(),
            status: http::StatusCode::BAD_GATEWAY,
        })
    }

    async fn wait_continuation(
        &mut self,
        tag: &str,
        stage: ImapStage,
    ) -> Result<(), ImapStageError> {
        let prefix = format!("{tag} ");
        for _ in 0..16 {
            let item = self.read_item(stage).await?;
            if item.line.starts_with('+') {
                return Ok(());
            }
            if item.line.starts_with(&prefix) {
                return Err(ImapStageError {
                    stage,
                    code: match stage {
                        ImapStage::Authentication => "imap_auth_failed",
                        ImapStage::MailboxSelect => "imap_mailbox_select_failed",
                        _ => "imap_command_rejected",
                    },
                    message: match stage {
                        ImapStage::Authentication => "IMAP authentication rejected".to_owned(),
                        ImapStage::MailboxSelect => "IMAP mailbox selection rejected".to_owned(),
                        _ => "IMAP command rejected".to_owned(),
                    },
                    status: match stage {
                        ImapStage::Authentication => http::StatusCode::CONFLICT,
                        _ => http::StatusCode::BAD_GATEWAY,
                    },
                });
            }
        }
        Err(ImapStageError {
            stage,
            code: "imap_protocol_error",
            message: "IMAP continuation not received".to_owned(),
            status: http::StatusCode::BAD_GATEWAY,
        })
    }

    async fn login(&mut self, username: &str, password: &str) -> Result<(), ImapStageError> {
        let tag = self.alloc_tag();
        let step1 = format!("{tag} LOGIN {{{}}}\r\n", username.len());
        self.write_bytes(step1.as_bytes(), ImapStage::Authentication)
            .await?;
        self.wait_continuation(&tag, ImapStage::Authentication)
            .await?;

        let step2 = format!("{username} {{{}}}\r\n", password.len());
        self.write_bytes(step2.as_bytes(), ImapStage::Authentication)
            .await?;
        self.wait_continuation(&tag, ImapStage::Authentication)
            .await?;

        let mut step3 = Zeroizing::new(format!("{password}\r\n"));
        let write_res = self
            .write_bytes(step3.as_bytes(), ImapStage::Authentication)
            .await;
        step3.zeroize();
        write_res?;

        let (status_line, _) = self
            .read_until_tagged(&tag, ImapStage::Authentication)
            .await?;
        if !status_line.to_ascii_uppercase().starts_with("OK") {
            return Err(ImapStageError {
                stage: ImapStage::Authentication,
                code: "imap_auth_failed",
                message: "IMAP authentication rejected by server".to_owned(),
                status: http::StatusCode::CONFLICT,
            });
        }
        Ok(())
    }

    async fn examine(&mut self, mailbox: &str) -> Result<(u32, u32), ImapStageError> {
        let tag = self.alloc_tag();
        let step1 = format!("{tag} EXAMINE {{{}}}\r\n", mailbox.len());
        self.write_bytes(step1.as_bytes(), ImapStage::MailboxSelect)
            .await?;
        self.wait_continuation(&tag, ImapStage::MailboxSelect)
            .await?;
        let step2 = format!("{mailbox}\r\n");
        self.write_bytes(step2.as_bytes(), ImapStage::MailboxSelect)
            .await?;

        let (status_line, untagged) = self
            .read_until_tagged(&tag, ImapStage::MailboxSelect)
            .await?;
        if !status_line.to_ascii_uppercase().starts_with("OK") {
            return Err(ImapStageError {
                stage: ImapStage::MailboxSelect,
                code: "imap_mailbox_select_failed",
                message: "IMAP read-only mailbox selection failed".to_owned(),
                status: http::StatusCode::BAD_GATEWAY,
            });
        }
        let mut uid_validity = None;
        let mut exists = 0u32;
        for item in &untagged {
            if let Some(uv) = parse_uid_validity(&item.line) {
                uid_validity = Some(uv);
            }
            if let Some(n) = parse_exists(&item.line) {
                exists = n;
            }
        }
        let Some(uv) = uid_validity.filter(|&v| v > 0) else {
            return Err(ImapStageError {
                stage: ImapStage::MailboxSelect,
                code: "imap_uidvalidity_missing",
                message: "IMAP server did not provide a valid UIDVALIDITY".to_owned(),
                status: http::StatusCode::BAD_GATEWAY,
            });
        };
        Ok((uv, exists))
    }

    async fn uid_search_criteria(&mut self, criteria: &str) -> Result<Vec<u32>, ImapStageError> {
        let tag = self.alloc_tag();
        let cmd = format!("{tag} UID SEARCH {criteria}\r\n");
        self.write_bytes(cmd.as_bytes(), ImapStage::MessageList)
            .await?;
        let (status_line, untagged) = self
            .read_until_tagged_with_cap(&tag, ImapStage::MessageList, MAX_SEARCH_LINE_BYTES)
            .await?;
        if !status_line.to_ascii_uppercase().starts_with("OK") {
            return Err(ImapStageError {
                stage: ImapStage::MessageList,
                code: "imap_search_failed",
                message: "IMAP UID SEARCH failed".to_owned(),
                status: http::StatusCode::BAD_GATEWAY,
            });
        }
        let mut uids = Vec::new();
        let mut seen = HashSet::new();
        for item in untagged {
            let trimmed = item.line.trim();
            if let Some(rest) = trimmed
                .strip_prefix("* SEARCH")
                .or_else(|| trimmed.strip_prefix("* search"))
            {
                for tok in rest.split_whitespace() {
                    if let Ok(uid) = tok.parse::<u32>()
                        && uid > 0
                        && seen.insert(uid)
                    {
                        uids.push(uid);
                    }
                }
            }
        }
        uids.sort_unstable_by(|a, b| b.cmp(a));
        Ok(uids)
    }

    async fn uid_search_window(
        &mut self,
        start: DateTime<FixedOffset>,
        end: DateTime<FixedOffset>,
    ) -> Result<Vec<u32>, ImapStageError> {
        let since_date = (start.with_timezone(&Utc) - chrono::Duration::days(1))
            .format("%d-%b-%Y")
            .to_string();
        let before_date = (end.with_timezone(&Utc) + chrono::Duration::days(2))
            .format("%d-%b-%Y")
            .to_string();
        self.uid_search_criteria(&format!("SINCE {since_date} BEFORE {before_date}"))
            .await
    }

    async fn uid_search_after(&mut self, last_uid: u32) -> Result<Vec<u32>, ImapStageError> {
        if last_uid == 0 {
            self.uid_search_criteria("ALL").await
        } else {
            let next_uid = last_uid.saturating_add(1);
            let uids = self
                .uid_search_criteria(&format!("UID {next_uid}:*"))
                .await?;
            Ok(uids.into_iter().filter(|&u| u > last_uid).collect())
        }
    }

    async fn fetch_headers(&mut self, uids: &[u32]) -> Result<Vec<FetchedHeader>, ImapStageError> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let uid_set = uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let tag = self.alloc_tag();
        let cmd = format!(
            "{tag} UID FETCH {uid_set} (UID INTERNALDATE BODY.PEEK[HEADER.FIELDS (SUBJECT FROM DATE)])\r\n"
        );
        self.write_bytes(cmd.as_bytes(), ImapStage::MessageList)
            .await?;
        let (status_line, untagged) = self.read_until_tagged(&tag, ImapStage::MessageList).await?;
        if !status_line.to_ascii_uppercase().starts_with("OK") {
            return Err(ImapStageError {
                stage: ImapStage::MessageList,
                code: "imap_fetch_headers_failed",
                message: "IMAP header fetch failed".to_owned(),
                status: http::StatusCode::BAD_GATEWAY,
            });
        }
        let mut out = Vec::new();
        for item in untagged {
            if !item.line.to_ascii_uppercase().contains(" FETCH (") {
                continue;
            }
            let Some(uid) = parse_fetch_uid(&item.line) else {
                continue;
            };
            let Some(received_at) = parse_internal_date(&item.line) else {
                continue;
            };
            let raw_headers = item.literals.first().map(Vec::as_slice).unwrap_or(&[]);
            let parsed = parse_header_fields(raw_headers);
            out.push(FetchedHeader {
                uid,
                received_at,
                subject: parsed.subject,
                sender: parsed.sender,
            });
        }
        out.sort_unstable_by_key(|a| std::cmp::Reverse(a.uid));
        Ok(out)
    }

    async fn fetch_body_peek(
        &mut self,
        uid: u32,
    ) -> Result<Option<(u32, DateTime<Utc>, Vec<u8>)>, ImapStageError> {
        let tag = self.alloc_tag();
        let cmd = format!(
            "{tag} UID FETCH {uid} (UID INTERNALDATE BODY.PEEK[]<0.{MAX_RAW_BODY_BYTES}>)\r\n"
        );
        self.write_bytes(cmd.as_bytes(), ImapStage::MessageBody)
            .await?;
        let (status_line, untagged) = self.read_until_tagged(&tag, ImapStage::MessageBody).await?;
        if !status_line.to_ascii_uppercase().starts_with("OK") {
            return Err(ImapStageError {
                stage: ImapStage::MessageBody,
                code: "imap_fetch_body_failed",
                message: "IMAP body fetch failed".to_owned(),
                status: http::StatusCode::BAD_GATEWAY,
            });
        }
        for item in untagged {
            if !item.line.to_ascii_uppercase().contains(" FETCH (") {
                continue;
            }
            let Some(item_uid) = parse_fetch_uid(&item.line) else {
                continue;
            };
            if item_uid != uid {
                continue;
            }
            let Some(received_at) = parse_internal_date(&item.line) else {
                continue;
            };
            let body = item.literals.into_iter().next().unwrap_or_default();
            return Ok(Some((item_uid, received_at, body)));
        }
        Ok(None)
    }

    async fn logout(mut self) {
        let tag = self.alloc_tag();
        let cmd = format!("{tag} LOGOUT\r\n");
        let _ = self
            .write_bytes(cmd.as_bytes(), ImapStage::MessageList)
            .await;
        let _ = self.stdin.shutdown().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
        let _ = self.child.kill().await;
    }
}

struct FetchedHeader {
    uid: u32,
    received_at: DateTime<Utc>,
    subject: String,
    sender: String,
}

struct ParsedHeaders {
    subject: String,
    sender: String,
}

fn parse_trailing_literal_len(line: &str) -> Option<usize> {
    let trimmed = line.trim_end();
    if !trimmed.ends_with('}') {
        return None;
    }
    let open = trimmed.rfind('{')?;
    let digits = &trimmed[open + 1..trimmed.len() - 1];
    let digits = digits.strip_suffix('+').unwrap_or(digits);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn parse_uid_validity(line: &str) -> Option<u32> {
    let upper = line.to_ascii_uppercase();
    let idx = upper.find("UIDVALIDITY ")?;
    let rest = &line[idx + "UIDVALIDITY ".len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn parse_exists(line: &str) -> Option<u32> {
    let rest = line.strip_prefix("* ")?;
    let mut parts = rest.split_whitespace();
    let num = parts.next()?.parse::<u32>().ok()?;
    let word = parts.next()?;
    word.eq_ignore_ascii_case("EXISTS").then_some(num)
}

fn parse_fetch_uid(line: &str) -> Option<u32> {
    let upper = line.to_ascii_uppercase();
    let idx = upper.find("UID ")?;
    let rest = &line[idx + 4..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<u32>().ok().filter(|&v| v > 0)
}

fn parse_internal_date(line: &str) -> Option<DateTime<Utc>> {
    let upper = line.to_ascii_uppercase();
    let idx = upper.find("INTERNALDATE \"")?;
    let rest = &line[idx + "INTERNALDATE \"".len()..];
    let end = rest.find('"')?;
    let raw = rest[..end].trim();
    if let Ok(dt) = DateTime::parse_from_str(raw, "%d-%b-%Y %H:%M:%S %z") {
        return Some(dt.with_timezone(&Utc));
    }
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn parse_header_fields(raw: &[u8]) -> ParsedHeaders {
    let text = String::from_utf8_lossy(raw);
    let mut unfolded: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            break;
        }
        if (line.starts_with(' ') || line.starts_with('\t')) && !unfolded.is_empty() {
            if let Some(last) = unfolded.last_mut() {
                last.push(' ');
                last.push_str(line.trim());
            }
        } else {
            unfolded.push(line.to_owned());
        }
    }
    let mut subject = String::new();
    let mut sender = String::new();
    for line in unfolded {
        if let Some((name, val)) = line.split_once(':') {
            let decoded = sanitize_header_text(&decode_rfc2047(val.trim()));
            if name.eq_ignore_ascii_case("Subject") && subject.is_empty() {
                subject = decoded.chars().take(512).collect();
            } else if name.eq_ignore_ascii_case("From") && sender.is_empty() {
                sender = decoded.chars().take(320).collect();
            }
        }
    }
    ParsedHeaders { subject, sender }
}

fn sanitize_header_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

pub(crate) fn decode_rfc2047(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    let mut prev_was_encoded = false;
    while let Some(start) = rest.find("=?") {
        let before = &rest[..start];
        let after_prefix = &rest[start + 2..];
        let Some(q1) = after_prefix.find('?') else {
            out.push_str(rest);
            return out;
        };
        let charset = &after_prefix[..q1];
        let after_charset = &after_prefix[q1 + 1..];
        let Some(q2) = after_charset.find('?') else {
            out.push_str(rest);
            return out;
        };
        let encoding = &after_charset[..q2];
        let after_enc = &after_charset[q2 + 1..];
        let Some(end) = after_enc.find("?=") else {
            out.push_str(rest);
            return out;
        };
        let payload = &after_enc[..end];
        if !(prev_was_encoded && before.chars().all(|c| matches!(c, ' ' | '\t'))) {
            out.push_str(before);
        }
        let decoded = decode_encoded_word(charset, encoding, payload);
        if let Some(text) = decoded {
            out.push_str(&text);
            prev_was_encoded = true;
        } else {
            out.push_str(&rest[start..start + 2 + q1 + 1 + q2 + 1 + end + 2]);
            prev_was_encoded = false;
        }
        rest = &after_enc[end + 2..];
    }
    out.push_str(rest);
    out
}

fn decode_encoded_word(charset: &str, encoding: &str, payload: &str) -> Option<String> {
    let cs = charset.to_ascii_lowercase();
    if !matches!(cs.as_str(), "utf-8" | "utf8" | "us-ascii" | "iso-8859-1") {
        return None;
    }
    let bytes = if encoding.eq_ignore_ascii_case("B") {
        crate::chat_attachments::decode_base64_relaxed(payload)?
    } else if encoding.eq_ignore_ascii_case("Q") {
        decode_q_encoding(payload)
    } else {
        return None;
    };
    if cs == "iso-8859-1" {
        return Some(bytes.into_iter().map(char::from).collect());
    }
    String::from_utf8(bytes).ok()
}

fn decode_q_encoding(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'_' => {
                out.push(b' ');
                i += 1;
            }
            b'=' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'=');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

fn decode_quoted_printable(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'=' {
            if i + 2 < input.len() && input[i + 1] == b'\r' && input[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 1 < input.len() && input[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if i + 2 < input.len()
                && let (Some(hi), Some(lo)) = (hex_val(input[i + 1]), hex_val(input[i + 2]))
            {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn extract_plain_text_from_mime(
    raw: &[u8],
    depth: usize,
    allow_trailing_truncation: bool,
) -> Option<String> {
    if depth > 8 || raw.is_empty() {
        return None;
    }
    let (header_bytes, body_bytes) = split_headers_and_body(raw)?;
    let headers = parse_mime_headers(header_bytes);
    if let Some(disp) = headers.get("content-disposition") {
        let lower = disp.to_ascii_lowercase();
        if lower.contains("attachment") || lower.contains("filename=") {
            return None;
        }
    }
    let content_type = headers
        .get("content-type")
        .map(String::as_str)
        .unwrap_or("text/plain; charset=utf-8");
    let lower_ct = content_type.to_ascii_lowercase();
    if lower_ct.contains("name=") && !lower_ct.starts_with("text/plain") {
        return None;
    }
    if lower_ct.starts_with("multipart/alternative")
        || lower_ct.starts_with("multipart/mixed")
        || lower_ct.starts_with("multipart/related")
    {
        let boundary = extract_boundary(content_type)?;
        let delimiter = format!("--{boundary}");
        let body_str = String::from_utf8_lossy(body_bytes);
        for part in body_str.split(&delimiter).skip(1) {
            if part.starts_with("--") {
                break;
            }
            let trimmed = part
                .strip_prefix("\r\n")
                .or_else(|| part.strip_prefix('\n'))
                .unwrap_or(part);
            let trimmed = trimmed
                .strip_suffix("\r\n")
                .or_else(|| trimmed.strip_suffix('\n'))
                .unwrap_or(trimmed);
            if let Some(text) = extract_plain_text_from_mime(
                trimmed.as_bytes(),
                depth + 1,
                allow_trailing_truncation,
            ) {
                return Some(text);
            }
        }
        return None;
    }
    if !lower_ct.starts_with("text/plain") {
        return None;
    }
    let charset = extract_charset(content_type)
        .unwrap_or_else(|| "utf-8".to_owned())
        .to_ascii_lowercase();
    if !matches!(
        charset.as_str(),
        "utf-8" | "utf8" | "us-ascii" | "ascii" | "iso-8859-1" | "latin1"
    ) {
        return None;
    }
    let transfer_encoding = headers
        .get("content-transfer-encoding")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let decoded_bytes = match transfer_encoding.as_str() {
        "base64" => {
            let cleaned: String = String::from_utf8_lossy(body_bytes)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            crate::chat_attachments::decode_base64_relaxed(&cleaned)?
        }
        "quoted-printable" => decode_quoted_printable(body_bytes),
        "" | "7bit" | "8bit" | "binary" => body_bytes.to_vec(),
        _ => return None,
    };
    let text = if matches!(charset.as_str(), "iso-8859-1" | "latin1") {
        decoded_bytes
            .into_iter()
            .map(char::from)
            .collect::<String>()
    } else {
        decode_utf8_strict(&decoded_bytes, allow_trailing_truncation)?
    };
    Some(
        text.chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect(),
    )
}

fn decode_utf8_strict(bytes: &[u8], allow_trailing_truncation: bool) -> Option<String> {
    match std::str::from_utf8(bytes) {
        Ok(s) => Some(s.to_owned()),
        Err(err) if allow_trailing_truncation && err.error_len().is_none() => {
            std::str::from_utf8(&bytes[..err.valid_up_to()])
                .ok()
                .map(str::to_owned)
        }
        Err(_) => None,
    }
}

fn extract_charset(content_type: &str) -> Option<String> {
    for param in content_type.split(';').skip(1) {
        let trimmed = param.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim().eq_ignore_ascii_case("charset")
        {
            let val = v.trim().trim_matches('"').trim();
            if !val.is_empty() && val.len() <= 64 {
                return Some(val.to_owned());
            }
        }
    }
    None
}

fn split_headers_and_body(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some((&raw[..pos], &raw[pos + 4..]));
    }
    if let Some(pos) = raw.windows(2).position(|w| w == b"\n\n") {
        return Some((&raw[..pos], &raw[pos + 2..]));
    }
    None
}

fn parse_mime_headers(raw: &[u8]) -> HashMap<String, String> {
    let text = String::from_utf8_lossy(raw);
    let mut unfolded: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if (line.starts_with(' ') || line.starts_with('\t')) && !unfolded.is_empty() {
            if let Some(last) = unfolded.last_mut() {
                last.push(' ');
                last.push_str(line.trim());
            }
        } else {
            unfolded.push(line.to_owned());
        }
    }
    let mut map = HashMap::new();
    for line in unfolded {
        if let Some((k, v)) = line.split_once(':') {
            map.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    map
}

fn extract_boundary(content_type: &str) -> Option<String> {
    for param in content_type.split(';').skip(1) {
        let trimmed = param.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim().eq_ignore_ascii_case("boundary")
        {
            let val = v.trim().trim_matches('"').trim();
            if !val.is_empty() && val.len() <= 128 {
                return Some(val.to_owned());
            }
        }
    }
    None
}

pub(crate) const LINK: &str = "/api/personal-connections/imap-link";
const REMEDIATION_REAUTH: &str =
    "Check the IMAP host, username, and app password, then test the connection again.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LinkRequest {
    connector_id: String,
}

fn creds_from_connector(
    rec: &af_desk_db::ConnectorRuntimeRecord,
    secrets: &serde_json::Map<String, Value>,
    mailbox: &str,
) -> Option<ImapCredentials> {
    let host = secrets
        .get("imapHost")
        .and_then(Value::as_str)
        .or_else(|| rec.config_nonsecret.get("imapHost").and_then(Value::as_str))
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let port = secrets
        .get("imapPort")
        .or_else(|| rec.config_nonsecret.get("imapPort"))
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok())
        .unwrap_or(993);
    let username = secrets
        .get("username")
        .and_then(Value::as_str)
        .or_else(|| rec.config_nonsecret.get("username").and_then(Value::as_str))
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let password = Zeroizing::new(
        secrets
            .get("password")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    );
    if host.is_empty() || username.is_empty() || password.is_empty() {
        return None;
    }
    Some(ImapCredentials {
        host,
        port,
        username,
        password,
        mailbox: mailbox.to_owned(),
    })
}

fn secrets_fingerprint(secrets: &serde_json::Map<String, Value>) -> String {
    let canonical: std::collections::BTreeMap<&str, &Value> =
        secrets.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let serialized = serde_json::to_vec(&canonical).unwrap_or_default();
    sha256_lower_hex(&serialized)
}

pub async fn link_connector(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(response) = rt::require_connector_gate_open(ctx).await {
        return rt::with_no_store(*response);
    }
    if !matches!(ctx.ingress_mode, IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return rt::with_no_store(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local owner required",
        ));
    }
    if ctx.raw_query.is_some() || ctx.body.len() > 4096 {
        return rt::with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Check IMAP link request",
        ));
    }
    let Ok(req) = serde_json::from_slice::<LinkRequest>(ctx.body) else {
        return rt::with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Check IMAP link request",
        ));
    };
    if !identifier(&req.connector_id) {
        return rt::with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Check IMAP link request",
        ));
    }
    let cid = req.connector_id.clone();
    let (rec, snapshot) = match run_db(ctx.db, move |db| {
        let snap = db.imap_link_snapshot(&cid)?;
        let rec = db.get_connector_runtime_record(&cid)?;
        Ok((rec, snap))
    })
    .await
    {
        Ok((Some(r), Some(snap))) if r.kind == "imap_smtp" && r.state == "connected" => (r, snap),
        Ok(_) => {
            return rt::with_no_store(ctx.err(
                StatusCode::NOT_FOUND,
                "personal_connection_not_found",
                "Connected IMAP connector not found",
            ));
        }
        Err(e) => return rt::with_no_store(db_error_response(e, &ctx.as_batch1())),
    };
    let vault = rt::resolve_vault(ctx);
    let Some(secrets) = rt::load_connector_secrets(&vault, &rec.id) else {
        return rt::with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "reauth_required",
            REMEDIATION_REAUTH,
        ));
    };
    let pre_secrets_sha = secrets_fingerprint(&secrets);
    let mailbox = secrets
        .get("mailbox")
        .and_then(Value::as_str)
        .or_else(|| rec.config_nonsecret.get("mailbox").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("INBOX");
    let Some(creds) = creds_from_connector(&rec, &secrets, mailbox) else {
        return rt::with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "reauth_required",
            REMEDIATION_REAUTH,
        ));
    };
    if let Err(fail) = probe_connection(&creds, ctx).await {
        return rt::with_no_store(match fail.stage {
            ImapStage::Authentication => {
                ctx.err(StatusCode::CONFLICT, "reauth_required", REMEDIATION_REAUTH)
            }
            _ if fail.status == StatusCode::FORBIDDEN => {
                ctx.err(fail.status, fail.code, &fail.message)
            }
            ImapStage::HostValidation | ImapStage::MailboxSelect => ctx.err(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_imap_config",
                "Invalid IMAP host, port, credentials, or mailbox",
            ),
            _ => ctx.err(
                StatusCode::SERVICE_UNAVAILABLE,
                "source_unavailable",
                "Could not verify IMAP credentials",
            ),
        });
    }
    let Some(post_secrets) = rt::load_connector_secrets(&vault, &rec.id) else {
        return rt::with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "permission_changed",
            "Connector credentials changed during IMAP verification",
        ));
    };
    if secrets_fingerprint(&post_secrets) != pre_secrets_sha {
        return rt::with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "permission_changed",
            "Connector credentials changed during IMAP verification",
        ));
    }
    let account = creds.username.clone();
    let connector_id = rec.id.clone();
    let linked = run_db(ctx.db, move |db| {
        let (owner, _) = db.personal_install_owner(true)?.ok_or(DbError::Forbidden {
            code: "owner_required",
            message: "Local owner required".into(),
        })?;
        db.link_verified_imap_account(
            &owner,
            &connector_id,
            &account,
            &ImapLinkCheck {
                expected_estop_epoch: snapshot.estop_epoch,
                expected_config_json: &snapshot.config_json,
                expected_vault_ref: snapshot.vault_ref.as_deref(),
                expected_updated_at: snapshot.updated_at,
            },
        )
    })
    .await;
    rt::with_no_store(match linked {
        Ok(connection_id) => json_response_opts(
            StatusCode::OK,
            &json!({
                "connectionId": connection_id,
                "authMode": "app_password",
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    })
}

pub(crate) fn management_status(
    vault: Option<&ServerVault>,
    link: &Link,
    ext_meta: Option<(Value, Value)>,
) -> Value {
    let secrets = vault.and_then(|v| rt::load_connector_secrets(v, &link.connector));
    let (cfg, _) = ext_meta.unwrap_or((Value::Null, Value::Null));
    let has_host = secrets
        .as_ref()
        .and_then(|s| s.get("imapHost").and_then(Value::as_str))
        .or_else(|| cfg.get("imapHost").and_then(Value::as_str))
        .is_some_and(|s| !s.trim().is_empty());
    let has_user = secrets
        .as_ref()
        .and_then(|s| s.get("username").and_then(Value::as_str))
        .or_else(|| cfg.get("username").and_then(Value::as_str))
        .is_some_and(|s| !s.trim().is_empty());
    let has_password = secrets
        .as_ref()
        .and_then(|s| s.get("password").and_then(Value::as_str))
        .is_some_and(|s| !s.is_empty());
    if !(has_host && has_user && has_password) {
        return json!({
            "authMode": "app_password",
            "status": "reauth_required",
            "providerStatus": "reauth_required",
            "remediation": REMEDIATION_REAUTH,
        });
    }
    json!({
        "authMode": "app_password",
        "status": "connected",
        "providerStatus": "unknown",
        "remediation": REMEDIATION_REAUTH,
    })
}

pub(crate) async fn probe_connection(
    creds: &ImapCredentials,
    ctx: &Batch3Context<'_>,
) -> Result<ImapProbeResult, ImapStageError> {
    let mut session = ImapSession::connect_tls(creds, ctx).await?;
    if let Err(err) = session
        .login(&creds.username, creds.password.as_str())
        .await
    {
        session.logout().await;
        return Err(err);
    }
    let examine = session.examine(&creds.mailbox).await;
    session.logout().await;
    let (uid_validity, exists) = examine?;
    Ok(ImapProbeResult {
        mailbox: creds.mailbox.clone(),
        uid_validity,
        exists,
    })
}

pub(crate) async fn sync_mailbox(
    creds: &ImapCredentials,
    prior_uid_validity: Option<u32>,
    prior_last_uid: u32,
    ctx: &Batch3Context<'_>,
) -> Result<ImapSyncResult, ImapStageError> {
    let mut session = ImapSession::connect_tls(creds, ctx).await?;
    if let Err(err) = session
        .login(&creds.username, creds.password.as_str())
        .await
    {
        session.logout().await;
        return Err(err);
    }
    let (uid_validity, exists) = match session.examine(&creds.mailbox).await {
        Ok(v) => v,
        Err(err) => {
            session.logout().await;
            return Err(err);
        }
    };
    let cursor_reset = prior_uid_validity.is_some_and(|prev| prev != uid_validity);
    if exists == 0 {
        session.logout().await;
        return Ok(ImapSyncResult {
            mailbox: creds.mailbox.clone(),
            uid_validity,
            exists: 0,
            fetched_count: 0,
            cursor_reset,
            last_uid: 0,
        });
    }
    let effective_last_uid = if cursor_reset { 0 } else { prior_last_uid };
    let uids = match session.uid_search_after(effective_last_uid).await {
        Ok(u) => u,
        Err(err) => {
            session.logout().await;
            return Err(err);
        }
    };
    let to_fetch: Vec<u32> = uids.iter().copied().take(MAX_ITEMS).collect();
    let headers = match session.fetch_headers(&to_fetch).await {
        Ok(h) => h,
        Err(err) => {
            session.logout().await;
            return Err(err);
        }
    };
    session.logout().await;
    let max_seen = uids
        .iter()
        .copied()
        .max()
        .unwrap_or(effective_last_uid)
        .max(effective_last_uid);
    Ok(ImapSyncResult {
        mailbox: creds.mailbox.clone(),
        uid_validity,
        exists,
        fetched_count: headers.len(),
        cursor_reset,
        last_uid: max_seen,
    })
}

struct Access<'a> {
    run: Uuid,
    ctx: &'a Batch3Context<'a>,
    who: &'a ReadPrincipal,
    permit: ReadPermit,
    operation: &'static str,
    enabled: &'a (dyn Fn() -> bool + Sync),
}

struct Output {
    lease: Option<Lease>,
    value: Value,
    reference: Option<(String, Reference)>,
}

impl Access<'_> {
    fn check<T>(&self, f: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
        self.ctx
            .db
            .with_personal_read(
                &self.permit.connection,
                self.who,
                self.operation,
                Some(&self.permit),
                |_| {
                    if !(self.enabled)() {
                        return Err(ReadError::Disabled);
                    }
                    f()
                },
            )
            .map_err(|_| ReadError::Changed)?
    }

    fn cache(&self) -> &Cache {
        &self.ctx.state.personal_reads.imap
    }

    fn load_credentials(&self, mailbox: &str) -> Outcome<ImapCredentials> {
        let rec = self
            .ctx
            .db
            .get_connector_runtime_record(&self.permit.connector)
            .map_err(|_| ReadError::Unavailable)?
            .ok_or(ReadError::NotFound)?;
        if rec.kind != "imap_smtp" || rec.state != "connected" {
            return Err(ReadError::Reauthenticate);
        }
        let vault = self.ctx.state.vault().ok_or(ReadError::Reauthenticate)?;
        let secrets =
            rt::load_connector_secrets(&vault, &rec.id).ok_or(ReadError::Reauthenticate)?;
        creds_from_connector(&rec, &secrets, mailbox).ok_or(ReadError::Reauthenticate)
    }

    async fn list(&self, mut search: Search) -> Outcome<Output> {
        search.validate()?;
        let (prior_cursor, lease) = self.check(|| self.cache().reserve(self, &mut search))?;
        let creds = self.load_credentials(&search.mailbox)?;
        self.check(|| Ok(()))?;

        let mut session = ImapSession::connect_tls(&creds, self.ctx)
            .await
            .map_err(|e| e.to_read_error())?;
        if let Err(err) = session
            .login(&creds.username, creds.password.as_str())
            .await
        {
            session.logout().await;
            return Err(err.to_read_error());
        }
        let (uid_validity, exists) = match session.examine(&creds.mailbox).await {
            Ok(v) => v,
            Err(err) => {
                session.logout().await;
                return Err(err.to_read_error());
            }
        };

        let validity_changed = self.cache().record_uid_validity(
            &self.permit.connection,
            &search.mailbox,
            uid_validity,
        );
        if let Some(cursor) = &prior_cursor
            && (validity_changed || cursor.uid_validity != uid_validity)
        {
            session.logout().await;
            return Err(ReadError::Changed);
        }

        let (candidate_uids, mut seen, page_count) = if let Some(cursor) = prior_cursor {
            (cursor.remaining_uids, cursor.seen, cursor.page_count + 1)
        } else if exists == 0 {
            (Vec::new(), HashSet::new(), 1)
        } else {
            let uids = match session.uid_search_window(search.start, search.end).await {
                Ok(u) => u,
                Err(err) => {
                    session.logout().await;
                    return Err(err.to_read_error());
                }
            };
            (uids, HashSet::new(), 1)
        };

        let mut items = Vec::new();
        let mut messages = HashMap::new();
        let mut remaining_uids = Vec::new();
        let mut missing = 0usize;
        let query_lower = search.search.to_lowercase();

        if !candidate_uids.is_empty() {
            let batch_size = (search.limit * 3).min(60);
            let mut offset = 0usize;
            while offset < candidate_uids.len() && items.len() < search.limit {
                let end = (offset + batch_size).min(candidate_uids.len());
                let slice = &candidate_uids[offset..end];
                let fetched = match session.fetch_headers(slice).await {
                    Ok(h) => h,
                    Err(err) => {
                        session.logout().await;
                        return Err(err.to_read_error());
                    }
                };
                let mut by_uid: HashMap<u32, FetchedHeader> =
                    fetched.into_iter().map(|h| (h.uid, h)).collect();
                let mut consumed_in_slice = 0usize;
                for &uid in slice {
                    consumed_in_slice += 1;
                    let dedup_key = (
                        self.permit.connection.clone(),
                        search.mailbox.clone(),
                        uid_validity,
                        uid,
                    );
                    if !seen.insert(dedup_key) {
                        continue;
                    }
                    let Some(hdr) = by_uid.remove(&uid) else {
                        missing += 1;
                        continue;
                    };
                    if hdr.received_at < search.start || hdr.received_at >= search.end {
                        continue;
                    }
                    if !query_lower.is_empty()
                        && !hdr.subject.to_lowercase().contains(&query_lower)
                        && !hdr.sender.to_lowercase().contains(&query_lower)
                    {
                        continue;
                    }
                    let key = Uuid::new_v4().to_string();
                    items.push(json!({
                        "sender": hdr.sender,
                        "subject": hdr.subject,
                        "receivedAt": hdr.received_at,
                        "messageRef": key,
                        "uid": hdr.uid,
                        "uidValidity": uid_validity,
                        "mailbox": search.mailbox
                    }));
                    messages.insert(
                        key,
                        MessageTarget {
                            mailbox: search.mailbox.clone(),
                            uid_validity,
                            uid: hdr.uid,
                            received_at: hdr.received_at,
                        },
                    );
                    if items.len() >= search.limit {
                        break;
                    }
                }
                offset += consumed_in_slice;
            }
            if offset < candidate_uids.len() {
                remaining_uids.extend_from_slice(&candidate_uids[offset..]);
            }
        }
        session.logout().await;

        let mut next = None;
        if !remaining_uids.is_empty() {
            if page_count >= MAX_PAGES {
                missing += 1;
            } else {
                next = Some((
                    Uuid::new_v4().to_string(),
                    CursorState {
                        uid_validity,
                        remaining_uids,
                        seen,
                        page_count,
                    },
                ));
            }
        }
        let source = Uuid::new_v4().to_string();
        let value = json!({
            "items": items,
            "source": source,
            "observedAt": Utc::now(),
            "timeZone": search.time_zone,
            "mailbox": search.mailbox,
            "uidValidity": uid_validity,
            "nextCursor": next.as_ref().map(|n| &n.0),
            "status": if missing > 0 { "partial" } else { "ok" },
            "missing": missing,
            "untrusted": true
        });
        Ok(Output {
            lease,
            value,
            reference: Some((
                source,
                Reference {
                    used: Arc::new(AtomicBool::new(false)),
                    run: self.run,
                    who: self.who.clone(),
                    permit: self.permit.clone(),
                    created: Instant::now(),
                    search,
                    uid_validity,
                    messages,
                    next,
                },
            )),
        })
    }

    async fn read(&self, selection: Selection) -> Outcome<Output> {
        let (target, search) = self.check(|| self.cache().selected(self, &selection))?;
        let creds = self.load_credentials(&target.mailbox)?;
        self.check(|| Ok(()))?;

        let mut session = ImapSession::connect_tls(&creds, self.ctx)
            .await
            .map_err(|e| e.to_read_error())?;
        if let Err(err) = session
            .login(&creds.username, creds.password.as_str())
            .await
        {
            session.logout().await;
            return Err(err.to_read_error());
        }
        let (uid_validity, _) = match session.examine(&creds.mailbox).await {
            Ok(v) => v,
            Err(err) => {
                session.logout().await;
                return Err(err.to_read_error());
            }
        };
        let validity_changed = self.cache().record_uid_validity(
            &self.permit.connection,
            &target.mailbox,
            uid_validity,
        );
        if validity_changed || uid_validity != target.uid_validity {
            session.logout().await;
            return Err(ReadError::Changed);
        }
        let fetched = match session.fetch_body_peek(target.uid).await {
            Ok(v) => v,
            Err(err) => {
                session.logout().await;
                return Err(err.to_read_error());
            }
        };
        session.logout().await;

        let Some((uid, received_at, raw_bytes)) = fetched else {
            return Err(ReadError::Changed);
        };
        if uid != target.uid || received_at != target.received_at {
            return Err(ReadError::Changed);
        }
        let raw_truncated = raw_bytes.len() >= MAX_RAW_BODY_BYTES;
        let text = extract_plain_text_from_mime(&raw_bytes, 0, raw_truncated);
        let missing = usize::from(text.is_none());
        let items: Vec<Value> = text
            .into_iter()
            .map(|body| {
                let char_truncated = body.chars().nth(MAX_BODY_CHARS).is_some();
                json!({
                    "messageRef": selection.message_ref,
                    "uid": target.uid,
                    "uidValidity": uid_validity,
                    "mailbox": target.mailbox,
                    "text": body.chars().take(MAX_BODY_CHARS).collect::<String>(),
                    "truncated": raw_truncated || char_truncated,
                    "format": "text/plain",
                    "remoteImagesBlocked": true,
                    "attachmentsBlocked": true
                })
            })
            .collect();
        let source = Uuid::new_v4().to_string();
        let value = json!({
            "items": items,
            "source": source,
            "observedAt": Utc::now(),
            "timeZone": search.time_zone,
            "mailbox": target.mailbox,
            "uidValidity": uid_validity,
            "untrusted": true,
            "nextCursor": null,
            "missing": missing,
            "status": if missing == 0 { "ok" } else { "partial" }
        });
        Ok(Output {
            lease: None,
            value,
            reference: Some((
                source,
                Reference {
                    used: Arc::new(AtomicBool::new(false)),
                    run: self.run,
                    who: self.who.clone(),
                    permit: self.permit.clone(),
                    created: Instant::now(),
                    search,
                    uid_validity,
                    messages: HashMap::new(),
                    next: None,
                },
            )),
        })
    }
}

pub async fn execute<T>(
    run: &Run<'_>,
    ctx: &Batch3Context<'_>,
    who: &ReadPrincipal,
    enabled: impl Fn() -> bool + Sync,
    publish: impl FnOnce(Value) -> T,
) -> Outcome<T> {
    if !enabled() {
        return Err(ReadError::Disabled);
    }
    if !std::ptr::eq(run.cache, &ctx.state.personal_reads.imap)
        || !matches!(ctx.ingress_mode, crate::auth::IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return Err(ReadError::Denied);
    }
    if ctx.body.len() > 4096 {
        return Err(ReadError::Invalid);
    }
    let request: Request = serde_json::from_slice(ctx.body).map_err(|_| ReadError::Invalid)?;
    if !identifier(&request.connector_id) || !identifier(&request.request_id) {
        return Err(ReadError::Invalid);
    }
    let operation = match request.operation.as_str() {
        "mail.list" => "mail.list",
        "mail.read" => "mail.read",
        _ => return Err(ReadError::Invalid),
    };
    let permit = ctx
        .db
        .with_personal_read(&request.connector_id, who, operation, None, |p| p)
        .map_err(|e| match e {
            DbError::NotFound { .. } => ReadError::NotFound,
            DbError::Forbidden { .. } => ReadError::Denied,
            DbError::Conflict { .. } if matches!(who.context, ReadContext::Chat(_)) => {
                ReadError::Changed
            }
            _ => ReadError::Unavailable,
        })?;
    if permit.kind != "imap_smtp" {
        return Err(ReadError::Denied);
    }
    let access = Access {
        run: run.id,
        ctx,
        who,
        permit,
        operation,
        enabled: &enabled,
    };
    let output = tokio::time::timeout(Duration::from_secs(20), async {
        match operation {
            "mail.list" => {
                access
                    .list(serde_json::from_value(request.args).map_err(|_| ReadError::Invalid)?)
                    .await
            }
            _ => {
                access
                    .read(serde_json::from_value(request.args).map_err(|_| ReadError::Invalid)?)
                    .await
            }
        }
    })
    .await
    .map_err(|_| ReadError::Unavailable)??;
    access.check(|| {
        if serde_json::to_vec(&output.value)
            .map_err(|_| ReadError::Unavailable)?
            .len()
            > super::MAX_BODY
        {
            return Err(ReadError::Unavailable);
        }
        if let Some((key, r)) = output.reference {
            let mut inner = access
                .cache()
                .0
                .lock()
                .map_err(|_| ReadError::Unavailable)?;
            inner.references.retain(|_, r| r.created.elapsed() < TTL);
            if inner.references.len() >= 256 {
                return Err(ReadError::Unavailable);
            }
            if let Some(mut lease) = output.lease {
                if lease.created.elapsed() >= TTL {
                    return Err(ReadError::Changed);
                }
                lease.committed = true;
            }
            if inner
                .uid_validities
                .get(&(r.permit.connection.clone(), r.search.mailbox.clone()))
                .is_some_and(|&current| current != r.uid_validity)
            {
                return Err(ReadError::Changed);
            }
            inner.references.insert(key, r);
        }
        Ok(publish(output.value))
    })
}
