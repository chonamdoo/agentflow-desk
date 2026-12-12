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
            "그룹 전송 정보가 올바르지 않아요."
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
        let slot = digest(&SHA256, scope.as_bytes());
        let bits = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, binding),
            format!("room-request-v1:{scope}").as_bytes(),
        );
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

    fn prepare(&self, action: Action) -> Result<Option<Pending>> {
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

fn current(client: &DeskClient, scope: &str) -> Result<Store> {
    let home =
        crate::cloud_targets::resolve_registry_path(None).context("홈 폴더를 찾지 못했어요.")?;
    let config = client.config();
    let binding = config.cookie_header().unwrap_or_else(|| config.token());
    Store::open(
        &home.with_file_name("pending-rooms"),
        scope,
        binding.as_bytes(),
    )
}

pub(crate) async fn preview(client: DeskClient, scope: String) -> Result<Option<Preview>> {
    tokio::task::spawn_blocking(move || -> Result<Option<Preview>> {
        let Some(pending) = current(&client, &scope)?.read()? else {
            return Ok(None);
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
    client: &DeskClient,
    room: &str,
    scope: &str,
    action: Action,
) -> Result<Option<RoomDetail>> {
    let identity = scope.to_owned();
    let session = client.clone();
    let (store, _guard, pending) = tokio::task::spawn_blocking(move || -> Result<_> {
        let store = current(&session, &identity)?;
        let guard = store.lock()?;
        let pending = store.prepare(action)?;
        Ok((store, guard, pending))
    })
    .await??;
    let Some(pending) = pending else {
        return Ok(None);
    };
    let sent = client
        .send_room_message(room, &pending.request, &pending.id, scope)
        .await;
    if sent.is_ok()
        || matches!(
            &sent,
            Err(DeskError::HttpStatus {
                status: 400..=407 | 409..=499,
                ..
            })
        )
    {
        tokio::task::spawn_blocking(move || fs::remove_file(store.file)).await??;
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
            assert!(Store::open(&dir, &scope, b"other")?.read().is_err());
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
        drop(guard);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
