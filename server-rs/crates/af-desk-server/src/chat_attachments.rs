use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use af_desk_db::DeskDb;
use af_desk_db::write::new_uuid;
use af_desk_db::write_sessions::RegisterArtifactParams;
use http::StatusCode;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const MAX_CHAT_ATTACHMENTS: usize = 4;
pub const MAX_SINGLE_ATTACHMENT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_TOTAL_ATTACHMENT_BYTES: usize = 12 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedChatAttachment {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub size_bytes: usize,
    pub path: PathBuf,
    pub is_image: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl AttachmentError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
}

pub fn prompt_contains_http_url(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("https://") || lower.contains("http://")
}

pub fn format_attachments_prompt_block(attachments: &[SavedChatAttachment]) -> Option<String> {
    if attachments.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(attachments.len() + 1);
    lines.push("[Attached files]".to_string());
    for att in attachments {
        lines.push(format!(
            "- {} ({}, {} bytes): {}",
            att.name,
            att.mime_type,
            att.size_bytes,
            att.path.display()
        ));
    }
    Some(lines.join("\n"))
}

pub fn append_attachments_prompt_block(
    prompt: &str,
    handoff_context: Option<&str>,
    attachments: &[SavedChatAttachment],
) -> String {
    if attachments.is_empty() {
        return prompt.to_string();
    }
    let missing: Vec<SavedChatAttachment> = attachments
        .iter()
        .filter(|att| {
            let needle = att.path.display().to_string();
            !prompt.contains(&needle) && !handoff_context.is_some_and(|ctx| ctx.contains(&needle))
        })
        .cloned()
        .collect();
    if missing.is_empty() {
        return prompt.to_string();
    }
    match format_attachments_prompt_block(&missing) {
        Some(block) if prompt.trim().is_empty() => block,
        Some(block) => format!("{prompt}\n\n{block}"),
        None => prompt.to_string(),
    }
}

pub fn collect_attachment_parent_dirs(attachments: &[SavedChatAttachment]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for att in attachments {
        if let Some(parent) = att.path.parent()
            && !parent.as_os_str().is_empty()
            && !dirs.iter().any(|existing| existing == parent)
        {
            dirs.push(parent.to_path_buf());
        }
    }
    dirs
}

fn attachments_dir_if_exists_segments(data_dir: &Path, segments: &[&str]) -> Option<PathBuf> {
    let canon_data = fs::canonicalize(data_dir).ok()?;
    let mut candidate = canon_data.join("chat-attachments");
    for seg in segments {
        candidate.push(sanitize_path_segment(seg, "default"));
    }
    let meta = fs::symlink_metadata(&candidate).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return None;
    }
    let canon_target = fs::canonicalize(&candidate).ok()?;
    canon_target
        .starts_with(canon_data.join("chat-attachments"))
        .then_some(canon_target)
}

pub fn session_attachments_dir_if_exists(data_dir: &Path, session_id: &str) -> Option<PathBuf> {
    attachments_dir_if_exists_segments(data_dir, &["sessions", session_id])
}

pub fn is_vision_safe_image_mime(mime: &str) -> bool {
    let normalized = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp"
    )
}

pub fn bot_conversation_attachments_dir_if_exists(
    data_dir: &Path,
    bot_id: &str,
    conversation_id: &str,
) -> Option<PathBuf> {
    attachments_dir_if_exists_segments(data_dir, &["bots", bot_id, conversation_id])
}

pub fn room_attachments_dir_if_exists(data_dir: &Path, room_id: &str) -> Option<PathBuf> {
    attachments_dir_if_exists_segments(data_dir, &["rooms", room_id])
}

pub fn format_attachments_summary(attachments: &[SavedChatAttachment]) -> Option<String> {
    if attachments.is_empty() {
        return None;
    }
    let names: Vec<&str> = attachments.iter().map(|a| a.name.as_str()).collect();
    Some(format!("[첨부: {}]", names.join(", ")))
}

enum PreparedAttachment {
    Passthrough(Value),
    Upload {
        display_name: String,
        disk_safe_name: String,
        verified_mime: &'static str,
        is_image: bool,
        bytes: Vec<u8>,
    },
}

fn extract_raw_base64(item: &Value) -> Option<&str> {
    item.get("dataBase64")
        .or_else(|| item.get("dataUrl"))
        .or_else(|| item.get("base64"))
        .or_else(|| {
            item.get("source")
                .filter(|src| src.get("type").and_then(Value::as_str) == Some("base64"))
                .and_then(|src| src.get("data"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
}

fn infer_mime_from_name(raw_name: &str) -> Option<&'static str> {
    let base_name = raw_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw_name)
        .trim();
    if base_name.eq_ignore_ascii_case("dockerfile") || base_name.eq_ignore_ascii_case("makefile") {
        return Some("text/plain");
    }
    let ext = base_name
        .rsplit_once('.')
        .map(|(_, e)| e)?
        .trim()
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "heic" => Some("image/heic"),
        "heif" => Some("image/heif"),
        "tif" | "tiff" => Some("image/tiff"),
        "bmp" => Some("image/bmp"),
        "mp4" => Some("video/mp4"),
        "mov" => Some("video/quicktime"),
        "webm" => Some("video/webm"),
        "mp3" => Some("audio/mpeg"),
        "wav" => Some("audio/wav"),
        "m4a" => Some("audio/mp4"),
        "ogg" => Some("audio/ogg"),
        "flac" => Some("audio/flac"),
        "aac" => Some("audio/aac"),
        "pdf" => Some("application/pdf"),
        "zip" => Some("application/zip"),
        "docx" => Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        "xlsx" => Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        "pptx" => Some("application/vnd.openxmlformats-officedocument.presentationml.presentation"),
        "rtf" => Some("application/rtf"),
        "txt" | "log" | "ini" | "diff" | "patch" | "proto" | "graphql" | "gradle"
        | "dockerfile" => Some("text/plain"),
        "md" | "markdown" => Some("text/markdown"),
        "csv" => Some("text/csv"),
        "tsv" => Some("text/tab-separated-values"),
        "json" | "jsonl" => Some("application/json"),
        "rs" => Some("text/x-rust"),
        "ts" | "tsx" => Some("application/typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("application/javascript"),
        "py" => Some("text/x-python"),
        "go" => Some("text/x-go"),
        "java" => Some("text/x-java"),
        "kt" | "kts" => Some("text/x-kotlin"),
        "swift" => Some("text/x-swift"),
        "c" | "h" => Some("text/x-c"),
        "cpp" | "cc" | "cxx" | "hpp" => Some("text/x-c++"),
        "cs" => Some("text/x-csharp"),
        "rb" => Some("text/x-ruby"),
        "php" => Some("text/x-php"),
        "sh" | "bash" | "zsh" => Some("text/x-shellscript"),
        "sql" => Some("text/x-sql"),
        "toml" => Some("application/toml"),
        "yaml" | "yml" => Some("application/yaml"),
        "xml" => Some("application/xml"),
        "html" | "htm" => Some("text/html"),
        "css" => Some("text/css"),
        _ => None,
    }
}

fn infer_text_ext_from_name(raw_name: &str) -> Option<&'static str> {
    let base_name = raw_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw_name)
        .trim();
    if base_name.eq_ignore_ascii_case("dockerfile") {
        return Some("dockerfile");
    }
    if base_name.eq_ignore_ascii_case("makefile") {
        return Some("txt");
    }
    let ext = base_name
        .rsplit_once('.')
        .map(|(_, e)| e)?
        .trim()
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some("rs"),
        "ts" => Some("ts"),
        "tsx" => Some("tsx"),
        "js" => Some("js"),
        "jsx" => Some("jsx"),
        "mjs" => Some("mjs"),
        "cjs" => Some("cjs"),
        "py" => Some("py"),
        "go" => Some("go"),
        "java" => Some("java"),
        "kt" => Some("kt"),
        "kts" => Some("kts"),
        "swift" => Some("swift"),
        "c" => Some("c"),
        "cc" => Some("cc"),
        "cpp" | "cxx" => Some("cpp"),
        "h" => Some("h"),
        "hpp" => Some("hpp"),
        "cs" => Some("cs"),
        "rb" => Some("rb"),
        "php" => Some("php"),
        "sh" => Some("sh"),
        "bash" => Some("bash"),
        "zsh" => Some("zsh"),
        "sql" => Some("sql"),
        "toml" => Some("toml"),
        "yaml" => Some("yaml"),
        "yml" => Some("yml"),
        "xml" => Some("xml"),
        "html" | "htm" => Some("html"),
        "css" => Some("css"),
        "svg" => Some("svg"),
        "json" => Some("json"),
        "jsonl" => Some("jsonl"),
        "md" | "markdown" => Some("md"),
        "csv" => Some("csv"),
        "tsv" => Some("tsv"),
        "ini" => Some("ini"),
        "diff" => Some("diff"),
        "patch" => Some("patch"),
        "proto" => Some("proto"),
        "graphql" => Some("graphql"),
        "gradle" => Some("gradle"),
        "dockerfile" => Some("dockerfile"),
        "log" => Some("log"),
        "txt" => Some("txt"),
        _ => None,
    }
}

fn prepare_chat_attachments(
    body: &Value,
    convert_images: bool,
) -> Result<Option<Vec<PreparedAttachment>>, AttachmentError> {
    let raw_list = body
        .get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array);
    let Some(items) = raw_list else {
        return Ok(None);
    };
    if items.is_empty() {
        return Ok(None);
    }
    if items.len() > MAX_CHAT_ATTACHMENTS {
        return Err(AttachmentError::new(
            StatusCode::BAD_REQUEST,
            "too_many_attachments",
            format!("At most {MAX_CHAT_ATTACHMENTS} attachments are allowed per message"),
        ));
    }

    let mut prepared: Vec<PreparedAttachment> = Vec::with_capacity(items.len());
    let mut total_bytes = 0usize;
    let mut has_upload = false;

    for (index, item) in items.iter().enumerate() {
        let Some(raw_b64) = extract_raw_base64(item) else {
            prepared.push(PreparedAttachment::Passthrough(item.clone()));
            continue;
        };
        has_upload = true;
        if raw_b64.is_empty() {
            return Err(AttachmentError::new(
                StatusCode::BAD_REQUEST,
                "invalid_attachment_encoding",
                "Attachment base64 payload must not be empty",
            ));
        }
        let (inferred_mime, encoded_body) = split_data_url_prefix(raw_b64);
        let raw_name = item
            .get("name")
            .or_else(|| item.get("filename"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let declared_mime = item
            .get("mimeType")
            .or_else(|| item.get("mediaType"))
            .or_else(|| item.get("contentType"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(inferred_mime)
            .or_else(|| infer_mime_from_name(raw_name))
            .unwrap_or("");

        let approx_max_b64 = (MAX_SINGLE_ATTACHMENT_BYTES / 3 + 2) * 4 + 1024;
        if encoded_body.len() > approx_max_b64 {
            return Err(AttachmentError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "attachment_too_large",
                format!(
                    "Single attachment exceeds maximum size of {} bytes",
                    MAX_SINGLE_ATTACHMENT_BYTES
                ),
            ));
        }
        let mut bytes = decode_base64_relaxed(encoded_body).ok_or_else(|| {
            AttachmentError::new(
                StatusCode::BAD_REQUEST,
                "invalid_attachment_encoding",
                "Attachment payload is not valid base64",
            )
        })?;
        if bytes.is_empty() {
            return Err(AttachmentError::new(
                StatusCode::BAD_REQUEST,
                "invalid_attachment_encoding",
                "Attachment payload decoded to zero bytes",
            ));
        }
        if bytes.len() > MAX_SINGLE_ATTACHMENT_BYTES {
            return Err(AttachmentError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "attachment_too_large",
                format!(
                    "Single attachment exceeds maximum size of {} bytes",
                    MAX_SINGLE_ATTACHMENT_BYTES
                ),
            ));
        }
        let (verified_mime, ext, is_image) =
            verify_mime_and_magic(declared_mime, raw_name, &mut bytes)?;
        if bytes.len() > MAX_SINGLE_ATTACHMENT_BYTES {
            return Err(AttachmentError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "attachment_too_large",
                format!(
                    "Single attachment exceeds maximum size of {} bytes",
                    MAX_SINGLE_ATTACHMENT_BYTES
                ),
            ));
        }
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > MAX_TOTAL_ATTACHMENT_BYTES {
            return Err(AttachmentError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "attachment_too_large",
                format!(
                    "Total attachments exceed maximum size of {} bytes",
                    MAX_TOTAL_ATTACHMENT_BYTES
                ),
            ));
        }
        let disk_safe_name = sanitize_attachment_name(raw_name, index + 1, ext);
        let display_name = sanitize_display_attachment_name(raw_name, &disk_safe_name);
        prepared.push(PreparedAttachment::Upload {
            display_name,
            disk_safe_name,
            verified_mime,
            is_image,
            bytes,
        });
    }

    if !has_upload {
        return Ok(None);
    }

    if convert_images {
        let mut effective_total_bytes = total_bytes;
        for (index, item) in prepared.iter_mut().enumerate() {
            if let PreparedAttachment::Upload {
                display_name,
                disk_safe_name,
                verified_mime,
                is_image,
                bytes,
            } = item
            {
                let src_ext = match *verified_mime {
                    "image/heic" => "heic",
                    "image/heif" => "heif",
                    "image/tiff" => "tiff",
                    _ => continue,
                };
                if let Some(jpeg_bytes) = try_convert_to_jpeg_via_sips(bytes, src_ext)
                    && jpeg_bytes.len() <= MAX_SINGLE_ATTACHMENT_BYTES
                {
                    let next_total = effective_total_bytes
                        .saturating_sub(bytes.len())
                        .saturating_add(jpeg_bytes.len());
                    if next_total <= MAX_TOTAL_ATTACHMENT_BYTES {
                        effective_total_bytes = next_total;
                        *bytes = jpeg_bytes;
                        *verified_mime = "image/jpeg";
                        *is_image = true;
                        let converted_name =
                            sanitize_attachment_name(display_name, index + 1, "jpg");
                        *disk_safe_name = converted_name;
                    }
                }
            }
        }
    }

    Ok(Some(prepared))
}

pub fn validate_chat_attachments(body: &Value) -> Result<(), AttachmentError> {
    let _ = prepare_chat_attachments(body, false)?;
    Ok(())
}

fn sanitized_attachment_json(att: &SavedChatAttachment) -> Value {
    let kind = if att.is_image { "image" } else { "file" };
    json!({
        "id": att.id,
        "type": kind,
        "kind": kind,
        "name": att.name,
        "mimeType": att.mime_type,
        "mediaType": att.mime_type,
        "sizeBytes": att.size_bytes,
        "path": att.path.to_string_lossy(),
        "source": {
            "type": "artifact",
            "artifactId": att.id,
        }
    })
}

pub fn ingest_chat_attachments(
    data_dir: &Path,
    scope_kind: &str,
    scope_id: &str,
    body: &Value,
) -> Result<(Value, Vec<SavedChatAttachment>), AttachmentError> {
    let safe_scope_kind = sanitize_path_segment(scope_kind, "chat");
    let safe_scope_id = sanitize_path_segment(scope_id, "default");
    ingest_chat_attachments_segments(data_dir, &[&safe_scope_kind, &safe_scope_id], body)
}

pub(crate) fn stage_bot_uploads(
    data_dir: &Path,
    bot_id: &str,
    conversation_id: &str,
    body: &Value,
) -> Result<(Value, PendingUploads), AttachmentError> {
    let safe_bot_id = sanitize_path_segment(bot_id, "default");
    let safe_conv_id = sanitize_path_segment(conversation_id, "default");
    let (body, mut uploads) =
        stage_chat_attachments(data_dir, &["bots", &safe_bot_id, &safe_conv_id], body)?;
    if cfg!(unix) && uploads.has_uploads() {
        uploads.bot_scope = Some(format!("{safe_bot_id}.{safe_conv_id}"));
    }
    Ok((body, uploads))
}

const BOT_PENDING: &str = ".bot-upload-pending";

#[cfg(unix)]
fn same_upload(stage: &Path, path: &Path) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let staged = fs::symlink_metadata(stage)?;
    let existing = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    Ok(staged.is_file() && staged.dev() == existing.dev() && staged.ino() == existing.ino())
}

#[cfg(unix)]
fn retire_bot_upload(stage: &Path, dest: &Path, id: &str) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let scope = stage.with_file_name(format!(".retire-{id}"));
    let held = scope.join("file");
    match fs::DirBuilder::new().mode(0o700).create(&scope) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(&scope)?.is_dir() {
                return Err(err);
            }
        }
        Err(err) => return Err(err),
    }
    match fs::symlink_metadata(&held) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if !same_upload(stage, dest)? {
                return fs::remove_dir(scope);
            }
            match fs::rename(dest, &held) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    return fs::remove_dir(scope);
                }
                Err(err) => return Err(err),
            }
        }
        Err(err) => return Err(err),
    }
    if !same_upload(stage, &held)? && !same_upload(&held, dest)? {
        fs::hard_link(&held, dest)?;
    }
    fs::remove_file(held)?;
    fs::remove_dir(scope)
}

#[cfg(unix)]
pub(crate) fn recover_bot_uploads(db: &DeskDb, root: &Path) -> Result<(), af_desk_db::DbError> {
    let root = fs::canonicalize(root)?;
    let journal = root.join(BOT_PENDING);
    if !journal.try_exists()? {
        return Ok(());
    }
    let check = |path: &Path| {
        check_attachment_directory(&root, path, false).map_err(|e| std::io::Error::other(e.message))
    };
    check(&journal)?;
    db.with_write_tx(|tx| {
        let recover = |entry: fs::DirEntry| -> Result<(), af_desk_db::DbError> {
            if !entry.file_type()?.is_file() {
                return Ok(());
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return Ok(());
            };
            let mut parts = name.splitn(3, '.');
            let (Some(bot), Some(conv), Some(file)) = (parts.next(), parts.next(), parts.next())
            else {
                return Ok(());
            };
            if bot.is_empty()
                || conv.is_empty()
                || sanitize_path_segment(bot, "") != bot
                || sanitize_path_segment(conv, "") != conv
                || !file
                    .get(..36)
                    .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
                || file.as_bytes().get(36) != Some(&b'-')
            {
                return Ok(());
            }
            let dir = root.join("chat-attachments/bots").join(bot).join(conv);
            check(&dir)?;
            let dest = dir.join(file);
            let rel = format!("chat-attachments/bots/{bot}/{conv}/{file}");
            let committed: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM artifacts WHERE id = ?1 AND path = ?2)",
                [&file[..36], &rel],
                |row| row.get(0),
            )?;
            if !committed {
                retire_bot_upload(&entry.path(), &dest, &file[..36])?;
            }
            fs::remove_file(entry.path())?;
            Ok(())
        };
        for entry in fs::read_dir(&journal)? {
            match entry.map_err(af_desk_db::DbError::from).and_then(&recover) {
                Ok(()) => {}
                Err(af_desk_db::DbError::Io(err)) => {
                    eprintln!(
                        "Bot attachment cleanup deferred until next boot: {}",
                        err.kind()
                    );
                }
                Err(err) => return Err(err),
            }
        }
        Ok(())
    })
}

#[derive(Default)]
pub struct PendingUploads {
    files: Vec<SavedChatAttachment>,
    contents: Vec<Vec<u8>>,
    data_dir: PathBuf,
    directory: PathBuf,
    bot_scope: Option<String>,
    staged: Vec<PathBuf>,
    published: usize,
}

impl PendingUploads {
    pub(crate) fn files(&self) -> &[SavedChatAttachment] {
        &self.files
    }

    pub(crate) fn publish_room(
        &mut self,
        tx: &af_desk_db::rusqlite::Connection,
        room_id: &str,
    ) -> Result<Vec<String>, af_desk_db::DbError> {
        self.publish_chat(tx, room_id)?;
        Ok(self.files.iter().map(|att| att.id.clone()).collect())
    }

    pub(crate) fn publish_chat(
        &mut self,
        tx: &af_desk_db::rusqlite::Connection,
        owner_id: &str,
    ) -> Result<(), af_desk_db::DbError> {
        for (att, bytes) in self.files.iter().zip(&self.contents) {
            let rel_path = relative_attachment_path(&self.data_dir, &att.path)
                .ok_or_else(|| std::io::Error::other("invalid chat attachment path"))?;
            let sha256 = format!("{:x}", Sha256::digest(bytes));
            DeskDb::register_chat_attachment_tx(
                tx,
                owner_id,
                &RegisterArtifactParams {
                    id: &att.id,
                    kind: if att.is_image { "image" } else { "file" },
                    name: &att.name,
                    media_type: &att.mime_type,
                    rel_path: &rel_path,
                    size_bytes: att.size_bytes as i64,
                    sha256: Some(&sha256),
                    project_id: None,
                    session_id: None,
                },
            )?;
        }
        self.publish()?;
        Ok(())
    }

    pub(crate) fn has_uploads(&self) -> bool {
        !self.files.is_empty()
    }

    pub(crate) fn publish(&mut self) -> std::io::Result<()> {
        let result = self.publish_files();
        if result.is_err() {
            drop(std::mem::take(self));
        }
        result
    }

    fn publish_files(&mut self) -> std::io::Result<()> {
        if !self.has_uploads() {
            return Ok(());
        }
        check_attachment_directory(&self.data_dir, &self.directory, true)
            .map_err(|err| std::io::Error::other(err.message))?;
        let journal = if self.bot_scope.is_some() {
            let dir = self.data_dir.join(BOT_PENDING);
            check_attachment_directory(&self.data_dir, &dir, true)
                .map_err(|err| std::io::Error::other(err.message))?;
            Some(dir)
        } else {
            None
        };
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        for (dest, bytes) in self.files.iter().zip(&self.contents) {
            let mut file = if let (Some(dir), Some(scope)) = (&journal, &self.bot_scope) {
                let name = dest.path.file_name().unwrap().to_string_lossy();
                let stage = dir.join(format!("{scope}.{name}"));
                let file = options.open(&stage)?;
                self.staged.push(stage);
                file
            } else {
                let file = options.open(&dest.path)?;
                self.published += 1;
                file
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        for (stage, dest) in self.staged.iter().zip(&self.files) {
            fs::hard_link(stage, &dest.path)?;
            self.published += 1;
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Vec<SavedChatAttachment> {
        if self.published != self.files.len() {
            return Vec::new();
        }
        self.published = 0;
        std::mem::take(&mut self.files)
    }
}

impl Drop for PendingUploads {
    fn drop(&mut self) {
        #[cfg(unix)]
        if !self.staged.is_empty() {
            for (index, stage) in self.staged.iter().enumerate() {
                if index < self.published {
                    let saved = &self.files[index];
                    if retire_bot_upload(stage, &saved.path, &saved.id).is_err() {
                        continue;
                    }
                }
                let _ = fs::remove_file(stage);
            }
            return;
        }
        for saved in self.files.iter().take(self.published) {
            let _ = fs::remove_file(&saved.path);
        }
    }
}

pub(crate) fn prepare_room_uploads(
    data_dir: &Path,
    room_id: &str,
    body: &Value,
) -> Result<(Value, PendingUploads), AttachmentError> {
    stage_chat_attachments(
        data_dir,
        &["rooms", &sanitize_path_segment(room_id, "default")],
        body,
    )
}

pub(crate) fn stage_session_uploads(
    data_dir: &Path,
    session_id: &str,
    body: &Value,
) -> Result<(Value, PendingUploads), AttachmentError> {
    stage_chat_attachments(
        data_dir,
        &["sessions", &sanitize_path_segment(session_id, "default")],
        body,
    )
}

fn storage_error(err: std::io::Error) -> AttachmentError {
    AttachmentError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "attachment_storage_failed",
        format!("Failed to persist attachment: {err}"),
    )
}

fn ingest_chat_attachments_segments(
    data_dir: &Path,
    scope_segments: &[&str],
    body: &Value,
) -> Result<(Value, Vec<SavedChatAttachment>), AttachmentError> {
    let (sanitized, mut pending) = stage_chat_attachments(data_dir, scope_segments, body)?;
    pending.publish().map_err(storage_error)?;
    Ok((sanitized, pending.finish()))
}

fn stage_chat_attachments(
    data_dir: &Path,
    scope_segments: &[&str],
    body: &Value,
) -> Result<(Value, PendingUploads), AttachmentError> {
    let Some(prepared) = prepare_chat_attachments(body, true)? else {
        return Ok((body.clone(), PendingUploads::default()));
    };

    fs::create_dir_all(data_dir).map_err(storage_error)?;
    let data_dir = fs::canonicalize(data_dir).map_err(storage_error)?;
    let mut directory = data_dir.join("chat-attachments");
    directory.extend(scope_segments);
    check_attachment_directory(&data_dir, &directory, false)?;
    let mut pending = PendingUploads {
        data_dir,
        directory,
        bot_scope: None,
        files: Vec::new(),
        contents: Vec::new(),
        staged: Vec::new(),
        published: 0,
    };
    let mut metadata_values = Vec::with_capacity(prepared.len());
    for entry in prepared {
        match entry {
            PreparedAttachment::Passthrough(val) => {
                metadata_values.push(val);
            }
            PreparedAttachment::Upload {
                display_name,
                disk_safe_name,
                verified_mime,
                is_image,
                bytes,
            } => {
                let id = new_uuid();
                let disk_name = format!("{id}-{disk_safe_name}");
                let dest_path = pending.directory.join(&disk_name);
                let saved_att = SavedChatAttachment {
                    id,
                    name: display_name,
                    mime_type: verified_mime.to_string(),
                    size_bytes: bytes.len(),
                    path: dest_path,
                    is_image,
                };
                metadata_values.push(sanitized_attachment_json(&saved_att));
                pending.files.push(saved_att);
                pending.contents.push(bytes);
            }
        }
    }

    let mut sanitized_body = body.clone();
    if let Some(obj) = sanitized_body.as_object_mut() {
        if obj.contains_key("attachments") {
            obj.insert(
                "attachments".to_string(),
                Value::Array(metadata_values.clone()),
            );
        }
        if let Some(input_obj) = obj.get_mut("input").and_then(Value::as_object_mut)
            && input_obj.contains_key("attachments")
        {
            input_obj.insert("attachments".to_string(), Value::Array(metadata_values));
        }
    }

    Ok((sanitized_body, pending))
}

fn relative_attachment_path(data_dir: &Path, path: &Path) -> Option<String> {
    let canon_data_dir = fs::canonicalize(data_dir).ok();
    let rel = path.strip_prefix(data_dir).ok().or_else(|| {
        canon_data_dir
            .as_deref()
            .and_then(|c| path.strip_prefix(c).ok())
    })?;
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    (!rel_str.is_empty()).then_some(rel_str)
}

pub(crate) fn load_room_turn_attachments(
    db: &DeskDb,
    data_dir: &Path,
    room_id: &str,
    message_id: &str,
) -> Result<Vec<SavedChatAttachment>, af_desk_db::DbError> {
    let ids = db.room_message_attachment_ids(room_id, message_id)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let unavailable = || std::io::Error::other("room attachment unavailable");
    let root = fs::canonicalize(data_dir)?;
    let dir = root
        .join("chat-attachments/rooms")
        .join(sanitize_path_segment(room_id, "default"));
    check_attachment_directory(&root, &dir, false).map_err(|_| unavailable())?;
    ids.into_iter()
        .map(|id| {
            let file = db.get_artifact(&id)?;
            let path = resolve_contained_attachment_file(data_dir, &data_dir.join(file.path))
                .ok_or_else(unavailable)?;
            if path.parent() != Some(dir.as_path())
                || !(0..=MAX_SINGLE_ATTACHMENT_BYTES as i64).contains(&file.size_bytes)
                || fs::metadata(&path)?.len() != file.size_bytes as u64
                || file.sha256.is_none()
                || sha256_hex_file(&path) != file.sha256
            {
                return Err(unavailable().into());
            }
            Ok(SavedChatAttachment {
                id,
                name: file.name,
                mime_type: file.media_type,
                size_bytes: file.size_bytes as usize,
                path,
                is_image: file.kind == "image",
            })
        })
        .collect()
}

fn sha256_hex_file(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Some(out)
}

pub fn register_saved_attachments_as_artifacts_on_db(
    db: &DeskDb,
    data_dir: &Path,
    project_id: Option<&str>,
    session_id: Option<&str>,
    attachments: &[SavedChatAttachment],
) {
    for att in attachments {
        let Some(rel_path) = relative_attachment_path(data_dir, &att.path) else {
            continue;
        };
        let sha256 = sha256_hex_file(&att.path);
        let kind = if att.is_image { "image" } else { "file" };
        let _ = db.register_artifact(&RegisterArtifactParams {
            id: &att.id,
            kind,
            name: &att.name,
            media_type: &att.mime_type,
            rel_path: &rel_path,
            size_bytes: att.size_bytes as i64,
            sha256: sha256.as_deref(),
            project_id,
            session_id,
        });
    }
}

fn resolve_contained_attachment_file(data_dir: &Path, candidate: &Path) -> Option<PathBuf> {
    let canon_data = fs::canonicalize(data_dir).ok()?;
    let attachments_root = canon_data.join("chat-attachments");
    let meta = fs::symlink_metadata(candidate).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let canon_file = fs::canonicalize(candidate).ok()?;
    canon_file
        .starts_with(&attachments_root)
        .then_some(canon_file)
}

pub fn rehydrate_saved_attachments(
    items: &[Value],
    data_dir: &Path,
    db: Option<&DeskDb>,
) -> Vec<SavedChatAttachment> {
    let mut out = Vec::new();
    for item in items {
        let mut resolved_path = item
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|raw| resolve_contained_attachment_file(data_dir, Path::new(raw)));

        let artifact_id = item
            .get("source")
            .filter(|s| s.get("type").and_then(Value::as_str) == Some("artifact"))
            .and_then(|s| s.get("artifactId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                item.get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            });

        let mut artifact_meta = None;
        if resolved_path.is_none()
            && let (Some(aid), Some(db_ref)) = (artifact_id, db)
            && let Ok(art) = db_ref.get_artifact(aid)
        {
            let candidate = data_dir.join(&art.path);
            resolved_path = resolve_contained_attachment_file(data_dir, &candidate);
            artifact_meta = Some(art);
        }

        let Some(path) = resolved_path else {
            continue;
        };
        let mime_type = item
            .get("mimeType")
            .or_else(|| item.get("mediaType"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| artifact_meta.as_ref().map(|a| a.media_type.clone()))
            .or_else(|| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(infer_mime_from_name)
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let is_image = is_vision_safe_image_mime(&mime_type);
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| artifact_meta.as_ref().map(|a| a.name.clone()))
            .or_else(|| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| "attachment".to_string());
        let size_bytes = item
            .get("sizeBytes")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .or_else(|| artifact_meta.as_ref().map(|a| a.size_bytes.max(0) as usize))
            .or_else(|| fs::metadata(&path).ok().map(|m| m.len() as usize))
            .unwrap_or(0);
        let id = artifact_id
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        out.push(SavedChatAttachment {
            id,
            name,
            mime_type,
            size_bytes,
            path,
            is_image,
        });
    }
    out
}

pub fn rehydrate_saved_attachments_from_body(
    body: &Value,
    data_dir: &Path,
    db: Option<&DeskDb>,
) -> Vec<SavedChatAttachment> {
    let Some(items) = body
        .get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    rehydrate_saved_attachments(items, data_dir, db)
}

pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn split_data_url_prefix(raw: &str) -> (Option<&str>, &str) {
    let Some(rest) = raw.strip_prefix("data:") else {
        return (None, raw);
    };
    let Some((header, payload)) = rest.split_once(',') else {
        return (None, raw);
    };
    let mime = header
        .split(';')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    (mime, payload)
}

fn is_zip_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

#[cfg(target_os = "macos")]
struct SipsTempDirGuard(PathBuf);

#[cfg(target_os = "macos")]
impl Drop for SipsTempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "macos")]
const SIPS_TIMEOUT_SECS: u64 = 15;
#[cfg(target_os = "macos")]
const SIPS_MAX_DIMENSION_PX: u64 = 16_384;
#[cfg(target_os = "macos")]
const SIPS_MAX_TOTAL_PIXELS: u64 = 100_000_000;

#[cfg(target_os = "macos")]
fn run_sips_with_timeout(
    args: &[&std::ffi::OsStr],
    capture_stdout: bool,
    timeout: std::time::Duration,
) -> Option<(std::process::ExitStatus, Vec<u8>)> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let mut cmd = Command::new("/usr/bin/sips");
    crate::vault::scrub_std_command_env(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(if capture_stdout {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    let mut child = cmd.spawn().ok()?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout_buf = Vec::new();
                if capture_stdout && let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_end(&mut stdout_buf);
                }
                return Some((status, stdout_buf));
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn parse_sips_dimension_field(output: &str, key: &str) -> Option<u64> {
    output.lines().find_map(|line| {
        let trimmed = line.trim();
        let rest = trimmed.strip_prefix(key)?.trim();
        let val = rest.strip_prefix(':')?.trim();
        val.parse::<u64>().ok()
    })
}

#[cfg(target_os = "macos")]
fn try_convert_to_jpeg_via_sips(bytes: &[u8], src_ext: &str) -> Option<Vec<u8>> {
    use std::ffi::OsStr;

    let tmp_dir = std::env::temp_dir().join(format!("afdesk-sips-{}", new_uuid()));
    fs::create_dir_all(&tmp_dir).ok()?;
    set_attachment_dir_mode(&tmp_dir);
    let _guard = SipsTempDirGuard(tmp_dir.clone());
    let src_path = tmp_dir.join(format!("input.{src_ext}"));
    let dst_path = tmp_dir.join("output.jpg");
    fs::write(&src_path, bytes).ok()?;

    let timeout = std::time::Duration::from_secs(SIPS_TIMEOUT_SECS);
    let (probe_status, probe_stdout) = run_sips_with_timeout(
        &[
            OsStr::new("-g"),
            OsStr::new("pixelWidth"),
            OsStr::new("-g"),
            OsStr::new("pixelHeight"),
            src_path.as_os_str(),
        ],
        true,
        timeout,
    )?;
    if !probe_status.success() {
        return None;
    }
    let probe_text = String::from_utf8_lossy(&probe_stdout);
    let width = parse_sips_dimension_field(&probe_text, "pixelWidth")?;
    let height = parse_sips_dimension_field(&probe_text, "pixelHeight")?;
    if width == 0
        || height == 0
        || width > SIPS_MAX_DIMENSION_PX
        || height > SIPS_MAX_DIMENSION_PX
        || width.saturating_mul(height) > SIPS_MAX_TOTAL_PIXELS
    {
        return None;
    }

    let (status, _) = run_sips_with_timeout(
        &[
            OsStr::new("-s"),
            OsStr::new("format"),
            OsStr::new("jpeg"),
            OsStr::new("-s"),
            OsStr::new("formatOptions"),
            OsStr::new("90"),
            src_path.as_os_str(),
            OsStr::new("--out"),
            dst_path.as_os_str(),
        ],
        false,
        timeout,
    )?;
    if !status.success() {
        return None;
    }
    let meta = fs::metadata(&dst_path).ok()?;
    if meta.len() > MAX_SINGLE_ATTACHMENT_BYTES as u64 {
        return None;
    }
    let out = fs::read(&dst_path).ok()?;
    if out.len() >= 3 && out[0] == 0xFF && out[1] == 0xD8 && out[2] == 0xFF {
        Some(out)
    } else {
        None
    }
}

#[cfg(not(target_os = "macos"))]
fn try_convert_to_jpeg_via_sips(_bytes: &[u8], _src_ext: &str) -> Option<Vec<u8>> {
    None
}

fn is_heif_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && matches!(
            &bytes[8..12],
            b"heic" | b"heix" | b"mif1" | b"msf1" | b"hevc" | b"hevx" | b"heim" | b"heis"
        )
}

fn is_pe_binary_magic(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"MZ") {
        return false;
    }
    if bytes.len() >= 64 {
        let pe_offset = u32::from_le_bytes([bytes[60], bytes[61], bytes[62], bytes[63]]) as usize;
        if pe_offset <= bytes.len().saturating_sub(4)
            && &bytes[pe_offset..pe_offset + 4] == b"PE\0\0"
        {
            return true;
        }
    }
    bytes.contains(&0) || std::str::from_utf8(bytes).is_err()
}

fn has_known_binary_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(&[0xFE, 0xED, 0xFA, 0xCE])
        || bytes.starts_with(&[0xFE, 0xED, 0xFA, 0xCF])
        || bytes.starts_with(&[0xCE, 0xFA, 0xED, 0xFE])
        || bytes.starts_with(&[0xCF, 0xFA, 0xED, 0xFE])
        || bytes.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE])
        || is_pe_binary_magic(bytes)
        || is_zip_magic(bytes)
        || bytes.starts_with(b"%PDF-")
        || bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        || (bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF)
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.starts_with(&[0x1F, 0x8B])
        || bytes.starts_with(b"Rar!")
        || bytes.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C])
        || bytes.starts_with(b"\0asm")
        || bytes.starts_with(b"SQLite format 3\0")
}

fn is_non_text_inferred_mime(mime: &str) -> bool {
    mime.starts_with("video/")
        || mime.starts_with("audio/")
        || (mime.starts_with("image/") && mime != "image/svg+xml")
        || matches!(
            mime,
            "application/pdf"
                | "application/zip"
                | "application/rtf"
                | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        )
}

fn verify_mime_and_magic(
    declared_mime: &str,
    raw_name: &str,
    bytes: &mut Vec<u8>,
) -> Result<(&'static str, &'static str, bool), AttachmentError> {
    let mut normalized = declared_mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if normalized == "video/mp2t" && raw_name.trim().to_ascii_lowercase().ends_with(".ts") {
        normalized = "application/typescript".to_string();
    } else if (normalized.is_empty() || normalized == "application/octet-stream")
        && let Some(inferred) = infer_mime_from_name(raw_name)
    {
        normalized = inferred.to_string();
    }

    match normalized.as_str() {
        "image/jpeg" | "image/jpg" => {
            if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
                Ok(("image/jpeg", "jpg", true))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "JPEG attachment failed magic-byte verification",
                ))
            }
        }
        "image/png" => {
            if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
                Ok(("image/png", "png", true))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "PNG attachment failed magic-byte verification",
                ))
            }
        }
        "image/gif" => {
            if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
                Ok(("image/gif", "gif", true))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "GIF attachment failed magic-byte verification",
                ))
            }
        }
        "image/webp" => {
            if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
                Ok(("image/webp", "webp", true))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "WebP attachment failed magic-byte verification",
                ))
            }
        }
        "image/heic" | "image/heif" => {
            if is_heif_magic(bytes) {
                let (mime, ext) = if normalized == "image/heif" {
                    ("image/heif", "heif")
                } else {
                    ("image/heic", "heic")
                };
                Ok((mime, ext, false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "HEIC/HEIF attachment failed magic-byte verification",
                ))
            }
        }
        "image/tiff" => {
            if bytes.len() >= 4 && (&bytes[0..4] == b"II*\0" || &bytes[0..4] == b"MM\0*") {
                Ok(("image/tiff", "tiff", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "TIFF attachment failed magic-byte verification",
                ))
            }
        }
        "image/bmp" => {
            if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
                Ok(("image/bmp", "bmp", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "BMP attachment failed magic-byte verification",
                ))
            }
        }
        "video/mp4" => {
            if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
                Ok(("video/mp4", "mp4", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "MP4 attachment failed magic-byte verification",
                ))
            }
        }
        "video/quicktime" => {
            if bytes.len() >= 8
                && matches!(
                    &bytes[4..8],
                    b"ftyp" | b"moov" | b"wide" | b"free" | b"mdat"
                )
            {
                Ok(("video/quicktime", "mov", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "QuickTime MOV attachment failed magic-byte verification",
                ))
            }
        }
        "video/webm" => {
            if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
                Ok(("video/webm", "webm", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "WebM attachment failed magic-byte verification",
                ))
            }
        }
        "audio/mpeg" => {
            if bytes.starts_with(b"ID3")
                || (bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)
            {
                Ok(("audio/mpeg", "mp3", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "MP3 attachment failed magic-byte verification",
                ))
            }
        }
        "audio/wav" | "audio/x-wav" | "audio/wave" => {
            if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
                Ok(("audio/wav", "wav", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "WAV attachment failed magic-byte verification",
                ))
            }
        }
        "audio/mp4" | "audio/x-m4a" => {
            if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
                Ok(("audio/mp4", "m4a", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "M4A audio attachment failed magic-byte verification",
                ))
            }
        }
        "audio/ogg" => {
            if bytes.starts_with(b"OggS") {
                Ok(("audio/ogg", "ogg", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "OGG audio attachment failed magic-byte verification",
                ))
            }
        }
        "audio/flac" | "audio/x-flac" => {
            if bytes.starts_with(b"fLaC") {
                Ok(("audio/flac", "flac", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "FLAC audio attachment failed magic-byte verification",
                ))
            }
        }
        "audio/aac" => {
            if bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xF0) == 0xF0 {
                Ok(("audio/aac", "aac", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "AAC audio attachment failed magic-byte verification",
                ))
            }
        }
        "application/pdf" => {
            if bytes.starts_with(b"%PDF-") {
                Ok(("application/pdf", "pdf", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "PDF attachment failed magic-byte verification",
                ))
            }
        }
        "application/zip" | "application/x-zip-compressed" => {
            if is_zip_magic(bytes) {
                Ok(("application/zip", "zip", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "ZIP attachment failed magic-byte verification",
                ))
            }
        }
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
            if is_zip_magic(bytes) {
                Ok((
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                    "docx",
                    false,
                ))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "DOCX attachment failed magic-byte verification",
                ))
            }
        }
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => {
            if is_zip_magic(bytes) {
                Ok((
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                    "xlsx",
                    false,
                ))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "XLSX attachment failed magic-byte verification",
                ))
            }
        }
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => {
            if is_zip_magic(bytes) {
                Ok((
                    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                    "pptx",
                    false,
                ))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "PPTX attachment failed magic-byte verification",
                ))
            }
        }
        "application/rtf" | "text/rtf" => {
            if bytes.starts_with(b"{\\rtf") {
                Ok(("application/rtf", "rtf", false))
            } else {
                Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "RTF attachment failed magic-byte verification",
                ))
            }
        }
        "text/plain" | "text/x-log" => {
            let ext = infer_text_ext_from_name(raw_name).unwrap_or("txt");
            ensure_utf8_text(bytes, "text/plain", ext, true)
        }
        "text/markdown" | "text/x-markdown" => ensure_utf8_text(bytes, "text/markdown", "md", true),
        "text/csv" => ensure_utf8_text(bytes, "text/csv", "csv", true),
        "text/tab-separated-values" => {
            ensure_utf8_text(bytes, "text/tab-separated-values", "tsv", true)
        }
        "application/json" | "text/json" => {
            let ext = infer_text_ext_from_name(raw_name).unwrap_or("json");
            ensure_utf8_text(bytes, "application/json", ext, true)
        }
        "application/x-ndjson" | "application/jsonl" => {
            ensure_utf8_text(bytes, "application/x-ndjson", "jsonl", true)
        }
        "application/xml" | "text/xml" => ensure_utf8_text(bytes, "application/xml", "xml", true),
        "application/yaml" | "application/x-yaml" | "text/yaml" | "text/x-yaml" => {
            let ext = infer_text_ext_from_name(raw_name).unwrap_or("yaml");
            ensure_utf8_text(bytes, "application/yaml", ext, true)
        }
        "application/toml" | "text/x-toml" => {
            ensure_utf8_text(bytes, "application/toml", "toml", true)
        }
        "application/javascript" | "text/javascript" => {
            let ext = infer_text_ext_from_name(raw_name).unwrap_or("js");
            ensure_utf8_text(bytes, "application/javascript", ext, true)
        }
        "application/typescript" | "text/typescript" => {
            let ext = infer_text_ext_from_name(raw_name).unwrap_or("ts");
            ensure_utf8_text(bytes, "application/typescript", ext, true)
        }
        "image/svg+xml" => ensure_utf8_text(bytes, "image/svg+xml", "svg", true),
        "text/html" => ensure_utf8_text(bytes, "text/html", "html", true),
        "text/css" => ensure_utf8_text(bytes, "text/css", "css", true),
        other if other.starts_with("text/") => {
            let ext = infer_text_ext_from_name(raw_name).unwrap_or("txt");
            ensure_utf8_text(bytes, "text/plain", ext, true)
        }
        other
            if !other.starts_with("image/")
                && !other.starts_with("video/")
                && !other.starts_with("audio/") =>
        {
            if infer_mime_from_name(raw_name).is_some_and(is_non_text_inferred_mime)
                || has_known_binary_magic(bytes)
            {
                return Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    format!("Unsupported attachment MIME type: {declared_mime}"),
                ));
            }
            ensure_utf8_text(bytes, "text/plain", "txt", false)
        }
        _ => Err(AttachmentError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_attachment_type",
            format!("Unsupported attachment MIME type: {declared_mime}"),
        )),
    }
}

fn decode_utf16_bom_to_utf8(bytes: &[u8]) -> Option<Result<Vec<u8>, AttachmentError>> {
    let (little_endian, payload) = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        (true, rest)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        (false, rest)
    } else {
        return None;
    };
    if !payload.len().is_multiple_of(2) {
        return Some(Err(AttachmentError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_attachment_type",
            "UTF-16 text attachment has odd byte length",
        )));
    }
    let units = payload.chunks_exact(2).map(|pair| {
        if little_endian {
            u16::from_le_bytes([pair[0], pair[1]])
        } else {
            u16::from_be_bytes([pair[0], pair[1]])
        }
    });
    let mut out = String::with_capacity(payload.len());
    for decoded in char::decode_utf16(units) {
        match decoded {
            Ok('\0') | Err(_) => {
                return Some(Err(AttachmentError::new(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_attachment_type",
                    "Text attachment must be valid UTF-8 or UTF-16 without NUL characters",
                )));
            }
            Ok(ch) => out.push(ch),
        }
    }
    Some(Ok(out.into_bytes()))
}

fn ensure_utf8_text(
    bytes: &mut Vec<u8>,
    mime: &'static str,
    ext: &'static str,
    allow_utf16_bom: bool,
) -> Result<(&'static str, &'static str, bool), AttachmentError> {
    if allow_utf16_bom && let Some(transcoded) = decode_utf16_bom_to_utf8(bytes) {
        *bytes = transcoded?;
        return Ok((mime, ext, false));
    }
    if bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
        return Err(AttachmentError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_attachment_type",
            "Text attachment must be valid UTF-8 without NUL bytes",
        ));
    }
    Ok((mime, ext, false))
}

fn sanitize_path_segment(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

fn sanitize_attachment_name(raw: &str, index: usize, ext: &str) -> String {
    let base_name = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let stem = base_name
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(base_name);
    let mut cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    while cleaned.contains("__") {
        cleaned = cleaned.replace("__", "_");
    }
    let cleaned = cleaned.trim_matches(['_', '-', '.']);
    if cleaned.is_empty() {
        format!("attachment_{index}.{ext}")
    } else {
        format!("{cleaned}.{ext}")
    }
}

fn sanitize_display_attachment_name(raw: &str, fallback: &str) -> String {
    let base_name = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let cleaned: String = base_name
        .chars()
        .filter(|&c| {
            let code = c as u32;
            !(c.is_control()
                || (0x202a..=0x202e).contains(&code)
                || (0x2066..=0x2069).contains(&code)
                || c == '/'
                || c == '\\')
        })
        .take(120)
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches('.');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(unix)]
fn set_attachment_dir_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_attachment_dir_mode(_path: &Path) {}

fn check_attachment_directory(
    data_dir: &Path,
    directory: &Path,
    create: bool,
) -> Result<(), AttachmentError> {
    let mut cur = data_dir.to_path_buf();
    for seg in directory
        .strip_prefix(data_dir)
        .expect("attachment under data directory")
    {
        cur.push(seg);
        let meta = match fs::symlink_metadata(&cur) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(());
                }
                if let Err(err) = fs::create_dir(&cur)
                    && err.kind() != std::io::ErrorKind::AlreadyExists
                {
                    return Err(storage_error(err));
                }
                fs::symlink_metadata(&cur)
            }
            result => result,
        }
        .map_err(storage_error)?;
        if !meta.is_dir() || meta.is_symlink() {
            return Err(AttachmentError::new(
                StatusCode::FORBIDDEN,
                "attachment_path_escape",
                "Attachment storage directory is invalid",
            ));
        }
        if create {
            set_attachment_dir_mode(&cur);
        }
    }
    if !fs::canonicalize(&cur)
        .map_err(storage_error)?
        .starts_with(data_dir)
    {
        return Err(AttachmentError::new(
            StatusCode::FORBIDDEN,
            "attachment_path_escape",
            "Attachment path escapes desk data directory",
        ));
    }
    Ok(())
}

pub(crate) fn decode_base64_relaxed(encoded: &str) -> Option<Vec<u8>> {
    let compact: Vec<u8> = encoded
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if compact.is_empty() || !compact.len().is_multiple_of(4) {
        return None;
    }
    let mut decoded = Vec::with_capacity(compact.len() / 4 * 3);
    for (idx, group) in compact.chunks_exact(4).enumerate() {
        let is_last = (idx + 1) * 4 == compact.len();
        let first = base64_digit(group[0])?;
        let second = base64_digit(group[1])?;
        decoded.push((first << 2) | (second >> 4));
        if group[2] == b'=' {
            if !is_last || group[3] != b'=' {
                return None;
            }
            break;
        }
        let third = base64_digit(group[2])?;
        decoded.push((second << 4) | (third >> 2));
        if group[3] == b'=' {
            if !is_last {
                return None;
            }
            break;
        }
        decoded.push((third << 6) | base64_digit(group[3])?);
    }
    Some(decoded)
}

fn base64_digit(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_b64(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let b0 = chunk[0];
            let b1 = *chunk.get(1).unwrap_or(&0);
            let b2 = *chunk.get(2).unwrap_or(&0);
            out.push(TABLE[(b0 >> 2) as usize] as char);
            out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(b2 & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    #[test]
    fn bot_upload_rollback_removes_only_its_own_files_and_all_new_metadata() {
        let root = std::env::temp_dir().join(new_uuid());
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        db.create_bot(&json!({"botId":"writer", "slug":"writer", "displayName":"Writer", "agentHarness":"codex"})).unwrap();
        let stage = |key: &str| {
            stage_bot_uploads(&root, "writer", "conv-writer", &json!({
            "clientMessageId":key, "content":"test",
            "attachments":[{"name":"a.txt","mimeType":"text/plain","dataBase64":"YQ=="},{"name":"b.txt","mimeType":"text/plain","dataBase64":"Yg=="}]
        })).unwrap()
        };
        let (body, mut denied) = stage("denied");
        let admission = Err(af_desk_db::DbError::Conflict {
            code: "blocked",
            message: "refused".into(),
        });
        let response =
            db.upsert_checked_bot_chat_turn("writer", &body, None, admission, |tx, owner| {
                denied.publish_chat(tx, owner)
            });
        assert!(matches!(
            response,
            Err(af_desk_db::DbError::Conflict {
                code: "blocked",
                ..
            })
        ));
        assert!(!denied.directory.exists());
        let (body, mut accepted) = stage("first");
        let first = db
            .upsert_checked_bot_chat_turn("writer", &body, None, Ok(()), |tx, owner| {
                accepted.publish_chat(tx, owner)
            })
            .unwrap();
        let saved = accepted.finish();
        let (body, duplicate) = stage("first");
        let replay = db
            .upsert_checked_bot_chat_turn("writer", &body, None, Ok(()), |_, _| {
                panic!("duplicate must not publish")
            })
            .unwrap();
        assert_eq!(
            first["userMessage"]["messageId"],
            replay["userMessage"]["messageId"]
        );
        assert!(replay["duplicate"].as_bool().unwrap());
        assert!(!duplicate.files()[0].path.exists());
        let (body, mut rejected) = stage("second");
        let partial = rejected.files()[0].path.clone();
        let collision = rejected.files()[1].path.clone();
        fs::write(&collision, b"pre-existing").unwrap();
        let failed = db.upsert_checked_bot_chat_turn("writer", &body, None, Ok(()), |tx, owner| {
            rejected.publish_chat(tx, owner)
        });
        assert!(
            matches!(failed, Err(af_desk_db::DbError::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists)
        );
        assert!(!partial.exists());
        assert_eq!(fs::read(&collision).unwrap(), b"pre-existing");
        assert_eq!(fs::read(&saved[0].path).unwrap(), b"a");
        assert_eq!(fs::read(&saved[1].path).unwrap(), b"b");
        assert!(
            db.lookup_bot_chat_turn_duplicate("writer", "second")
                .unwrap()
                .is_none()
        );
        let counts: (i64,i64,i64,i64) = db.with_conn(|conn| Ok(conn.query_row(
            "SELECT (SELECT count(*) FROM temp_blob),(SELECT count(*) FROM artifacts),(SELECT count(*) FROM blob_pin),(SELECT count(*) FROM blob_pin WHERE owner_id='conv-writer')",
            [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))
        )?)).unwrap();
        assert_eq!(counts, (2, 2, 2, 2));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn restart_after_link_keeps_committed_bot_upload_and_unrelated_collision() {
        let root = std::env::temp_dir().join(new_uuid());
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        let mut paths = Vec::new();
        for scenario in ["committed", "rolled-back", "unrelated"] {
            let (_, mut pending) = stage_bot_uploads(
                &root,
                "bot",
                "conv",
                &json!({
                    "attachments":[{"name":"file.txt","mimeType":"text/plain","dataBase64":"YQ=="}]
                }),
            )
            .unwrap();
            let path = pending.files[0].path.clone();
            let outcome = db.with_write_tx(|tx| {
                pending.publish_chat(tx, "conv")?;
                if scenario == "committed" {
                    Ok(())
                } else {
                    Err(std::io::Error::other("interrupted").into())
                }
            });
            assert_eq!(outcome.is_ok(), scenario == "committed");
            assert_eq!(fs::read(&path).unwrap(), b"a");
            if scenario == "unrelated" {
                fs::remove_file(&path).unwrap();
                fs::write(&path, b"other").unwrap();
            }
            pending.published = 0;
            pending.staged.clear();
            paths.push(path);
        }
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(fs::read(&paths[0]).unwrap(), b"a");
        assert!(!paths[1].exists());
        assert_eq!(fs::read(&paths[2]).unwrap(), b"other");
        assert_eq!(fs::read_dir(root.join(BOT_PENDING)).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn restart_restores_displaced_replacement_and_defers_colliding_recovery() {
        let root = std::env::temp_dir().join(new_uuid());
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        let interrupted = |block: bool| {
            let (_, mut pending) = stage_bot_uploads(
                &root, "bot", "conv",
                &json!({"attachments":[{"name":"file.txt","mimeType":"text/plain","dataBase64":"YQ=="}]}),
            ).unwrap();
            pending.publish().unwrap();
            let dest = pending.files[0].path.clone();
            let stage = pending.staged.pop().unwrap();
            let scope = stage.with_file_name(format!(".retire-{}", pending.files[0].id));
            pending.published = 0;
            fs::create_dir(&scope).unwrap();
            fs::remove_file(&dest).unwrap();
            fs::write(&dest, b"replacement").unwrap();
            fs::rename(&dest, scope.join("file")).unwrap();
            if block {
                fs::write(&dest, b"newer").unwrap();
            }
            (dest, stage, scope)
        };
        let (blocked, marker, held) = interrupted(true);
        let (restored, done, _) = interrupted(false);
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(fs::read(&blocked).unwrap(), b"newer");
        assert_eq!(fs::read(held.join("file")).unwrap(), b"replacement");
        assert!(marker.exists());
        assert_eq!(fs::read(restored).unwrap(), b"replacement");
        assert!(!done.exists());
        fs::rename(&blocked, root.join("kept")).unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(fs::read(blocked).unwrap(), b"replacement");
        assert!(!marker.exists());
        assert!(!held.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn room_upload_metadata_follows_commit_even_if_response_receiver_is_gone() {
        let root = std::env::temp_dir().join(new_uuid());
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        db.create_or_upsert_p4_room(&json!({"roomId":"files"}))
            .unwrap();
        let flags = crate::policy_shadow::room_turn_grant_flags(
            "files",
            af_protocol::policy::ElevationGrant::Absent,
        );
        let body = json!({"content":"keep","attachments":[
            {"name":"note.txt","mimeType":"text/plain","dataBase64":"aGVsbG8="}
        ]});
        let (response, receiver) = tokio::sync::oneshot::channel();
        drop(receiver);
        let (sanitized, mut pending) = prepare_room_uploads(&root, "files", &body).unwrap();
        let path = pending.files()[0].path.clone();
        let sent = db
            .send_p4_room_message_with_uploads("files", &sanitized, &flags, &mut |tx| {
                pending.publish_room(tx, "files")
            })
            .unwrap();
        let _ = response.send((sent, pending.finish()));
        let before = db.get_p4_room("files").unwrap();
        let (sanitized, mut pending) = prepare_room_uploads(&root, "files", &body).unwrap();
        let rejected_path = pending.files()[0].path.clone();
        let result = db.send_p4_room_message_with_uploads("files", &sanitized, &flags, &mut |tx| {
            pending.publish_room(tx, "files")?;
            Err(std::io::Error::other("publication interrupted").into())
        });
        assert!(matches!(result, Err(af_desk_db::DbError::Io(_))));
        drop(pending);
        assert!(!rejected_path.exists());
        assert_eq!(fs::read(&path).unwrap(), b"hello");
        assert_eq!(
            db.get_p4_room("files").unwrap()["messages"],
            before["messages"]
        );
        let rows: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
            "SELECT COUNT(*) FROM artifacts a JOIN temp_blob t ON t.id=a.id AND t.relpath=a.path
             JOIN blob_pin p ON p.blob_id=t.id WHERE p.owner_id='files' AND a.sha256=?1",
            [format!("{:x}", Sha256::digest(b"hello"))], |row| row.get(0),
        )?)
            })
            .unwrap();
        assert_eq!(rows, 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancelled_room_upload_keeps_previously_accepted_files() {
        let root = std::env::temp_dir().join(format!("af-room-cancel-{}", new_uuid()));
        let body = json!({"attachments": [
            {"name":"note.txt","mimeType":"text/plain","dataBase64":"YWJjZGVmZ2g="}
        ]});
        let (_, mut accepted) = prepare_room_uploads(&root, "kept", &body).unwrap();
        accepted.publish().unwrap();
        let saved = accepted.finish();
        let (_, mut pending) = prepare_room_uploads(&root, "cancelled", &body).unwrap();
        let path = pending.files()[0].path.clone();
        assert!(!path.exists());
        pending.publish().unwrap();
        assert!(path.is_file());
        drop(pending);
        assert!(!path.exists());
        assert_eq!(fs::read(&saved[0].path).unwrap(), b"abcdefgh");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn uncommitted_batch_never_overwrites_or_removes_an_existing_destination() {
        let root = std::env::temp_dir().join(format!("af-chat-rollback-{}", new_uuid()));
        fs::create_dir(&root).unwrap();
        let input = json!({"name":"eight.txt","mimeType":"text/plain","dataBase64":"YWJjZGVmZ2g="});
        let (_, mut pending) =
            stage_session_uploads(&root, "s", &json!({"attachments":[input,input]})).unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::create_dir_all(&pending.directory).unwrap();
        let first = pending.files[0].path.clone();
        let existing = pending.files[1].path.clone();
        fs::write(&existing, b"reserved").unwrap();
        assert_eq!(
            pending.publish().unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        drop(pending);
        assert!(!first.exists());
        assert_eq!(fs::read(&existing).unwrap(), b"reserved");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ingests_valid_png_and_strips_base64_from_body() {
        let root = std::env::temp_dir().join(format!("af-chat-att-ok-{}", new_uuid()));
        fs::create_dir_all(&root).expect("temp dir");
        set_attachment_dir_mode(&root);
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 1];
        let body = json!({
            "content": "버그 화면 확인해줘",
            "attachments": [{
                "name": "../evil/bug shot.png",
                "mimeType": "image/png",
                "dataBase64": encode_b64(&png)
            }]
        });
        let (sanitized, saved) =
            ingest_chat_attachments(&root, "bots", "bot-1", &body).expect("ingest png");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "bug shot.png");
        assert_eq!(saved[0].mime_type, "image/png");
        assert!(saved[0].is_image);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&saved[0].path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(fs::read(&saved[0].path).expect("read"), png);
        assert!(sanitized["attachments"][0].get("dataBase64").is_none());
        assert_eq!(sanitized["attachments"][0]["name"], "bug shot.png");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_invalid_count_encoding_size_type_and_symlink() {
        let root = std::env::temp_dir().join(format!("af-chat-att-rej-{}", new_uuid()));
        fs::create_dir_all(&root).expect("temp dir");

        let too_many = json!({
            "attachments": [
                {"name": "1.txt", "mimeType": "text/plain", "dataBase64": encode_b64(b"a")},
                {"name": "2.txt", "mimeType": "text/plain", "dataBase64": encode_b64(b"b")},
                {"name": "3.txt", "mimeType": "text/plain", "dataBase64": encode_b64(b"c")},
                {"name": "4.txt", "mimeType": "text/plain", "dataBase64": encode_b64(b"d")},
                {"name": "5.txt", "mimeType": "text/plain", "dataBase64": encode_b64(b"e")}
            ]
        });
        assert_eq!(
            ingest_chat_attachments(&root, "bots", "bot-1", &too_many)
                .unwrap_err()
                .code,
            "too_many_attachments"
        );

        let bad_b64 = json!({
            "attachments": [{"name": "a.txt", "mimeType": "text/plain", "dataBase64": "!!!"}]
        });
        assert_eq!(
            ingest_chat_attachments(&root, "bots", "bot-1", &bad_b64)
                .unwrap_err()
                .code,
            "invalid_attachment_encoding"
        );

        let bad_magic = json!({
            "attachments": [{"name": "fake.png", "mimeType": "image/png", "dataBase64": encode_b64(b"not a png")}]
        });
        assert_eq!(
            ingest_chat_attachments(&root, "bots", "bot-1", &bad_magic)
                .unwrap_err()
                .code,
            "unsupported_attachment_type"
        );

        let big = vec![b'A'; MAX_SINGLE_ATTACHMENT_BYTES + 4];
        let too_large = json!({
            "attachments": [{"name": "big.txt", "mimeType": "text/plain", "dataBase64": encode_b64(&big)}]
        });
        assert_eq!(
            ingest_chat_attachments(&root, "bots", "bot-1", &too_large)
                .unwrap_err()
                .code,
            "attachment_too_large"
        );

        #[cfg(unix)]
        {
            let outside = std::env::temp_dir().join(format!("af-chat-att-out-{}", new_uuid()));
            fs::create_dir_all(&outside).expect("outside dir");
            std::os::unix::fs::symlink(&outside, root.join("chat-attachments")).expect("symlink");
            let ok_txt = json!({
                "attachments": [{"name": "ok.txt", "mimeType": "text/plain", "dataBase64": encode_b64(b"hello")}]
            });
            assert_eq!(
                ingest_chat_attachments(&root, "bots", "bot-1", &ok_txt)
                    .unwrap_err()
                    .code,
                "attachment_path_escape"
            );
            let _ = fs::remove_dir_all(&outside);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ingests_nested_source_base64_and_strips_raw_payload_with_contract_metadata() {
        let root = std::env::temp_dir().join(format!("af-chat-att-nested-{}", new_uuid()));
        fs::create_dir_all(&root).expect("temp dir");
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        let b64 = encode_base64(&png);
        let body = json!({
            "input": {
                "text": "이미지 확인해줘",
                "attachments": [
                    {
                        "type": "image",
                        "mediaType": "image/png",
                        "name": "스크린샷 2026-12-04 오후 10.14.02.png",
                        "source": {
                            "type": "base64",
                            "data": b64
                        }
                    },
                    {
                        "type": "file",
                        "name": "notes.txt",
                        "mediaType": "text/plain",
                        "source": {
                            "type": "base64",
                            "data": encode_base64(b"hello world")
                        }
                    }
                ]
            }
        });

        let (sanitized, saved) =
            ingest_chat_attachments(&root, "sessions", "sess-1", &body).expect("ingest nested");
        assert_eq!(saved.len(), 2);
        assert!(saved[0].is_image);
        assert_eq!(saved[0].mime_type, "image/png");
        assert_eq!(fs::read(&saved[0].path).expect("read png"), png);
        assert!(!saved[1].is_image);
        assert_eq!(saved[1].mime_type, "text/plain");
        assert_eq!(fs::read(&saved[1].path).expect("read txt"), b"hello world");

        let serialized = sanitized.to_string();
        assert!(!serialized.contains(&b64));
        let att0 = &sanitized["input"]["attachments"][0];
        assert_eq!(att0["type"], "image");
        assert_eq!(att0["kind"], "image");
        assert_eq!(att0["mediaType"], "image/png");
        assert_eq!(att0["mimeType"], "image/png");
        assert_eq!(att0["source"]["type"], "artifact");
        assert_eq!(att0["source"]["artifactId"], saved[0].id);
        assert!(att0["source"].get("data").is_none());
        assert_eq!(att0["path"], saved[0].path.to_string_lossy().as_ref());

        let att1 = &sanitized["input"]["attachments"][1];
        assert_eq!(att1["type"], "file");
        assert_eq!(att1["kind"], "file");
        assert_eq!(att1["mediaType"], "text/plain");
        assert_eq!(att1["source"]["type"], "artifact");
        assert_eq!(att1["source"]["artifactId"], saved[1].id);

        let outside_file = std::env::temp_dir().join(format!("af-outside-{}.png", new_uuid()));
        fs::write(&outside_file, png).expect("outside png");
        let rehydrated = rehydrate_saved_attachments(
            &[
                att0.clone(),
                json!({
                    "id": "evil-1",
                    "type": "image",
                    "mediaType": "image/png",
                    "name": "evil.png",
                    "path": outside_file.to_string_lossy(),
                }),
            ],
            &root,
            None,
        );
        assert_eq!(rehydrated.len(), 1);
        assert_eq!(rehydrated[0].path, saved[0].path);
        assert!(rehydrated[0].is_image);

        let _ = fs::remove_file(&outside_file);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn validates_video_audio_office_archive_heic_and_code_attachments() {
        let root = std::env::temp_dir().join(format!("af-chat-att-formats-{}", new_uuid()));
        fs::create_dir_all(&root).expect("temp dir");

        let mp4_bytes = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom";
        let mov_bytes = b"\x00\x00\x00\x14ftypqt  \x20\x05\x03\x00qt  ";
        let webm_bytes = [0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81];
        let mp3_bytes = b"ID3\x03\x00\x00\x00\x00\x00\x00";
        let docx_bytes = b"PK\x03\x04\x14\x00\x00\x00\x08\x00";
        let heic_bytes = b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00heicmif1";
        let ts_bytes = b"export const answer: number = 42;\n";

        let batch1 = json!({
            "attachments": [
                {"name": "demo.mp4", "mimeType": "video/mp4", "dataBase64": encode_base64(mp4_bytes)},
                {"name": "clip.mov", "mimeType": "video/quicktime", "dataBase64": encode_base64(mov_bytes)},
                {"name": "screen.webm", "mimeType": "video/webm", "dataBase64": encode_base64(&webm_bytes)},
                {"name": "voice.mp3", "mimeType": "audio/mpeg", "dataBase64": encode_base64(mp3_bytes)}
            ]
        });
        let (_, saved1) = ingest_chat_attachments(&root, "sessions", "s-media", &batch1)
            .expect("ingest video and audio");
        assert_eq!(saved1.len(), 4);
        assert_eq!(saved1[0].mime_type, "video/mp4");
        assert!(!saved1[0].is_image);
        assert_eq!(saved1[1].mime_type, "video/quicktime");
        assert!(!saved1[1].is_image);
        assert_eq!(saved1[2].mime_type, "video/webm");
        assert!(!saved1[2].is_image);
        assert_eq!(saved1[3].mime_type, "audio/mpeg");
        assert!(!saved1[3].is_image);

        let batch2 = json!({
            "attachments": [
                {"name": "spec.docx", "mimeType": "application/vnd.openxmlformats-officedocument.wordprocessingml.document", "dataBase64": encode_base64(docx_bytes)},
                {"name": "archive.zip", "mimeType": "application/zip", "dataBase64": encode_base64(docx_bytes)},
                {"name": "photo.heic", "mimeType": "image/heic", "dataBase64": encode_base64(heic_bytes)},
                {"name": "index.ts", "mimeType": "video/mp2t", "dataBase64": encode_base64(ts_bytes)}
            ]
        });
        let (_, saved2) = ingest_chat_attachments(&root, "sessions", "s-docs", &batch2)
            .expect("ingest office, archive, heic, and ts");
        assert_eq!(saved2.len(), 4);
        assert_eq!(
            saved2[0].mime_type,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );
        assert_eq!(saved2[1].mime_type, "application/zip");
        assert_eq!(saved2[2].mime_type, "image/heic");
        assert!(!saved2[2].is_image);
        assert_eq!(saved2[3].mime_type, "application/typescript");
        assert!(!saved2[3].is_image);

        let forged_mp4 = json!({
            "attachments": [
                {"name": "forged.mp4", "mimeType": "video/mp4", "dataBase64": encode_base64(b"not an mp4 file")}
            ]
        });
        let err = ingest_chat_attachments(&root, "sessions", "s-bad", &forged_mp4)
            .expect_err("forged mp4 must fail with 415");
        assert_eq!(err.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(err.code, "unsupported_attachment_type");

        let forged_docx = json!({
            "attachments": [
                {"name": "forged.docx", "mimeType": "application/vnd.openxmlformats-officedocument.wordprocessingml.document", "dataBase64": encode_base64(b"plain text pretending to be docx")}
            ]
        });
        let err_docx = ingest_chat_attachments(&root, "sessions", "s-bad", &forged_docx)
            .expect_err("forged docx must fail with 415");
        assert_eq!(err_docx.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

        assert!(prompt_contains_http_url(
            "Check https://example.com/docs please"
        ));
        assert!(!prompt_contains_http_url("no web links here"));

        let ndjson_batch = json!({
            "attachments": [
                {"name": "events.jsonl", "mimeType": "application/x-ndjson", "dataBase64": encode_base64(b"{\"a\":1}\n{\"a\":2}\n")}
            ]
        });
        let (_, saved_ndjson) =
            ingest_chat_attachments(&root, "sessions", "s-jsonl", &ndjson_batch)
                .expect("ingest application/x-ndjson");
        assert_eq!(saved_ndjson[0].mime_type, "application/x-ndjson");
        assert!(!saved_ndjson[0].is_image);

        let rehydrated_heic = rehydrate_saved_attachments(
            &[json!({
                "id": "heic-1",
                "type": "image",
                "kind": "image",
                "mediaType": "image/heic",
                "name": "photo.heic",
                "path": saved2[2].path.to_string_lossy()
            })],
            &root,
            None,
        );
        assert_eq!(rehydrated_heic.len(), 1);
        assert!(!rehydrated_heic[0].is_image);

        let conv_a = json!({
            "attachments": [{"name": "a.txt", "mimeType": "text/plain", "dataBase64": encode_base64(b"conv a")}]
        });
        let (_, mut pending) = stage_bot_uploads(&root, "bot-iso", "conv-a", &conv_a).unwrap();
        assert!(!pending.files()[0].path.exists());
        pending.publish().unwrap();
        let saved = pending.finish();
        assert_eq!(fs::read(&saved[0].path).unwrap(), b"conv a");
        assert!(bot_conversation_attachments_dir_if_exists(&root, "bot-iso", "conv-a").is_some());
        assert!(bot_conversation_attachments_dir_if_exists(&root, "bot-iso", "conv-b").is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unknown_non_media_mime_allows_valid_utf8_text_and_rejects_binary_or_spoofed_media() {
        let root = std::env::temp_dir().join(format!(
            "afdesk-att-unknown-mime-{}",
            af_desk_db::write::new_uuid()
        ));
        let valid_pdb = json!({
            "attachments": [{
                "name": "protein.pdb",
                "mimeType": "application/x-pilot",
                "dataBase64": encode_base64(b"HEADER    TEST STRUCTURE\nATOM      1  N   ALA A   1\n")
            }]
        });
        let (_, saved) = ingest_chat_attachments(&root, "sessions", "s-pdb", &valid_pdb)
            .expect("valid UTF-8 .pdb with application/x-pilot must succeed");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].mime_type, "text/plain");
        assert!(!saved[0].is_image);

        let binary_elf = json!({
            "attachments": [{
                "name": "payload.pdb",
                "mimeType": "application/x-pilot",
                "dataBase64": encode_base64(b"\x7fELF\x02\x01\x01\x00binary")
            }]
        });
        let err_elf = ingest_chat_attachments(&root, "sessions", "s-elf", &binary_elf)
            .expect_err("binary bytes with application/x-pilot must fail 415");
        assert_eq!(err_elf.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

        let invalid_utf8 = json!({
            "attachments": [{
                "name": "bad.pdb",
                "mimeType": "application/x-pilot",
                "dataBase64": encode_base64(&[0xFF, 0xFE, 0x00, 0x01])
            }]
        });
        let err_utf8 = ingest_chat_attachments(&root, "sessions", "s-utf8", &invalid_utf8)
            .expect_err("invalid UTF-8 with application/x-pilot must fail 415");
        assert_eq!(err_utf8.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

        let spoofed_mp4 = json!({
            "attachments": [{
                "name": "fake.mp4",
                "mimeType": "application/x-pilot",
                "dataBase64": encode_base64(b"plain text pretending to be mp4")
            }]
        });
        let err_mp4 = ingest_chat_attachments(&root, "sessions", "s-mp4", &spoofed_mp4)
            .expect_err("spoofed .mp4 with unknown MIME must fail 415");
        assert_eq!(err_mp4.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

        let mz_utf8_text = json!({
            "attachments": [{
                "name": "report.html",
                "mimeType": "application/x-pilot",
                "dataBase64": encode_base64("MZ세대 소비 트렌드 분석".as_bytes())
            }]
        });
        let (_, saved_mz) = ingest_chat_attachments(&root, "sessions", "s-mz-text", &mz_utf8_text)
            .expect("plain UTF-8 text starting with MZ must succeed as text/plain");
        assert_eq!(saved_mz.len(), 1);
        assert_eq!(saved_mz[0].mime_type, "text/plain");
        assert!(saved_mz[0].path.extension().and_then(|e| e.to_str()) == Some("txt"));

        let pe_binary = json!({
            "attachments": [{
                "name": "prog.bin",
                "mimeType": "application/x-pilot",
                "dataBase64": encode_base64(b"MZ\x90\x00\x03\x00\x00\x00")
            }]
        });
        let err_pe = ingest_chat_attachments(&root, "sessions", "s-pe", &pe_binary)
            .expect_err("PE binary starting with MZ and NUL must fail 415");
        assert_eq!(err_pe.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn valid_tiff_converts_to_jpeg_with_is_image_true_on_macos() {
        let root = std::env::temp_dir().join(format!(
            "afdesk-att-tiff-sips-{}",
            af_desk_db::write::new_uuid()
        ));
        let mut tiff: Vec<u8> = Vec::new();
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&10u16.to_le_bytes());
        let mut push_entry = |tag: u16, typ: u16, count: u32, val: u32| {
            tiff.extend_from_slice(&tag.to_le_bytes());
            tiff.extend_from_slice(&typ.to_le_bytes());
            tiff.extend_from_slice(&count.to_le_bytes());
            tiff.extend_from_slice(&val.to_le_bytes());
        };
        let bits_offset: u32 = 8 + 2 + 10 * 12 + 4;
        let pixel_offset: u32 = bits_offset + 6;
        push_entry(256, 4, 1, 1);
        push_entry(257, 4, 1, 1);
        push_entry(258, 3, 3, bits_offset);
        push_entry(259, 3, 1, 1);
        push_entry(262, 3, 1, 2);
        push_entry(273, 4, 1, pixel_offset);
        push_entry(277, 3, 1, 3);
        push_entry(278, 4, 1, 1);
        push_entry(279, 4, 1, 3);
        push_entry(284, 3, 1, 1);
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff.extend_from_slice(&8u16.to_le_bytes());
        tiff.extend_from_slice(&8u16.to_le_bytes());
        tiff.extend_from_slice(&8u16.to_le_bytes());
        tiff.extend_from_slice(&[255u8, 64, 32]);

        let body = json!({
            "attachments": [{
                "name": "scan.tiff",
                "mimeType": "image/tiff",
                "dataBase64": encode_base64(&tiff)
            }]
        });
        let (sanitized, saved) =
            ingest_chat_attachments(&root, "sessions", "s-tiff", &body).expect("ingest tiff");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].mime_type, "image/jpeg");
        assert!(saved[0].is_image);
        assert_eq!(sanitized["attachments"][0]["type"], "image");
        assert_eq!(sanitized["attachments"][0]["mediaType"], "image/jpeg");
        let stored_bytes = fs::read(&saved[0].path).expect("read converted jpeg");
        assert!(stored_bytes.starts_with(&[0xFF, 0xD8, 0xFF]));

        let _ = fs::remove_dir_all(&root);
    }
}
