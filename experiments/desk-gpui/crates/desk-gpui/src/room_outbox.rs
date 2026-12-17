use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use desk_protocol::{DeskClient, DeskError, RoomDetail, SendRoomMessageRequest};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::digest::{SHA256, digest};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Pending {
    id: String,
    request: SendRoomMessageRequest,
}

pub enum Action {
    Send(
        SendRoomMessageRequest,
        Vec<crate::composer::ComposerAttachment>,
    ),
    Retry(String),
    Discard(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub id: String,
    pub label: String,
}

#[derive(Clone)]
pub struct Session {
    pub generation: u64,
    pub online: bool,
    pub revision: std::time::Instant,
    pub saved: bool,
    scope: String,
    binding: hmac::Tag,
}

impl Session {
    pub(crate) fn new(client: &DeskClient, scope: String, generation: u64) -> Self {
        let config = client.config();
        let credential = config.cookie_header().unwrap_or_else(|| config.token());
        let binding = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, credential.as_bytes()),
            b"room-outbox-session-v1",
        );
        let scope = if credential.is_empty() {
            String::new()
        } else {
            scope
        };
        Self {
            generation,
            scope,
            binding,
            online: true,
            revision: std::time::Instant::now(),
            saved: false,
        }
    }

    pub(crate) fn matches_scope(&self, scope: Option<&str>) -> bool {
        !self.scope.is_empty() && scope == Some(self.scope.as_str())
    }

    pub(crate) async fn check_execution(
        &self,
        client: &DeskClient,
        room_id: &str,
        client_id: &str,
        token: Option<&str>,
    ) -> Option<desk_protocol::rooms::RoomExecutionStatus> {
        if !self.matches(&Self::new(client, self.scope.clone(), self.generation)) || !self.online {
            return None;
        }
        client
            .room_execution_status(room_id, &self.scope, client_id, token)
            .await
            .ok()
    }

    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.scope == other.scope && self.binding.as_ref() == other.binding.as_ref()
    }

    fn store(&self) -> Result<Store> {
        let home = crate::cloud_targets::resolve_registry_path(None)
            .context("홈 폴더를 찾지 못했어요.")?;
        Store::open(
            &home.with_file_name("pending-rooms"),
            &self.scope,
            self.binding.as_ref(),
        )
    }
}

struct Store {
    file: PathBuf,
    key: LessSafeKey,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("전송 식별자를 생성하지 못했어요."))?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("write to string");
    }
    out
}

fn private_file(path: &Path, new: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create(true)
        .create_new(new)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

impl Store {
    fn open(dir: &Path, scope: &str, binding: &[u8]) -> Result<Self> {
        ensure!(!binding.is_empty(), "인증 세션이 없습니다.");
        ensure!(
            scope.len() == 64 && scope.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "전송 정보를 확인하지 못했어요. 서버 버전과 인증 상태를 확인하고 방을 다시 열어 주세요."
        );
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(dir)?;
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "그룹 전송 저장소를 확인하세요."
        );
        let bits = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, binding),
            format!("room-request-v1:{scope}").as_bytes(),
        );
        let slot = digest(&SHA256, bits.as_ref());
        let key = UnboundKey::new(&AES_256_GCM, bits.as_ref())
            .map_err(|_| anyhow::anyhow!("전송 정보를 보호하지 못했어요."))?;
        Ok(Self {
            file: dir.join(hex(slot.as_ref())),
            key: LessSafeKey::new(key),
        })
    }

    fn lock(&self) -> Result<File> {
        let guard = private_file(&self.file.with_extension("lock"), false)?;
        guard
            .try_lock()
            .context("이 대화방의 전송이 이미 진행 중이에요.")?;
        Ok(guard)
    }

    fn read(&self) -> Result<Option<Pending>> {
        let mut bytes = match fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let (iv, body) = bytes
            .split_at_mut_checked(12)
            .context("전송 기록이 손상됐어요.")?;
        let nonce = Nonce::try_assume_unique_for_key(iv)
            .map_err(|_| anyhow::anyhow!("전송 기록의 형식이 잘못됐어요."))?;
        let plain = self
            .key
            .open_in_place(nonce, Aad::empty(), body)
            .map_err(|_| anyhow::anyhow!("전송 기록을 확인하지 못했어요."))?;
        Ok(Some(serde_json::from_slice(plain)?))
    }

    fn save(&self, pending: &Pending) -> Result<()> {
        let iv = random::<12>()?;
        let mut body = serde_json::to_vec(pending)?;
        self.key
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(iv), Aad::empty(), &mut body)
            .map_err(|_| anyhow::anyhow!("전송 기록을 보호하지 못했어요."))?;
        let tmp = self.file.with_extension(format!("{}.tmp", pending.id));
        let mut file = private_file(&tmp, true)?;
        let mut write = || -> Result<()> {
            file.write_all(&iv)?;
            file.write_all(&body)?;
            file.sync_all()?;
            fs::rename(&tmp, &self.file)?;
            Ok(())
        };
        let result = write();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }

    fn corrupted_id(&self) -> Result<String> {
        let bytes = fs::read(&self.file)?;
        Ok(format!("damaged:{}", hex(digest(&SHA256, &bytes).as_ref())))
    }

    fn prepare(&self, action: Action) -> Result<Option<Pending>> {
        if let Action::Discard(id) = &action
            && id.starts_with("damaged:")
        {
            ensure!(
                self.read().is_err() && *id == self.corrupted_id()?,
                "전송 기록이 바뀌었어요."
            );
            fs::remove_file(&self.file)?;
            return Ok(None);
        }
        match (self.read()?, action) {
            (None, Action::Send(mut request, files)) => {
                if !files.is_empty() {
                    request.attachments = crate::composer::build_protocol_attachments(&files)
                        .map_err(anyhow::Error::msg)?;
                }
                let pending = Pending {
                    id: hex(&random::<16>()?),
                    request,
                };
                self.save(&pending)?;
                Ok(Some(pending))
            }
            (Some(pending), Action::Retry(id)) if id == pending.id => Ok(Some(pending)),
            (Some(pending), Action::Discard(id)) if id == pending.id => {
                fs::remove_file(&self.file)?;
                Ok(None)
            }
            (Some(_), _) => bail!("앞선 전송 결과를 먼저 확인하세요."),
            _ => bail!("이미 처리된 전송이에요."),
        }
    }
}

pub(crate) async fn preview(session: Session) -> Result<Option<Preview>> {
    tokio::task::spawn_blocking(move || -> Result<Option<Preview>> {
        let store = session.store()?;
        let pending = match store.read() {
            Ok(Some(pending)) => pending,
            Ok(None) => return Ok(None),
            Err(_) => {
                let _guard = store.lock()?;
                match store.read() {
                    Ok(Some(pending)) => pending,
                    Ok(None) => return Ok(None),
                    Err(_) => return Ok(Some(Preview {
                        id: store.corrupted_id()?,
                        label:
                            "저장한 요청이 손상됐어요. 실행 여부를 확인한 뒤 기록을 지워 주세요."
                                .into(),
                    })),
                }
            }
        };
        let req = pending.request;
        let text = req.content.chars().take(48).collect::<String>();
        let mode = match req.send_mode {
            Some(desk_protocol::RoomSendMode::Queue) => "대기",
            Some(desk_protocol::RoomSendMode::StopAndSend) => "답변 중단 후 전송",
            _ if req.resume == Some(true) => "재개",
            _ => "전송",
        };
        let label = format!("{mode} · {text} · 첨부 {}개", req.attachments.len());
        Ok(Some(Preview {
            id: pending.id,
            label,
        }))
    })
    .await?
}

pub(crate) async fn deliver(
    client: Option<&DeskClient>,
    room: &str,
    session: &mut Session,
    action: Action,
    epoch: &std::sync::atomic::AtomicU64,
) -> Result<Option<RoomDetail>> {
    let identity = session.clone();
    let first = matches!(action, Action::Send(..));
    let (store, _guard, pending) = tokio::task::spawn_blocking(move || -> Result<_> {
        let store = identity.store()?;
        let guard = store.lock()?;
        let pending = store.prepare(action)?;
        Ok((store, guard, pending))
    })
    .await??;
    let Some(pending) = pending else {
        return Ok(None);
    };
    session.saved = first;
    let client = client
        .filter(|_| {
            session.online && session.generation == epoch.load(std::sync::atomic::Ordering::Acquire)
        })
        .context("기기에 보관했어요. 다시 연결되면 같은 요청을 보내세요.")?;
    let sent = client
        .send_room_message(room, &pending.request, &pending.id, &session.scope)
        .await;
    if sent.is_ok()
        || (first
            && matches!(
                &sent,
                Err(DeskError::HttpStatus {
                    status: 400..=407 | 409..=424 | 426..=428 | 430..=499,
                    ..
                })
            ))
    {
        tokio::task::spawn_blocking(move || fs::remove_file(store.file)).await??;
        session.saved = first && sent.is_ok();
    }
    Ok(Some(sent?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{RoomReplyTarget, RoomSendMode};

    #[test]
    fn room_restart_preserves_exact_request_and_excludes_stale_clicks() -> Result<()> {
        let dir = std::env::temp_dir().join(hex(&random::<16>()?));
        let scope = "b".repeat(64);
        let open = || Store::open(&dir, &scope, b"owner");
        let store = open()?;
        let guard = store.lock()?;
        assert!(open()?.lock().is_err());
        for mode in [
            RoomSendMode::Steer,
            RoomSendMode::Queue,
            RoomSendMode::StopAndSend,
        ] {
            let request = SendRoomMessageRequest {
                content: "private-pending-text".into(),
                send_mode: Some(mode),
                turn_seq: Some(19),
                reply_target: Some(RoomReplyTarget::Bot {
                    bot_id: "member".into(),
                }),
                attachments: serde_json::from_str(
                    r#"[{"type":"file","name":"send.txt","path":"send.txt","source":{"type":"base64","data":"cm9vbQ=="}}]"#,
                )?,
                ..Default::default()
            };
            let new = || Action::Send(request.clone(), Vec::new());
            let saved = store.prepare(new())?.unwrap();
            let bytes = fs::read(&store.file)?;
            assert!(
                !bytes
                    .windows(request.content.len())
                    .any(|bytes| bytes == request.content.as_bytes())
            );
            assert!(open()?.prepare(new()).is_err());
            assert!(
                Store::open(&dir, &"c".repeat(64), b"owner")?
                    .read()?
                    .is_none()
            );
            let rotated = Store::open(&dir, &scope, b"other")?;
            assert!(rotated.read()?.is_none());
            let distinct = rotated.prepare(new())?.unwrap();
            assert_ne!(distinct.id, saved.id);
            rotated.prepare(Action::Discard(distinct.id))?;
            let retry = open()?.prepare(Action::Retry(saved.id.clone()))?.unwrap();
            assert_eq!(retry.id, saved.id);
            assert_eq!(retry.request, request);
            store.prepare(Action::Discard(saved.id.clone()))?;
            let next = store.prepare(new())?.unwrap();
            assert_ne!(saved.id, next.id);
            assert!(store.prepare(Action::Discard(saved.id)).is_err());
            assert_eq!(store.read()?.unwrap().id, next.id);
            store.prepare(Action::Discard(next.id))?;
        }
        fs::write(&store.file, b"bad")?;
        let old = store.corrupted_id()?;
        fs::write(&store.file, b"bad2")?;
        assert!(store.prepare(Action::Discard(old)).is_err());
        store.prepare(Action::Discard(store.corrupted_id()?))?;
        assert!(store.read()?.is_none());
        drop(guard);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
